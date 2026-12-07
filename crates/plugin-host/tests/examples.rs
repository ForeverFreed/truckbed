//! The example plugins (`plugin-api/examples`) against mock servers: the webhook notifier,
//! Wikidata and TheTVDB. `TRUCKBED_TEST_PLUGINS` points at the built plugins; the tests are
//! ignored by default and `dev/truckbed check` runs them.
//! The Wikidata fixtures are trimmed real responses (Big Buck Bunny, Q282456; CC0); the
//! TheTVDB ones follow its v4 API documentation.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Map, Value, json};
use truckbed_core::model::{ItemKind, LibraryKind};
use truckbed_db::{Db, items, libraries, plugins as db, users};
use truckbed_events::{Event, EventBus};
use truckbed_plugin_host::{ImageKind, Limits, LookupQuery, MediaKind, PluginHost, PluginState};
use wiremock::matchers::{body_json, body_partial_json, header, method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn plugin(name: &str) -> Vec<u8> {
    let dir = std::env::var_os("TRUCKBED_TEST_PLUGINS")
        .expect("TRUCKBED_TEST_PLUGINS points at the built plugins (dev/scripts/plugins.sh)");
    let file = PathBuf::from(dir).join(format!("truckbed_plugin_{name}.wasm"));
    std::fs::read(&file).unwrap_or_else(|e| panic!("{}: {e}", file.display()))
}

fn fixture(name: &str) -> Value {
    let file = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name);
    serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap()
}

struct Setup {
    host: PluginHost,
    db: Db,
    bus: EventBus,
    settings: Arc<Mutex<Map<String, Value>>>,
    _dir: tempfile::TempDir,
}

/// A host with one example plugin installed and enabled, allowed to reach the mock server.
async fn setup(name: &str, settings: Value) -> Setup {
    let bytes = plugin(name);
    let dir = tempfile::tempdir().unwrap();
    let db = Db::in_memory().await.unwrap();
    let bus = EventBus::default();
    let settings = Arc::new(Mutex::new(settings.as_object().unwrap().clone()));
    let source = settings.clone();
    let host = PluginHost::start(
        db.clone(),
        &bus,
        dir.path().join("plugins"),
        Limits {
            extra_hosts: vec!["127.0.0.1".into()],
            ..Limits::default()
        },
        Arc::new(move |_| source.lock().unwrap().clone()),
    )
    .await
    .unwrap();
    let info = host.install(bytes).await.unwrap();
    assert_eq!(info.manifest.id, name);
    let info = host
        .enable(name, info.manifest.capabilities.clone())
        .await
        .unwrap();
    assert_eq!(info.state, PluginState::Enabled, "{:?}", info.error);
    Setup {
        host,
        db,
        bus,
        settings,
        _dir: dir,
    }
}

fn query(kind: MediaKind, title: &str, year: Option<i32>, ids: &[(&str, &str)]) -> LookupQuery {
    LookupQuery {
        kind,
        title: title.into(),
        year,
        ids: ids
            .iter()
            .map(|(k, v)| ((*k).into(), (*v).into()))
            .collect(),
        series_ids: vec![],
        season_number: None,
        episode_number: None,
        language: "en-US".into(),
    }
}

async fn until<T>(mut check: impl AsyncFnMut() -> Option<T>) -> T {
    for _ in 0..200 {
        if let Some(v) = check().await {
            return v;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("timed out");
}

#[tokio::test]
#[ignore = "needs TRUCKBED_TEST_PLUGINS (dev/truckbed check sets it)"]
async fn webhook_posts_chosen_events_in_the_chosen_format() {
    let server = MockServer::start().await;
    let s = setup(
        "webhook",
        json!({ "url": format!("{}/hook", server.uri()), "format": "discord" }),
    )
    .await;
    let lib = libraries::create(&s.db, "Movies", LibraryKind::Movies, &[])
        .await
        .unwrap();
    let (movie, _) = items::upsert_scanned(
        &s.db,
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
    let user = users::create(
        &s.db,
        &users::NewUser {
            username: "ana".into(),
            display_name: "Ana".into(),
            password_hash: "x".into(),
            role: truckbed_core::model::BuiltinRole::Default.into(),
            library_access: truckbed_core::model::LibraryAccess::Role,
            library_ids: vec![],
            email: None,
            email_verified: false,
        },
    )
    .await
    .unwrap();

    Mock::given(method("POST"))
        .and(path("/hook"))
        .and(body_json(
            json!({ "content": "New movie in Movies: Big Buck Bunny (2008)" }),
        ))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/hook"))
        .and(body_json(
            json!({ "content": "Ana finished Big Buck Bunny (2008)" }),
        ))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;
    // Not worth a message: an episode (by default), unwatching, an event not chosen.
    s.bus.publish(Event::ItemAdded {
        item_id: movie,
        library_id: lib,
        kind: ItemKind::Episode,
    });
    s.bus.publish(Event::ItemPlayed {
        user_id: user,
        item_id: movie,
        played: false,
    });
    s.bus.publish(Event::LibraryScanFinished {
        library_id: lib,
        added: 1,
        updated: 0,
        removed: 0,
        failed: 0,
    });
    s.bus.publish(Event::ItemAdded {
        item_id: movie,
        library_id: lib,
        kind: ItemKind::Movie,
    });
    s.bus.publish(Event::ItemPlayed {
        user_id: user,
        item_id: movie,
        played: true,
    });
    until(async || {
        let received = server.received_requests().await.unwrap_or_default();
        (received.len() >= 2).then_some(())
    })
    .await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    server.verify().await;
    assert_eq!(server.received_requests().await.unwrap().len(), 2);

    // JSON with an Authorization header, from the test task.
    server.reset().await;
    {
        let mut settings = s.settings.lock().unwrap();
        settings.insert("format".into(), json!("json"));
        settings.insert("authorization".into(), json!("Bearer abc"));
    }
    s.host.reload_settings("webhook").await;
    Mock::given(method("POST"))
        .and(path("/hook"))
        .and(header("authorization", "Bearer abc"))
        .and(body_partial_json(
            json!({ "event": "test", "text": "TruckBed can reach this webhook." }),
        ))
        .respond_with(ResponseTemplate::new(200))
        .expect(1)
        .mount(&server)
        .await;
    s.host.run_task("webhook", "test").await.unwrap();
    server.verify().await;

    // A webhook that fails is an error the dashboard shows.
    server.reset().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(500))
        .mount(&server)
        .await;
    let err = s.host.run_task("webhook", "test").await.unwrap_err();
    assert!(err.to_string().contains("HTTP 500"), "{err}");
    s.settings.lock().unwrap().insert("url".into(), json!(""));
    s.host.reload_settings("webhook").await;
    let err = s.host.run_task("webhook", "test").await.unwrap_err();
    assert!(err.to_string().contains("no webhook URL"), "{err}");
}

async fn mock_wikidata(server: &MockServer) {
    Mock::given(method("GET"))
        .and(path("/sparql"))
        .respond_with(ResponseTemplate::new(200).set_body_json(fixture("wikidata-sparql.json")))
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path("/w/api.php"))
        .and(query_param("action", "wbsearchentities"))
        .and(query_param("search", "Big Buck Bunny"))
        .respond_with(ResponseTemplate::new(200).set_body_json(fixture("wikidata-search.json")))
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path("/w/api.php"))
        .and(query_param("action", "wbgetentities"))
        .and(query_param("props", "labels"))
        .respond_with(ResponseTemplate::new(200).set_body_json(fixture("wikidata-labels.json")))
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path("/w/api.php"))
        .and(query_param("action", "wbgetentities"))
        .and(query_param("ids", "Q282456"))
        .respond_with(ResponseTemplate::new(200).set_body_json(fixture("wikidata-entity.json")))
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path("/w/api.php"))
        .and(query_param("action", "wbgetentities"))
        .and(query_param("ids", "Q1|Q282456"))
        .respond_with(ResponseTemplate::new(200).set_body_json(fixture("wikidata-candidates.json")))
        .mount(server)
        .await;
}

#[tokio::test]
#[ignore = "needs TRUCKBED_TEST_PLUGINS (dev/truckbed check sets it)"]
async fn wikidata_finds_movies_by_id_or_title() {
    let server = MockServer::start().await;
    let s = setup(
        "wikidata",
        json!({
            "api_url": format!("{}/w/api.php", server.uri()),
            "sparql_url": format!("{}/sparql", server.uri()),
            "commons_url": server.uri(),
        }),
    )
    .await;
    mock_wikidata(&server).await;

    let check = |found: &[(String, truckbed_plugin_host::ItemMetadata)]| {
        assert_eq!(found.len(), 1, "{found:?}");
        let (id, m) = &found[0];
        assert_eq!(id, "wikidata");
        assert!(
            m.ids.contains(&("wikidata".into(), "Q282456".into())),
            "{:?}",
            m.ids
        );
        assert!(m.ids.contains(&("imdb".into(), "tt1254207".into())));
        assert!(m.ids.contains(&("tmdb".into(), "10378".into())));
        assert_eq!(m.title.as_deref(), Some("Big Buck Bunny"));
        assert_eq!(m.original_title.as_deref(), Some("Big Buck Bunny"));
        assert_eq!(
            (m.year, m.premiere_date.as_deref()),
            (Some(2008), None),
            "year precision only"
        );
        assert_eq!(m.runtime_minutes, Some(11), "635 seconds");
        assert_eq!(m.genres, vec!["Silent", "Animated"]);
        assert_eq!(m.studios, vec!["Blender Institute"]);
        assert_eq!(m.images.len(), 1);
        assert_eq!(m.images[0].kind, ImageKind::Poster);
        assert_eq!(
            m.images[0].url,
            format!(
                "{}/wiki/Special:FilePath/Big_buck_bunny_poster_big.jpg?width=1000",
                server.uri()
            )
        );
    };
    // By IMDb id (one SPARQL query).
    let by_id = s
        .host
        .lookup(&query(MediaKind::Movie, "", None, &[("imdb", "tt1254207")]))
        .await;
    check(&by_id);
    let sparql = server
        .received_requests()
        .await
        .unwrap()
        .into_iter()
        .find(|r| r.url.path() == "/sparql")
        .unwrap();
    let q: String = sparql
        .url
        .query_pairs()
        .find(|(k, _)| k == "query")
        .unwrap()
        .1
        .into_owned();
    assert!(
        q.contains(r#"wdt:P345 "tt1254207""#) && !q.contains("P4983"),
        "{q}"
    );

    // By title and year: the film among the candidates.
    let by_title = s
        .host
        .lookup(&query(MediaKind::Movie, "Big Buck Bunny", Some(2008), &[]))
        .await;
    check(&by_title);
    // The wrong year, a kind Wikidata isn't asked about, an id that can't be in a query.
    assert!(
        s.host
            .lookup(&query(MediaKind::Movie, "Big Buck Bunny", Some(1990), &[]))
            .await
            .is_empty()
    );
    assert!(
        s.host
            .lookup(&query(MediaKind::Episode, "Big Buck Bunny", None, &[]))
            .await
            .is_empty()
    );
    let before = server.received_requests().await.unwrap().len();
    assert!(
        s.host
            .lookup(&query(
                MediaKind::Movie,
                "",
                None,
                &[("imdb", "tt1\" } ?x")]
            ))
            .await
            .is_empty()
    );
    assert_eq!(server.received_requests().await.unwrap().len(), before);
}

async fn mock_tvdb(server: &MockServer, logins: u64) {
    Mock::given(method("POST"))
        .and(path("/v4/login"))
        .and(body_json(json!({ "apikey": "my-key" })))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({ "status": "success", "data": { "token": "tok-1" } })),
        )
        .expect(logins)
        .mount(server)
        .await;
    let ok = |data: Value| {
        ResponseTemplate::new(200).set_body_json(json!({ "status": "success", "data": data }))
    };
    Mock::given(method("GET"))
        .and(path("/v4/search/remoteid/tt0903747"))
        .and(header("authorization", "Bearer tok-1"))
        .respond_with(ok(
            json!([{ "series": { "id": 81189, "name": "Breaking Bad" } }]),
        ))
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path("/v4/search"))
        .and(query_param("query", "Breaking Bad"))
        .and(query_param("type", "series"))
        .and(query_param("year", "2008"))
        .respond_with(ok(json!([{ "tvdb_id": "81189", "name": "Breaking Bad" }])))
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path("/v4/series/81189/extended"))
        .and(query_param("short", "true"))
        .respond_with(ok(json!({
            "id": 81189,
            "name": "Breaking Bad",
            "overview": "A chemistry teacher...",
            "firstAired": "2008-01-20",
            "year": "2008",
            "averageRuntime": 47,
            "image": "https://artworks.thetvdb.com/banners/posters/81189-1.jpg",
            "genres": [{ "id": 1, "name": "Crime" }, { "id": 2, "name": "Drama" }],
            "originalNetwork": { "id": 1, "name": "AMC" },
            "contentRatings": [
                { "id": 1, "name": "TV-MA", "country": "usa" },
                { "id": 2, "name": "16", "country": "deu" }
            ],
            "remoteIds": [
                { "id": "tt0903747", "type": 2, "sourceName": "IMDB" },
                { "id": "1396", "type": 12, "sourceName": "TheMovieDB.com" }
            ],
            "seasons": [
                { "id": 30272, "number": 1, "image": "https://artworks.thetvdb.com/banners/seasons/81189-1.jpg", "type": { "type": "official" } },
                { "id": 99999, "number": 1, "image": "https://artworks.thetvdb.com/dvd.jpg", "type": { "type": "dvd" } }
            ]
        })))
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path("/v4/series/81189/translations/deu"))
        .respond_with(ok(
            json!({ "language": "deu", "name": "Breaking Bad", "overview": "Ein Chemielehrer..." }),
        ))
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path("/v4/series/81189/translations/eng"))
        .respond_with(ResponseTemplate::new(404))
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path("/v4/series/81189/episodes/default"))
        .and(query_param("season", "1"))
        .and(query_param("episodeNumber", "2"))
        .respond_with(ok(json!({
            "series": { "id": 81189 },
            "episodes": [{
                "id": 349232,
                "name": "Cat's in the Bag...",
                "overview": "Walt and Jesse...",
                "aired": "2008-01-27",
                "runtime": 48,
                "seasonNumber": 1,
                "number": 2,
                "image": "https://artworks.thetvdb.com/banners/episodes/81189/349232.jpg"
            }]
        })))
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path("/v4/episodes/349232/translations/deu"))
        .respond_with(ok(
            json!({ "language": "deu", "name": "Die Katze ist im Sack...", "overview": "" }),
        ))
        .mount(server)
        .await;
}

#[tokio::test]
#[ignore = "needs TRUCKBED_TEST_PLUGINS (dev/truckbed check sets it)"]
async fn tvdb_signs_in_once_and_describes_shows_seasons_and_episodes() {
    let server = MockServer::start().await;
    let s = setup("tvdb", json!({ "api_url": format!("{}/v4", server.uri()) })).await;
    // Without a key it says what's missing.
    let found = s
        .host
        .lookup(&query(MediaKind::Series, "Breaking Bad", Some(2008), &[]))
        .await;
    assert!(found.is_empty());
    let info = s.host.info("tvdb").await.unwrap();
    assert!(info.error.unwrap().contains("no TheTVDB API key"));

    s.settings
        .lock()
        .unwrap()
        .insert("api_key".into(), json!("my-key"));
    s.settings
        .lock()
        .unwrap()
        .insert("country".into(), json!("deu"));
    s.host.reload_settings("tvdb").await;
    mock_tvdb(&server, 1).await;

    let mut series_query = query(MediaKind::Series, "Breaking Bad", Some(2008), &[]);
    series_query.language = "de-DE".into();
    let found = s.host.lookup(&series_query).await;
    let (_, m) = &found[0];
    assert_eq!(
        m.overview.as_deref(),
        Some("Ein Chemielehrer..."),
        "translated"
    );
    assert_eq!(m.original_title.as_deref(), Some("Breaking Bad"));
    assert_eq!(m.premiere_date.as_deref(), Some("2008-01-20"));
    assert_eq!((m.year, m.runtime_minutes), (Some(2008), Some(47)));
    assert_eq!(m.official_rating.as_deref(), Some("16"));
    assert_eq!(m.genres, vec!["Crime", "Drama"]);
    assert_eq!(m.studios, vec!["AMC"]);
    for id in [("tvdb", "81189"), ("imdb", "tt0903747"), ("tmdb", "1396")] {
        assert!(m.ids.contains(&(id.0.into(), id.1.into())), "{:?}", m.ids);
    }
    assert_eq!(
        m.images[0].url,
        "https://artworks.thetvdb.com/banners/posters/81189-1.jpg"
    );

    // By IMDb id, in English (no translation: the original text).
    let found = s
        .host
        .lookup(&query(
            MediaKind::Series,
            "",
            None,
            &[("imdb", "tt0903747")],
        ))
        .await;
    assert_eq!(
        found[0].1.overview.as_deref(),
        Some("A chemistry teacher...")
    );

    // A season's poster (the official order), an episode in German.
    let mut season = query(MediaKind::Season, "Season 1", None, &[]);
    season.series_ids = vec![("tvdb".into(), "81189".into())];
    season.season_number = Some(1);
    let found = s.host.lookup(&season).await;
    assert_eq!(
        found[0].1.images[0].url,
        "https://artworks.thetvdb.com/banners/seasons/81189-1.jpg"
    );
    let mut episode = query(MediaKind::Episode, "Episode 2", None, &[]);
    episode.series_ids = vec![("tvdb".into(), "81189".into())];
    episode.season_number = Some(1);
    episode.episode_number = Some(2);
    episode.language = "de-DE".into();
    let found = s.host.lookup(&episode).await;
    let (_, m) = &found[0];
    assert_eq!(m.title.as_deref(), Some("Die Katze ist im Sack..."));
    assert_eq!(
        m.overview.as_deref(),
        Some("Walt and Jesse..."),
        "empty translation: original"
    );
    assert_eq!(m.premiere_date.as_deref(), Some("2008-01-27"));
    assert_eq!(m.runtime_minutes, Some(48));
    assert_eq!(m.images[0].kind, ImageKind::Thumb);
    assert_eq!(m.ids, vec![("tvdb".to_owned(), "349232".to_owned())]);
    // Movies aren't TheTVDB's.
    assert!(
        s.host
            .lookup(&query(MediaKind::Movie, "Heat", Some(1995), &[]))
            .await
            .is_empty()
    );
    // One sign-in for all of that; the token is in the plugin's storage.
    server.verify().await;
    let saved = db::storage_get(&s.db, "tvdb", "token")
        .await
        .unwrap()
        .unwrap();
    let saved: Value = serde_json::from_slice(&saved).unwrap();
    assert_eq!(saved["token"], "tok-1");
    assert!(!String::from_utf8_lossy(&serde_json::to_vec(&saved).unwrap()).contains("my-key"));

    // A refused token is renewed once; a new key signs in again.
    server.reset().await;
    Mock::given(method("GET"))
        .and(header("authorization", "Bearer tok-1"))
        .respond_with(ResponseTemplate::new(401))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/v4/login"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({ "status": "success", "data": { "token": "tok-2" } })),
        )
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/v4/series/81189/extended"))
        .and(header("authorization", "Bearer tok-2"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({ "data": { "id": 81189, "name": "Breaking Bad" } })),
        )
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/v4/series/81189/translations/eng"))
        .respond_with(ResponseTemplate::new(404))
        .mount(&server)
        .await;
    let found = s
        .host
        .lookup(&query(MediaKind::Series, "", None, &[("tvdb", "81189")]))
        .await;
    assert_eq!(found[0].1.title.as_deref(), Some("Breaking Bad"));
    server.verify().await;
}

/// Against the real Wikidata (needs the network, so `dev/truckbed check` skips it by name):
/// `TRUCKBED_TEST_PLUGINS=... cargo test -p truckbed-plugin-host --test examples -- --ignored wikidata_live`.
#[tokio::test]
#[ignore = "uses the network, and needs TRUCKBED_TEST_PLUGINS"]
async fn wikidata_live() {
    let s = setup("wikidata", json!({})).await;
    let found = s
        .host
        .lookup(&query(MediaKind::Movie, "Big Buck Bunny", Some(2008), &[]))
        .await;
    let (_, m) = found.first().expect("found");
    assert!(
        m.ids.contains(&("wikidata".into(), "Q282456".into())),
        "{m:?}"
    );
    let poster = &m.images.first().expect("a poster").url;
    let bytes = s.host.download("wikidata", poster, 20 << 20).await.unwrap();
    assert!(bytes.len() > 1000, "{} bytes", bytes.len());
    let found = s
        .host
        .lookup(&query(
            MediaKind::Series,
            "",
            None,
            &[("imdb", "tt0903747")],
        ))
        .await;
    let (_, m) = found.first().expect("found");
    eprintln!("{m:#?}");
    assert_eq!(m.title.as_deref(), Some("Breaking Bad"));
    assert_eq!(m.year, Some(2008));
}
