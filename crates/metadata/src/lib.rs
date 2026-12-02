//! Metadata for library items.
//!
//! Sources, in priority order: local `.nfo` files, then TMDB. Local artwork wins over
//! downloaded artwork. Every refreshed item is marked as such even when nothing was found,
//! so it isn't retried on every scan; network errors leave it unmarked so it is.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use nitrate_core::events::Event;
use nitrate_core::model::{ImageKind, ItemKind};
use nitrate_db::items::{self, Item, ItemMetadata};
use nitrate_db::{Db, DbError};
use nitrate_events::EventBus;
use nitrate_library::MetadataRefresher;
use nitrate_library::naming;

pub mod local;
pub mod nfo;
pub mod tmdb;

use nfo::Nfo;
use tmdb::{SeasonDetails, TmdbClient, TmdbError};

/// Nitrate's project key for The Movie Database (a v3 API key), shipped so metadata works out
/// of the box, as PLAN.md §0 decided. It's public by nature: any shipped binary contains it.
const PROJECT_TMDB_KEY: &str = "b9e63257c6feceb88b8e33bae7561474";

/// The TMDB key built into this binary: `NITRATE_TMDB_API_KEY` at build time when it's set and
/// not empty (e.g. a fork with its own key), otherwise the project key. Owners can always set
/// their own key in the settings, which wins over this one.
pub fn built_in_tmdb_key() -> Option<&'static str> {
    let key = option_env!("NITRATE_TMDB_API_KEY")
        .map(str::trim)
        .filter(|k| !k.is_empty())
        .unwrap_or(PROJECT_TMDB_KEY);
    Some(key)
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
}

pub struct MetadataService {
    db: Db,
    bus: EventBus,
    tmdb: Option<TmdbClient>,
    options: MetadataOptions,
    seasons: Mutex<HashMap<(i64, i32), Arc<SeasonDetails>>>,
}

impl MetadataService {
    pub fn new(db: Db, bus: EventBus, tmdb: Option<TmdbClient>, options: MetadataOptions) -> Self {
        Self {
            db,
            bus,
            tmdb,
            options,
            seasons: Mutex::new(HashMap::new()),
        }
    }

    pub fn has_tmdb(&self) -> bool {
        self.tmdb.is_some()
    }

    /// Refreshes one item now.
    pub async fn refresh_item(&self, id: i64) -> Result<(), MetadataError> {
        let Some(item) = items::get(&self.db, id).await? else {
            return Ok(());
        };
        let result = match item.kind {
            ItemKind::Movie => self.movie(&item).await,
            ItemKind::Series => self.series(&item).await,
            ItemKind::Season => self.season(&item).await,
            ItemKind::Episode => self.episode(&item).await,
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

    // ---- movies ---------------------------------------------------------------------------

    async fn movie(&self, item: &Item) -> Result<(), MetadataError> {
        let files = items::files_for_item(&self.db, item.id).await?;
        let first = files.first().map(|f| PathBuf::from(&f.path));
        let dir = item.path.as_deref().map(PathBuf::from);
        let stem = first.as_deref().and_then(stem_of);
        let own_folder = dir
            .as_deref()
            .is_some_and(|d| count_videos(d) == files.len());

        let nfo = match &dir {
            Some(d) => {
                let mut names: Vec<String> = stem.iter().cloned().collect();
                if own_folder {
                    names.push("movie".into());
                }
                read_nfo(d, &names)
            }
            None => Nfo::default(),
        };
        self.store_nfo_ids(item.id, &nfo).await?;
        let local = nfo_metadata(&nfo);

        let mut remote = ItemMetadata::default();
        let mut remote_images = Vec::new();
        if let Some(tmdb) = &self.tmdb {
            let ids = self.ids(item.id).await?;
            let title = local.title.clone().unwrap_or_else(|| item.title.clone());
            let year = local.year.or(item.year);
            let found = match self.movie_id(tmdb, &ids, &title, year).await? {
                // A stale id (e.g. from an old NFO) is "no match", not a failure.
                Some(id) => match tmdb.movie(id).await {
                    Ok(details) => Some((id, details)),
                    Err(TmdbError::Status(404)) => None,
                    Err(e) => return Err(e.into()),
                },
                None => None,
            };
            if let Some((tmdb_id, details)) = found {
                items::set_external_id(&self.db, item.id, "tmdb", &tmdb_id.to_string()).await?;
                if let Some(imdb) = details.imdb_id.as_deref().filter(|s| !s.is_empty()) {
                    items::set_external_id(&self.db, item.id, "imdb", imdb).await?;
                }
                let country = tmdb.country().to_owned();
                remote = ItemMetadata {
                    title: details.title.clone(),
                    original_title: details.original_title.clone(),
                    sort_title: None,
                    year: tmdb::year_of(details.release_date.as_deref()),
                    overview: details.overview.clone().filter(|s| !s.is_empty()),
                    tagline: details.tagline.clone().filter(|s| !s.is_empty()),
                    premiere_date: details.release_date.clone().filter(|s| !s.is_empty()),
                    runtime_ms: details.runtime.filter(|r| *r > 0).map(|m| m * 60_000),
                    community_rating: details.vote_average.filter(|v| *v > 0.0),
                    official_rating: details.release_dates.as_ref().and_then(|r| {
                        r.results
                            .iter()
                            .find(|c| c.iso_3166_1 == country)
                            .and_then(|c| {
                                c.release_dates.iter().find(|d| !d.certification.is_empty())
                            })
                            .map(|d| d.certification.clone())
                    }),
                    genres: non_empty_list(details.genres.iter().map(|g| g.name.clone()).collect()),
                    studios: non_empty_list(
                        details
                            .production_companies
                            .iter()
                            .map(|g| g.name.clone())
                            .collect(),
                    ),
                };
                remote_images.extend(
                    details
                        .poster_path
                        .map(|p| (ImageKind::Poster, tmdb.image_url(&p, "w780"))),
                );
                remote_images.extend(
                    details
                        .backdrop_path
                        .map(|p| (ImageKind::Backdrop, tmdb.image_url(&p, "w1280"))),
                );
            } else {
                tracing::info!(item_id = item.id, %title, ?year, "no TMDB match");
            }
        }

        let local_images = match &dir {
            Some(d) => local::item_images(d, stem.as_deref(), own_folder, false),
            None => vec![],
        };
        self.store_images(item.id, local_images, remote_images)
            .await?;
        items::set_metadata(&self.db, item.id, &overlay(remote, local)).await?;
        Ok(())
    }

    async fn movie_id(
        &self,
        tmdb: &TmdbClient,
        ids: &HashMap<String, String>,
        title: &str,
        year: Option<i32>,
    ) -> Result<Option<i64>, MetadataError> {
        if let Some(id) = ids.get("tmdb").and_then(|id| id.parse().ok()) {
            return Ok(Some(id));
        }
        if let Some(imdb) = ids.get("imdb")
            && let Some(found) = tmdb.find_by_imdb(imdb).await?.movie_results.first()
        {
            return Ok(Some(found.id));
        }
        let mut results = tmdb.search_movie(title, year).await?;
        if results.is_empty() && year.is_some() {
            results = tmdb.search_movie(title, None).await?;
        }
        Ok(tmdb::best_match(&results, title, year, |m| {
            (
                m.title.as_str(),
                m.original_title.as_deref(),
                m.release_date.as_deref(),
                m.popularity,
            )
        })
        .map(|m| m.id))
    }

    // ---- series / seasons / episodes ------------------------------------------------------

    async fn series(&self, item: &Item) -> Result<(), MetadataError> {
        let dir = item.path.as_deref().map(PathBuf::from);
        let nfo = dir
            .as_deref()
            .map(|d| read_nfo(d, &["tvshow".into()]))
            .unwrap_or_default();
        self.store_nfo_ids(item.id, &nfo).await?;
        let local = nfo_metadata(&nfo);

        let mut remote = ItemMetadata::default();
        let mut remote_images = Vec::new();
        if let Some(tmdb) = &self.tmdb {
            let ids = self.ids(item.id).await?;
            let title = local.title.clone().unwrap_or_else(|| item.title.clone());
            let year = local.year.or(item.year);
            let found = match self.tv_id(tmdb, &ids, &title, year).await? {
                Some(id) => match tmdb.tv(id).await {
                    Ok(details) => Some((id, details)),
                    Err(TmdbError::Status(404)) => None,
                    Err(e) => return Err(e.into()),
                },
                None => None,
            };
            if let Some((tmdb_id, details)) = found {
                items::set_external_id(&self.db, item.id, "tmdb", &tmdb_id.to_string()).await?;
                if let Some(ext) = &details.external_ids {
                    if let Some(imdb) = ext.imdb_id.as_deref().filter(|s| !s.is_empty()) {
                        items::set_external_id(&self.db, item.id, "imdb", imdb).await?;
                    }
                    if let Some(tvdb) = ext.tvdb_id {
                        items::set_external_id(&self.db, item.id, "tvdb", &tvdb.to_string())
                            .await?;
                    }
                }
                let country = tmdb.country().to_owned();
                remote = ItemMetadata {
                    title: details.name.clone(),
                    original_title: details.original_name.clone(),
                    sort_title: None,
                    year: tmdb::year_of(details.first_air_date.as_deref()),
                    overview: details.overview.clone().filter(|s| !s.is_empty()),
                    tagline: details.tagline.clone().filter(|s| !s.is_empty()),
                    premiere_date: details.first_air_date.clone().filter(|s| !s.is_empty()),
                    runtime_ms: details.episode_run_time.first().map(|m| m * 60_000),
                    community_rating: details.vote_average.filter(|v| *v > 0.0),
                    official_rating: details.content_ratings.as_ref().and_then(|r| {
                        r.results
                            .iter()
                            .find(|c| c.iso_3166_1 == country && !c.rating.is_empty())
                            .map(|c| c.rating.clone())
                    }),
                    genres: non_empty_list(details.genres.iter().map(|g| g.name.clone()).collect()),
                    studios: non_empty_list(
                        details.networks.iter().map(|g| g.name.clone()).collect(),
                    ),
                };
                remote_images.extend(
                    details
                        .poster_path
                        .map(|p| (ImageKind::Poster, tmdb.image_url(&p, "w780"))),
                );
                remote_images.extend(
                    details
                        .backdrop_path
                        .map(|p| (ImageKind::Backdrop, tmdb.image_url(&p, "w1280"))),
                );
            } else {
                tracing::info!(item_id = item.id, %title, ?year, "no TMDB match");
            }
        }
        let local_images = match &dir {
            Some(d) => local::item_images(d, None, true, false),
            None => vec![],
        };
        self.store_images(item.id, local_images, remote_images)
            .await?;
        items::set_metadata(&self.db, item.id, &overlay(remote, local)).await?;
        Ok(())
    }

    async fn tv_id(
        &self,
        tmdb: &TmdbClient,
        ids: &HashMap<String, String>,
        title: &str,
        year: Option<i32>,
    ) -> Result<Option<i64>, MetadataError> {
        if let Some(id) = ids.get("tmdb").and_then(|id| id.parse().ok()) {
            return Ok(Some(id));
        }
        if let Some(imdb) = ids.get("imdb")
            && let Some(found) = tmdb.find_by_imdb(imdb).await?.tv_results.first()
        {
            return Ok(Some(found.id));
        }
        let mut results = tmdb.search_tv(title, year).await?;
        if results.is_empty() && year.is_some() {
            results = tmdb.search_tv(title, None).await?;
        }
        Ok(tmdb::best_match(&results, title, year, |r| {
            (
                r.name.as_str(),
                r.original_name.as_deref(),
                r.first_air_date.as_deref(),
                r.popularity,
            )
        })
        .map(|r| r.id))
    }

    /// TMDB season details for an item's series, cached for the duration of the process
    /// (one request per season instead of one per episode).
    async fn tmdb_season(
        &self,
        series: &Item,
        number: i32,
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
        if let Some(cached) = self
            .seasons
            .lock()
            .expect("cache lock")
            .get(&(tv_id, number))
        {
            return Ok(Some(cached.clone()));
        }
        let details = match tmdb.season(tv_id, number).await {
            Ok(d) => Arc::new(d),
            Err(TmdbError::Status(404)) => return Ok(None),
            Err(e) => return Err(e.into()),
        };
        self.seasons
            .lock()
            .expect("cache lock")
            .insert((tv_id, number), details.clone());
        Ok(Some(details))
    }

    async fn season(&self, item: &Item) -> Result<(), MetadataError> {
        let Some(series) = self.parent(item).await? else {
            return Ok(());
        };
        let number = item.index_number.unwrap_or(1);
        let season_dir = item.path.as_deref().map(PathBuf::from);
        let series_dir = series.path.as_deref().map(PathBuf::from);
        let own_dir = season_dir
            .as_deref()
            .filter(|d| Some(*d) != series_dir.as_deref());

        let nfo = own_dir
            .map(|d| read_nfo(d, &["season".into()]))
            .unwrap_or_default();
        let local = nfo_metadata(&nfo);

        let mut remote = ItemMetadata::default();
        let mut remote_images = Vec::new();
        if let Some(season) = self.tmdb_season(&series, number).await? {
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
        let local_images = local::season_poster(own_dir, series_dir.as_deref(), number)
            .map(|p| vec![(ImageKind::Poster, p)])
            .unwrap_or_default();
        self.store_images(item.id, local_images, remote_images)
            .await?;
        items::set_metadata(&self.db, item.id, &overlay(remote, local)).await?;
        Ok(())
    }

    async fn episode(&self, item: &Item) -> Result<(), MetadataError> {
        let files = items::files_for_item(&self.db, item.id).await?;
        let file = files.first().map(|f| PathBuf::from(&f.path));
        let stem = file.as_deref().and_then(stem_of);
        let dir = file
            .as_deref()
            .and_then(Path::parent)
            .map(Path::to_path_buf);

        let nfo = match (&dir, &stem) {
            (Some(d), Some(s)) => read_nfo(d, std::slice::from_ref(s)),
            _ => Nfo::default(),
        };
        self.store_nfo_ids(item.id, &nfo).await?;
        let local = nfo_metadata(&nfo);

        let mut remote = ItemMetadata::default();
        let mut remote_images = Vec::new();
        let season = self.parent(item).await?;
        let series = match &season {
            Some(s) => self.parent(s).await?,
            None => None,
        };
        if let (Some(season), Some(series), Some(number)) = (&season, &series, item.index_number) {
            let season_number = season.index_number.unwrap_or(1);
            if let Some(details) = self.tmdb_season(series, season_number).await?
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
        let local_images = match (&dir, &stem) {
            (Some(d), Some(s)) => local::item_images(d, Some(s), false, true),
            _ => vec![],
        };
        self.store_images(item.id, local_images, remote_images)
            .await?;
        items::set_metadata(&self.db, item.id, &overlay(remote, local)).await?;
        Ok(())
    }

    async fn parent(&self, item: &Item) -> Result<Option<Item>, MetadataError> {
        match item.parent_id {
            Some(id) => Ok(items::get(&self.db, id).await?),
            None => Ok(None),
        }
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
            items::set_image(&self.db, item_id, kind, &path.to_string_lossy(), "local").await?;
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
                Ok(bytes) => {
                    let ext = url
                        .rsplit('.')
                        .next()
                        .filter(|e| e.len() <= 4)
                        .unwrap_or("jpg");
                    let dir = self.options.images_dir.join(item_id.to_string());
                    tokio::fs::create_dir_all(&dir).await?;
                    let path = dir.join(format!("{}.{ext}", kind.as_str()));
                    let tmp = dir.join(format!(".{}.tmp", kind.as_str()));
                    tokio::fs::write(&tmp, &bytes).await?;
                    tokio::fs::rename(&tmp, &path).await?;
                    items::set_image(&self.db, item_id, kind, &path.to_string_lossy(), "tmdb")
                        .await?;
                }
                Err(e) => tracing::warn!(item_id, %url, "image download failed: {e}"),
            }
        }
        Ok(())
    }
}

/// Computes placeholder colours (DESIGN.md §7.1) for every image that lacks one. Runs at
/// startup and after each metadata refresh; cheap when there's nothing to do.
pub async fn fill_image_colors(db: &Db) -> Result<u64, MetadataError> {
    let mut done = 0;
    loop {
        let batch = items::images_without_color(db, 64).await?;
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
            items::set_image_color(db, item_id, kind, color.as_deref().unwrap_or("")).await?;
            done += 1;
        }
    }
}

/// Mean colour of an image as `#rrggbb` (decoded at a small size; alpha-weighted).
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
    async fn refresh(&self, item_ids: &[i64]) -> u64 {
        let failed = self.refresh_all(item_ids).await;
        if let Err(e) = fill_image_colors(&self.db).await {
            tracing::warn!("computing image colours failed: {e}");
        }
        failed
    }
}

impl MetadataService {
    async fn refresh_all(&self, item_ids: &[i64]) -> u64 {
        let mut failed = 0;
        for (n, id) in item_ids.iter().enumerate() {
            if let Err(e) = self.refresh_item(*id).await {
                tracing::warn!(item_id = id, "metadata refresh failed: {e}");
                failed += 1;
                if matches!(e, MetadataError::Tmdb(TmdbError::Unauthorized)) {
                    tracing::error!("TMDB rejected the API key; skipping the rest of this refresh");
                    return failed + (item_ids.len() - n - 1) as u64;
                }
            }
        }
        failed
    }
}

// ---- helpers ------------------------------------------------------------------------------

fn stem_of(path: &Path) -> Option<String> {
    path.file_stem().map(|s| s.to_string_lossy().into_owned())
}

fn count_videos(dir: &Path) -> usize {
    std::fs::read_dir(dir)
        .map(|entries| {
            entries
                .filter_map(Result::ok)
                .filter(|e| {
                    let p = e.path();
                    naming::has_extension(&p, naming::VIDEO_EXTENSIONS) && !naming::is_ignored(&p)
                })
                .count()
        })
        .unwrap_or(0)
}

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
