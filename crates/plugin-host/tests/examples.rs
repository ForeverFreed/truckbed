//! The example plugins (`plugin-api/examples`) against mock servers: the webhook notifier,
//! Wikidata, TheTVDB and Seerr. `TRUCKBED_TEST_PLUGINS` points at the built plugins; the tests
//! are ignored by default and `dev/truckbed check` runs them.
//! The Wikidata fixtures are trimmed real responses (Big Buck Bunny, Q282456; CC0); the
//! TheTVDB ones follow its v4 API documentation. The Seerr ones (`seerr-*.json`) are trimmed
//! answers of Seerr 3.5.2 run by `dev/seerr-test` (TMDB's public data of a few titles, and that
//! instance's made-up test accounts).

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use serde_json::{Map, Value, json};
use truckbed_core::model::{ItemKind, LibraryKind};
use truckbed_db::{Db, items, libraries, plugins as db, users};
use truckbed_events::{Event, EventBus};
use truckbed_plugin_host::{
    ImageKind, Limits, LookupQuery, MediaKind, PluginHost, PluginState, RouteCaller, RouteRequest,
};
use wiremock::matchers::{body_json, body_partial_json, header, method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

mod common;
use common::{eventually, plugin};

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
    // Events reach the plugin in order: once the message for the last one arrived, every
    // earlier event was handled, and a message for an ignored one would be here too.
    eventually(async || {
        let received = server.received_requests().await.unwrap_or_default();
        received
            .iter()
            .any(|r| String::from_utf8_lossy(&r.body).contains("Ana finished"))
            .then_some(())
    })
    .await;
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
        .await
        .found;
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
        .await
        .found;
    check(&by_title);
    // The wrong year, a kind Wikidata isn't asked about, an id that can't be in a query.
    assert!(
        s.host
            .lookup(&query(MediaKind::Movie, "Big Buck Bunny", Some(1990), &[]))
            .await
            .found
            .is_empty()
    );
    assert!(
        s.host
            .lookup(&query(MediaKind::Episode, "Big Buck Bunny", None, &[]))
            .await
            .found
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
            .found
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
    let lookup = s
        .host
        .lookup(&query(MediaKind::Series, "Breaking Bad", Some(2008), &[]))
        .await;
    assert!(lookup.found.is_empty());
    assert_eq!(lookup.retry, ["tvdb"], "asked again once there is a key");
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
    let found = s.host.lookup(&series_query).await.found;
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
        .await
        .found;
    assert_eq!(
        found[0].1.overview.as_deref(),
        Some("A chemistry teacher...")
    );

    // A season's poster (the official order), an episode in German.
    let mut season = query(MediaKind::Season, "Season 1", None, &[]);
    season.series_ids = vec![("tvdb".into(), "81189".into())];
    season.season_number = Some(1);
    let found = s.host.lookup(&season).await.found;
    assert_eq!(
        found[0].1.images[0].url,
        "https://artworks.thetvdb.com/banners/seasons/81189-1.jpg"
    );
    let mut episode = query(MediaKind::Episode, "Episode 2", None, &[]);
    episode.series_ids = vec![("tvdb".into(), "81189".into())];
    episode.season_number = Some(1);
    episode.episode_number = Some(2);
    episode.language = "de-DE".into();
    let found = s.host.lookup(&episode).await.found;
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
            .found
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
        .await
        .found;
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
        .await
        .found;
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
        .await
        .found;
    let (_, m) = found.first().expect("found");
    eprintln!("{m:#?}");
    assert_eq!(m.title.as_deref(), Some("Breaking Bad"));
    assert_eq!(m.year, Some(2008));
}

/// A route call to the Seerr plugin from TruckBed account `username`.
async fn seerr(
    s: &Setup,
    method: &str,
    route: &str,
    query: &str,
    body: Option<Value>,
    username: &str,
) -> (u16, Value) {
    let (status, content_type, body) = seerr_raw(s, method, route, query, body, username).await;
    assert_eq!(content_type, "application/json", "{status}: {body}");
    let body = serde_json::from_str(&body).unwrap_or_else(|e| panic!("{status} {body}: {e}"));
    (status, body)
}

async fn seerr_raw(
    s: &Setup,
    method: &str,
    route: &str,
    query: &str,
    body: Option<Value>,
    username: &str,
) -> (u16, String, String) {
    let answer = s
        .host
        .handle_http(
            "seerr",
            RouteRequest {
                method: method.into(),
                path: route.into(),
                query: query.into(),
                headers: vec![("accept-language".into(), "de-DE,de;q=0.9,en;q=0.5".into())],
                body: body.map(|b| b.to_string().into_bytes()).unwrap_or_default(),
                caller: RouteCaller {
                    user_id: 7,
                    username: username.into(),
                    display_name: "Someone".into(),
                    permissions: vec![],
                },
            },
        )
        .await
        .unwrap_or_else(|e| panic!("{method} {route}: {e:?}"));
    let content_type = answer
        .headers
        .iter()
        .find(|(k, _)| k == "content-type")
        .map(|(_, v)| v.clone())
        .unwrap_or_default();
    (
        answer.status,
        content_type,
        String::from_utf8(answer.body).unwrap(),
    )
}

async fn seerr_setup(server: &MockServer) -> Setup {
    setup(
        "seerr",
        json!({ "url": format!("{}/", server.uri()), "api_key": "test-key" }),
    )
    .await
}

/// Seerr's user list narrowed to names containing `q`.
async fn mock_seerr_users(server: &MockServer, q: &str, answer: Value, times: u64) {
    Mock::given(method("GET"))
        .and(path("/api/v1/user"))
        .and(query_param("q", q))
        .and(query_param("take", "1000"))
        .and(query_param("skip", "0"))
        .and(header("x-api-key", "test-key"))
        .respond_with(ResponseTemplate::new(200).set_body_json(answer))
        .expect(times)
        .mount(server)
        .await;
}

fn no_users() -> Value {
    json!({ "pageInfo": { "pages": 0, "pageSize": 1000, "results": 0, "page": 1 }, "results": [] })
}

async fn assert_still_on(s: &Setup) {
    let info = s.host.info("seerr").await.unwrap();
    assert_eq!((info.state, info.error), (PluginState::Enabled, None));
}

#[tokio::test]
#[ignore = "needs TRUCKBED_TEST_PLUGINS (dev/truckbed check sets it)"]
async fn seerr_search_lists_movies_and_series() {
    let server = MockServer::start().await;
    let s = seerr_setup(&server).await;
    Mock::given(method("GET"))
        .and(path("/api/v1/search"))
        .and(query_param("query", "dune part"))
        .and(query_param("page", "1"))
        .and(query_param("language", "de-DE"))
        .and(header("x-api-key", "test-key"))
        .respond_with(ResponseTemplate::new(200).set_body_json(fixture("seerr-search.json")))
        .expect(1)
        .mount(&server)
        .await;

    let (status, body) = seerr(&s, "GET", "/search", "q=dune%20part", None, "viewer").await;
    assert_eq!(status, 200, "{body}");
    let request = json!([{ "id": "request", "label": "Request" }]);
    let poster = |p: &str| format!("https://image.tmdb.org/t/p/w342{p}");
    let movie = |id: u64| json!({ "kind": "movie", "ids": { "tmdb": id.to_string() } });
    let series = |id: u64| json!({ "kind": "series", "ids": { "tmdb": id.to_string() } });
    assert_eq!(
        body,
        json!({ "items": [
            // Requested (pending), processing and available: no Request.
            { "id": "movie-438631", "title": "Dune", "subtitle": "2021 · Movie",
              "image": poster("/v1tRXZ4JtD2Iv6fjkPvT4GiwslV.jpg"), "status": "Requested", "match": movie(438631) },
            { "id": "movie-1170608", "title": "Dune: Part Three", "subtitle": "2026 · Movie",
              "image": poster("/4JUv2TCQ8nOE5joqLvmBc4KTv9.jpg"), "status": "Processing", "match": movie(1170608) },
            { "id": "movie-693134", "title": "Dune: Part Two", "subtitle": "2024 · Movie",
              "image": poster("/6izwz7rsy95ARzTR3poZ8H6c5pp.jpg"), "status": "Available", "match": movie(693134) },
            // A partly available series can ask for the seasons it misses.
            { "id": "tv-90228", "title": "Dune: Prophecy", "subtitle": "2024 · Series",
              "image": poster("/oWVohNsxkxA3u92EzRo8fTuXIS0.jpg"), "status": "Partially available",
              "actions": request, "match": series(90228) },
            // Blocklisted (6): no status, and it can't be requested.
            { "id": "movie-841", "title": "Dune", "subtitle": "1984 · Movie",
              "image": poster("/4kJmUCE7mkVJjXa7A0g2rY4IGTm.jpg"), "match": movie(841) },
            // Unknown to Seerr.
            { "id": "tv-19566", "title": "Frank Herbert's Dune", "subtitle": "2000 · Series",
              "image": poster("/iIf5XeuuBKPtG6H7MfWLirbJGrQ.jpg"), "actions": request, "match": series(19566) },
            // The person is left out. No date and no poster.
            { "id": "movie-1661403", "title": "In the Musical Intimacy of a Film Score",
              "subtitle": "Movie", "actions": request, "match": movie(1661403) },
        ] })
    );
    // The query is percent-encoded (a space is %20), with the viewer's first language.
    let sent = server.received_requests().await.unwrap();
    assert_eq!(
        sent[0].url.query(),
        Some("query=dune%20part&page=1&language=de-DE")
    );

    // Nothing typed: nothing asked.
    let (status, body) = seerr(&s, "GET", "/search", "q=%20", None, "viewer").await;
    assert_eq!((status, body), (200, json!({ "items": [] })));
    server.verify().await;
}

#[tokio::test]
#[ignore = "needs TRUCKBED_TEST_PLUGINS (dev/truckbed check sets it)"]
async fn seerr_requests_as_the_matching_seerr_account() {
    let server = MockServer::start().await;
    let s = seerr_setup(&server).await;
    // One lookup for both requests: the match is kept.
    mock_seerr_users(&server, "viewer", fixture("seerr-users-viewer.json"), 1).await;
    Mock::given(method("GET"))
        .and(path("/api/v1/movie/438631"))
        .and(query_param("language", "de-DE"))
        .respond_with(ResponseTemplate::new(200).set_body_json(fixture("seerr-movie-438631.json")))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/v1/tv/90228"))
        .respond_with(ResponseTemplate::new(200).set_body_json(fixture("seerr-tv-90228.json")))
        .expect(1)
        .mount(&server)
        .await;
    // Acting as account 2 (X-API-User), so its approval rules and quota apply.
    Mock::given(method("POST"))
        .and(path("/api/v1/request"))
        .and(header("x-api-key", "test-key"))
        .and(header("x-api-user", "2"))
        .and(body_json(
            json!({ "mediaType": "movie", "mediaId": 438631 }),
        ))
        .respond_with(
            ResponseTemplate::new(201).set_body_json(fixture("seerr-request-created.json")),
        )
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/v1/request"))
        .and(header("x-api-user", "2"))
        .and(body_json(
            json!({ "mediaType": "tv", "mediaId": 90228, "seasons": "all" }),
        ))
        .respond_with(
            ResponseTemplate::new(201).set_body_json(fixture("seerr-request-created-tv.json")),
        )
        .expect(1)
        .mount(&server)
        .await;

    let act = |item: &str| json!({ "action": "request", "item": item });
    // The name matches ignoring case and spaces at the ends.
    let (status, body) = seerr(
        &s,
        "POST",
        "/search",
        "q=dune",
        Some(act("movie-438631")),
        " Viewer ",
    )
    .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(
        body,
        json!({
            "message": "Requested Dune",
            "item": {
                "id": "movie-438631", "title": "Dune", "subtitle": "2021 · Movie",
                "image": "https://image.tmdb.org/t/p/w342/v1tRXZ4JtD2Iv6fjkPvT4GiwslV.jpg",
                "status": "Requested",
                "match": { "kind": "movie", "ids": { "tmdb": "438631" } },
            },
        })
    );
    let (status, body) = seerr(
        &s,
        "POST",
        "/search",
        "q=dune",
        Some(act("tv-90228")),
        "viewer",
    )
    .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["message"], "Requested Dune: Prophecy");
    // What Seerr reports for the series after the request (season 1 there, 2 requested).
    assert_eq!(body["item"]["status"], "Partially available");
    assert!(body["item"].get("actions").is_none(), "{body}");
    server.verify().await;

    // A TruckBed name that is the Seerr account's email address.
    server.reset().await;
    mock_seerr_users(
        &server,
        "email.match@example.com",
        fixture("seerr-users-email.json"),
        1,
    )
    .await;
    Mock::given(method("POST"))
        .and(path("/api/v1/request"))
        .and(header("x-api-user", "6"))
        .and(body_json(
            json!({ "mediaType": "movie", "mediaId": 438631 }),
        ))
        .respond_with(
            ResponseTemplate::new(201).set_body_json(fixture("seerr-request-created.json")),
        )
        .expect(1)
        .mount(&server)
        .await;
    let (status, body) = seerr(
        &s,
        "POST",
        "/search",
        "q=dune",
        Some(act("movie-438631")),
        "Email.Match@example.com",
    )
    .await;
    assert_eq!(status, 200, "{body}");
    server.verify().await;

    // Not an action or an item the plugin knows: refused without asking Seerr.
    server.reset().await;
    for body in [
        json!({ "action": "delete", "item": "movie-438631" }),
        act("person-1"),
        act("movie-x"),
    ] {
        let (status, _) = seerr(&s, "POST", "/search", "", Some(body), "viewer").await;
        assert_eq!(status, 400);
    }
    assert!(server.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
#[ignore = "needs TRUCKBED_TEST_PLUGINS (dev/truckbed check sets it)"]
async fn seerr_refuses_without_exactly_one_matching_account() {
    let server = MockServer::start().await;
    let s = seerr_setup(&server).await;
    Mock::given(method("GET"))
        .and(path("/api/v1/movie/438631"))
        .respond_with(ResponseTemplate::new(200).set_body_json(fixture("seerr-movie-438631.json")))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/v1/request"))
        .respond_with(ResponseTemplate::new(500))
        .expect(0)
        .mount(&server)
        .await;
    let act = json!({ "action": "request", "item": "movie-438631" });

    mock_seerr_users(&server, "nobody", no_users(), 1).await;
    let (status, body) = seerr(&s, "POST", "/search", "", Some(act.clone()), "nobody").await;
    assert_eq!(status, 403);
    assert_eq!(
        body["message"],
        "No Seerr account matches 'nobody'. An admin can fix this by giving your Seerr account the same name as your TruckBed username."
    );
    // `twin` and `Twin`: refused, never filed as the API key's owner instead.
    mock_seerr_users(&server, "twin", fixture("seerr-users-twin.json"), 1).await;
    let (status, body) = seerr(&s, "POST", "/search", "", Some(act.clone()), "twin").await;
    assert_eq!(status, 403);
    assert_eq!(
        body["message"],
        "More than one Seerr account matches 'twin', so TruckBed can't tell which one is yours. An admin can fix this by keeping that name on only one of them."
    );
    server.verify().await;

    // A Seerr account made since works at once: a name without a match is looked up again.
    server.reset().await;
    let mut created = fixture("seerr-users-viewer.json");
    created["results"][0]["id"] = json!(9);
    created["results"][0]["username"] = json!("nobody");
    created["results"][0]["displayName"] = json!("nobody");
    created["results"][0]["email"] = json!("nobody@example.com");
    mock_seerr_users(&server, "nobody", created, 1).await;
    Mock::given(method("GET"))
        .and(path("/api/v1/movie/438631"))
        .respond_with(ResponseTemplate::new(200).set_body_json(fixture("seerr-movie-438631.json")))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/v1/request"))
        .and(header("x-api-user", "9"))
        .respond_with(
            ResponseTemplate::new(201).set_body_json(fixture("seerr-request-created.json")),
        )
        .expect(1)
        .mount(&server)
        .await;
    let (status, body) = seerr(&s, "POST", "/search", "", Some(act), "nobody").await;
    assert_eq!(status, 200, "{body}");
    server.verify().await;
}

#[tokio::test]
#[ignore = "needs TRUCKBED_TEST_PLUGINS (dev/truckbed check sets it)"]
async fn seerr_refusals_become_plain_messages() {
    let server = MockServer::start().await;
    let s = seerr_setup(&server).await;
    // Looked up once and kept, like the titles (until the API key refusal below).
    mock_seerr_users(&server, "viewer", fixture("seerr-users-viewer.json"), 2).await;
    Mock::given(method("GET"))
        .and(path("/api/v1/movie/438631"))
        .respond_with(ResponseTemplate::new(200).set_body_json(fixture("seerr-movie-438631.json")))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/v1/tv/90228"))
        .respond_with(ResponseTemplate::new(200).set_body_json(fixture("seerr-tv-90228.json")))
        .expect(1)
        .mount(&server)
        .await;
    // Seerr 3.5.2's answers, as dev/seerr-test gave them.
    let cases = [
        (
            "movie-438631",
            403,
            json!({ "message": "Movie Quota exceeded." }),
            403,
            "You've reached your Seerr request limit for movies. Try again later.",
        ),
        (
            "tv-90228",
            403,
            json!({ "message": "Series Quota exceeded." }),
            403,
            "You've reached your Seerr request limit for series. Try again later.",
        ),
        (
            "movie-438631",
            409,
            json!({ "message": "Request for this media already exists." }),
            409,
            "Dune is already requested.",
        ),
        (
            "tv-90228",
            202,
            json!({ "message": "No seasons available to request" }),
            409,
            "Every season of Dune: Prophecy is already requested or available.",
        ),
        (
            "movie-438631",
            403,
            json!({ "message": "You do not have permission to make movie requests." }),
            403,
            "Your Seerr account (viewer) may not request movies. An admin can give it the Request permission in Seerr.",
        ),
        (
            "movie-438631",
            403,
            json!({ "message": "This media is blocklisted." }),
            403,
            "Seerr doesn't take requests for Dune.",
        ),
        (
            "movie-438631",
            500,
            json!({ "message": "Something broke." }),
            502,
            "Seerr answered with an error (HTTP 500). Try again later.",
        ),
        // Seerr's sign-in check (a wrong key, or an account deleted since the lookup): the
        // matched account is forgotten, so the next call looks it up again.
        (
            "movie-438631",
            403,
            json!({ "status": 403, "error": "You do not have permission to access this endpoint" }),
            502,
            "Seerr refused the plugin's API key. An admin needs to check it in the plugin's settings.",
        ),
        (
            "movie-438631",
            409,
            json!({ "message": "Request for this media already exists." }),
            409,
            "Dune is already requested.",
        ),
    ];
    for (item, seerr_status, seerr_body, status, message) in cases {
        let mock = Mock::given(method("POST"))
            .and(path("/api/v1/request"))
            .respond_with(ResponseTemplate::new(seerr_status).set_body_json(seerr_body))
            .expect(1)
            .mount_as_scoped(&server)
            .await;
        let (got, body) = seerr(
            &s,
            "POST",
            "/search",
            "",
            Some(json!({ "action": "request", "item": item })),
            "viewer",
        )
        .await;
        assert_eq!(
            (got, body["message"].as_str()),
            (status, Some(message)),
            "{item} {seerr_status}"
        );
        drop(mock);
    }
    server.verify().await;
    assert_still_on(&s).await;
}

#[tokio::test]
#[ignore = "needs TRUCKBED_TEST_PLUGINS (dev/truckbed check sets it)"]
async fn seerr_down_or_garbled_is_a_message_not_a_crash() {
    let server = MockServer::start().await;
    // Not set up: every JSON route says so; the page still loads (and shows it).
    let s = setup("seerr", json!({})).await;
    let not_set_up = "The Seerr plugin isn't set up yet: an admin needs to enter Seerr's address and API key in its settings.";
    for route in ["/search", "/requests"] {
        let (status, body) = seerr(&s, "GET", route, "q=dune", None, "viewer").await;
        assert_eq!((status, body["message"].as_str()), (503, Some(not_set_up)));
    }
    let (status, _, _) = seerr_raw(&s, "GET", "/page", "", None, "viewer").await;
    assert_eq!(status, 200);
    let set = |url: String| {
        let mut settings = s.settings.lock().unwrap();
        settings.insert("url".into(), json!(url));
        settings.insert("api_key".into(), json!("test-key"));
    };
    set("seerr:5055".into());
    s.host.reload_settings("seerr").await;
    let (status, body) = seerr(&s, "GET", "/search", "q=dune", None, "viewer").await;
    assert_eq!(
        (status, body["message"].as_str()),
        (503, Some(not_set_up)),
        "an address without http:// or https://"
    );

    // Nothing listening there (a port just freed; wiremock keeps its servers in a pool).
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    set(format!("http://127.0.0.1:{port}"));
    s.host.reload_settings("seerr").await;
    let (status, body) = seerr(&s, "GET", "/search", "q=dune", None, "viewer").await;
    assert_eq!(status, 502);
    assert_eq!(
        body["message"],
        "Couldn't reach Seerr. Try again later; if it keeps happening, an admin should check the Seerr plugin's address."
    );

    // Something that isn't Seerr, and Seerr failing.
    set(server.uri());
    s.host.reload_settings("seerr").await;
    Mock::given(method("GET"))
        .and(path("/api/v1/search"))
        .respond_with(ResponseTemplate::new(200).set_body_string("<html>not Seerr</html>"))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/v1/user"))
        .respond_with(ResponseTemplate::new(503))
        .mount(&server)
        .await;
    let (status, body) = seerr(&s, "GET", "/search", "q=dune", None, "viewer").await;
    assert_eq!(
        (status, body["message"].as_str()),
        (
            502,
            Some("Seerr sent an answer that couldn't be read. Try again later.")
        )
    );
    let (status, body) = seerr(&s, "GET", "/requests", "", None, "viewer").await;
    assert_eq!(
        (status, body["message"].as_str()),
        (
            502,
            Some("Seerr answered with an error (HTTP 503). Try again later.")
        )
    );
    // A failed fetch ends the call: nothing more was asked after the lookup failed.
    let (status, _) = seerr(
        &s,
        "POST",
        "/search",
        "",
        Some(json!({ "action": "request", "item": "movie-438631" })),
        "viewer",
    )
    .await;
    assert_eq!(status, 502);
    let paths: Vec<String> = server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .map(|r| r.url.path().to_owned())
        .collect();
    assert_eq!(
        paths,
        ["/api/v1/search", "/api/v1/user", "/api/v1/user"],
        "{paths:?}"
    );
    // None of that crashed the plugin.
    assert_still_on(&s).await;
}

#[tokio::test]
#[ignore = "needs TRUCKBED_TEST_PLUGINS (dev/truckbed check sets it)"]
async fn seerr_lists_the_callers_own_requests() {
    let server = MockServer::start().await;
    let s = seerr_setup(&server).await;
    mock_seerr_users(&server, "viewer", fixture("seerr-users-viewer.json"), 1).await;
    // Account 2's requests (viewer's), 10 a page; two pages.
    let mut first = fixture("seerr-user-requests.json");
    first["pageInfo"] = json!({ "pages": 2, "pageSize": 10, "results": 12, "page": 1 });
    Mock::given(method("GET"))
        .and(path("/api/v1/user/2/requests"))
        .and(query_param("take", "10"))
        .and(query_param("skip", "0"))
        .respond_with(ResponseTemplate::new(200).set_body_json(first))
        .expect(1)
        .mount(&server)
        .await;
    let mut second = fixture("seerr-user-requests.json");
    second["pageInfo"] = json!({ "pages": 2, "pageSize": 10, "results": 12, "page": 2 });
    Mock::given(method("GET"))
        .and(path("/api/v1/user/2/requests"))
        .and(query_param("take", "10"))
        .and(query_param("skip", "10"))
        .respond_with(ResponseTemplate::new(200).set_body_json(second))
        .expect(1)
        .mount(&server)
        .await;
    // Each title once: the second page finds them in the cache.
    Mock::given(method("GET"))
        .and(path("/api/v1/movie/438631"))
        .and(query_param("language", "de-DE"))
        .respond_with(ResponseTemplate::new(200).set_body_json(fixture("seerr-movie-438631.json")))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/v1/tv/90228"))
        .respond_with(ResponseTemplate::new(200).set_body_json(fixture("seerr-tv-90228.json")))
        .expect(1)
        .mount(&server)
        .await;

    let (status, body) = seerr(&s, "GET", "/requests", "", None, "viewer").await;
    assert_eq!(status, 200, "{body}");
    let requests = json!([
        { "id": 5, "title": "Dune: Prophecy", "year": "2024", "kind": "series",
          "status": "Pending approval", "requestedAt": "2026-12-12T05:55:58.000Z" },
        { "id": 1, "title": "Dune", "year": "2021", "kind": "movie",
          "status": "Pending approval", "requestedAt": "2026-12-12T05:55:37.000Z" },
    ]);
    assert_eq!(
        body,
        json!({ "requests": requests, "page": 1, "nextPage": 2 })
    );
    let (status, body) = seerr(&s, "GET", "/requests", "page=2", None, "viewer").await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(
        body,
        json!({ "requests": requests, "page": 2, "nextPage": null })
    );
    server.verify().await;

    // No Seerr account: an empty list that says why.
    mock_seerr_users(&server, "nobody", no_users(), 1).await;
    let (status, body) = seerr(&s, "GET", "/requests", "", None, "nobody").await;
    assert_eq!(status, 200);
    assert_eq!(body["requests"], json!([]));
    assert!(
        body["message"]
            .as_str()
            .unwrap()
            .starts_with("No Seerr account matches 'nobody'."),
        "{body}"
    );

    // Statuses in words; the first title that fails stops loading the others.
    server.reset().await;
    let mut list = fixture("seerr-user-requests.json");
    let template = list["results"][1].clone();
    let mut results = vec![];
    for (id, request_status, media_status, tmdb) in [
        (11, 2, 5, 438631),
        (12, 2, 4, 438631),
        (13, 2, 3, 438631),
        (14, 2, 2, 438631),
        (15, 3, 1, 438631),
        (16, 5, 5, 438631),
        (17, 4, 2, 438631),
        (18, 1, 2, 1),
        (19, 1, 2, 2),
    ] {
        let mut r = template.clone();
        r["id"] = json!(id);
        r["status"] = json!(request_status);
        r["media"]["status"] = json!(media_status);
        r["media"]["tmdbId"] = json!(tmdb);
        results.push(r);
    }
    list["results"] = json!(results);
    Mock::given(method("GET"))
        .and(path("/api/v1/user/2/requests"))
        .respond_with(ResponseTemplate::new(200).set_body_json(list))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/v1/movie/1"))
        .respond_with(ResponseTemplate::new(500))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/v1/movie/2"))
        .respond_with(ResponseTemplate::new(200).set_body_json(fixture("seerr-movie-438631.json")))
        .expect(0)
        .mount(&server)
        .await;
    let (status, body) = seerr(&s, "GET", "/requests", "", None, "viewer").await;
    assert_eq!(status, 200, "{body}");
    let got: Vec<(&str, Option<&str>)> = body["requests"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| (r["status"].as_str().unwrap(), r["title"].as_str()))
        .collect();
    assert_eq!(
        got,
        [
            ("Available", Some("Dune")),
            ("Partially available", Some("Dune")),
            ("Processing", Some("Dune")),
            ("Approved", Some("Dune")),
            ("Declined", Some("Dune")),
            ("Available", Some("Dune")),
            ("Failed", Some("Dune")),
            ("Pending approval", None),
            ("Pending approval", None),
        ]
    );
    assert_eq!(
        body["message"],
        "Some titles couldn't be loaded. Seerr answered with an error (HTTP 500). Try again later."
    );
    server.verify().await;
    assert_still_on(&s).await;
}

#[tokio::test]
#[ignore = "needs TRUCKBED_TEST_PLUGINS (dev/truckbed check sets it)"]
async fn seerr_page_is_one_document_on_the_bridge() {
    let server = MockServer::start().await;
    let s = seerr_setup(&server).await;
    let (status, content_type, html) = seerr_raw(&s, "GET", "/page", "", None, "viewer").await;
    assert_eq!(status, 200);
    assert_eq!(content_type, "text/html; charset=utf-8");
    assert!(html.starts_with("<!doctype html>"));
    for needed in [
        "bridge.fetch(\"/requests\"",
        "bridge.ready",
        "role=\"status\"",
        ">Show more</button>",
        ">Try again</button>",
        "No requests yet.",
        "var(--text-1)",
    ] {
        assert!(html.contains(needed), "{needed}");
    }
    // Self-contained, and Seerr's text goes in as text.
    for banned in ["innerHTML", "<link", "src=\"http", "@import", "url("] {
        assert!(!html.contains(banned), "{banned}");
    }
    // Serving the page asks nothing of Seerr.
    assert!(server.received_requests().await.unwrap().is_empty());
}

/// Against the throwaway Seerr of `dev/seerr-test` (needs it running, and the network for
/// Seerr's TMDB data, so `dev/truckbed check` skips it by name): `dev/seerr-test up`, then
/// `TRUCKBED_TEST_PLUGINS=... cargo test -p truckbed-plugin-host --test examples -- --ignored seerr_live`.
#[tokio::test]
#[ignore = "needs dev/seerr-test"]
async fn seerr_live() {
    let state = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../dev/state/seerr-test");
    let key = std::fs::read_to_string(state.join("api-key"))
        .expect("dev/seerr-test up writes dev/state/seerr-test/api-key")
        .trim()
        .to_owned();
    let url = "http://127.0.0.1:5155";
    let s = setup("seerr", json!({ "url": url, "api_key": key })).await;

    // Search as `viewer`, and take the first movie nobody asked for yet.
    let (status, body) = seerr(
        &s,
        "GET",
        "/search",
        "q=night%20of%20the%20living%20dead",
        None,
        "viewer",
    )
    .await;
    assert_eq!(status, 200, "{body}");
    let items = body["items"].as_array().unwrap();
    eprintln!("search: {} items", items.len());
    let item = items
        .iter()
        .find(|i| i["id"].as_str().unwrap().starts_with("movie-") && i.get("actions").is_some())
        .expect("a movie that can be requested");
    eprintln!("item: {item}");
    let id = item["id"].as_str().unwrap();
    let tmdb: u64 = id.trim_start_matches("movie-").parse().unwrap();

    // Request it as `viewer`: a plain account without auto-approve.
    let (status, body) = seerr(
        &s,
        "POST",
        "/search",
        "",
        Some(json!({ "action": "request", "item": id })),
        "viewer",
    )
    .await;
    eprintln!("request: {status} {body}");
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["item"]["status"], "Requested");

    // It's the newest of viewer's requests, waiting for approval.
    let (status, body) = seerr(&s, "GET", "/requests", "", None, "viewer").await;
    assert_eq!(status, 200, "{body}");
    eprintln!("requests: {}", body["requests"][0]);
    assert_eq!(body["requests"][0]["title"], item["title"]);
    assert_eq!(body["requests"][0]["status"], "Pending approval");

    // Seerr's own view, with the admin key: pending, filed by viewer, approved by nobody.
    let response = reqwest::Client::new()
        .get(format!("{url}/api/v1/request?take=50&sort=added"))
        .header("x-api-key", &key)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let all: Value = response.json().await.unwrap();
    let filed = all["results"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["media"]["tmdbId"] == tmdb)
        .expect("the request in Seerr");
    eprintln!(
        "admin view: request {} status {} requestedBy {} modifiedBy {}",
        filed["id"], filed["status"], filed["requestedBy"]["username"], filed["modifiedBy"]
    );
    assert_eq!(filed["status"], 1, "pending approval");
    assert_eq!(filed["requestedBy"]["username"], "viewer");
    assert!(filed["modifiedBy"].is_null());
    assert_still_on(&s).await;
}
