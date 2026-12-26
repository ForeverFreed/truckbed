//! End-to-end metadata tests: a real scan of a temp library, with TMDB mocked.

use std::sync::Arc;

use serde_json::json;
use truckbed_core::model::{ImageKind, ItemKind, LibraryKind};
use truckbed_db::{Db, images, items, libraries};
use truckbed_events::EventBus;
use truckbed_library::{LibraryManager, ScanOptions};
use wiremock::matchers::{method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

use super::*;

async fn mock_tmdb() -> MockServer {
    let server = MockServer::start().await;
    let ok = |body: serde_json::Value| ResponseTemplate::new(200).set_body_json(body);

    Mock::given(method("GET"))
        .and(path("/3/search/movie"))
        .and(query_param("query", "Heat"))
        .respond_with(ok(json!({"results": [
            {"id": 949, "title": "Heat", "release_date": "1995-12-15", "popularity": 30.0},
            {"id": 1, "title": "Heat", "release_date": "1986-01-01", "popularity": 2.0}
        ]})))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/3/movie/949"))
        .respond_with(ok(json!({
            "id": 949, "title": "Heat", "original_title": "Heat",
            "overview": "A group of professional bank robbers...", "tagline": "A Los Angeles crime saga",
            "release_date": "1995-12-15", "runtime": 170, "vote_average": 7.9,
            "genres": [{"id": 28, "name": "Action"}, {"id": 80, "name": "Crime"}],
            "production_companies": [{"name": "Regency"}], "imdb_id": "tt0113277",
            "poster_path": "/heat.jpg", "backdrop_path": "/heat-bd.jpg",
            "release_dates": {"results": [{"iso_3166_1": "US", "release_dates": [{"certification": "R"}]}]}
        })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/3/search/tv"))
        .respond_with(ok(json!({"results": [
            {"id": 63639, "name": "The Expanse", "first_air_date": "2015-12-14", "popularity": 50.0}
        ]})))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/3/tv/63639"))
        .respond_with(ok(json!({
            "id": 63639, "name": "The Expanse", "overview": "Space politics.",
            "first_air_date": "2015-12-14", "episode_run_time": [45], "vote_average": 8.1,
            "genres": [{"name": "Sci-Fi & Fantasy"}], "networks": [{"name": "Syfy"}],
            "poster_path": "/exp.jpg", "backdrop_path": null,
            "content_ratings": {"results": [{"iso_3166_1": "US", "rating": "TV-14"}]},
            "external_ids": {"imdb_id": "tt3230854", "tvdb_id": 280619}
        })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/3/tv/63639/season/1"))
        .respond_with(ok(json!({
            "name": "Season 1", "overview": "Belt.", "air_date": "2015-12-14", "poster_path": "/s1.jpg",
            "episodes": [
                {"episode_number": 1, "name": "Dulcinea", "overview": "Pilot.", "air_date": "2015-12-14", "runtime": 44, "still_path": "/e1.jpg", "vote_average": 7.5},
                {"episode_number": 2, "name": "The Big Empty", "air_date": "2015-12-15"}
            ]
        })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/img/w780/heat.jpg"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(b"poster-bytes".to_vec()))
        .mount(&server)
        .await;
    // Every other image: 404, which must not fail the refresh.
    server
}

struct Fixture {
    _dir: tempfile::TempDir,
    db: Db,
    manager: LibraryManager,
    movies: i64,
    shows: i64,
}

async fn fixture(server: &MockServer) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let movies_root = dir.path().join("movies");
    let shows_root = dir.path().join("shows");

    // Heat: matched on TMDB by search. Alien: local NFO + poster only.
    std::fs::create_dir_all(movies_root.join("Heat (1995)")).unwrap();
    std::fs::write(movies_root.join("Heat (1995)/Heat (1995).mkv"), b"x").unwrap();
    std::fs::create_dir_all(movies_root.join("Alien (1979)")).unwrap();
    std::fs::write(movies_root.join("Alien (1979)/Alien (1979).mkv"), b"x").unwrap();
    std::fs::write(
        movies_root.join("Alien (1979)/movie.nfo"),
        "<movie><title>Alien</title><plot>Local plot.</plot><genre>Horror</genre><year>1979</year><tmdbid>348</tmdbid></movie>",
    )
    .unwrap();
    std::fs::write(movies_root.join("Alien (1979)/poster.jpg"), b"local-poster").unwrap();

    let season = shows_root.join("The Expanse (2015)/Season 01");
    std::fs::create_dir_all(&season).unwrap();
    std::fs::write(season.join("The Expanse - S01E01.mkv"), b"x").unwrap();
    std::fs::write(season.join("The Expanse - S01E02.mkv"), b"x").unwrap();
    std::fs::write(
        season.join("The Expanse - S01E02.nfo"),
        "<episodedetails><title>Local Title Wins</title></episodedetails>",
    )
    .unwrap();

    let db = Db::in_memory().await.unwrap();
    let bus = EventBus::default();
    let movies = libraries::create(
        &db,
        "Movies",
        LibraryKind::Movies,
        &[movies_root.to_string_lossy().into_owned()],
    )
    .await
    .unwrap();
    let shows = libraries::create(
        &db,
        "Shows",
        LibraryKind::Shows,
        &[shows_root.to_string_lossy().into_owned()],
    )
    .await
    .unwrap();

    let tmdb = TmdbClient::with_urls(
        "0123456789abcdef0123456789abcdef",
        "en-US",
        format!("{}/3", server.uri()),
        format!("{}/img", server.uri()),
    );
    let service = MetadataService::new(
        db.clone(),
        bus.clone(),
        Some(tmdb),
        MetadataOptions {
            images_dir: dir.path().join("images"),
            download_images: true,
            language: "en-US".into(),
        },
    );
    let options = ScanOptions {
        ffprobe_path: "/nonexistent/ffprobe".into(),
        extract_keyframes: false,
        ..Default::default()
    };
    let manager = LibraryManager::start(db.clone(), bus, options, Arc::new(service));
    Fixture {
        _dir: dir,
        db,
        manager,
        movies,
        shows,
    }
}

async fn find(db: &Db, library: i64, kind: ItemKind, title: &str) -> items::Item {
    items::list_by_kind(db, library, kind)
        .await
        .unwrap()
        .into_iter()
        .find(|i| i.title == title)
        .unwrap_or_else(|| panic!("no {kind} titled {title}"))
}

#[tokio::test]
async fn movies_from_tmdb_and_local_nfo() {
    let server = mock_tmdb().await;
    let f = fixture(&server).await;
    f.manager.scan(f.movies, false).await.unwrap();

    let heat = find(&f.db, f.movies, ItemKind::Movie, "Heat").await;
    assert_eq!(heat.runtime_ms, Some(170 * 60_000));
    assert_eq!(heat.genres, vec!["Action", "Crime"]);
    assert_eq!(heat.official_rating.as_deref(), Some("R"));
    assert!(heat.metadata_refreshed_at.is_some());
    let ids = items::external_ids(&f.db, heat.id).await.unwrap();
    assert!(ids.contains(&("tmdb".into(), "949".into())));
    assert!(ids.contains(&("imdb".into(), "tt0113277".into())));
    let poster = images::image(&f.db, heat.id, ImageKind::Poster)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(poster.source, "tmdb");
    assert_eq!(std::fs::read(&poster.path).unwrap(), b"poster-bytes");
    assert!(
        images::image(&f.db, heat.id, ImageKind::Backdrop)
            .await
            .unwrap()
            .is_none(),
        "failed download is skipped"
    );

    // Alien: its NFO's TMDB id 348 isn't on the mock (404): treated as no match, so the
    // local NFO and poster still apply.
    let alien = find(&f.db, f.movies, ItemKind::Movie, "Alien").await;
    assert_eq!(alien.overview.as_deref(), Some("Local plot."));
    assert!(alien.metadata_refreshed_at.is_some());
    // And with TMDB off entirely:
    let offline = MetadataService::new(
        f.db.clone(),
        EventBus::default(),
        None,
        MetadataOptions {
            images_dir: std::env::temp_dir(),
            download_images: false,
            language: "en-US".into(),
        },
    );
    offline.refresh_item(alien.id).await.unwrap();
    let alien = items::get(&f.db, alien.id).await.unwrap().unwrap();
    assert_eq!(alien.overview.as_deref(), Some("Local plot."));
    assert_eq!(alien.genres, vec!["Horror"]);
    let poster = images::image(&f.db, alien.id, ImageKind::Poster)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(poster.source, "local");
    let ids = items::external_ids(&f.db, alien.id).await.unwrap();
    assert!(ids.contains(&("tmdb".into(), "348".into())), "id from NFO");
}

#[tokio::test]
async fn shows_seasons_and_episodes() {
    let server = mock_tmdb().await;
    let f = fixture(&server).await;
    let report = f.manager.scan(f.shows, false).await.unwrap();
    assert_eq!(report.added, 4, "series + season + 2 episodes");

    let series = find(&f.db, f.shows, ItemKind::Series, "The Expanse").await;
    assert_eq!(series.official_rating.as_deref(), Some("TV-14"));
    assert_eq!(series.studios, vec!["Syfy"]);
    let ids = items::external_ids(&f.db, series.id).await.unwrap();
    assert!(ids.contains(&("tvdb".into(), "280619".into())));

    let season = find(&f.db, f.shows, ItemKind::Season, "Season 1").await;
    assert_eq!(season.overview.as_deref(), Some("Belt."));

    let e1 = find(&f.db, f.shows, ItemKind::Episode, "Dulcinea").await;
    assert_eq!(e1.runtime_ms, Some(44 * 60_000));
    assert_eq!(e1.premiere_date.as_deref(), Some("2015-12-14"));
    let e2 = find(&f.db, f.shows, ItemKind::Episode, "Local Title Wins").await;
    assert_eq!(
        e2.premiere_date.as_deref(),
        Some("2015-12-15"),
        "TMDB fills what the NFO lacks"
    );
}

#[tokio::test]
async fn season_details_are_fetched_once_per_refresh() {
    let server = mock_tmdb().await;
    let f = fixture(&server).await;
    let season_requests = || async {
        server
            .received_requests()
            .await
            .unwrap()
            .iter()
            .filter(|r| r.url.path() == "/3/tv/63639/season/1")
            .count()
    };
    f.manager.scan(f.shows, false).await.unwrap();
    assert_eq!(
        season_requests().await,
        1,
        "the season and its two episodes share one request"
    );

    // TMDB changes the episode's title; the next refresh sees the change.
    Mock::given(method("GET"))
        .and(path("/3/tv/63639/season/1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "name": "Season 1", "air_date": "2015-12-14",
            "episodes": [{"episode_number": 1, "name": "Dulcinea (renamed)"}]
        })))
        .with_priority(1)
        .mount(&server)
        .await;
    f.manager.scan(f.shows, true).await.unwrap();
    assert_eq!(season_requests().await, 2, "a new refresh asks again");
    find(&f.db, f.shows, ItemKind::Episode, "Dulcinea (renamed)").await;
}

/// A refresh that fails changes nothing: the titles keep what they have, also when the next
/// scan writes them again, and wait to be looked up until TMDB answers.
#[tokio::test]
async fn a_refresh_that_fails_keeps_the_titles() {
    let server = mock_tmdb().await;
    let f = fixture(&server).await;
    f.manager.scan(f.shows, false).await.unwrap();
    let before = items::list_by_kind(&f.db, f.shows, ItemKind::Episode)
        .await
        .unwrap();
    assert_eq!(before[0].title, "Dulcinea");
    let first = before[0].id;
    let season = before[0].parent_id.unwrap();

    server.reset().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(503))
        .mount(&server)
        .await;
    // All of the library, then one season on its own.
    let report = f.manager.scan(f.shows, true).await.unwrap();
    assert_eq!(report.failed, 4);
    let unchanged = async || {
        let titles = items::list_by_kind(&f.db, f.shows, ItemKind::Episode)
            .await
            .unwrap();
        let names = |list: &[items::Item]| -> Vec<(String, String)> {
            list.iter()
                .map(|i| (i.title.clone(), i.sort_title.clone()))
                .collect()
        };
        assert_eq!(names(&titles), names(&before));
    };
    unchanged().await;
    let report = f.manager.scan(f.shows, false).await.unwrap();
    assert_eq!(report.failed, 4, "still waiting, so tried again");
    unchanged().await;
    let ids = items::clear_metadata_refreshed(&f.db, season, true)
        .await
        .unwrap();
    assert_eq!(ids.len(), 3);
    f.manager.scan(f.shows, false).await.unwrap();
    unchanged().await;

    server.reset().await;
    Mock::given(method("GET"))
        .and(path("/3/tv/63639/season/1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "name": "Season 1",
            "episodes": [{"episode_number": 1, "name": "Dulcinea (renamed)"}]
        })))
        .mount(&server)
        .await;
    let report = f.manager.scan(f.shows, false).await.unwrap();
    assert_eq!(report.failed, 0);
    let renamed = items::get(&f.db, first).await.unwrap().unwrap();
    assert_eq!(renamed.title, "Dulcinea (renamed)");
    assert!(
        items::needing_metadata(&f.db, f.shows)
            .await
            .unwrap()
            .is_empty()
    );
}

/// When TMDB can't be reached, a refresh stops after a few titles instead of waiting out the
/// timeout for each. The titles count as failed and stay waiting; one failure alone doesn't
/// stop it.
#[tokio::test]
async fn a_refresh_stops_when_tmdb_cannot_be_reached() {
    // Hangs up on every connection, and counts them.
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let connections = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let counted = connections.clone();
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            counted.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            drop(stream);
        }
    });
    let db = Db::in_memory().await.unwrap();
    let lib = libraries::create(&db, "M", LibraryKind::Movies, &[])
        .await
        .unwrap();
    let mut ids = Vec::new();
    for n in 0..20 {
        let item = items::ScannedItem {
            library_id: lib,
            parent_id: None,
            kind: ItemKind::Movie,
            identity: &format!("m:{n}"),
            title: "Heat",
            year: Some(1995),
            index_number: None,
            index_number_end: None,
            path: None,
        };
        ids.push(items::upsert_scanned(&db, &item).await.unwrap().0);
    }
    let service = |api: &str| {
        let options = MetadataOptions {
            images_dir: std::env::temp_dir(),
            download_images: false,
            language: "en-US".into(),
        };
        let tmdb = TmdbClient::with_urls("k", "en-US", api, api);
        MetadataService::new(db.clone(), EventBus::default(), Some(tmdb), options)
    };
    let failed = service(&url).refresh(&ids, &|_| {}).await;
    assert_eq!(failed, 20);
    assert_eq!(connections.load(std::sync::atomic::Ordering::SeqCst), 3);
    let waiting = async || items::needing_metadata(&db, lib).await.unwrap().len();
    assert_eq!(waiting().await, 20);

    // TMDB answers, with an error for some titles: those fail alone.
    let server = mock_tmdb().await;
    Mock::given(method("GET"))
        .and(path("/3/search/movie"))
        .respond_with(ResponseTemplate::new(500))
        .up_to_n_times(5)
        .with_priority(1)
        .mount(&server)
        .await;
    let failed = service(&format!("{}/3", server.uri()))
        .refresh(&ids, &|_| {})
        .await;
    assert_eq!(failed, 5);
    assert_eq!(waiting().await, 5);
}

#[test]
fn average_color_of_an_image() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("p.png");
    let mut img = image::RgbaImage::from_pixel(40, 40, image::Rgba([200, 100, 0, 255]));
    // A fully transparent half doesn't count.
    for x in 0..20 {
        for y in 0..40 {
            img.put_pixel(x, y, image::Rgba([0, 0, 255, 0]));
        }
    }
    img.save(&path).unwrap();
    assert_eq!(average_color(&path).as_deref(), Some("#c86400"));
    assert_eq!(average_color(&dir.path().join("missing.png")), None);
    std::fs::write(dir.path().join("bad.jpg"), b"not an image").unwrap();
    assert_eq!(average_color(&dir.path().join("bad.jpg")), None);
}

#[tokio::test]
async fn image_colors_are_filled_and_unreadable_ones_marked() {
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open(&dir.path().join("t.db")).await.unwrap();
    let lib = libraries::create(&db, "M", LibraryKind::Movies, &[])
        .await
        .unwrap();
    let (good, _) = items::upsert_scanned(
        &db,
        &items::ScannedItem {
            library_id: lib,
            parent_id: None,
            kind: ItemKind::Movie,
            identity: "m:1",
            title: "One",
            year: None,
            index_number: None,
            index_number_end: None,
            path: None,
        },
    )
    .await
    .unwrap();
    let png = dir.path().join("poster.png");
    image::RgbImage::from_pixel(8, 8, image::Rgb([16, 32, 48]))
        .save(&png)
        .unwrap();
    images::set_image(
        &db,
        good,
        ImageKind::Poster,
        &png.to_string_lossy(),
        "local",
    )
    .await
    .unwrap();
    images::set_image(
        &db,
        good,
        ImageKind::Backdrop,
        "/does/not/exist.jpg",
        "local",
    )
    .await
    .unwrap();

    assert_eq!(fill_image_colors(&db).await.unwrap(), 2);
    assert_eq!(
        images::image(&db, good, ImageKind::Poster)
            .await
            .unwrap()
            .unwrap()
            .color
            .as_deref(),
        Some("#102030")
    );
    assert_eq!(
        images::image(&db, good, ImageKind::Backdrop)
            .await
            .unwrap()
            .unwrap()
            .color
            .as_deref(),
        Some(""),
        "unreadable image is marked, not retried"
    );
    assert_eq!(fill_image_colors(&db).await.unwrap(), 0);
}

/// A plugin host in `dir` running the probe plugin (built by `dev/scripts/plugins.sh`, in the
/// folder `TRUCKBED_TEST_PLUGINS` points at), which suggests the poster at `url`.
pub(crate) async fn probe_host(
    db: &Db,
    bus: &EventBus,
    dir: &std::path::Path,
    url: &str,
) -> truckbed_plugin_host::PluginHost {
    let plugins = std::env::var_os("TRUCKBED_TEST_PLUGINS")
        .expect("TRUCKBED_TEST_PLUGINS points at the built plugins (dev/scripts/plugins.sh)");
    let bytes =
        std::fs::read(std::path::Path::new(&plugins).join("truckbed_plugin_probe.wasm")).unwrap();
    let mut settings = serde_json::Map::new();
    settings.insert("url".into(), url.into());
    let host = truckbed_plugin_host::PluginHost::start(
        db.clone(),
        bus,
        dir.join("plugins"),
        Default::default(),
        Arc::new(move |_| settings.clone()),
    )
    .await
    .unwrap();
    let info = host.install(bytes).await.unwrap();
    host.enable("probe", info.manifest.capabilities.clone())
        .await
        .unwrap();
    host
}

/// Metadata plugins fill what local files and TMDB left empty (the probe plugin, built by
/// `dev/scripts/plugins.sh`, in the folder `TRUCKBED_TEST_PLUGINS` points at).
#[tokio::test]
#[ignore = "needs TRUCKBED_TEST_PLUGINS (dev/truckbed check sets it)"]
async fn plugins_fill_the_gaps() {
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    let server = MockServer::start().await;
    let mut png = Vec::new();
    image::RgbImage::from_pixel(4, 6, image::Rgb([1, 2, 3]))
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .unwrap();
    Mock::given(method("GET"))
        .and(path("/poster"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(png.clone()))
        .mount(&server)
        .await;

    let dir = tempfile::tempdir().unwrap();
    let db = Db::in_memory().await.unwrap();
    let bus = EventBus::default();
    let poster = format!("{}/poster", server.uri());
    let host = probe_host(&db, &bus, dir.path(), &poster).await;

    let lib = libraries::create(&db, "M", LibraryKind::Movies, &[])
        .await
        .unwrap();
    let (id, _) = items::upsert_scanned(
        &db,
        &items::ScannedItem {
            library_id: lib,
            parent_id: None,
            kind: ItemKind::Movie,
            identity: "m:bbb",
            title: "Big Buck Bunny",
            year: Some(2008),
            index_number: None,
            index_number_end: None,
            path: None,
        },
    )
    .await
    .unwrap();
    // A known id is never replaced by a plugin's.
    items::set_external_id(&db, id, "probe", "known")
        .await
        .unwrap();

    let service = MetadataService::new(
        db.clone(),
        bus,
        None,
        MetadataOptions {
            images_dir: dir.path().join("images"),
            download_images: true,
            language: "de-DE".into(),
        },
    )
    .with_plugins(Arc::new(host));
    service.refresh_item(id).await.unwrap();

    let item = items::get(&db, id).await.unwrap().unwrap();
    assert_eq!(item.original_title.as_deref(), Some("BIG BUCK BUNNY"));
    assert_eq!(item.overview.as_deref(), Some("MediaKind::Movie in de-DE"));
    assert_eq!(item.runtime_ms, Some(42 * 60_000));
    assert_eq!(item.genres, vec!["Probe"]);
    let ids = items::external_ids(&db, id).await.unwrap();
    assert_eq!(ids, vec![("probe".to_owned(), "known".to_owned())]);
    let poster = images::image(&db, id, ImageKind::Poster)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(poster.source, "plugin:probe");
    assert!(poster.path.ends_with("poster.png"), "{}", poster.path);
    assert_eq!(std::fs::read(&poster.path).unwrap(), png);
}
