//! Metadata for library items.
//!
//! Sources, in priority order: local `.nfo` files, then TMDB, then metadata plugins (which
//! fill what the others left empty). Local artwork wins over downloaded artwork. Every refreshed item is marked as such even when nothing was found,
//! so it isn't retried on every scan; network errors leave it unmarked so it is.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use truckbed_core::events::Event;
use truckbed_core::model::{ImageKind, ItemKind};
use truckbed_db::images;
use truckbed_db::items::{self, Item, ItemMetadata};
use truckbed_db::{Db, DbError};
use truckbed_db::{matches, media};
use truckbed_events::EventBus;
use truckbed_library::MetadataRefresher;
use truckbed_library::naming;
use truckbed_plugin_host::PluginHost;

pub mod local;
pub mod nfo;
pub mod tmdb;

use nfo::Nfo;
use tmdb::{FindResults, SeasonDetails, TmdbClient, TmdbError};

/// TruckBed's project key for The Movie Database (a v3 API key), shipped so metadata works out of
/// the box, as docs/decisions.md ("Bundled TMDB key") records. It's public by nature: any shipped
/// binary contains it.
const PROJECT_TMDB_KEY: &str = "b9e63257c6feceb88b8e33bae7561474";

/// The TMDB key built into this binary: `TRUCKBED_TMDB_API_KEY` at build time when it's set and
/// not empty (e.g. a fork with its own key), otherwise the project key. Owners can always set
/// their own key in the settings, which wins over this one.
pub fn built_in_tmdb_key() -> &'static str {
    option_env!("TRUCKBED_TMDB_API_KEY")
        .map(str::trim)
        .filter(|k| !k.is_empty())
        .unwrap_or(PROJECT_TMDB_KEY)
}

#[derive(Debug, thiserror::Error)]
pub enum MetadataError {
    #[error(transparent)]
    Db(#[from] DbError),
    #[error(transparent)]
    Tmdb(#[from] TmdbError),
    #[error("cannot save image: {0}")]
    Io(#[from] std::io::Error),
}

#[derive(Debug, Clone)]
pub struct MetadataOptions {
    /// Where downloaded artwork goes (`<data>/metadata`).
    pub images_dir: PathBuf,
    pub download_images: bool,
    /// Metadata language (`en-US`), passed to metadata plugins.
    pub language: String,
}

pub struct MetadataService {
    db: Db,
    bus: EventBus,
    tmdb: Option<TmdbClient>,
    options: MetadataOptions,
    plugins: Option<Arc<PluginHost>>,
}

/// TMDB season details fetched during one refresh batch, so a season's episodes share one
/// request. Every batch (a scan's refresh, or one item refreshed on its own) starts with an
/// empty cache, so a refresh always sees TMDB's current data.
#[derive(Default)]
struct SeasonCache(HashMap<(i64, i32), Arc<SeasonDetails>>);

/// What a refresh reads from the files next to an item: its NFO and its artwork.
#[derive(Default)]
struct LocalFiles {
    nfo: Nfo,
    images: Vec<(ImageKind, PathBuf)>,
}

/// Runs `read` on the blocking thread pool: finding and reading local files is synchronous
/// file I/O, which mustn't hold up the async workers (a slow network share stalls it).
async fn read_local(
    read: impl FnOnce() -> LocalFiles + Send + 'static,
) -> Result<LocalFiles, MetadataError> {
    tokio::task::spawn_blocking(read)
        .await
        .map_err(|e| MetadataError::Io(std::io::Error::other(e)))
}

/// What TMDB says about a movie or a series, in TruckBed's terms.
struct Found {
    metadata: ItemMetadata,
    poster: Option<String>,
    backdrop: Option<String>,
    /// Ids on other sites, as `(provider, id)`.
    ids: Vec<(&'static str, String)>,
}

/// The TMDB calls and fields that differ between movies and series; the lookup around
/// them is [`MetadataService::title`].
trait TmdbTitle {
    /// A search result.
    type Hit;
    type Details;
    async fn search(
        tmdb: &TmdbClient,
        title: &str,
        year: Option<i32>,
    ) -> Result<Vec<Self::Hit>, TmdbError>;
    /// The id of the first match of a lookup by IMDb id.
    fn imdb_match(found: &FindResults) -> Option<i64>;
    /// Title, original title, release date and popularity, for [`tmdb::best_match`].
    fn hit_fields(hit: &Self::Hit) -> (&str, Option<&str>, Option<&str>, f64);
    fn hit_id(hit: &Self::Hit) -> i64;
    async fn details(tmdb: &TmdbClient, id: i64) -> Result<Self::Details, TmdbError>;
    /// The details, with the age rating for `country`.
    fn read(details: Self::Details, country: &str) -> Found;
}

struct Movie;

impl TmdbTitle for Movie {
    type Hit = tmdb::MovieResult;
    type Details = tmdb::MovieDetails;

    async fn search(
        tmdb: &TmdbClient,
        title: &str,
        year: Option<i32>,
    ) -> Result<Vec<Self::Hit>, TmdbError> {
        tmdb.search_movie(title, year).await
    }

    fn imdb_match(found: &FindResults) -> Option<i64> {
        found.movie_results.first().map(|m| m.id)
    }

    fn hit_fields(m: &Self::Hit) -> (&str, Option<&str>, Option<&str>, f64) {
        (
            m.title.as_str(),
            m.original_title.as_deref(),
            m.release_date.as_deref(),
            m.popularity,
        )
    }

    fn hit_id(m: &Self::Hit) -> i64 {
        m.id
    }

    async fn details(tmdb: &TmdbClient, id: i64) -> Result<Self::Details, TmdbError> {
        tmdb.movie(id).await
    }

    fn read(details: Self::Details, country: &str) -> Found {
        Found {
            metadata: ItemMetadata {
                title: details.title,
                original_title: details.original_title,
                sort_title: None,
                year: tmdb::year_of(details.release_date.as_deref()),
                overview: details.overview.filter(|s| !s.is_empty()),
                tagline: details.tagline.filter(|s| !s.is_empty()),
                premiere_date: details.release_date.filter(|s| !s.is_empty()),
                runtime_ms: details.runtime.filter(|r| *r > 0).map(|m| m * 60_000),
                community_rating: details.vote_average.filter(|v| *v > 0.0),
                official_rating: details.release_dates.as_ref().and_then(|r| {
                    r.results
                        .iter()
                        .find(|c| c.iso_3166_1 == country)
                        .and_then(|c| c.release_dates.iter().find(|d| !d.certification.is_empty()))
                        .map(|d| d.certification.clone())
                }),
                genres: non_empty_list(details.genres.into_iter().map(|g| g.name).collect()),
                studios: non_empty_list(
                    details
                        .production_companies
                        .into_iter()
                        .map(|g| g.name)
                        .collect(),
                ),
            },
            poster: details.poster_path,
            backdrop: details.backdrop_path,
            ids: details
                .imdb_id
                .filter(|s| !s.is_empty())
                .map(|imdb| ("imdb", imdb))
                .into_iter()
                .collect(),
        }
    }
}

struct Series;

impl TmdbTitle for Series {
    type Hit = tmdb::TvResult;
    type Details = tmdb::TvDetails;

    async fn search(
        tmdb: &TmdbClient,
        title: &str,
        year: Option<i32>,
    ) -> Result<Vec<Self::Hit>, TmdbError> {
        tmdb.search_tv(title, year).await
    }

    fn imdb_match(found: &FindResults) -> Option<i64> {
        found.tv_results.first().map(|r| r.id)
    }

    fn hit_fields(r: &Self::Hit) -> (&str, Option<&str>, Option<&str>, f64) {
        (
            r.name.as_str(),
            r.original_name.as_deref(),
            r.first_air_date.as_deref(),
            r.popularity,
        )
    }

    fn hit_id(r: &Self::Hit) -> i64 {
        r.id
    }

    async fn details(tmdb: &TmdbClient, id: i64) -> Result<Self::Details, TmdbError> {
        tmdb.tv(id).await
    }

    fn read(details: Self::Details, country: &str) -> Found {
        let mut ids = Vec::new();
        if let Some(ext) = details.external_ids {
            if let Some(imdb) = ext.imdb_id.filter(|s| !s.is_empty()) {
                ids.push(("imdb", imdb));
            }
            if let Some(tvdb) = ext.tvdb_id {
                ids.push(("tvdb", tvdb.to_string()));
            }
        }
        Found {
            metadata: ItemMetadata {
                title: details.name,
                original_title: details.original_name,
                sort_title: None,
                year: tmdb::year_of(details.first_air_date.as_deref()),
                overview: details.overview.filter(|s| !s.is_empty()),
                tagline: details.tagline.filter(|s| !s.is_empty()),
                premiere_date: details.first_air_date.filter(|s| !s.is_empty()),
                runtime_ms: details.episode_run_time.first().map(|m| m * 60_000),
                community_rating: details.vote_average.filter(|v| *v > 0.0),
                official_rating: details.content_ratings.as_ref().and_then(|r| {
                    r.results
                        .iter()
                        .find(|c| c.iso_3166_1 == country && !c.rating.is_empty())
                        .map(|c| c.rating.clone())
                }),
                genres: non_empty_list(details.genres.into_iter().map(|g| g.name).collect()),
                studios: non_empty_list(details.networks.into_iter().map(|g| g.name).collect()),
            },
            poster: details.poster_path,
            backdrop: details.backdrop_path,
            ids,
        }
    }
}

impl MetadataService {
    pub fn new(db: Db, bus: EventBus, tmdb: Option<TmdbClient>, options: MetadataOptions) -> Self {
        Self {
            db,
            bus,
            tmdb,
            options,
            plugins: None,
        }
    }

    /// Also asks the metadata plugins running in `host`.
    pub fn with_plugins(mut self, host: Arc<PluginHost>) -> Self {
        self.plugins = Some(host);
        self
    }

    pub fn has_tmdb(&self) -> bool {
        self.tmdb.is_some()
    }

    /// Refreshes one item now.
    pub async fn refresh_item(&self, id: i64) -> Result<(), MetadataError> {
        self.refresh_in_batch(id, &mut SeasonCache::default()).await
    }

    /// Refreshes one item as part of a batch that shares `seasons`.
    async fn refresh_in_batch(
        &self,
        id: i64,
        seasons: &mut SeasonCache,
    ) -> Result<(), MetadataError> {
        let Some(item) = items::get(&self.db, id).await? else {
            return Ok(());
        };
        let result = match item.kind {
            ItemKind::Movie => self.movie(&item).await,
            ItemKind::Series => self.series(&item).await,
            ItemKind::Season => self.season(&item, seasons).await,
            ItemKind::Episode => self.episode(&item, seasons).await,
        };
        if result.is_ok() {
            self.bus.publish(Event::MetadataRefreshed { item_id: id });
        }
        result
    }

    async fn ids(&self, item_id: i64) -> Result<HashMap<String, String>, MetadataError> {
        Ok(items::external_ids(&self.db, item_id)
            .await?
            .into_iter()
            .collect())
    }

    async fn store_nfo_ids(&self, item_id: i64, nfo: &Nfo) -> Result<(), MetadataError> {
        for (provider, value) in [
            ("tmdb", &nfo.tmdb_id),
            ("imdb", &nfo.imdb_id),
            ("tvdb", &nfo.tvdb_id),
        ] {
            if let Some(value) = value {
                items::set_external_id(&self.db, item_id, provider, value).await?;
            }
        }
        Ok(())
    }

    /// Stores what a refresh found: the artwork (local first), then the metadata, `ours`
    /// (local) over `remote` (TMDB), with what the plugins add.
    async fn save(
        &self,
        item: &Item,
        local_images: Vec<(ImageKind, PathBuf)>,
        remote_images: Vec<(ImageKind, String)>,
        remote: ItemMetadata,
        ours: ItemMetadata,
    ) -> Result<(), MetadataError> {
        self.store_images(item.id, local_images, remote_images)
            .await?;
        let merged = self
            .with_plugin_metadata(item, overlay(remote, ours))
            .await?;
        items::set_metadata(&self.db, item.id, &merged).await?;
        Ok(())
    }

    // ---- movies and series ----------------------------------------------------------------

    async fn movie(&self, item: &Item) -> Result<(), MetadataError> {
        let files = media::files_for_item(&self.db, item.id).await?;
        let first = files.first().map(|f| PathBuf::from(&f.path));
        let file_count = files.len();
        let dir = item.path.as_deref().map(PathBuf::from);
        let local = read_local(move || {
            let Some(dir) = dir else {
                return LocalFiles::default();
            };
            let stem = first.as_deref().and_then(stem_of);
            let own_folder = count_videos(&dir) == file_count;
            let mut names: Vec<String> = stem.iter().cloned().collect();
            if own_folder {
                names.push("movie".into());
            }
            LocalFiles {
                nfo: read_nfo(&dir, &names),
                images: local::item_images(&dir, stem.as_deref(), own_folder, false),
            }
        })
        .await?;
        self.title::<Movie>(item, local).await
    }

    async fn series(&self, item: &Item) -> Result<(), MetadataError> {
        let dir = item.path.as_deref().map(PathBuf::from);
        let local = read_local(move || match dir {
            Some(dir) => LocalFiles {
                nfo: read_nfo(&dir, &["tvshow".into()]),
                images: local::item_images(&dir, None, true, false),
            },
            None => LocalFiles::default(),
        })
        .await?;
        self.title::<Series>(item, local).await
    }

    /// Refreshes a movie or a series: its NFO, then TMDB, then the plugins.
    async fn title<K: TmdbTitle>(
        &self,
        item: &Item,
        local: LocalFiles,
    ) -> Result<(), MetadataError> {
        self.store_nfo_ids(item.id, &local.nfo).await?;
        let ours = nfo_metadata(&local.nfo);

        let mut remote = ItemMetadata::default();
        let mut remote_images = Vec::new();
        if let Some(tmdb) = &self.tmdb {
            let title = ours.title.clone().unwrap_or_else(|| item.title.clone());
            let year = ours.year.or(item.year);
            match self.tmdb_details::<K>(tmdb, item.id, &title, year).await? {
                Some((tmdb_id, details)) => {
                    let found = K::read(details, tmdb.country());
                    items::set_external_id(&self.db, item.id, "tmdb", &tmdb_id.to_string()).await?;
                    for (provider, value) in &found.ids {
                        items::set_external_id(&self.db, item.id, provider, value).await?;
                    }
                    remote = found.metadata;
                    remote_images.extend(
                        found
                            .poster
                            .map(|p| (ImageKind::Poster, tmdb.image_url(&p, "w780"))),
                    );
                    remote_images.extend(
                        found
                            .backdrop
                            .map(|p| (ImageKind::Backdrop, tmdb.image_url(&p, "w1280"))),
                    );
                }
                None => tracing::info!(item_id = item.id, %title, ?year, "no TMDB match"),
            }
        }
        self.save(item, local.images, remote_images, remote, ours)
            .await
    }

    /// The title's TMDB id and details: by the TMDB id it has, its IMDb id, then a search
    /// with and without the year. A stale id (e.g. from an old NFO) is "no match", not a
    /// failure.
    async fn tmdb_details<K: TmdbTitle>(
        &self,
        tmdb: &TmdbClient,
        item_id: i64,
        title: &str,
        year: Option<i32>,
    ) -> Result<Option<(i64, K::Details)>, MetadataError> {
        let Some(stored) = matches::get(&self.db, item_id).await? else {
            return Ok(None);
        };
        let mut ids = stored.name_ids;
        ids.extend(stored.ids);
        let id = if let Some(id) = ids.get("tmdb").and_then(|id| id.parse().ok()) {
            Some(id)
        } else if let Some(imdb) = ids.get("imdb")
            && let Some(id) = K::imdb_match(&tmdb.find_by_imdb(imdb).await?)
        {
            Some(id)
        } else {
            let mut results = K::search(tmdb, title, year).await?;
            if results.is_empty() && year.is_some() {
                results = K::search(tmdb, title, None).await?;
            }
            tmdb::best_match(&results, title, year, K::hit_fields).map(K::hit_id)
        };
        let Some(id) = id else {
            return Ok(None);
        };
        match K::details(tmdb, id).await {
            Ok(details) => Ok(Some((id, details))),
            Err(TmdbError::Status(404)) => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    // ---- seasons and episodes -------------------------------------------------------------

    /// TMDB season details for an item's series, fetched once per refresh batch.
    async fn tmdb_season(
        &self,
        series: &Item,
        number: i32,
        seasons: &mut SeasonCache,
    ) -> Result<Option<Arc<SeasonDetails>>, MetadataError> {
        let Some(tmdb) = &self.tmdb else {
            return Ok(None);
        };
        let Some(tv_id) = self
            .ids(series.id)
            .await?
            .get("tmdb")
            .and_then(|id| id.parse::<i64>().ok())
        else {
            return Ok(None);
        };
        if let Some(cached) = seasons.0.get(&(tv_id, number)) {
            return Ok(Some(cached.clone()));
        }
        let details = match tmdb.season(tv_id, number).await {
            Ok(d) => Arc::new(d),
            Err(TmdbError::Status(404)) => return Ok(None),
            Err(e) => return Err(e.into()),
        };
        seasons.0.insert((tv_id, number), details.clone());
        Ok(Some(details))
    }

    async fn season(&self, item: &Item, seasons: &mut SeasonCache) -> Result<(), MetadataError> {
        let Some(series) = self.parent(item).await? else {
            return Ok(());
        };
        let number = item.index_number.unwrap_or(1);
        let series_dir = series.path.as_deref().map(PathBuf::from);
        let own_dir = item
            .path
            .as_deref()
            .map(PathBuf::from)
            .filter(|d| Some(d) != series_dir.as_ref());
        let local = read_local(move || LocalFiles {
            nfo: own_dir
                .as_deref()
                .map(|d| read_nfo(d, &["season".into()]))
                .unwrap_or_default(),
            images: local::season_poster(own_dir.as_deref(), series_dir.as_deref(), number)
                .map(|p| vec![(ImageKind::Poster, p)])
                .unwrap_or_default(),
        })
        .await?;
        let ours = nfo_metadata(&local.nfo);

        let mut remote = ItemMetadata::default();
        let mut remote_images = Vec::new();
        if let Some(season) = self.tmdb_season(&series, number, seasons).await? {
            remote = ItemMetadata {
                title: season.name.clone().filter(|s| !s.is_empty()),
                overview: season.overview.clone().filter(|s| !s.is_empty()),
                premiere_date: season.air_date.clone(),
                year: tmdb::year_of(season.air_date.as_deref()),
                ..Default::default()
            };
            if let (Some(tmdb), Some(path)) = (&self.tmdb, &season.poster_path) {
                remote_images.push((ImageKind::Poster, tmdb.image_url(path, "w780")));
            }
        }
        self.save(item, local.images, remote_images, remote, ours)
            .await
    }

    async fn episode(&self, item: &Item, seasons: &mut SeasonCache) -> Result<(), MetadataError> {
        let files = media::files_for_item(&self.db, item.id).await?;
        let file = files.first().map(|f| PathBuf::from(&f.path));
        let local = read_local(move || {
            let stem = file.as_deref().and_then(stem_of);
            match (file.as_deref().and_then(Path::parent), stem) {
                (Some(dir), Some(stem)) => LocalFiles {
                    nfo: read_nfo(dir, std::slice::from_ref(&stem)),
                    images: local::item_images(dir, Some(&stem), false, true),
                },
                _ => LocalFiles::default(),
            }
        })
        .await?;
        self.store_nfo_ids(item.id, &local.nfo).await?;
        let ours = nfo_metadata(&local.nfo);

        let mut remote = ItemMetadata::default();
        let mut remote_images = Vec::new();
        let season = self.parent(item).await?;
        let series = match &season {
            Some(s) => self.parent(s).await?,
            None => None,
        };
        if let (Some(season), Some(series), Some(number)) = (&season, &series, item.index_number) {
            let season_number = season.index_number.unwrap_or(1);
            if let Some(details) = self.tmdb_season(series, season_number, seasons).await?
                && let Some(ep) = details.episodes.iter().find(|e| e.episode_number == number)
            {
                remote = ItemMetadata {
                    title: ep.name.clone().filter(|s| !s.is_empty()),
                    overview: ep.overview.clone().filter(|s| !s.is_empty()),
                    premiere_date: ep.air_date.clone(),
                    year: tmdb::year_of(ep.air_date.as_deref()),
                    runtime_ms: ep.runtime.filter(|r| *r > 0).map(|m| m * 60_000),
                    community_rating: ep.vote_average.filter(|v| *v > 0.0),
                    ..Default::default()
                };
                if let (Some(tmdb), Some(path)) = (&self.tmdb, &ep.still_path) {
                    remote_images.push((ImageKind::Thumb, tmdb.image_url(path, "w780")));
                }
            }
        }
        self.save(item, local.images, remote_images, remote, ours)
            .await
    }

    async fn parent(&self, item: &Item) -> Result<Option<Item>, MetadataError> {
        match item.parent_id {
            Some(id) => Ok(items::get(&self.db, id).await?),
            None => Ok(None),
        }
    }

    // ---- plugins --------------------------------------------------------------------------

    /// Asks the metadata plugins about `item` and fills what `merged` (local + TMDB) left
    /// empty. Ids they found are stored (never replacing known ones); artwork they suggest
    /// is downloaded for kinds the item has no image of yet.
    async fn with_plugin_metadata(
        &self,
        item: &Item,
        mut merged: ItemMetadata,
    ) -> Result<ItemMetadata, MetadataError> {
        let Some(host) = self.plugins.as_ref().filter(|h| h.has_metadata_providers()) else {
            return Ok(merged);
        };
        use truckbed_plugin_host::{ImageKind as PluginImage, LookupQuery, MediaKind};
        let ids = items::external_ids(&self.db, item.id).await?;
        let (mut series_ids, mut season_number, mut episode_number) = (vec![], None, None);
        match item.kind {
            ItemKind::Season => {
                season_number = item.index_number;
                if let Some(series) = self.parent(item).await? {
                    series_ids = items::external_ids(&self.db, series.id).await?;
                }
            }
            ItemKind::Episode => {
                episode_number = item.index_number;
                if let Some(season) = self.parent(item).await? {
                    season_number = season.index_number;
                    if let Some(series) = self.parent(&season).await? {
                        series_ids = items::external_ids(&self.db, series.id).await?;
                    }
                }
            }
            ItemKind::Movie | ItemKind::Series => {}
        }
        let query = LookupQuery {
            kind: match item.kind {
                ItemKind::Movie => MediaKind::Movie,
                ItemKind::Series => MediaKind::Series,
                ItemKind::Season => MediaKind::Season,
                ItemKind::Episode => MediaKind::Episode,
            },
            title: merged.title.clone().unwrap_or_else(|| item.title.clone()),
            year: merged.year.or(item.year),
            ids: ids.clone(),
            series_ids,
            season_number,
            episode_number,
            language: self.options.language.clone(),
        };
        let mut known: Vec<String> = ids.into_iter().map(|(provider, _)| provider).collect();
        for (plugin, found) in host.lookup(&query).await {
            for (provider, value) in &found.ids {
                let provider = provider.trim().to_lowercase();
                if provider.is_empty() || value.trim().is_empty() || known.contains(&provider) {
                    continue;
                }
                items::set_external_id(&self.db, item.id, &provider, value.trim()).await?;
                known.push(provider);
            }
            let text = |s: &Option<String>| s.clone().filter(|s| !s.trim().is_empty());
            let list = |l: &[String]| non_empty_list(l.to_vec());
            let theirs = ItemMetadata {
                title: text(&found.title),
                original_title: text(&found.original_title),
                sort_title: None,
                year: found.year,
                overview: text(&found.overview),
                tagline: text(&found.tagline),
                premiere_date: text(&found.premiere_date),
                runtime_ms: found
                    .runtime_minutes
                    .filter(|m| *m > 0)
                    .map(|m| i64::from(m) * 60_000),
                community_rating: found
                    .community_rating
                    .filter(|r| (0.0..=10.0).contains(r) && *r > 0.0)
                    .map(f64::from),
                official_rating: text(&found.official_rating),
                genres: list(&found.genres),
                studios: list(&found.studios),
            };
            merged = overlay(theirs, merged);

            if !self.options.download_images {
                continue;
            }
            let have: Vec<ImageKind> = images::images(&self.db, item.id)
                .await?
                .into_iter()
                .map(|i| i.kind)
                .collect();
            for image in &found.images {
                let kind = match image.kind {
                    PluginImage::Poster => ImageKind::Poster,
                    PluginImage::Backdrop => ImageKind::Backdrop,
                    PluginImage::Logo => ImageKind::Logo,
                    PluginImage::Thumb => ImageKind::Thumb,
                };
                if have.contains(&kind) {
                    continue;
                }
                match host.download(&plugin, &image.url, 20 << 20).await {
                    Ok(bytes) => {
                        let source = format!("plugin:{plugin}");
                        self.save_image(item.id, kind, &image.url, &bytes, &source)
                            .await?;
                    }
                    Err(e) => {
                        tracing::warn!(
                            item_id = item.id,
                            plugin,
                            url = image.url,
                            "image download failed: {e}"
                        )
                    }
                }
            }
        }
        Ok(merged)
    }

    // ---- images ---------------------------------------------------------------------------

    async fn store_images(
        &self,
        item_id: i64,
        local: Vec<(ImageKind, PathBuf)>,
        remote: Vec<(ImageKind, String)>,
    ) -> Result<(), MetadataError> {
        let mut have = Vec::new();
        for (kind, path) in local {
            images::set_image(&self.db, item_id, kind, &path.to_string_lossy(), "local").await?;
            have.push(kind);
        }
        if !self.options.download_images {
            return Ok(());
        }
        let Some(tmdb) = &self.tmdb else {
            return Ok(());
        };
        for (kind, url) in remote {
            if have.contains(&kind) {
                continue;
            }
            // Keep a previous download if this one fails; artwork is nice-to-have.
            match tmdb.download(&url).await {
                Ok(bytes) => self.save_image(item_id, kind, &url, &bytes, "tmdb").await?,
                Err(e) => tracing::warn!(item_id, %url, "image download failed: {e}"),
            }
        }
        Ok(())
    }
}

impl MetadataService {
    /// Stores downloaded artwork as `<images>/<item>/<kind>.<ext>`.
    async fn save_image(
        &self,
        item_id: i64,
        kind: ImageKind,
        url: &str,
        bytes: &[u8],
        source: &str,
    ) -> Result<(), MetadataError> {
        let ext = image::guess_format(bytes)
            .ok()
            .and_then(|f| f.extensions_str().first().copied())
            .or_else(|| {
                url.split(['?', '#'])
                    .next()
                    .and_then(|u| u.rsplit('.').next())
                    .filter(|e| e.len() <= 4 && e.chars().all(|c| c.is_ascii_alphanumeric()))
            })
            .unwrap_or("jpg");
        let dir = self.options.images_dir.join(item_id.to_string());
        tokio::fs::create_dir_all(&dir).await?;
        let path = dir.join(format!("{}.{ext}", kind.as_str()));
        let tmp = dir.join(format!(".{}.tmp", kind.as_str()));
        tokio::fs::write(&tmp, bytes).await?;
        tokio::fs::rename(&tmp, &path).await?;
        images::set_image(&self.db, item_id, kind, &path.to_string_lossy(), source).await?;
        Ok(())
    }
}

/// Computes placeholder colors (DESIGN.md §7.1) for every image that lacks one. Runs at
/// startup and after each metadata refresh; cheap when there's nothing to do.
pub async fn fill_image_colors(db: &Db) -> Result<u64, MetadataError> {
    let mut done = 0;
    loop {
        let batch = images::images_without_color(db, 64).await?;
        if batch.is_empty() {
            return Ok(done);
        }
        for (item_id, kind, path) in batch {
            let color =
                tokio::task::spawn_blocking(move || average_color(std::path::Path::new(&path)))
                    .await
                    .ok()
                    .flatten();
            // "" marks an unreadable image so it isn't retried every pass.
            images::set_image_color(db, item_id, kind, color.as_deref().unwrap_or("")).await?;
            done += 1;
        }
    }
}

/// Mean color of an image as `#rrggbb` (decoded at a small size; alpha-weighted).
pub fn average_color(path: &std::path::Path) -> Option<String> {
    let img = image::ImageReader::open(path)
        .ok()?
        .with_guessed_format()
        .ok()?
        .decode()
        .ok()?;
    let small = img.thumbnail(32, 32).to_rgba8();
    let (mut r, mut g, mut b, mut w) = (0u64, 0u64, 0u64, 0u64);
    for p in small.pixels() {
        let a = u64::from(p[3]);
        r += u64::from(p[0]) * a;
        g += u64::from(p[1]) * a;
        b += u64::from(p[2]) * a;
        w += a;
    }
    if w == 0 {
        return None;
    }
    Some(format!("#{:02x}{:02x}{:02x}", r / w, g / w, b / w))
}

#[async_trait::async_trait]
impl MetadataRefresher for MetadataService {
    async fn refresh(&self, item_ids: &[i64], progress: &truckbed_library::Progress) -> u64 {
        let failed = self.refresh_all(item_ids, progress).await;
        if let Err(e) = fill_image_colors(&self.db).await {
            tracing::warn!("computing image colors failed: {e}");
        }
        failed
    }
}

/// After this many titles in a row for which TMDB couldn't be reached, a refresh stops: each
/// of the others would wait out the timeout, too, and no library is scanned meanwhile.
const MAX_UNREACHABLE: u32 = 3;

impl MetadataService {
    async fn refresh_all(&self, item_ids: &[i64], progress: &truckbed_library::Progress) -> u64 {
        let mut failed = 0;
        let mut unreachable = 0;
        let mut seasons = SeasonCache::default();
        for (n, id) in item_ids.iter().enumerate() {
            progress(n as u64);
            let Err(e) = self.refresh_in_batch(*id, &mut seasons).await else {
                unreachable = 0;
                continue;
            };
            tracing::warn!(item_id = id, "metadata refresh failed: {e}");
            failed += 1;
            let left = (item_ids.len() - n - 1) as u64;
            match e {
                MetadataError::Tmdb(TmdbError::Unauthorized) => {
                    tracing::error!("TMDB rejected the API key; skipping the rest of this refresh");
                    return failed + left;
                }
                MetadataError::Tmdb(e) if e.is_unreachable() => {
                    unreachable += 1;
                    if unreachable == MAX_UNREACHABLE {
                        tracing::error!(
                            left,
                            "TMDB can't be reached; the rest of this refresh waits for the next scan"
                        );
                        return failed + left;
                    }
                }
                _ => unreachable = 0,
            }
        }
        progress(item_ids.len() as u64);
        failed
    }
}

// ---- helpers ------------------------------------------------------------------------------

fn stem_of(path: &Path) -> Option<String> {
    path.file_stem().map(|s| s.to_string_lossy().into_owned())
}

/// The video files directly in `dir` that a scan takes for titles. Blocking: reads the folder.
fn count_videos(dir: &Path) -> usize {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    let mut videos: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| naming::has_extension(p, naming::VIDEO_EXTENSIONS) && !naming::is_ignored(p))
        .collect();
    naming::main_videos(&mut videos, |path| path);
    videos.len()
}

/// The first NFO named `<name>.nfo` in `dir`, parsed. Blocking: reads the folder and file.
fn read_nfo(dir: &Path, names: &[String]) -> Nfo {
    local::find_nfo(dir, names)
        .and_then(|path| std::fs::read(&path).ok())
        .map(|bytes| nfo::parse(&String::from_utf8_lossy(&bytes)))
        .unwrap_or_default()
}

fn non_empty_list(list: Vec<String>) -> Option<Vec<String>> {
    (!list.is_empty()).then_some(list)
}

fn nfo_metadata(nfo: &Nfo) -> ItemMetadata {
    ItemMetadata {
        title: nfo.title.clone(),
        original_title: nfo.original_title.clone(),
        sort_title: nfo.sort_title.as_deref().map(str::to_lowercase),
        year: nfo
            .year
            .or_else(|| tmdb::year_of(nfo.premiere_date.as_deref())),
        overview: nfo.overview.clone(),
        tagline: nfo.tagline.clone(),
        premiere_date: nfo.premiere_date.clone(),
        runtime_ms: nfo.runtime_minutes.map(|m| m * 60_000),
        community_rating: nfo.rating,
        official_rating: nfo.official_rating.clone(),
        genres: non_empty_list(nfo.genres.clone()),
        studios: non_empty_list(nfo.studios.clone()),
    }
}

/// `top` wins wherever it has a value.
fn overlay(base: ItemMetadata, top: ItemMetadata) -> ItemMetadata {
    ItemMetadata {
        title: top.title.or(base.title),
        original_title: top.original_title.or(base.original_title),
        sort_title: top.sort_title.or(base.sort_title),
        year: top.year.or(base.year),
        overview: top.overview.or(base.overview),
        tagline: top.tagline.or(base.tagline),
        premiere_date: top.premiere_date.or(base.premiere_date),
        runtime_ms: top.runtime_ms.or(base.runtime_ms),
        community_rating: top.community_rating.or(base.community_rating),
        official_rating: top.official_rating.or(base.official_rating),
        genres: top.genres.or(base.genres),
        studios: top.studios.or(base.studios),
    }
}

#[cfg(test)]
mod tests;
