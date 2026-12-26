//! What a title is matched with, over real scans of a temporary library, with TMDB faked.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use truckbed_core::events::Event;
use truckbed_core::model::{ItemKind, LibraryKind, MatchSource};
use truckbed_db::items::{self, ExternalMatch, Item};
use truckbed_db::matches::{self, Ids};
use truckbed_db::{Db, images, libraries, sqlx};
use truckbed_events::EventBus;
use truckbed_library::{LibraryManager, MetadataRefresher, ScanOptions};
use wiremock::matchers::{method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

use crate::tmdb::TmdbClient;
use crate::{MatchError, MetadataOptions, MetadataService};

struct Fixture {
    dir: tempfile::TempDir,
    db: Db,
    bus: EventBus,
    server: MockServer,
    service: Arc<MetadataService>,
    manager: LibraryManager,
    library: i64,
    /// How many of TMDB's requests [`Self::asked`] has reported.
    reported: AtomicUsize,
}

/// How long a request about a match may take in the tests of what happens when it is over.
const LIMIT: Duration = Duration::from_millis(1500);
/// And in the others, where it must not be over because the machine is busy.
const PATIENT: Duration = Duration::from_secs(60);

impl Fixture {
    /// A library with these files, not scanned yet, and a TMDB that knows nothing.
    async fn new(kind: LibraryKind, files: &[&str]) -> Self {
        Self::build(kind, files, true, PATIENT).await
    }

    /// `provider`: whether titles are looked up at TMDB at all. `limit`: how long a request
    /// about a match may take.
    async fn build(kind: LibraryKind, files: &[&str], provider: bool, limit: Duration) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("library");
        std::fs::create_dir(&root).unwrap();
        let db = Db::in_memory().await.unwrap();
        let bus = EventBus::default();
        let roots = [root.to_string_lossy().into_owned()];
        let library = libraries::create(&db, "L", kind, &roots).await.unwrap();
        let server = MockServer::start().await;
        let service = service(&db, &bus, dir.path(), provider.then_some(&server));
        let service = Arc::new(service.with_request_limit(limit));
        let options = ScanOptions {
            ffprobe_path: "/nonexistent/ffprobe".into(),
            extract_keyframes: false,
            ..Default::default()
        };
        let manager = LibraryManager::start(db.clone(), bus.clone(), options, service.clone());
        let fixture = Self {
            dir,
            db,
            bus,
            server,
            service,
            manager,
            library,
            reported: AtomicUsize::new(0),
        };
        for file in files {
            fixture.write(file, "x");
        }
        fixture
    }

    /// The service of a server started with the built-in provider off, over the same library.
    fn with_provider_off(&self) -> MetadataService {
        service(&self.db, &self.bus, self.dir.path(), None)
    }

    /// Picks an entry for the title, and refreshes what follows from that.
    async fn pick(&self, entry: i64) {
        let id = self.title().await.id;
        let follow = self.service.pick(id, entry).await.unwrap();
        self.refresh(&follow).await;
    }

    async fn refresh(&self, items: &[i64]) {
        assert_eq!(self.service.refresh(items, &|_| {}).await, 0);
    }

    /// Everything that is stored about the title's match and shows on its page.
    async fn everything(&self) -> impl PartialEq + std::fmt::Debug + use<> {
        let title = self.title().await;
        let below = [
            self.all(ItemKind::Season).await,
            self.all(ItemKind::Episode).await,
        ];
        let pictures = self.pictures(title.id).await;
        (title, below, pictures, self.stored().await)
    }

    fn on_disk(&self, relative: &str) -> std::path::PathBuf {
        self.dir.path().join("library").join(relative)
    }

    fn write(&self, relative: &str, text: &str) {
        let path = self.on_disk(relative);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    /// Scans the library; none of its titles may fail.
    async fn scan(&self) {
        let report = self.manager.scan(self.library, false).await.unwrap();
        assert_eq!(report.failed, 0);
    }

    /// "Refresh all metadata".
    async fn refresh_all(&self) {
        let report = self.manager.scan(self.library, true).await.unwrap();
        assert_eq!(report.failed, 0);
    }

    async fn all(&self, kind: ItemKind) -> Vec<Item> {
        items::list_by_kind(&self.db, self.library, kind)
            .await
            .unwrap()
    }

    /// The library's one movie or series.
    async fn title(&self) -> Item {
        let mut titles = self.all(ItemKind::Movie).await;
        titles.extend(self.all(ItemKind::Series).await);
        assert_eq!(titles.len(), 1, "{titles:?}");
        titles.remove(0)
    }

    async fn stored(&self) -> matches::Match {
        let id = self.title().await.id;
        matches::get(&self.db, id).await.unwrap().unwrap()
    }

    /// Where the title's match came from and its TMDB id.
    async fn matched(&self) -> (Option<MatchSource>, Option<String>) {
        let stored = self.stored().await;
        (stored.source, stored.ids.get("tmdb").cloned())
    }

    async fn answers(&self, at: &str, body: Value) {
        answers(
            &self.server,
            at,
            ResponseTemplate::new(200).set_body_json(body),
        )
        .await;
    }

    /// TMDB knows a movie or a series: its details, and its IMDb id through `/find`.
    async fn entry(&self, kind: LibraryKind, id: i64, title: &str, more: Value) {
        let (at, title_key, found) = match kind {
            LibraryKind::Movies => ("movie", "title", "movie_results"),
            LibraryKind::Shows => ("tv", "name", "tv_results"),
        };
        let imdb = format!("tt{id:07}");
        let mut body = json!({"id": id, title_key: title});
        match kind {
            LibraryKind::Movies => body["imdb_id"] = json!(imdb),
            LibraryKind::Shows => {
                body["external_ids"] = json!({"imdb_id": imdb, "tvdb_id": 1000 + id});
            }
        }
        for (key, value) in more.as_object().unwrap() {
            body[key] = value.clone();
        }
        self.answers(&format!("/3/{at}/{id}"), body).await;
        let mut hits = json!({"movie_results": [], "tv_results": []});
        hits[found] = json!([{"id": id, title_key: title}]);
        for (external, source) in [(imdb, "imdb_id"), ((1000 + id).to_string(), "tvdb_id")] {
            // TMDB finds no movies by TheTVDB's ids.
            if source == "tvdb_id" && kind == LibraryKind::Movies {
                continue;
            }
            Mock::given(path(format!("/3/find/{external}")))
                .and(query_param("external_source", source))
                .respond_with(ResponseTemplate::new(200).set_body_json(&hits))
                .mount(&self.server)
                .await;
        }
    }

    async fn movie(&self, id: i64, title: &str, more: Value) {
        self.entry(LibraryKind::Movies, id, title, more).await;
    }

    /// A search for `text` finds this entry, and no other text finds any.
    async fn found_by(&self, kind: LibraryKind, text: &str, id: i64) {
        let (at, title_key) = match kind {
            LibraryKind::Movies => ("/3/search/movie", "title"),
            LibraryKind::Shows => ("/3/search/tv", "name"),
        };
        let hit = json!({"results": [{"id": id, title_key: text, "popularity": 1.0}]});
        Mock::given(path(at))
            .and(query_param("query", text))
            .respond_with(ResponseTemplate::new(200).set_body_json(hit))
            .mount(&self.server)
            .await;
        Mock::given(path(at))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"results": []})))
            .with_priority(9)
            .mount(&self.server)
            .await;
    }

    async fn picture(&self, name: &str) {
        for size in ["w780", "w1280"] {
            let bytes = ResponseTemplate::new(200).set_body_bytes(name.as_bytes());
            answers(&self.server, &format!("/img/{size}/{name}"), bytes).await;
        }
    }

    /// The paths TMDB was asked for since the last call.
    async fn asked(&self) -> Vec<String> {
        let requests = self.server.received_requests().await.unwrap();
        let before = self.reported.swap(requests.len(), Ordering::SeqCst);
        let new = requests.iter().skip(before);
        new.map(|r| r.url.path().to_owned()).collect()
    }

    /// TMDB answers this address like this from now on, whatever it said before.
    async fn instead(&self, at: &str, answer: ResponseTemplate) {
        Mock::given(path(at))
            .respond_with(answer)
            .with_priority(1)
            .mount(&self.server)
            .await;
    }

    /// Waits until TMDB has been asked for this address since the last [`Self::asked`].
    async fn asked_for(&self, at: &str) {
        let waiting = async {
            while !self.asked().await.iter().any(|path| path == at) {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        };
        let limit = Duration::from_secs(10);
        tokio::time::timeout(limit, waiting)
            .await
            .unwrap_or_else(|_| panic!("TMDB was never asked for {at}"));
    }

    /// TMDB knows nothing again.
    async fn know_nothing(&self) {
        self.server.reset().await;
        self.reported.store(0, Ordering::SeqCst);
    }

    /// The title's pictures: kind, where each came from, and whether its file is there.
    async fn pictures(&self, item: i64) -> Vec<(String, String, bool)> {
        let all = images::images(&self.db, item).await.unwrap();
        all.into_iter()
            .map(|i| {
                let there = std::path::Path::new(&i.path).is_file();
                (i.kind.as_str().to_owned(), i.source, there)
            })
            .collect()
    }
}

/// A metadata service that asks this TMDB, or with `None` none.
fn service(
    db: &Db,
    bus: &EventBus,
    dir: &std::path::Path,
    tmdb: Option<&MockServer>,
) -> MetadataService {
    let tmdb = tmdb.map(|server| {
        let (api, images) = (
            format!("{}/3", server.uri()),
            format!("{}/img", server.uri()),
        );
        TmdbClient::with_urls("key", "en-US", api, images)
    });
    let options = MetadataOptions {
        images_dir: dir.join("images"),
        download_images: true,
        language: "en-US".into(),
    };
    MetadataService::new(db.clone(), bus.clone(), tmdb, options)
}

async fn answers(server: &MockServer, at: &str, answer: ResponseTemplate) {
    Mock::given(method("GET"))
        .and(path(at))
        .respond_with(answer)
        .mount(server)
        .await;
}

fn ids(list: &[(&str, &str)]) -> Ids {
    list.iter()
        .map(|(p, v)| ((*p).to_owned(), (*v).to_owned()))
        .collect()
}

fn from(source: MatchSource, tmdb: &str) -> (Option<MatchSource>, Option<String>) {
    (Some(source), Some(tmdb.to_owned()))
}

const HEAT: &str = "Heat (1995)/Heat.mkv";

/// A library matched by a search: Heat with entry 1, the wrong one, which has everything an
/// entry can have. Entry 2 is the right one, and has less.
async fn wrong_heat() -> Fixture {
    wrong_heat_within(PATIENT).await
}

/// [`wrong_heat`], where a request about a match may take this long.
async fn wrong_heat_within(limit: Duration) -> Fixture {
    let f = Fixture::build(LibraryKind::Movies, &[HEAT], true, limit).await;
    f.found_by(LibraryKind::Movies, "Heat", 1).await;
    f.movie(
        1,
        "Wrong Heat",
        json!({
            "original_title": "Falsch", "overview": "Wrong.", "tagline": "Wrong, too.",
            "release_date": "1986-01-01", "runtime": 90, "vote_average": 2.0,
            "genres": [{"name": "Farce"}], "production_companies": [{"name": "Wrong Inc."}],
            "poster_path": "/wrong.jpg", "backdrop_path": "/wrong.jpg",
        }),
    )
    .await;
    f.picture("wrong.jpg").await;
    f.movie(2, "Right Heat", json!({"overview": "Right."}))
        .await;
    f.scan().await;
    let title = f.title().await;
    assert_eq!(
        (title.title.as_str(), title.year),
        ("Wrong Heat", Some(1986))
    );
    assert_eq!(f.pictures(title.id).await.len(), 2);
    f.asked().await;
    f
}

/// Whether a movie shows the right entry of [`wrong_heat`] and nothing of the wrong one.
async fn assert_right(f: &Fixture) -> i64 {
    let now = f.title().await;
    assert_eq!(now.title, "Right Heat");
    assert_eq!(now.overview.as_deref(), Some("Right."));
    assert_eq!(now.year, Some(1995), "the one in the folder's name");
    let left = (&now.original_title, &now.tagline, &now.premiere_date);
    assert_eq!(left, (&None, &None, &None));
    assert_eq!((now.runtime_ms, now.community_rating), (None, None));
    assert_eq!((now.genres, now.studios), (vec![], vec![]));
    assert_eq!(
        f.stored().await.ids,
        ids(&[("imdb", "tt0000002"), ("tmdb", "2")])
    );
    now.id
}

/// An NFO file decides by whichever id it has, also when a search came first.
#[tokio::test]
async fn an_imdb_id_in_an_nfo_replaces_an_earlier_search() {
    let f = wrong_heat().await;
    f.write(
        "Heat (1995)/movie.nfo",
        "<movie><uniqueid type=\"imdb\">tt0000002</uniqueid></movie>",
    );
    f.refresh_all().await;
    let id = assert_right(&f).await;
    assert_eq!(f.pictures(id).await, vec![]);
    assert_eq!(f.matched().await, from(MatchSource::Nfo, "2"));
    // Its entry carries the id: the next refresh doesn't have to find it again.
    f.asked().await;
    f.refresh_all().await;
    assert_eq!(f.asked().await, ["/3/movie/2"]);
    assert_right(&f).await;
}

/// The id in a folder's name doesn't come back over the NFO file's with the next scan.
#[tokio::test]
async fn a_rescan_leaves_the_nfo_files_id_in_place() {
    let folder = "Heat (1995) [tmdbid-1]";
    let f = Fixture::new(LibraryKind::Movies, &[&format!("{folder}/Heat.mkv")]).await;
    f.movie(1, "Wrong Heat", json!({})).await;
    f.movie(2, "Right Heat", json!({"overview": "Right."}))
        .await;
    f.write(
        &format!("{folder}/movie.nfo"),
        "<movie><tmdbid>2</tmdbid></movie>",
    );
    for _ in 0..2 {
        f.scan().await;
        assert_right(&f).await;
        assert_eq!(f.matched().await, from(MatchSource::Nfo, "2"));
    }
    assert_eq!(f.stored().await.name_ids, ids(&[("tmdb", "1")]));
}

#[tokio::test]
async fn a_tvdb_id_in_a_folder_name_finds_the_series() {
    let f = Fixture::new(LibraryKind::Shows, &["Show [tvdbid-1002]/Show S01E01.mkv"]).await;
    f.found_by(LibraryKind::Shows, "Show", 1).await;
    f.entry(LibraryKind::Shows, 1, "Wrong Show", json!({}))
        .await;
    f.entry(LibraryKind::Shows, 2, "Right Show", json!({}))
        .await;
    f.scan().await;
    assert_eq!(f.title().await.title, "Right Show");
    assert_eq!(f.matched().await, from(MatchSource::Name, "2"));
    let asked = f.asked().await;
    assert!(!asked.contains(&"/3/search/tv".to_owned()), "{asked:?}");
}

/// Another entry replaces the old one whole, whichever source it comes from: texts, ids,
/// downloaded artwork with its files, and for a series what its seasons and episodes had.
#[tokio::test]
async fn another_entry_leaves_nothing_of_the_old_one() {
    let f = wrong_heat().await;
    f.write("Heat (1995)/fanart.jpg", "local");
    let old: Vec<String> = images::images(&f.db, f.title().await.id)
        .await
        .unwrap()
        .into_iter()
        .map(|i| i.path)
        .collect();
    f.write("Heat (1995)/movie.nfo", "<movie><tmdbid>2</tmdbid></movie>");
    f.refresh_all().await;
    let id = assert_right(&f).await;
    let local = [("backdrop".to_owned(), "local".to_owned(), true)];
    assert_eq!(f.pictures(id).await, local);
    for path in old {
        assert!(!std::path::Path::new(&path).exists(), "{path} is left");
    }

    let f = wrong_show().await;
    f.write("Show/tvshow.nfo", "<tvshow><tmdbid>2</tmdbid></tvshow>");
    f.refresh_all().await;
    assert_right_show(&f).await;
    assert_eq!(f.matched().await, from(MatchSource::Nfo, "2"));
}

/// A series matched with the wrong entry (1) by a search. The right one (2) has no second
/// episode.
async fn wrong_show() -> Fixture {
    let files = [
        "Show/Show S01E01 - Pilot.mkv",
        "Show/Show S01E02 - Second.mkv",
    ];
    let f = Fixture::new(LibraryKind::Shows, &files).await;
    f.found_by(LibraryKind::Shows, "Show", 1).await;
    f.entry(LibraryKind::Shows, 1, "Wrong Show", json!({}))
        .await;
    f.entry(LibraryKind::Shows, 2, "Right Show", json!({}))
        .await;
    let wrong = json!({"name": "Wrong Season", "overview": "Wrong.", "episodes": [
        {"episode_number": 1, "name": "Wrong One", "overview": "Wrong."},
        {"episode_number": 2, "name": "Wrong Two", "overview": "Wrong."},
    ]});
    f.answers("/3/tv/1/season/1", wrong).await;
    let right = json!({"episodes": [{"episode_number": 1, "name": "Right One"}]});
    f.answers("/3/tv/2/season/1", right).await;
    f.scan().await;
    let names = async |kind| f.all(kind).await.into_iter().map(|i| i.title);
    let episodes: Vec<String> = names(ItemKind::Episode).await.collect();
    assert_eq!(episodes, ["Wrong One", "Wrong Two"]);
    f.asked().await;
    f
}

/// The series of [`wrong_show`] and what is below it show the right entry; the episode that
/// entry doesn't have goes by its file.
async fn assert_right_show(f: &Fixture) {
    assert_eq!(f.title().await.title, "Right Show");
    let shown = async |kind| -> Vec<(String, Option<String>)> {
        let all = f.all(kind).await;
        assert!(all.iter().all(|i| i.metadata_refreshed_at.is_some()));
        all.into_iter().map(|i| (i.title, i.overview)).collect()
    };
    assert_eq!(shown(ItemKind::Season).await, [("Season 1".into(), None)]);
    assert_eq!(
        shown(ItemKind::Episode).await,
        [("Right One".into(), None), ("Second".into(), None)]
    );
    let waiting = items::needing_metadata(&f.db, f.library).await.unwrap();
    assert_eq!(waiting, vec![]);
}

/// A title that found no entry is searched for by its name on disk as the rules read it at
/// the last scan, not by what an earlier reading of the name left as its title.
#[tokio::test]
async fn a_title_without_an_entry_is_searched_for_by_its_name_on_disk() {
    let f = Fixture::new(LibraryKind::Movies, &[HEAT]).await;
    f.found_by(LibraryKind::Movies, "Nothing", 1).await;
    f.scan().await;
    assert_eq!(f.matched().await, (None, None));
    sqlx::query("UPDATE items SET title = 'Heat 1995 1080p', year = 1080")
        .execute(f.db.pool())
        .await
        .unwrap();
    f.know_nothing().await;
    f.found_by(LibraryKind::Movies, "Heat", 2).await;
    f.movie(2, "Right Heat", json!({"overview": "Right."}))
        .await;
    f.refresh_all().await;
    assert_right(&f).await;
    assert_eq!(f.matched().await, from(MatchSource::Search, "2"));
}

/// A library from before the server kept where a match came from: a full refresh gives each
/// title the entry its NFO file or its name names, and leaves the others with theirs.
#[tokio::test]
async fn a_full_refresh_follows_the_ids_on_disk_in_a_library_from_before() {
    let shows = ["Named [tvdbid-1002]", "Unknown [tvdbid-77]", "Plain"];
    let files = shows.map(|show| format!("{show}/S01E01.mkv"));
    let files: Vec<&str> = files.iter().map(String::as_str).collect();
    let f = Fixture::new(LibraryKind::Shows, &files).await;
    f.entry(LibraryKind::Shows, 1, "Searched", json!({})).await;
    f.entry(LibraryKind::Shows, 2, "By its id", json!({})).await;
    f.found_by(LibraryKind::Shows, "Nothing", 1).await;
    f.scan().await;
    // As they were left: every one matched with entry 1 by a search, and the id in the name
    // written over the entry's own.
    sqlx::query("DELETE FROM item_external_ids")
        .execute(f.db.pool())
        .await
        .unwrap();
    for series in f.all(ItemKind::Series).await {
        let stored = matches::get(&f.db, series.id).await.unwrap().unwrap();
        let mut left = ids(&[("tmdb", "1"), ("imdb", "tt0000001"), ("tvdb", "1001")]);
        left.extend(stored.name_ids);
        for (provider, value) in &left {
            items::set_external_id(&f.db, series.id, provider, value)
                .await
                .unwrap();
        }
    }
    sqlx::query("UPDATE items SET match_source = NULL")
        .execute(f.db.pool())
        .await
        .unwrap();

    f.refresh_all().await;
    let mut now = Vec::new();
    for series in f.all(ItemKind::Series).await {
        let stored = matches::get(&f.db, series.id).await.unwrap().unwrap();
        let tvdb = stored.ids.get("tvdb").cloned().unwrap_or_default();
        now.push((stored.scan_title, series.title, tvdb, stored.source));
    }
    now.sort_by(|a, b| a.0.cmp(&b.0));
    let row = |name: &str, title: &str, tvdb: &str, source| {
        (
            name.to_owned(),
            title.to_owned(),
            tvdb.to_owned(),
            Some(source),
        )
    };
    assert_eq!(
        now,
        [
            row("Named", "By its id", "1002", MatchSource::Name),
            row("Plain", "Searched", "1001", MatchSource::Search),
            row("Unknown", "Searched", "1001", MatchSource::Search),
        ]
    );
}

/// With the built-in provider off nothing is looked up, and a title still carries the ids of
/// its NFO file, or else of its name: plugins and `POST /items/match` find it by them.
#[tokio::test]
async fn with_the_provider_off_a_title_still_carries_the_ids_of_its_nfo_file_and_its_name() {
    let files = [
        "Both [tmdbid-1]/Both.mkv",
        "Named [imdbid-tt0000003]/Named.mkv",
        "Plain/Plain.mkv",
    ];
    let f = Fixture::build(LibraryKind::Movies, &files, false, PATIENT).await;
    f.write(
        "Both [tmdbid-1]/movie.nfo",
        "<movie><title>From the file</title><tmdbid>2</tmdbid></movie>",
    );
    let find = async |provider: &str, id: &str| {
        let wanted = [ExternalMatch {
            kind: ItemKind::Movie,
            ids: vec![(provider.to_owned(), id.to_owned())],
        }];
        let found = items::match_external(&f.db, None, &wanted).await.unwrap();
        let item = items::get(&f.db, found[0]?).await.unwrap().unwrap();
        Some(item.title)
    };
    for full in [false, false, true] {
        f.manager.scan(f.library, full).await.unwrap();
        assert_eq!(find("tmdb", "2").await.as_deref(), Some("From the file"));
        assert_eq!(find("imdb", "tt0000003").await.as_deref(), Some("Named"));
        assert_eq!(find("tmdb", "1").await, None, "the NFO file's id wins");
    }
    let mut sources = Vec::new();
    for movie in f.all(ItemKind::Movie).await {
        let stored = matches::get(&f.db, movie.id).await.unwrap().unwrap();
        sources.push((stored.scan_title, stored.source));
    }
    sources.sort_by(|a: &(String, _), b| a.0.cmp(&b.0));
    assert_eq!(
        sources,
        [
            ("Both".to_owned(), Some(MatchSource::Nfo)),
            ("Named".to_owned(), Some(MatchSource::Name)),
            ("Plain".to_owned(), None),
        ]
    );
    assert_eq!(f.asked().await, Vec::<String>::new());
}

// ---- by hand ------------------------------------------------------------------------------

/// Each source gives way to the one before it, and a pick to none: not to a scan, not to a
/// full refresh. Within a source a TMDB id counts first, then an IMDb id.
#[tokio::test]
async fn a_pick_then_an_nfo_then_a_name_then_a_search() {
    let folder = "Heat (1995) [tmdbid-3]";
    let f = Fixture::new(LibraryKind::Movies, &[&format!("{folder}/Heat.mkv")]).await;
    f.found_by(LibraryKind::Movies, "Heat", 1).await;
    for (id, title) in [(1, "One"), (2, "Two"), (3, "Three"), (4, "Four")] {
        f.movie(id, title, json!({})).await;
    }
    f.scan().await;
    assert_eq!(f.matched().await, from(MatchSource::Name, "3"));

    let nfo = format!("{folder}/movie.nfo");
    f.write(
        &nfo,
        "<movie><tmdbid>4</tmdbid><imdbid>tt0000001</imdbid></movie>",
    );
    f.refresh_all().await;
    assert_eq!(f.matched().await, from(MatchSource::Nfo, "4"));

    f.pick(2).await;
    for _ in 0..2 {
        assert_eq!(f.matched().await, from(MatchSource::Hand, "2"));
        assert_eq!(f.title().await.title, "Two");
        f.scan().await;
        f.refresh_all().await;
    }

    let id = f.title().await.id;
    let follow = f.service.take_back(id).await.unwrap();
    assert_eq!(follow, [id]);
    f.refresh(&follow).await;
    assert_eq!(f.matched().await, from(MatchSource::Nfo, "4"));
    assert_eq!(f.stored().await.pick, None);

    std::fs::remove_file(f.on_disk(&nfo)).unwrap();
    f.refresh_all().await;
    assert_eq!(f.matched().await, from(MatchSource::Name, "3"));
    assert_eq!(f.title().await.title, "Three");
    let searched = f.asked().await.iter().any(|p| p.contains("search"));
    assert!(!searched, "an id was there all along");

    // Without any of them.
    assert_eq!(
        wrong_heat().await.matched().await,
        from(MatchSource::Search, "1")
    );
}

/// The title shows the picked entry at once, with nothing of the old one, and its artwork
/// follows. The bus says so in that order.
#[tokio::test]
async fn a_pick_shows_at_once_and_its_artwork_follows() {
    let f = wrong_heat().await;
    f.movie(
        3,
        "Pictured Heat",
        json!({"overview": "Right.", "poster_path": "/right.jpg"}),
    )
    .await;
    f.picture("right.jpg").await;
    let id = f.title().await.id;
    let mut events = f.bus.subscribe();
    let follow = f.service.pick(id, 2).await.unwrap();
    assert_eq!(follow, [id]);
    assert_eq!(assert_right(&f).await, id);
    assert_eq!(f.pictures(id).await, vec![]);
    assert_eq!(f.stored().await.pick, Some(("tmdb".into(), "2".into())));
    let waiting = items::needing_metadata(&f.db, f.library).await.unwrap();
    assert_eq!(waiting.len(), 1, "the next scan would finish it");

    let follow = f.service.pick(id, 3).await.unwrap();
    f.refresh(&follow).await;
    assert_eq!(f.title().await.title, "Pictured Heat");
    let poster = [("poster".to_owned(), "tmdb".to_owned(), true)];
    assert_eq!(f.pictures(id).await, poster);
    let waiting = items::needing_metadata(&f.db, f.library).await.unwrap();
    assert_eq!(waiting, vec![]);

    let seen: Vec<Event> = std::iter::from_fn(|| events.try_recv().ok())
        .map(|e| (*e).clone())
        .collect();
    let picked = Event::ItemUpdated { item_id: id };
    let refreshed = Event::MetadataRefreshed { item_id: id };
    assert_eq!(seen, [picked.clone(), picked, refreshed]);
}

/// Seasons and episodes follow the series. Until they are looked up, and for good when the
/// picked entry doesn't have them, they go by their files.
#[tokio::test]
async fn episodes_the_picked_series_lacks_go_by_their_files() {
    let f = wrong_show().await;
    let series = f.title().await.id;
    let follow = f.service.pick(series, 2).await.unwrap();
    let names = async |kind| -> Vec<(i64, String)> {
        let all = f.all(kind).await.into_iter();
        all.map(|i| (i.id, i.title)).collect()
    };
    let (seasons, episodes) = (
        names(ItemKind::Season).await,
        names(ItemKind::Episode).await,
    );
    let shown = seasons.iter().chain(&episodes).map(|(_, title)| title);
    assert_eq!(shown.collect::<Vec<_>>(), ["Season 1", "Pilot", "Second"]);
    let below = seasons.iter().chain(&episodes).map(|(id, _)| *id);
    let expected: Vec<i64> = std::iter::once(series).chain(below).collect();
    assert_eq!(follow, expected);

    f.asked().await;
    f.refresh(&follow).await;
    assert_right_show(&f).await;
    assert_eq!(f.matched().await, from(MatchSource::Hand, "2"));
    assert_eq!(f.asked().await, ["/3/tv/2", "/3/tv/2/season/1"]);

    // An episode that is added later is looked up under the picked entry too.
    let season = json!({"episodes": [
        {"episode_number": 1, "name": "Right One"}, {"episode_number": 3, "name": "Right Three"},
    ]});
    f.instead(
        "/3/tv/2/season/1",
        ResponseTemplate::new(200).set_body_json(season),
    )
    .await;
    f.write("Show/Show S01E03 - Third.mkv", "x");
    f.scan().await;
    let episodes: Vec<String> = f
        .all(ItemKind::Episode)
        .await
        .into_iter()
        .map(|i| i.title)
        .collect();
    assert_eq!(episodes, ["Right One", "Second", "Right Three"]);
}

/// Picking the entry a title shows makes the match permanent, and fetches nothing. A title
/// that only carries the entry's id, from a time without the provider, gets its details.
#[tokio::test]
async fn picking_the_entry_a_title_has_keeps_it() {
    let f = wrong_heat().await;
    let title = f.title().await;
    let pictures = f.pictures(title.id).await;
    assert_eq!(
        f.service.pick(title.id, 1).await.unwrap(),
        Vec::<i64>::new()
    );
    assert_eq!(f.asked().await, Vec::<String>::new());
    assert_eq!(f.title().await, title);
    assert_eq!(f.pictures(title.id).await, pictures);
    assert_eq!(f.matched().await, from(MatchSource::Hand, "1"));

    let f = Fixture::new(LibraryKind::Movies, &["Heat (1995) [tmdbid-2]/Heat.mkv"]).await;
    f.movie(2, "Right Heat", json!({"overview": "Right."}))
        .await;
    let options = ScanOptions {
        ffprobe_path: "/nonexistent/ffprobe".into(),
        extract_keyframes: false,
        ..Default::default()
    };
    let off = Arc::new(f.with_provider_off());
    let manager = LibraryManager::start(f.db.clone(), f.bus.clone(), options, off);
    manager.scan(f.library, false).await.unwrap();
    assert_eq!(f.matched().await, from(MatchSource::Name, "2"));
    assert_eq!(f.title().await.title, "Heat");
    f.pick(2).await;
    assert_right(&f).await;
    assert_eq!(f.matched().await, from(MatchSource::Hand, "2"));
}

/// A picked entry that is gone at TMDB: the title keeps the pick and everything it shows, and
/// isn't searched for instead.
#[tokio::test]
async fn a_picked_entry_that_is_gone_leaves_the_title_as_it_is() {
    let f = wrong_heat().await;
    f.movie(
        3,
        "Pictured Heat",
        json!({"tagline": "Right.", "poster_path": "/right.jpg"}),
    )
    .await;
    f.picture("right.jpg").await;
    f.pick(3).await;
    let before = f.title().await;
    let (pictures, stored) = (f.pictures(before.id).await, f.stored().await);

    f.know_nothing().await;
    f.found_by(LibraryKind::Movies, "Heat", 1).await;
    f.movie(1, "Wrong Heat", json!({})).await;
    f.refresh_all().await;
    assert_eq!(f.asked().await, ["/3/movie/3"]);
    let now = f.title().await;
    let without_time = |item: Item| Item {
        metadata_refreshed_at: None,
        ..item
    };
    assert_eq!(without_time(now), without_time(before.clone()));
    assert_eq!(f.pictures(before.id).await, pictures);
    assert_eq!(f.stored().await, stored);
    assert_eq!(stored.source, Some(MatchSource::Hand));
}

/// Whatever is wrong at the provider, a pick and taking one back change nothing then, and say
/// what it was.
#[tokio::test]
async fn a_pick_that_cannot_be_fetched_changes_nothing() {
    let f = wrong_heat_within(LIMIT).await;
    let id = f.title().await.id;
    let before = f.everything().await;
    let pick = async || f.service.pick(id, 2).await.unwrap_err();
    let gone = f.service.pick(id, 404).await.unwrap_err();
    assert!(matches!(gone, MatchError::NoSuchEntry), "{gone:?}");
    let answer = |status| ResponseTemplate::new(status);
    type Expected = fn(&MatchError) -> bool;
    let failures: [(ResponseTemplate, Expected); 4] = [
        (answer(500), |e| matches!(e, MatchError::Unavailable)),
        (answer(401), |e| matches!(e, MatchError::KeyRefused)),
        // Asked to wait for longer than anybody does.
        (answer(429).insert_header("retry-after", "9"), |e| {
            matches!(e, MatchError::Unavailable)
        }),
        (answer(200).set_body_string("not JSON"), |e| {
            matches!(e, MatchError::Unavailable)
        }),
    ];
    for (n, (answer, expected)) in failures.into_iter().enumerate() {
        // The one that was mounted first wins among equals.
        f.know_nothing().await;
        f.instead("/3/movie/2", answer).await;
        let e = pick().await;
        assert!(expected(&e), "{n}: {e:?}");
        assert_eq!(f.everything().await, before, "{n}");
    }

    f.know_nothing().await;
    f.movie(2, "Right Heat", json!({})).await;
    f.pick(2).await;
    let before = f.everything().await;
    f.know_nothing().await;
    f.instead("/3/search/movie", answer(500)).await;
    let e = f.service.take_back(id).await.unwrap_err();
    assert!(matches!(e, MatchError::Unavailable), "{e:?}");
    assert_eq!(f.everything().await, before);
    assert_eq!(f.stored().await.source, Some(MatchSource::Hand));

    let off = f.with_provider_off();
    let e = off.pick(id, 1).await.unwrap_err();
    assert!(matches!(e, MatchError::Off), "{e:?}");
    let e = off.candidates(&f.title().await, None, None).await;
    assert!(matches!(e, Err(MatchError::Off)), "{e:?}");
    assert_eq!(f.everything().await, before);
}

/// A person doesn't wait longer than the limit: not for a slow provider, nor for a title that
/// somebody else has the turn of.
#[tokio::test]
async fn a_request_gives_up_in_time() {
    let f = wrong_heat_within(LIMIT).await;
    let title = f.title().await;
    let before = f.everything().await;
    let slow = ResponseTemplate::new(200)
        .set_body_json(json!({"id": 1, "title": "Late"}))
        .set_delay(LIMIT * 20);
    for at in ["/3/movie/1", "/3/movie/2", "/3/search/movie"] {
        f.instead(at, slow.clone()).await;
    }
    let started = tokio::time::Instant::now();
    let e = f.service.pick(title.id, 2).await.unwrap_err();
    assert!(matches!(e, MatchError::Unavailable), "{e:?}");
    let e = f.service.candidates(&title, None, None).await;
    assert!(matches!(e, Err(MatchError::Unavailable)), "{e:?}");

    let (service, id) = (f.service.clone(), title.id);
    let refresh = tokio::spawn(async move { service.refresh_item(id).await });
    f.asked_for("/3/movie/1").await;
    let e = f.service.pick(id, 2).await.unwrap_err();
    assert!(matches!(e, MatchError::Busy), "{e:?}");
    assert!(started.elapsed() < LIMIT * 10);
    refresh.abort();
    assert!(refresh.await.unwrap_err().is_cancelled());
    assert_eq!(f.everything().await, before);
    // Nobody has its turn any more.
    f.know_nothing().await;
    f.movie(2, "Right Heat", json!({"overview": "Right."}))
        .await;
    f.pick(2).await;
    assert_right(&f).await;
}

/// A refresh that started with the old entry finishes before the pick, not over it.
#[tokio::test]
async fn a_refresh_under_way_does_not_undo_a_pick() {
    let f = wrong_heat().await;
    let id = f.title().await.id;
    let late = json!({"id": 1, "title": "Wrong Heat", "tagline": "Late."});
    let late = ResponseTemplate::new(200)
        .set_body_json(late)
        .set_delay(LIMIT / 5);
    f.instead("/3/movie/1", late).await;
    let service = f.service.clone();
    let refresh = tokio::spawn(async move { service.refresh_item(id).await });
    f.asked_for("/3/movie/1").await;
    let follow = f.service.pick(id, 2).await.unwrap();
    refresh.await.unwrap().unwrap();
    assert_right(&f).await;
    f.refresh(&follow).await;
    assert_right(&f).await;
    assert_eq!(f.matched().await, from(MatchSource::Hand, "2"));
}

/// Of two picks at once the later one counts, whole, also when its entry was there first.
#[tokio::test]
async fn of_two_picks_at_once_the_later_one_counts() {
    let f = wrong_heat().await;
    let id = f.title().await.id;
    let slow = json!({
        "id": 3, "title": "Slow Heat", "imdb_id": "tt0000003", "tagline": "Slow.",
        "poster_path": "/wrong.jpg",
    });
    let slow = ResponseTemplate::new(200)
        .set_body_json(slow)
        .set_delay(LIMIT / 5);
    f.instead("/3/movie/3", slow).await;
    // In this order: the first has the title's turn when the second asks for it.
    let (first, second) = tokio::join!(f.service.pick(id, 3), f.service.pick(id, 2));
    let (first, second) = (first.unwrap(), second.unwrap());
    let picked = f.stored().await.pick;
    assert_eq!(picked, Some(("tmdb".into(), "2".into())));
    assert_right(&f).await;
    let (a, b) = tokio::join!(
        f.service.refresh(&first, &|_| {}),
        f.service.refresh(&second, &|_| {})
    );
    assert_eq!((a, b), (0, 0));
    assert_right(&f).await;
    assert_eq!(f.pictures(id).await, vec![]);
}

/// Taken back, a pick leaves the title as if it had just been found: matched by a search for
/// its name on disk, or with nothing.
#[tokio::test]
async fn a_pick_taken_back_is_matched_by_the_name_on_disk() {
    let f = wrong_heat().await;
    let id = f.title().await.id;
    assert_eq!(f.service.take_back(id).await.unwrap(), Vec::<i64>::new());
    assert_eq!(f.asked().await, Vec::<String>::new(), "it has no pick");
    f.pick(2).await;
    let follow = f.service.take_back(id).await.unwrap();
    // At once, before anything is refreshed.
    assert_eq!(f.matched().await, from(MatchSource::Search, "1"));
    assert_eq!(f.title().await.title, "Wrong Heat");
    f.refresh(&follow).await;
    assert_eq!(f.matched().await, from(MatchSource::Search, "1"));
    let now = f.title().await;
    assert_eq!(now.title, "Wrong Heat");
    assert_eq!(f.pictures(id).await.len(), 2);

    f.pick(2).await;
    f.know_nothing().await;
    f.found_by(LibraryKind::Movies, "Nothing", 1).await;
    let follow = f.service.take_back(id).await.unwrap();
    f.refresh(&follow).await;
    let now = f.title().await;
    assert_eq!((now.title.as_str(), now.year), ("Heat", Some(1995)));
    assert_eq!((now.overview, now.tagline), (None, None));
    let stored = f.stored().await;
    assert_eq!((stored.pick, stored.source), (None, None));
    assert_eq!(stored.ids, Ids::new());
}

/// With the provider off a pick stays, with its entry's ids, and can be taken back: the title
/// goes by its NFO file and its name then.
#[tokio::test]
async fn with_the_provider_off_a_pick_stays_and_can_be_taken_back() {
    let f = Fixture::new(LibraryKind::Movies, &["Heat (1995) [tmdbid-1]/Heat.mkv"]).await;
    f.movie(1, "Wrong Heat", json!({"tagline": "Wrong."})).await;
    f.movie(2, "Right Heat", json!({"overview": "Right."}))
        .await;
    f.scan().await;
    f.pick(2).await;
    f.asked().await;
    let off = f.with_provider_off();
    let id = f.title().await.id;
    off.refresh_item(id).await.unwrap();
    assert_right(&f).await;
    assert_eq!(f.matched().await, from(MatchSource::Hand, "2"));

    assert_eq!(off.take_back(id).await.unwrap(), [id]);
    off.refresh_item(id).await.unwrap();
    let now = f.title().await;
    assert_eq!((now.title.as_str(), now.overview), ("Heat", None));
    assert_eq!(f.stored().await.ids, ids(&[("tmdb", "1")]));
    assert_eq!(f.matched().await, from(MatchSource::Name, "1"));
    assert_eq!(f.asked().await, Vec::<String>::new());
}

/// Artwork that can't be deleted is left behind; the pick counts all the same.
#[tokio::test]
async fn old_artwork_that_cannot_be_deleted_does_not_fail_a_pick() {
    let f = wrong_heat().await;
    let id = f.title().await.id;
    let old = images::images(&f.db, id).await.unwrap();
    // A folder with something in it, where the file was.
    let stuck = std::path::Path::new(&old[0].path);
    std::fs::remove_file(stuck).unwrap();
    std::fs::create_dir(stuck).unwrap();
    std::fs::write(stuck.join("in the way"), "x").unwrap();
    f.pick(2).await;
    assert_right(&f).await;
    assert_eq!(f.pictures(id).await, vec![]);
    assert!(stuck.exists());
    assert!(!std::path::Path::new(&old[1].path).exists());
}

// ---- an NFO file beside a pick ------------------------------------------------------------

const TEXTS: &str = "<title>From the file</title><plot>From the file.</plot>";

/// Heat, picked as entry 2, with an NFO file that gives these ids and some texts.
async fn picked_beside_nfo(ids: &str) -> Fixture {
    let f = wrong_heat().await;
    let nfo = format!("<movie>{TEXTS}{ids}</movie>");
    f.write("Heat (1995)/movie.nfo", &nfo);
    f.pick(2).await;
    f
}

/// An NFO file whose ids name another entry than the pick describes another film: nothing of
/// it shows, at the pick, after a refresh and after a scan. Without the pick it decides again.
#[tokio::test]
async fn an_nfo_file_about_another_entry_is_left_out_of_a_picked_title() {
    for ids in [
        "<tmdbid>1</tmdbid>",
        "<uniqueid type=\"imdb\">tt0000001</uniqueid>",
        // One that agrees doesn't outweigh one that doesn't.
        "<tmdbid>2</tmdbid><uniqueid type=\"imdb\">tt0000001</uniqueid>",
        // TMDB has no such id for the film, so nothing says that it is the same one.
        "<uniqueid type=\"tvdb\">77</uniqueid>",
    ] {
        let f = picked_beside_nfo(ids).await;
        assert_right(&f).await;
        f.refresh_all().await;
        assert_right(&f).await;
        assert_eq!(f.matched().await, from(MatchSource::Hand, "2"), "{ids}");
        let title = f.title().await;
        let search = f.service.candidates(&title, None, None).await.unwrap();
        assert_eq!(search.nfo_title, None, "{ids}");
    }

    let f = picked_beside_nfo("<tmdbid>1</tmdbid>").await;
    let id = f.title().await.id;
    let follow = f.service.take_back(id).await.unwrap();
    f.refresh(&follow).await;
    let now = f.title().await;
    assert_eq!(now.title, "From the file");
    assert_eq!(now.tagline.as_deref(), Some("Wrong, too."));
    assert_eq!(f.matched().await, from(MatchSource::Nfo, "1"));
}

/// An NFO file without ids can't be about another entry: its texts win over the picked one's,
/// and a search says that it sets the title.
#[tokio::test]
async fn an_nfo_file_without_ids_keeps_its_say_over_a_pick() {
    let f = picked_beside_nfo("").await;
    for _ in 0..2 {
        let now = f.title().await;
        assert_eq!(now.title, "From the file");
        assert_eq!(now.overview.as_deref(), Some("From the file."));
        assert_eq!(now.tagline, None, "the old entry's is gone");
        assert_eq!(f.matched().await, from(MatchSource::Hand, "2"));
        let search = f.service.candidates(&now, None, None).await.unwrap();
        assert_eq!(search.nfo_title.as_deref(), Some("From the file"));
        f.refresh_all().await;
    }
}

#[tokio::test]
async fn an_nfo_file_that_agrees_with_the_pick_is_applied() {
    for ids in [
        "<tmdbid>2</tmdbid>",
        "<uniqueid type=\"imdb\">tt0000002</uniqueid>",
        "<tmdbid>2</tmdbid><uniqueid type=\"tvdb\">77</uniqueid>",
    ] {
        let f = picked_beside_nfo(ids).await;
        for _ in 0..2 {
            let now = f.title().await;
            assert_eq!(now.title, "From the file", "{ids}");
            assert_eq!(now.tagline, None);
            assert_eq!(f.matched().await, from(MatchSource::Hand, "2"), "{ids}");
            let search = f.service.candidates(&now, None, None).await.unwrap();
            assert_eq!(search.nfo_title, None, "{ids}");
            f.refresh_all().await;
        }
    }
}

/// What a plugin added belongs to the entry it was asked about: with another one it goes, the
/// plugin's own id included, and the plugin is asked about the picked entry.
#[tokio::test]
#[ignore = "needs TRUCKBED_TEST_PLUGINS (dev/truckbed check sets it)"]
async fn a_plugin_is_asked_about_the_picked_entry() {
    let f = wrong_heat().await;
    let mut png = Vec::new();
    image::RgbImage::new(4, 6)
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .unwrap();
    let answer = ResponseTemplate::new(200).set_body_bytes(png);
    answers(&f.server, "/plugin-poster", answer).await;
    let poster = format!("{}/plugin-poster", f.server.uri());
    let host = crate::tests::probe_host(&f.db, &f.bus, f.dir.path(), &poster).await;
    let service = service(&f.db, &f.bus, f.dir.path(), Some(&f.server)).with_plugins(host.into());
    let id = f.title().await.id;
    service.refresh_item(id).await.unwrap();
    // The probe makes its id, and the original title that this entry has already, from the
    // title it is asked about.
    let probe = async || f.stored().await.ids.get("probe").cloned();
    assert_eq!(probe().await.as_deref(), Some("wrong heat"));

    let follow = service.pick(id, 2).await.unwrap();
    assert_right(&f).await;
    for id in follow {
        service.refresh_item(id).await.unwrap();
    }
    assert_eq!(probe().await.as_deref(), Some("right heat"));
    let now = f.title().await;
    assert_eq!(now.original_title.as_deref(), Some("RIGHT HEAT"));
    assert_eq!(now.overview.as_deref(), Some("Right."), "the entry's");
    assert_eq!(now.runtime_ms, Some(42 * 60_000));
    assert_eq!(now.tagline, None);
    let poster = [("poster".to_owned(), "plugin:probe".to_owned(), true)];
    assert_eq!(f.pictures(id).await, poster);
}

/// An id on disk that TMDB can't place doesn't say which entry the title is, but it stays with
/// it: a plugin for that site and `POST /items/match` know it. Once TMDB can place it, it
/// decides.
#[tokio::test]
async fn an_id_the_provider_cannot_place_stays_with_the_title() {
    let f = Fixture::new(LibraryKind::Shows, &["Show [tvdbid-1002]/Show S01E01.mkv"]).await;
    f.found_by(LibraryKind::Shows, "Show", 1).await;
    let without = json!({"external_ids": {"imdb_id": "tt0000001"}});
    f.entry(LibraryKind::Shows, 1, "Searched", without).await;
    f.scan().await;
    for _ in 0..2 {
        assert_eq!(f.matched().await, from(MatchSource::Search, "1"));
        let expected = ids(&[("imdb", "tt0000001"), ("tmdb", "1"), ("tvdb", "1002")]);
        assert_eq!(f.stored().await.ids, expected);
        f.refresh_all().await;
    }
    f.entry(LibraryKind::Shows, 2, "By its id", json!({})).await;
    f.refresh_all().await;
    assert_eq!(f.title().await.title, "By its id");
    assert_eq!(f.matched().await, from(MatchSource::Name, "2"));
}

/// A scan's own metadata pass and a refresh somebody asked for share the turns of titles: a
/// title is never fetched by both at once, nor an episode while its series is.
#[tokio::test]
async fn a_scan_and_a_refresh_never_fetch_one_title_at_once() {
    const TAKES: Duration = Duration::from_millis(150);
    let f = Fixture::new(LibraryKind::Shows, &["Show [tmdbid-2]/Show S01E01.mkv"]).await;
    let asked: Arc<Mutex<Vec<(String, Instant)>>> = Arc::default();
    let bodies = [
        ("/3/tv/2", json!({"id": 2, "name": "Right Show"})),
        ("/3/tv/2/season/1", json!({"episodes": []})),
    ];
    for (at, body) in bodies {
        let asked = asked.clone();
        let answer = move |request: &wiremock::Request| {
            let now = (request.url.path().to_owned(), Instant::now());
            asked.lock().unwrap().push(now);
            ResponseTemplate::new(200)
                .set_body_json(&body)
                .set_delay(TAKES)
        };
        Mock::given(path(at))
            .respond_with(answer)
            .mount(&f.server)
            .await;
    }
    let mut events = f.bus.subscribe();
    let (manager, library) = (f.manager.clone(), f.library);
    let scan = tokio::spawn(async move { manager.scan(library, false).await });
    f.asked_for("/3/tv/2").await;
    let series = f.title().await.id;
    let below = [ItemKind::Season, ItemKind::Episode];
    let mut items = vec![series];
    for kind in below {
        items.extend(f.all(kind).await.iter().map(|i| i.id));
    }
    f.manager.queue_refresh(items.clone());
    let both = async {
        let mut refreshed = Vec::new();
        while refreshed.len() < 2 * items.len() {
            if let Event::MetadataRefreshed { item_id } = &*events.recv().await.unwrap() {
                refreshed.push(*item_id);
            }
        }
        refreshed.sort();
        refreshed
    };
    let refreshed = tokio::time::timeout(Duration::from_secs(10), both).await;
    let mut twice = [items.clone(), items].concat();
    twice.sort();
    assert_eq!(refreshed.expect("both finish"), twice);
    assert_eq!(scan.await.unwrap().unwrap().failed, 0);

    let asked = asked.lock().unwrap();
    assert_eq!(asked.len(), 4, "each asks for the series and its season");
    for pair in asked.windows(2) {
        let apart = pair[1].1 - pair[0].1;
        assert!(apart >= TAKES, "{pair:?}: {apart:?} apart");
    }
}
