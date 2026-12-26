//! Fixing a wrong match over the API: searching for the entry a title really is, picking it,
//! and giving the title back to automatic matching. TMDB is faked; what the metadata service
//! does with a match is tested where it lives (`crates/metadata/src/matching/tests.rs`).

use std::time::{Duration, Instant};

use axum::http::{Method, StatusCode};
use serde_json::{Value, json};
use truckbed_core::model::{ItemKind, LibraryKind};
use truckbed_db::{items, libraries, sqlx};
use wiremock::matchers::{path, query_param, query_param_is_missing};
use wiremock::{Mock, MockServer, ResponseTemplate};

use crate::access::{changes, everything};
use crate::common::{
    Harness, HarnessBuilder, Resp, TMDB_KEY, open_events, read_until, role, user, wait_for,
};

/// A server with TMDB behind it, and one library that a scan has been through.
struct World {
    h: Harness,
    tmdb: MockServer,
    admin: String,
    library: i64,
    /// The library's one movie or series.
    title: i64,
}

fn ok(body: Value) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_json(body)
}

/// TMDB answers `at` like this from now on, whatever it said before.
async fn instead(tmdb: &MockServer, at: &str, answer: ResponseTemplate) {
    Mock::given(path(at))
        .respond_with(answer)
        .with_priority(1)
        .mount(tmdb)
        .await;
}

async fn answers(tmdb: &MockServer, at: &str, body: Value) {
    Mock::given(path(at))
        .respond_with(ok(body))
        .mount(tmdb)
        .await;
}

async fn world(kind: LibraryKind, files: &[&str], tmdb: MockServer, h: HarnessBuilder) -> World {
    let h = h.tmdb(&tmdb).build().await;
    let admin = h.admin().await;
    for file in files {
        let file = h.media.path().join(file);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, b"not a video").unwrap();
    }
    let folder = [h.media.path().to_string_lossy().into_owned()];
    let library = libraries::create(&h.state.db, "L", kind, &folder)
        .await
        .unwrap();
    let report = h.state.library.scan(library, false).await.unwrap();
    assert_eq!(report.failed, 0);
    let top = match kind {
        LibraryKind::Movies => ItemKind::Movie,
        LibraryKind::Shows => ItemKind::Series,
    };
    let titles = items::list_by_kind(&h.state.db, library, top)
        .await
        .unwrap();
    assert_eq!(titles.len(), 1);
    World {
        title: titles[0].id,
        h,
        tmdb,
        admin,
        library,
    }
}

/// The search for "Heat" finds the wrong film (1), which has a poster; 2 is the right one,
/// and 3 another.
async fn films() -> MockServer {
    let tmdb = MockServer::start().await;
    let hits = json!({"results": [
        {"id": 1, "title": "Heat", "original_title": "Falsch", "release_date": "1995-05-01",
         "overview": "Wrong.", "poster_path": "/wrong.png", "popularity": 1.0},
        {"id": 2, "title": "Right Heat", "original_title": "Right Heat", "release_date": "",
         "overview": "", "poster_path": null, "popularity": 0.5},
    ]});
    Mock::given(path("/3/search/movie"))
        .and(query_param("query", "Heat"))
        .respond_with(ok(hits))
        .mount(&tmdb)
        .await;
    Mock::given(path("/3/search/movie"))
        .respond_with(ok(json!({"results": []})))
        .with_priority(9)
        .mount(&tmdb)
        .await;
    let wrong = json!({
        "id": 1, "title": "Wrong Heat", "overview": "Wrong.", "tagline": "Wrong, too.",
        "release_date": "1995-05-01", "imdb_id": "tt0000001", "poster_path": "/wrong.png",
    });
    answers(&tmdb, "/3/movie/1", wrong).await;
    let right = json!({
        "id": 2, "title": "Right Heat", "overview": "Right.", "release_date": "1995-12-15",
        "imdb_id": "tt0000002", "poster_path": "/right.png",
    });
    answers(&tmdb, "/3/movie/2", right).await;
    let other = json!({
        "id": 3, "title": "Other Heat", "overview": "Other.", "release_date": "2013-06-28",
        "imdb_id": "tt0000003", "poster_path": "/other.png",
    });
    answers(&tmdb, "/3/movie/3", other).await;
    for name in ["wrong", "right", "other"] {
        let mut png = Vec::new();
        image::RgbImage::new(4, 6)
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        let picture = ResponseTemplate::new(200).set_body_bytes(png);
        Mock::given(path(format!("/img/w780/{name}.png")))
            .respond_with(picture)
            .mount(&tmdb)
            .await;
    }
    tmdb
}

/// A movie library with Heat, matched with the wrong film.
async fn heat() -> World {
    heat_with(Harness::builder()).await
}

async fn heat_with(builder: HarnessBuilder) -> World {
    let files = ["Heat (1995)/Heat.mkv"];
    let w = world(LibraryKind::Movies, &files, films().await, builder).await;
    let shown = w.detail(&w.admin).await;
    assert_eq!(shown["title"], "Wrong Heat");
    w
}

impl World {
    fn uri(&self, rest: &str) -> String {
        format!("/api/v1/items/{}{rest}", self.title)
    }

    async fn detail(&self, token: &str) -> Value {
        self.h.get(&self.uri(""), Some(token)).await.json_ok()
    }

    async fn search(&self, query: &str) -> Value {
        let uri = self.uri(&format!("/match/candidates{query}"));
        self.h.get(&uri, Some(&self.admin)).await.json_ok()
    }

    async fn pick(&self, id: &str) -> Resp {
        let body = json!({"provider": "tmdb", "id": id});
        self.h
            .put(&self.uri("/match"), Some(&self.admin), body)
            .await
    }

    /// Waits until nothing in the library is left to be refreshed, artwork colors included.
    async fn settled(&self) {
        wait_for("what follows a pick", Duration::from_secs(20), async || {
            let db = &self.h.state.db;
            let waiting = items::needing_metadata(db, self.library).await.unwrap();
            let colorless = truckbed_db::images::images_without_color(db, 1)
                .await
                .unwrap();
            match (waiting.len(), colorless.len()) {
                (0, 0) => Ok(()),
                (n, _) => Err(format!("{n} items wait")),
            }
        })
        .await;
    }
}

/// The search starts from the name on disk, not from the wrong entry's, and says what it
/// looked for. Each result has what someone needs to tell it from the others.
#[tokio::test]
async fn candidates_start_from_the_name_on_disk() {
    let w = heat().await;
    let found = w.search("").await;
    let poster = format!("{}/img/w185/wrong.png", w.tmdb.uri());
    assert_eq!(
        found,
        json!({
            "query": "Heat", "year": 1995, "nfoTitle": null,
            "candidates": [
                {"provider": "tmdb", "id": "1", "title": "Heat", "originalTitle": "Falsch",
                 "year": 1995, "overview": "Wrong.", "posterUrl": poster, "current": true},
                {"provider": "tmdb", "id": "2", "title": "Right Heat", "originalTitle": null,
                 "year": null, "overview": null, "posterUrl": null, "current": false},
            ],
        })
    );
    // A blank text is none.
    assert_eq!(w.search("?q=%20&year=2001").await, found);

    let nfo = w.h.media.path().join("Heat (1995)/movie.nfo");
    let texts = "<title>From the file</title>";
    std::fs::write(&nfo, format!("<movie>{texts}</movie>")).unwrap();
    assert_eq!(w.search("").await["nfoTitle"], "From the file");
    std::fs::write(&nfo, format!("<movie>{texts}<tmdbid>2</tmdbid></movie>")).unwrap();
    assert_eq!(w.search("").await["nfoTitle"], Value::Null);
}

/// By any text, with or without a year, and by an id as a folder name carries one.
#[tokio::test]
async fn candidates_by_text_by_year_and_by_id() {
    let w = heat().await;
    let hit = |id: i64| json!({"id": id, "title": format!("Film {id}"), "popularity": 1.0});
    let search = |text: &str| {
        Mock::given(path("/3/search/movie"))
            .and(query_param("query", text))
            .and(query_param("include_adult", "false"))
            .and(query_param("language", "en-US"))
    };
    let of = |ids: std::ops::Range<i64>| json!({"results": ids.map(hit).collect::<Vec<_>>()});
    search("Blade Runner 2049")
        .and(query_param_is_missing("year"))
        .respond_with(ok(of(10..11)))
        .mount(&w.tmdb)
        .await;
    search("Dune")
        .and(query_param("year", "2021"))
        .respond_with(ok(of(20..21)))
        .mount(&w.tmdb)
        .await;
    search("Dune")
        .and(query_param_is_missing("year"))
        .respond_with(ok(of(21..60)))
        .mount(&w.tmdb)
        .await;
    let found = json!({"movie_results": [{"id": 3, "title": "Other Heat"}], "tv_results": []});
    Mock::given(path("/3/find/tt0000003"))
        .and(query_param("external_source", "imdb_id"))
        .respond_with(ok(found))
        .mount(&w.tmdb)
        .await;
    let ids = async |query: &str| -> Vec<String> {
        let found = w.search(query).await;
        let candidates = found["candidates"].as_array().unwrap().iter();
        candidates
            .map(|c| c["id"].as_str().unwrap().to_owned())
            .collect()
    };
    assert_eq!(ids("?q=Blade%20Runner%202049").await, ["10"]);
    assert_eq!(ids("?q=Dune&year=2021").await, ["20"]);
    // None of that year: those of any.
    assert_eq!(ids("?q=Dune&year=1950").await.len(), 20);
    assert_eq!(ids("?q=Nothing%20like%20it").await, Vec::<String>::new());

    for id in ["tmdbid-3", "%5Btmdbid-3%5D", "imdb-tt0000003", "tmdb:3"] {
        let found = w.search(&format!("?q={id}&year=1950")).await;
        let candidates = found["candidates"].as_array().unwrap();
        assert_eq!(candidates.len(), 1, "{id}: {found}");
        assert_eq!(candidates[0]["id"], "3", "{id}");
        assert_eq!(candidates[0]["title"], "Other Heat");
        assert_eq!(candidates[0]["year"], 2013);
        assert_eq!(found["year"], Value::Null, "an id needs no year");
    }
    assert_eq!(ids("?q=tmdbid-404").await, Vec::<String>::new());
    assert_eq!(ids("?q=imdbid-tt404").await, Vec::<String>::new());
    // Nothing was picked by looking.
    assert_eq!(w.detail(&w.admin).await["title"], "Wrong Heat");
}

/// A pick is answered with the title as it is from then on; its poster follows. Taking it
/// back is answered the same way.
#[tokio::test]
async fn a_pick_answers_the_title_it_became() {
    let w = heat().await;
    assert_eq!(w.detail(&w.admin).await["matchSource"], "search");
    let picked = w.pick("2").await.json_ok();
    assert_eq!(picked["id"], w.title);
    assert_eq!(picked["title"], "Right Heat");
    assert_eq!(picked["overview"], "Right.");
    assert_eq!(picked["tagline"], Value::Null, "the wrong film's");
    assert_eq!(picked["year"], 1995);
    assert_eq!(picked["matchSource"], "hand");
    assert_eq!(
        picked["externalIds"],
        json!([
            {"provider": "imdb", "value": "tt0000002"},
            {"provider": "tmdb", "value": "2"},
        ])
    );
    assert_eq!(picked["images"], json!([]), "the wrong poster is gone");
    w.settled().await;
    let now = w.detail(&w.admin).await;
    assert_eq!(now["images"][0]["kind"], "poster");
    let poster = w.uri("/images/poster");
    let poster = w.h.get(&poster, Some(&w.admin)).await;
    assert_eq!(poster.status, StatusCode::OK);
    let found = w.search("").await;
    assert_eq!(found["candidates"][0]["current"], false);
    assert_eq!(found["candidates"][1]["current"], true);

    // It outlives a full refresh.
    w.h.state.library.scan(w.library, true).await.unwrap();
    assert_eq!(w.detail(&w.admin).await["matchSource"], "hand");

    for _ in 0..2 {
        let back = w.h.delete(&w.uri("/match"), Some(&w.admin)).await.json_ok();
        assert_eq!(back["title"], "Wrong Heat");
        assert_eq!(back["matchSource"], "search");
        w.settled().await;
    }
}

/// Every refusal has its code and a message in words, names neither the key nor the
/// provider's address, and changes nothing. The same request goes through once what was
/// wrong isn't.
#[tokio::test]
async fn every_refusal_leaves_the_title_as_it_was() {
    let w = heat_with(Harness::builder().match_limit(Duration::from_secs(3))).await;
    let (h, admin) = (&w.h, w.admin.as_str());
    let manager = json!({"name": "Librarian", "permissions": ["manage_libraries"]});
    let manager = role(h, admin, manager).await;
    let (_, librarian) = user(h, admin, "librarian", json!({"roleId": manager})).await;
    let (_, viewer) = user(h, admin, "viewer", json!({})).await;
    let seen = h.get(&w.uri(""), Some(&viewer)).await;
    assert_eq!(seen.status, StatusCode::OK, "the viewer sees the title");
    let before = everything(h).await;

    let entry = |id: &str| json!({"provider": "tmdb", "id": id});
    let candidates = w.uri("/match/candidates");
    let matched = w.uri("/match");
    let all = [
        (Method::GET, candidates.as_str(), None),
        (Method::PUT, &matched, Some(entry("3"))),
        (Method::DELETE, &matched, None),
    ];
    let refused = |r: Resp, status: StatusCode, code: &str, what: &str| {
        let body = r.json_at(status);
        assert_eq!(body["code"], code, "{what}");
        let message = body["message"].as_str().unwrap();
        for secret in [TMDB_KEY, &w.tmdb.uri(), "127.0.0.1"] {
            assert!(!message.contains(secret), "{what}: {message}");
        }
        (r.headers.get("retry-after").cloned(), message.to_owned())
    };
    let unchanged = async |what: &str| {
        let left = changes(&before, &everything(h).await);
        assert_eq!(left, Vec::<String>::new(), "{what} changed something");
    };

    for (method, uri, body) in &all {
        let what = format!("{method} {uri}");
        let send = async |token| h.send(method.clone(), uri, token, body.clone(), &[]).await;
        let r = send(None).await;
        refused(r, StatusCode::UNAUTHORIZED, "unauthorized", &what);
        let r = send(Some(&viewer)).await;
        refused(r, StatusCode::FORBIDDEN, "forbidden", &what);
    }
    unchanged("a caller who may not").await;

    // Missing from disk, the title is hidden from everyone. (Who manages libraries sees all of
    // them; an account that doesn't see this one is refused as above, see `access.rs`.)
    let missing = async |since: Option<i64>| {
        sqlx::query("UPDATE items SET missing_since = ? WHERE id = ?")
            .bind(since)
            .bind(w.title)
            .execute(h.state.db.pool())
            .await
            .unwrap();
    };
    missing(Some(5)).await;
    for (method, uri, body) in &all {
        let r = h
            .send(method.clone(), uri, Some(&librarian), body.clone(), &[])
            .await;
        let what = format!("{method} {uri} of a missing title");
        refused(r, StatusCode::NOT_FOUND, "not_found", &what);
    }
    missing(None).await;
    unchanged("a missing title").await;
    let back = h.get(&candidates, Some(&librarian)).await;
    assert_eq!(back.status, StatusCode::OK, "the permission is enough");

    // Whoever asks, these can't be meant.
    let long = "x".repeat(201);
    for query in [&format!("q={long}"), "q=Heat&year=999", "year=10000"] {
        let r = h.get(&format!("{candidates}?{query}"), Some(admin)).await;
        refused(r, StatusCode::BAD_REQUEST, "bad_request", query);
    }
    for (provider, id) in [
        ("tvdb", "2"),
        ("tmdb", ""),
        ("tmdb", "tt0000002"),
        ("tmdb", "-2"),
        ("tmdb", "../2"),
        ("tmdb", "99999999999999999999"),
    ] {
        let body = json!({"provider": provider, "id": id});
        let r = h.put(&matched, Some(admin), body).await;
        let what = format!("{provider} {id}");
        refused(r, StatusCode::BAD_REQUEST, "bad_request", &what);
    }
    unchanged("a request nobody can mean").await;

    let r = w.pick("404").await;
    let what = "an entry that is gone";
    refused(r, StatusCode::UNPROCESSABLE_ENTITY, "entry_not_found", what);
    unchanged(what).await;

    // What the provider does wrong. With a pick, taking it back asks the provider too.
    w.pick("2").await.json_ok();
    w.settled().await;
    let before = everything(h).await;
    for (answer, status, code) in [
        (401, StatusCode::BAD_GATEWAY, "provider_key_refused"),
        (500, StatusCode::SERVICE_UNAVAILABLE, "provider_unavailable"),
    ] {
        w.tmdb.reset().await;
        Mock::given(wiremock::matchers::any())
            .respond_with(ResponseTemplate::new(answer))
            .mount(&w.tmdb)
            .await;
        for (method, uri, body) in &all {
            let what = format!("{answer} at {method} {uri}");
            let r = h
                .send(method.clone(), uri, Some(admin), body.clone(), &[])
                .await;
            let (retry, _) = refused(r, status, code, &what);
            assert_eq!(retry.is_some(), answer == 500, "{what}");
            let left = changes(&before, &everything(h).await);
            assert_eq!(left, Vec::<String>::new(), "{what}");
        }
    }

    // The title is being refreshed for longer than anyone waits.
    let slow = ok(json!({"id": 2, "title": "Late"})).set_delay(Duration::from_secs(60));
    instead(&w.tmdb, "/3/movie/2", slow).await;
    let asked = w.tmdb.received_requests().await.unwrap().len();
    let refresh = h.post(&w.uri("/refresh"), Some(admin), json!({})).await;
    assert_eq!(refresh.status, StatusCode::ACCEPTED);
    wait_for("the refresh", Duration::from_secs(10), async || {
        let now = w.tmdb.received_requests().await.unwrap().len();
        if now > asked {
            Ok(())
        } else {
            Err("not asked".into())
        }
    })
    .await;
    let started = Instant::now();
    let r = w.pick("3").await;
    let (retry, _) = refused(
        r,
        StatusCode::SERVICE_UNAVAILABLE,
        "unavailable",
        "a busy title",
    );
    assert!(retry.is_some());
    assert!(started.elapsed() < Duration::from_secs(30));
    assert_eq!(w.detail(admin).await["title"], "Right Heat");
}

/// Without the built-in provider there is nothing to search or pick from; a pick from before
/// can still be taken back.
#[tokio::test]
async fn with_the_provider_off_a_pick_can_only_be_taken_back() {
    let h = Harness::new().await;
    let admin = h.admin().await;
    let (_, title) = crate::common::movie(&h, "Heat").await;
    let uri = format!("/api/v1/items/{title}/match");
    let picked = async || {
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM item_picks")
            .fetch_one(h.state.db.pool())
            .await
            .unwrap()
    };
    sqlx::query("INSERT INTO item_picks (item_id, provider, value) VALUES (?, 'tmdb', '1')")
        .bind(title)
        .execute(h.state.db.pool())
        .await
        .unwrap();
    let search = h.get(&format!("{uri}/candidates"), Some(&admin)).await;
    let pick = json!({"provider": "tmdb", "id": "2"});
    let pick = h.put(&uri, Some(&admin), pick).await;
    for r in [search, pick] {
        assert_eq!(r.json_at(StatusCode::CONFLICT)["code"], "metadata_off");
    }
    assert_eq!(picked().await, 1);
    let back = h.delete(&uri, Some(&admin)).await.json_ok();
    assert_eq!(back["matchSource"], Value::Null);
    assert_eq!(picked().await, 0);
}

/// Seasons and episodes follow their series: they are refused like any item of a kind that a
/// route isn't for, and say nothing about a match.
#[tokio::test]
async fn seasons_and_episodes_have_no_match_of_their_own() {
    let tmdb = MockServer::start().await;
    for (id, title) in [(1, "Wrong Show"), (2, "Right Show")] {
        let details = json!({"id": id, "name": title, "external_ids": {"tvdb_id": 1000 + id}});
        answers(&tmdb, &format!("/3/tv/{id}"), details).await;
        let season = json!({"episodes": [{"episode_number": 1, "name": format!("{title} One")}]});
        answers(&tmdb, &format!("/3/tv/{id}/season/1"), season).await;
    }
    let hits = json!({"results": [{"id": 1, "name": "Show", "popularity": 1.0}]});
    answers(&tmdb, "/3/search/tv", hits).await;
    let found = json!({"movie_results": [], "tv_results": [{"id": 2, "name": "Right Show"}]});
    Mock::given(path("/3/find/1002"))
        .and(query_param("external_source", "tvdb_id"))
        .respond_with(ok(found))
        .mount(&tmdb)
        .await;
    let files = ["Show/Show S01E01 - Pilot.mkv"];
    let w = world(LibraryKind::Shows, &files, tmdb, Harness::builder()).await;
    let (h, admin) = (&w.h, Some(w.admin.as_str()));
    let of_kind = async |kind| {
        let all = items::list_by_kind(&h.state.db, w.library, kind)
            .await
            .unwrap();
        all[0].id
    };
    let (season, episode) = (
        of_kind(ItemKind::Season).await,
        of_kind(ItemKind::Episode).await,
    );
    for id in [season, episode] {
        let uri = format!("/api/v1/items/{id}");
        let pick = json!({"provider": "tmdb", "id": "2"});
        for r in [
            h.get(&format!("{uri}/match/candidates"), admin).await,
            h.put(&format!("{uri}/match"), admin, pick).await,
            h.delete(&format!("{uri}/match"), admin).await,
        ] {
            assert_eq!(r.json_at(StatusCode::BAD_REQUEST)["code"], "bad_request");
        }
        let detail = h.get(&uri, admin).await.json_ok();
        assert!(detail.get("matchSource").is_none(), "{detail}");
    }

    let found = w.search("?q=tvdb-1002").await;
    assert_eq!(found["candidates"][0]["title"], "Right Show");
    assert_eq!(w.pick("2").await.json_ok()["title"], "Right Show");
    w.settled().await;
    let episode = format!("/api/v1/items/{episode}");
    let episode = h.get(&episode, admin).await.json_ok();
    assert_eq!(episode["title"], "Right Show One");
    assert_eq!(episode["parents"][1]["title"], "Right Show");
}

/// Where a match came from is for who manages libraries, whether their role shows file
/// details or not.
#[tokio::test]
async fn only_who_manages_libraries_sees_where_a_match_came_from() {
    let w = heat().await;
    let (h, admin) = (&w.h, w.admin.as_str());
    for (name, manages, details) in [
        ("manager", true, true),
        ("discreet", true, false),
        ("viewer", false, true),
    ] {
        let permissions: &[&str] = if manages { &["manage_libraries"] } else { &[] };
        let body = json!({"name": name, "permissions": permissions, "fileDetails": details});
        let role = role(h, admin, body).await;
        let (_, token) = user(h, admin, name, json!({"roleId": role})).await;
        let detail = w.detail(&token).await;
        assert_eq!(detail["title"], "Wrong Heat");
        let expected = manages.then(|| json!("search"));
        assert_eq!(detail.get("matchSource"), expected.as_ref(), "{name}");
    }
}

/// The event stream says when a pick is stored and when what follows it is there, to who
/// manages libraries.
#[tokio::test]
async fn a_pick_publishes_the_title_and_then_what_follows() {
    let w = heat().await;
    let (_, viewer) = user(&w.h, &w.admin, "viewer", json!({})).await;
    let mut managers = open_events(&w.h, &w.admin, "").await;
    let mut viewers = open_events(&w.h, &viewer, "").await;
    w.pick("2").await.json_ok();
    let about = |seen: &[(String, Value)]| -> Vec<String> {
        seen.iter()
            .filter(|(_, data)| data["itemId"] == w.title)
            .map(|(_, data)| data["type"].as_str().unwrap().to_owned())
            .collect()
    };
    let seen = read_until(&mut managers, |seen| about(seen).len() == 2).await;
    assert_eq!(about(&seen), ["item_updated", "metadata_refreshed"]);
    // A later event that everyone gets: nothing about the title came before it.
    w.h.state
        .bus
        .publish(truckbed_core::events::Event::AppearanceChanged);
    let last = |seen: &[(String, Value)]| {
        seen.last()
            .is_some_and(|(_, data)| data["type"] == "appearance_changed")
    };
    let seen = read_until(&mut viewers, last).await;
    assert_eq!(about(&seen), Vec::<String>::new());
}

/// Two people pick different entries for one title at once: it ends as the one picked last,
/// whole and with that one's artwork, also when the provider is slower to answer the first.
#[tokio::test]
async fn two_picks_at_once_leave_one_of_them_whole() {
    let w = heat().await;
    let slow = json!({
        "id": 2, "title": "Right Heat", "overview": "Right.", "tagline": "Slow.",
        "imdb_id": "tt0000002", "poster_path": "/right.png",
    });
    let slow = ok(slow).set_delay(Duration::from_millis(500));
    instead(&w.tmdb, "/3/movie/2", slow).await;
    let second = async {
        // The first has the title's turn, and waits for the provider.
        wait_for("the first pick", Duration::from_secs(10), async || {
            let requests = w.tmdb.received_requests().await.unwrap();
            match requests.iter().any(|r| r.url.path() == "/3/movie/2") {
                true => Ok(()),
                false => Err("its entry wasn't asked for".into()),
            }
        })
        .await;
        w.pick("3").await
    };
    let (first, second) = tokio::join!(w.pick("2"), second);
    assert_eq!(first.json_ok()["title"], "Right Heat");
    assert_eq!(second.json_ok()["title"], "Other Heat");
    w.settled().await;
    let now = w.detail(&w.admin).await;
    assert_eq!(now["title"], "Other Heat");
    assert_eq!(now["overview"], "Other.");
    assert_eq!(now["tagline"], Value::Null);
    let ids = json!([
        {"provider": "imdb", "value": "tt0000003"},
        {"provider": "tmdb", "value": "3"},
    ]);
    assert_eq!(now["externalIds"], ids);
    assert_eq!(now["matchSource"], "hand");
    let pick: String = sqlx::query_scalar("SELECT value FROM item_picks WHERE item_id = ?")
        .bind(w.title)
        .fetch_one(w.h.state.db.pool())
        .await
        .unwrap();
    assert_eq!(pick, "3");
    let requests = w.tmdb.received_requests().await.unwrap();
    let posters: Vec<&str> = requests
        .iter()
        .map(|r| r.url.path())
        .filter(|p| p.starts_with("/img/"))
        .collect();
    assert_eq!(posters.last(), Some(&"/img/w780/other.png"), "{posters:?}");
}
