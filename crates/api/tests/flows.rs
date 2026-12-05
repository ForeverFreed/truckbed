//! End-to-end API flows against an in-memory database and a temp library folder.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::http::{Method, Request, StatusCode, header};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tower::ServiceExt;
use truckbed_api::{AppState, AppStateInner, AuthConfig};
use truckbed_auth::LoginLimiter;
use truckbed_db::{Db, sqlx};
use truckbed_events::EventBus;
use truckbed_library::{LibraryManager, NoMetadata, ScanOptions};

const SETUP_TOKEN: &str = "test-setup-token";

struct Harness {
    app: Router,
    state: AppState,
    media: tempfile::TempDir,
    _cache: tempfile::TempDir,
}

async fn harness() -> Harness {
    harness_with("/nonexistent/ffprobe").await
}

async fn harness_with(ffprobe: &str) -> Harness {
    harness_full(ffprobe, None).await
}

async fn harness_full(
    ffprobe: &str,
    settings: Option<truckbed_api::state::SettingsAdmin>,
) -> Harness {
    let db = Db::in_memory().await.unwrap();
    let bus = EventBus::default();
    let manager = LibraryManager::start(
        db.clone(),
        bus.clone(),
        ScanOptions {
            ffprobe_path: ffprobe.into(),
            extract_keyframes: false,
            ..Default::default()
        },
        Arc::new(NoMetadata),
    );
    let cache = tempfile::tempdir().unwrap();
    let state = AppState(Arc::new(AppStateInner {
        server_name: "Test".into(),
        db,
        bus,
        library: manager,
        watcher: None,
        auth: AuthConfig {
            session_ttl: Duration::from_secs(3600),
            secure_cookies: false,
        },
        limiter: LoginLimiter::new(3, Duration::from_secs(60)),
        setup_token: Mutex::new(Some(SETUP_TOKEN.into())),
        setup_token_file: None,
        image_cache: cache.path().to_path_buf(),
        subtitle_cache: cache.path().join("subtitles"),
        transcoder: truckbed_transcode::TranscodeManager::start(
            truckbed_transcode::TranscodeConfig {
                work_dir: cache.path().join("transcodes"),
                ..Default::default()
            },
            Arc::new(truckbed_transcode::Software {
                preset: "ultrafast".into(),
            }),
        )
        .unwrap(),
        max_transcode_height: None,
        hardware: Default::default(),
        settings,
        lifecycle: Default::default(),
        logs: Default::default(),
        startup_problems: vec![],
        accounts: Default::default(),
        plugins: None,
        stream_tokens: Default::default(),
    }));
    Harness {
        app: truckbed_api::router(state.clone()),
        state,
        media: tempfile::tempdir().unwrap(),
        _cache: cache,
    }
}

struct Resp {
    status: StatusCode,
    headers: axum::http::HeaderMap,
    body: Vec<u8>,
}

impl Resp {
    fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap_or(Value::Null)
    }
}

impl Harness {
    async fn send(
        &self,
        method: Method,
        uri: &str,
        auth: Option<&str>,
        body: Option<Value>,
        extra: &[(&str, &str)],
    ) -> Resp {
        let mut req = Request::builder().method(method).uri(uri);
        if let Some(token) = auth {
            req = req.header(header::AUTHORIZATION, format!("Bearer {token}"));
        }
        for (k, v) in extra {
            req = req.header(*k, *v);
        }
        let req = match body {
            Some(b) => req
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(b.to_string()))
                .unwrap(),
            None => req.body(Body::empty()).unwrap(),
        };
        let response = self.app.clone().oneshot(req).await.unwrap();
        let status = response.status();
        let headers = response.headers().clone();
        let body = response
            .into_body()
            .collect()
            .await
            .unwrap()
            .to_bytes()
            .to_vec();
        Resp {
            status,
            headers,
            body,
        }
    }

    async fn get(&self, uri: &str, auth: Option<&str>) -> Resp {
        self.send(Method::GET, uri, auth, None, &[]).await
    }

    async fn post(&self, uri: &str, auth: Option<&str>, body: Value) -> Resp {
        self.send(Method::POST, uri, auth, Some(body), &[]).await
    }

    async fn put(&self, uri: &str, auth: Option<&str>, body: Value) -> Resp {
        self.send(Method::PUT, uri, auth, Some(body), &[]).await
    }

    /// Runs setup and returns the admin's token.
    async fn admin(&self) -> String {
        let r = self
            .post(
                "/api/v1/setup",
                None,
                json!({"setupToken": SETUP_TOKEN, "username": "admin", "password": "correct horse battery"}),
            )
            .await;
        assert_eq!(r.status, StatusCode::CREATED, "{:?}", r.json());
        r.json()["token"].as_str().unwrap().to_owned()
    }

    async fn login(&self, username: &str, password: &str) -> Resp {
        self.post(
            "/api/v1/auth/login",
            None,
            json!({"username": username, "password": password}),
        )
        .await
    }
}

#[tokio::test]
async fn series_next_episode_and_user_track_preferences() {
    let h = harness().await;
    let admin = h.admin().await;
    let db = h.state.db.pool();
    let library: i64 = sqlx::query_scalar("INSERT INTO libraries (name, kind, created_at, updated_at) VALUES ('Shows', 'shows', 0, 0) RETURNING id")
        .fetch_one(db).await.unwrap();
    async fn item(
        db: &sqlx::SqlitePool,
        lib: i64,
        parent: Option<i64>,
        kind: &str,
        name: &str,
        index: Option<i64>,
    ) -> i64 {
        sqlx::query_scalar("INSERT INTO items (library_id, parent_id, kind, identity, title, sort_title, index_number, created_at, updated_at) VALUES (?, ?, ?, ?, ?, ?, ?, 0, 0) RETURNING id")
            .bind(lib).bind(parent).bind(kind).bind(name).bind(name).bind(name).bind(index).fetch_one(db).await.unwrap()
    }
    let series = item(db, library, None, "series", "Show", None).await;
    let s1 = item(db, library, Some(series), "season", "One", Some(1)).await;
    let s2 = item(db, library, Some(series), "season", "Two", Some(2)).await;
    let e1 = item(db, library, Some(s1), "episode", "Episode one", Some(1)).await;
    let e2 = item(db, library, Some(s2), "episode", "Episode two", Some(1)).await;
    for (id, path) in [(e1, "/one.mkv"), (e2, "/two.mkv")] {
        sqlx::query("INSERT INTO media_files (item_id, path, size, mtime_ms, created_at, updated_at) VALUES (?, ?, 1, 0, 0, 0)")
            .bind(id).bind(path).execute(db).await.unwrap();
    }
    sqlx::query("UPDATE items SET overview = 'It begins.' WHERE id = ?")
        .bind(e1)
        .execute(db)
        .await
        .unwrap();
    let episodes = h
        .get(&format!("/api/v1/items/{s1}/children"), Some(&admin))
        .await;
    assert_eq!(episodes.status, StatusCode::OK);
    assert_eq!(episodes.json()[0]["overview"], "It begins.");
    let next = |id| format!("/api/v1/items/{id}/next-episode");
    assert_eq!(
        h.get(&next(series), Some(&admin)).await.json()["episode"]["id"],
        e1
    );
    assert_eq!(
        h.get(&next(e1), Some(&admin)).await.json()["episode"]["id"],
        e2,
        "crosses seasons"
    );
    assert_eq!(
        h.get(&next(e2), Some(&admin)).await.json()["episode"],
        Value::Null
    );
    h.send(
        Method::POST,
        &format!("/api/v1/items/{e1}/played"),
        Some(&admin),
        None,
        &[],
    )
    .await;
    assert_eq!(
        h.get(&next(series), Some(&admin)).await.json()["episode"]["id"],
        e2
    );

    let tracks = |id| format!("/api/v1/items/{id}/track-preferences");
    assert_eq!(
        h.get(&tracks(e1), Some(&admin)).await.json()["preferences"],
        Value::Null
    );
    let choice =
        json!({"audio": {"language": "eng", "title": null, "channels": 2}, "subtitle": null});
    assert_eq!(
        h.put(&tracks(e1), Some(&admin), choice.clone())
            .await
            .status,
        StatusCode::OK
    );
    assert_eq!(
        h.get(&tracks(e2), Some(&admin)).await.json()["preferences"],
        choice
    );

    let created = h
        .post(
            "/api/v1/users",
            Some(&admin),
            json!({"username":"other", "password":"other password 1", "allLibraries":true}),
        )
        .await;
    assert_eq!(created.status, StatusCode::CREATED);
    let other = h.login("other", "other password 1").await.json()["token"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(
        h.get(&tracks(e2), Some(&other)).await.json()["preferences"],
        Value::Null
    );
    assert_eq!(
        h.get(&next(series), Some(&other)).await.json()["episode"]["id"],
        e1
    );
}

#[tokio::test]
async fn chapter_and_commentary_metadata_reaches_playback_and_item_detail() {
    use truckbed_core::model::StreamKind;
    use truckbed_db::items::{self, Chapter, MediaStream, ProbeResult};
    let h = harness().await;
    let admin = h.admin().await;
    let db = h.state.db.pool();
    let lib: i64 = sqlx::query_scalar("INSERT INTO libraries (name, kind, created_at, updated_at) VALUES ('Movies', 'movies', 0, 0) RETURNING id").fetch_one(db).await.unwrap();
    let item: i64 = sqlx::query_scalar("INSERT INTO items (library_id, kind, identity, title, sort_title, created_at, updated_at) VALUES (?, 'movie', 'chapter-test', 'Movie', 'movie', 0, 0) RETURNING id").bind(lib).fetch_one(db).await.unwrap();
    let file: i64 = sqlx::query_scalar("INSERT INTO media_files (item_id, path, size, mtime_ms, created_at, updated_at) VALUES (?, '/chapter.mp4', 1, 0, 0, 0) RETURNING id").bind(item).fetch_one(db).await.unwrap();
    items::set_probe(
        &h.state.db,
        file,
        &ProbeResult {
            container: Some("mov,mp4,m4a,3gp,3g2,mj2".into()),
            duration_ms: Some(10000),
            streams: vec![
                MediaStream {
                    index: 0,
                    kind: Some(StreamKind::Video),
                    codec: Some("h264".into()),
                    ..Default::default()
                },
                MediaStream {
                    index: 1,
                    kind: Some(StreamKind::Audio),
                    codec: Some("aac".into()),
                    is_commentary: true,
                    ..Default::default()
                },
                MediaStream {
                    index: 2,
                    kind: Some(StreamKind::Subtitle),
                    codec: Some("subrip".into()),
                    language: Some("eng".into()),
                    is_forced: true,
                    is_hearing_impaired: true,
                    is_commentary: true,
                    ..Default::default()
                },
            ],
            chapters: vec![Chapter {
                start_ms: 1000,
                end_ms: 5000,
                title: Some("Opening".into()),
            }],
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let detail = h
        .get(&format!("/api/v1/items/{item}"), Some(&admin))
        .await
        .json();
    assert_eq!(detail["files"][0]["streams"][1]["isCommentary"], true);
    let expected = json!([{"startMs": 1000, "endMs": 5000, "title": "Opening"}]);
    assert_eq!(detail["files"][0]["chapters"], expected);
    let playback = h.post(&format!("/api/v1/items/{item}/playback"), Some(&admin), json!({"capabilities": {"containers": ["mp4"], "videoCodecs": ["h264"], "audioCodecs": ["aac"]}})).await;
    assert_eq!(playback.status, StatusCode::OK, "{:?}", playback.json());
    let body = playback.json();
    assert_eq!(body["chapters"], expected);
    assert_eq!(body["subtitles"][0]["isForced"], true);
    assert_eq!(body["subtitles"][0]["isHearingImpaired"], true);
    assert_eq!(body["subtitles"][0]["isCommentary"], true);
}

#[tokio::test]
async fn setup_then_login_and_throttling() {
    let h = harness().await;
    assert_eq!(
        h.get("/api/v1/setup", None).await.json()["setupRequired"],
        true
    );
    assert_eq!(
        h.get("/api/v1/auth/me", None).await.status,
        StatusCode::UNAUTHORIZED
    );

    let wrong = h
        .post(
            "/api/v1/setup",
            None,
            json!({"setupToken": "nope", "username": "admin", "password": "correct horse battery"}),
        )
        .await;
    assert_eq!(wrong.status, StatusCode::FORBIDDEN);

    let r = h
        .post(
            "/api/v1/setup",
            None,
            json!({"setupToken": SETUP_TOKEN, "username": "admin", "password": "correct horse battery"}),
        )
        .await;
    assert_eq!(r.status, StatusCode::CREATED);
    let cookie = r.headers[header::SET_COOKIE].to_str().unwrap();
    assert!(cookie.contains("HttpOnly") && cookie.contains("SameSite=Lax"));
    let token = r.json()["token"].as_str().unwrap().to_owned();

    let again = h
        .post("/api/v1/setup", None, json!({"setupToken": SETUP_TOKEN, "username": "x", "password": "correct horse battery"}))
        .await;
    assert_eq!(again.status, StatusCode::CONFLICT, "setup is one-time");
    assert_eq!(
        h.get("/api/v1/setup", None).await.json()["setupRequired"],
        false
    );

    let me = h.get("/api/v1/auth/me", Some(&token)).await;
    assert_eq!(me.json()["role"], "admin");

    assert_eq!(
        h.login("ADMIN", "correct horse battery").await.status,
        StatusCode::OK
    );
    for _ in 0..3 {
        assert_eq!(
            h.login("admin", "wrong").await.status,
            StatusCode::UNAUTHORIZED
        );
    }
    let locked = h.login("admin", "correct horse battery").await;
    assert_eq!(locked.status, StatusCode::TOO_MANY_REQUESTS);
    assert!(locked.headers.contains_key(header::RETRY_AFTER));

    let out = h
        .send(Method::POST, "/api/v1/auth/logout", Some(&token), None, &[])
        .await;
    assert_eq!(out.status, StatusCode::NO_CONTENT);
    assert_eq!(
        h.get("/api/v1/auth/me", Some(&token)).await.status,
        StatusCode::UNAUTHORIZED
    );
}

#[tokio::test]
async fn libraries_browse_stream_and_watch_state() {
    let h = harness().await;
    let admin = h.admin().await;

    let movie_dir = h.media.path().join("Heat (1995)");
    std::fs::create_dir_all(&movie_dir).unwrap();
    std::fs::write(movie_dir.join("Heat (1995).mkv"), b"0123456789abcdef").unwrap();

    let bad = h
        .post(
            "/api/v1/libraries",
            Some(&admin),
            json!({"name": "Movies", "kind": "movies", "paths": ["/nope"]}),
        )
        .await;
    assert_eq!(bad.status, StatusCode::BAD_REQUEST);

    let created = h
        .post(
            "/api/v1/libraries",
            Some(&admin),
            json!({"name": "Movies", "kind": "movies", "paths": [h.media.path().to_string_lossy()]}),
        )
        .await;
    assert_eq!(created.status, StatusCode::CREATED, "{:?}", created.json());
    let lib = created.json()["id"].as_i64().unwrap();
    // Run the scan inline instead of waiting for the queued one.
    h.state.library.scan(lib, false).await.unwrap();

    let page = h
        .get(
            &format!("/api/v1/libraries/{lib}/items?sort=title"),
            Some(&admin),
        )
        .await
        .json();
    assert_eq!(page["total"], 1);
    let item = page["items"][0]["id"].as_i64().unwrap();
    assert_eq!(page["items"][0]["title"], "Heat");
    assert_eq!(page["items"][0]["year"], 1995);

    let detail = h
        .get(&format!("/api/v1/items/{item}"), Some(&admin))
        .await
        .json();
    assert_eq!(detail["kind"], "movie");
    assert_eq!(detail["files"][0]["fileName"], "Heat (1995).mkv");
    assert!(detail["files"][0]["path"].is_string(), "admins see paths");

    // Direct play with a range request.
    let partial = h
        .send(
            Method::GET,
            &format!("/api/v1/items/{item}/stream"),
            Some(&admin),
            None,
            &[("range", "bytes=4-7")],
        )
        .await;
    assert_eq!(partial.status, StatusCode::PARTIAL_CONTENT);
    assert_eq!(partial.body, b"4567");
    // A sign-in token is never accepted in the query (it would end up in logs and history);
    // players without the cookie use a scoped stream token (`?st=`) instead.
    let via_query = h
        .get(&format!("/api/v1/items/{item}/stream?token={admin}"), None)
        .await;
    assert_eq!(via_query.status, StatusCode::UNAUTHORIZED);

    // Watch state.
    let progress = h
        .post(
            &format!("/api/v1/items/{item}/progress"),
            Some(&admin),
            json!({"positionMs": 600_000, "durationMs": 10_000_000}),
        )
        .await;
    assert_eq!(progress.json()["positionMs"], 600_000);
    let resume = h.get("/api/v1/items/resume", Some(&admin)).await.json();
    assert_eq!(resume[0]["id"], item);
    let played = h
        .send(
            Method::POST,
            &format!("/api/v1/items/{item}/played"),
            Some(&admin),
            None,
            &[],
        )
        .await;
    assert_eq!(played.json()["played"], true);
    assert_eq!(
        h.get("/api/v1/items/resume", Some(&admin)).await.json(),
        json!([])
    );
    let latest = h.get("/api/v1/items/latest", Some(&admin)).await.json();
    assert_eq!(latest[0]["userData"]["played"], true);
    let found = h.get("/api/v1/search?q=eA", Some(&admin)).await.json();
    assert_eq!(found[0]["id"], item, "search is case-insensitive substring");
    assert_eq!(
        h.get("/api/v1/search?q=100%25", Some(&admin)).await.json(),
        json!([]),
        "wildcards match literally"
    );

    // A user without access to this library sees nothing and gets 404s, not 403s.
    let created = h
        .post(
            "/api/v1/users",
            Some(&admin),
            json!({"username": "kid", "password": "kid password 1", "allLibraries": false, "libraryIds": []}),
        )
        .await;
    assert_eq!(created.status, StatusCode::CREATED);
    let kid = h.login("kid", "kid password 1").await.json()["token"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(
        h.get("/api/v1/libraries", Some(&kid)).await.json(),
        json!([])
    );
    assert_eq!(
        h.get(&format!("/api/v1/items/{item}"), Some(&kid))
            .await
            .status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        h.get("/api/v1/users", Some(&kid)).await.status,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        h.get("/api/v1/search?q=heat", Some(&kid)).await.json(),
        json!([]),
        "search only covers accessible libraries"
    );

    // Granting access makes it visible, without paths.
    let kid_id = created.json()["id"].as_i64().unwrap();
    let patched = h
        .send(
            Method::PATCH,
            &format!("/api/v1/users/{kid_id}"),
            Some(&admin),
            Some(json!({"libraryIds": [lib]})),
            &[],
        )
        .await;
    assert_eq!(patched.status, StatusCode::OK);
    let libs = h.get("/api/v1/libraries", Some(&kid)).await.json();
    assert_eq!(libs[0]["id"], lib);
    assert!(libs[0].get("paths").is_none());
    let detail = h
        .get(&format!("/api/v1/items/{item}"), Some(&kid))
        .await
        .json();
    assert!(detail["files"][0].get("path").is_none());
    assert_eq!(
        detail["userData"]["played"], false,
        "watch state is per user"
    );
}

#[tokio::test]
async fn cookie_auth_rejects_cross_origin_writes() {
    let h = harness().await;
    let admin = h.admin().await;
    let cookie = format!("truckbed_session={admin}");
    let foreign = h
        .send(
            Method::POST,
            "/api/v1/auth/logout",
            None,
            None,
            &[
                ("cookie", &cookie),
                ("origin", "https://evil.example"),
                ("host", "media.local:8420"),
            ],
        )
        .await;
    assert_eq!(foreign.status, StatusCode::FORBIDDEN);
    let same = h
        .send(
            Method::POST,
            "/api/v1/auth/logout",
            None,
            None,
            &[
                ("cookie", &cookie),
                ("origin", "http://media.local:8420"),
                ("host", "media.local:8420"),
            ],
        )
        .await;
    assert_eq!(same.status, StatusCode::NO_CONTENT);
}

#[tokio::test]
async fn images_are_resized_and_cached() {
    let h = harness().await;
    let admin = h.admin().await;
    let movie_dir = h.media.path().join("Alien (1979)");
    std::fs::create_dir_all(&movie_dir).unwrap();
    std::fs::write(movie_dir.join("Alien (1979).mkv"), b"x").unwrap();
    image::RgbImage::from_pixel(1000, 1500, image::Rgb([109, 40, 217]))
        .save(movie_dir.join("poster.png"))
        .unwrap();
    let lib = truckbed_db::libraries::create(
        &h.state.db,
        "Movies",
        truckbed_core::model::LibraryKind::Movies,
        &[h.media.path().to_string_lossy().into_owned()],
    )
    .await
    .unwrap();
    h.state.library.scan(lib, false).await.unwrap();
    let item =
        truckbed_db::items::list_by_kind(&h.state.db, lib, truckbed_core::model::ItemKind::Movie)
            .await
            .unwrap()[0]
            .id;
    // NoMetadata is used here, so register the local poster directly.
    truckbed_db::items::set_image(
        &h.state.db,
        item,
        truckbed_core::model::ImageKind::Poster,
        &movie_dir.join("poster.png").to_string_lossy(),
        "local",
    )
    .await
    .unwrap();
    let summary = h
        .get(&format!("/api/v1/items/{item}"), Some(&admin))
        .await
        .json();
    let tag = summary["images"][0]["tag"].as_i64().unwrap();
    assert!(
        summary["images"][0].get("color").is_none(),
        "no colour until computed"
    );
    truckbed_db::items::set_image_color(
        &h.state.db,
        item,
        truckbed_core::model::ImageKind::Poster,
        "#6d28d9",
    )
    .await
    .unwrap();
    let summary = h
        .get(&format!("/api/v1/items/{item}"), Some(&admin))
        .await
        .json();
    assert_eq!(summary["images"][0]["color"], "#6d28d9");
    truckbed_db::items::set_image_color(
        &h.state.db,
        item,
        truckbed_core::model::ImageKind::Poster,
        "",
    )
    .await
    .unwrap();
    let summary = h
        .get(&format!("/api/v1/items/{item}"), Some(&admin))
        .await
        .json();
    assert!(
        summary["images"][0].get("color").is_none(),
        "unreadable marker isn't exposed"
    );

    let r = h
        .get(
            &format!("/api/v1/items/{item}/images/poster?maxWidth=300&tag={tag}"),
            Some(&admin),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK);
    assert!(
        r.headers[header::CACHE_CONTROL]
            .to_str()
            .unwrap()
            .contains("immutable")
    );
    let img = image::load_from_memory(&r.body).unwrap();
    assert_eq!(
        (img.width(), img.height()),
        (320, 480),
        "bucketed to 320 wide"
    );

    let missing = h
        .get(
            &format!("/api/v1/items/{item}/images/backdrop"),
            Some(&admin),
        )
        .await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND);
}

/// Real ffprobe/ffmpeg on `dev/truckbed gen-media` output, which `TRUCKBED_SAMPLE_MEDIA` points at.
#[tokio::test]
#[ignore = "needs TRUCKBED_SAMPLE_MEDIA (dev/truckbed check sets it)"]
async fn hls_playback_end_to_end() {
    let media = std::env::var("TRUCKBED_SAMPLE_MEDIA")
        .expect("TRUCKBED_SAMPLE_MEDIA points at the sample media (dev/truckbed gen-media)");
    let h = harness_with("ffprobe").await;
    let admin = h.admin().await;
    let movies = std::path::Path::new(&media).join("movies");
    let created = h
        .post(
            "/api/v1/libraries",
            Some(&admin),
            json!({"name": "Movies", "kind": "movies", "paths": [movies.to_string_lossy()]}),
        )
        .await;
    let lib = created.json()["id"].as_i64().unwrap();
    h.state.library.scan(lib, false).await.unwrap();
    // The background worker would do this after a scan.
    let prober = truckbed_library::Prober::new("ffprobe");
    for item in
        truckbed_db::items::list_by_kind(&h.state.db, lib, truckbed_core::model::ItemKind::Movie)
            .await
            .unwrap()
    {
        for f in truckbed_db::items::files_for_item(&h.state.db, item.id)
            .await
            .unwrap()
        {
            let kf = prober
                .keyframes(std::path::Path::new(&f.path), Duration::from_secs(60))
                .await
                .unwrap();
            truckbed_db::items::set_keyframes(&h.state.db, f.id, &kf)
                .await
                .unwrap();
        }
    }
    let page = h
        .get(
            &format!("/api/v1/libraries/{lib}/items?sort=title"),
            Some(&admin),
        )
        .await
        .json();
    let find = |title: &str| {
        page["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|i| i["title"] == title)
            .unwrap()["id"]
            .as_i64()
            .unwrap()
    };
    let browser = json!({
        "containers": ["mp4", "webm"],
        "videoCodecs": ["h264"],
        "audioCodecs": ["aac", "mp3", "opus", "flac"],
        "hls": true
    });

    // MKV with H.264 + AAC: remuxed, video untouched.
    let one = find("Test Pattern One");
    let r = h
        .post(
            &format!("/api/v1/items/{one}/playback"),
            Some(&admin),
            json!({"capabilities": browser}),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.json());
    let info = r.json();
    assert_eq!(info["mode"], "remux");
    assert_eq!(info["reasons"], json!(["container_not_supported"]));
    assert_eq!(info["video"]["action"], "copy");
    let session = info["sessionId"].as_str().unwrap().to_owned();
    let url = info["url"].as_str().unwrap().to_owned();

    let master = h.get(&url, Some(&admin)).await;
    assert_eq!(master.status, StatusCode::OK);
    assert_eq!(
        master.headers[header::CONTENT_TYPE],
        "application/vnd.apple.mpegurl"
    );
    let master = String::from_utf8(master.body).unwrap();
    let variant = master
        .lines()
        .find(|l| l.ends_with("index.m3u8"))
        .unwrap()
        .to_owned();
    let base = format!(
        "/api/v1/playback/{session}/{}",
        variant.trim_end_matches("index.m3u8")
    );
    let media =
        String::from_utf8(h.get(&format!("{base}index.m3u8"), Some(&admin)).await.body).unwrap();
    assert!(media.contains("#EXT-X-MAP:URI=\"init.mp4\""));
    assert!(media.ends_with("#EXT-X-ENDLIST\n"));
    let init = h.get(&format!("{base}init.mp4"), Some(&admin)).await;
    assert_eq!(init.status, StatusCode::OK);
    let seg = h.get(&format!("{base}1.m4s"), Some(&admin)).await;
    assert_eq!(seg.status, StatusCode::OK);
    assert_eq!(seg.headers[header::CONTENT_TYPE], "video/mp4");
    let tracks = truckbed_transcode::mp4::parse_init(&init.body);
    let start = truckbed_transcode::mp4::segment_start_ms(&tracks, &seg.body).unwrap();
    assert!(
        (10_300..10_700).contains(&start),
        "segment 1 starts at the second keyframe: {start}"
    );
    assert_eq!(
        h.get(&format!("{base}9999.m4s"), Some(&admin)).await.status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        h.get(
            &format!("/api/v1/playback/{session}/other/index.m3u8"),
            Some(&admin)
        )
        .await
        .status,
        StatusCode::NOT_FOUND
    );

    // Other users can't see it; admins can list it.
    h.post(
        "/api/v1/users",
        Some(&admin),
        json!({"username": "guest", "password": "guest password", "allLibraries": true}),
    )
    .await;
    let guest = h.login("guest", "guest password").await.json()["token"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(
        h.get(&url, Some(&guest)).await.status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        h.get("/api/v1/playback", Some(&guest)).await.status,
        StatusCode::FORBIDDEN
    );
    let list = h.get("/api/v1/playback", Some(&admin)).await.json();
    assert_eq!(list[0]["id"], session.as_str());
    assert_eq!(list[0]["mode"], "remux");

    let stop = h
        .send(
            Method::DELETE,
            &format!("/api/v1/playback/{session}"),
            Some(&admin),
            None,
            &[],
        )
        .await;
    assert_eq!(stop.status, StatusCode::NO_CONTENT);
    assert_eq!(
        h.get(&url, Some(&admin)).await.status,
        StatusCode::NOT_FOUND
    );

    // MPEG-4 Part 2 in AVI: transcoded, starting mid-file.
    let legacy = find("Legacy Codec Test");
    let info = h
        .post(
            &format!("/api/v1/items/{legacy}/playback"),
            Some(&guest),
            json!({"capabilities": browser, "startMs": 12_500}),
        )
        .await
        .json();
    assert_eq!(info["mode"], "transcode", "{info:?}");
    assert_eq!(info["video"]["codec"], "h264");
    assert_eq!(info["encoder"], "software");
    let url = info["url"].as_str().unwrap();
    let master = String::from_utf8(h.get(url, Some(&guest)).await.body).unwrap();
    assert!(master.contains("CODECS=\"avc1."), "{master}");

    // Direct play stays direct.
    let mp4 = json!({"containers": ["mkv"], "videoCodecs": ["h264"], "audioCodecs": ["aac"], "hls": false});
    let info = h
        .post(
            &format!("/api/v1/items/{one}/playback"),
            Some(&guest),
            json!({"capabilities": mp4}),
        )
        .await
        .json();
    assert_eq!(info["mode"], "direct");
    assert!(info["url"].as_str().unwrap().contains("/stream?fileId="));
    assert!(info["sessionId"].is_null());

    // Unless the player asks for qualities to switch between: then it's repackaged, with
    // lower renditions under the copy.
    let adaptive = h
        .post(
            &format!("/api/v1/items/{one}/playback"),
            Some(&guest),
            json!({"capabilities": {"containers": ["mkv"], "videoCodecs": ["h264"], "audioCodecs": ["aac"]}, "adaptive": true}),
        )
        .await
        .json();
    assert_eq!(adaptive["mode"], "remux", "{adaptive:?}");
    assert_eq!(adaptive["reasons"], json!(["adaptive_requested"]));
    let session = adaptive["sessionId"].as_str().unwrap().to_owned();
    let master = String::from_utf8(
        h.get(adaptive["url"].as_str().unwrap(), Some(&guest))
            .await
            .body,
    )
    .unwrap();
    assert!(master.matches("#EXT-X-STREAM-INF").count() > 1, "{master}");
    let stop = h
        .send(
            Method::DELETE,
            &format!("/api/v1/playback/{session}"),
            Some(&guest),
            None,
            &[],
        )
        .await;
    assert_eq!(stop.status, StatusCode::NO_CONTENT);

    // Subtitles: listed with the playback info, text ones as WebVTT.
    let subs = &info["subtitles"];
    let keys: Vec<&str> = subs
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["key"].as_str().unwrap())
        .collect();
    assert_eq!(keys.len(), 2, "{subs:?}");
    assert_eq!(keys[0], "s3");
    assert!(keys[1].starts_with('x'));
    assert_eq!(subs[1]["language"], "spa");
    for track in subs.as_array().unwrap() {
        let r = h.get(track["url"].as_str().unwrap(), Some(&guest)).await;
        assert_eq!(r.status, StatusCode::OK);
        assert!(
            r.headers[header::CONTENT_TYPE]
                .to_str()
                .unwrap()
                .starts_with("text/vtt")
        );
        assert!(String::from_utf8(r.body).unwrap().starts_with("WEBVTT"));
    }
    let file_id = info["fileId"].as_i64().unwrap();
    let missing = h
        .get(
            &format!("/api/v1/items/{one}/files/{file_id}/subtitles/s0.vtt"),
            Some(&guest),
        )
        .await;
    assert_eq!(
        missing.status,
        StatusCode::NOT_FOUND,
        "a video stream isn't a subtitle"
    );

    // Image subtitles: no WebVTT, burned in on request.
    let st = find("Subtitle Test");
    let info = h
        .post(
            &format!("/api/v1/items/{st}/playback"),
            Some(&guest),
            json!({"capabilities": browser}),
        )
        .await
        .json();
    let subs = info["subtitles"].as_array().unwrap().clone();
    let pgs = subs.iter().find(|s| s["format"] == "image").unwrap();
    assert!(pgs["url"].is_null());
    let ass = subs.iter().find(|s| s["codec"] == "ass").unwrap();
    assert_eq!(ass["styled"], true);
    let file_id = info["fileId"].as_i64().unwrap();
    let image_vtt = h
        .get(
            &format!(
                "/api/v1/items/{st}/files/{file_id}/subtitles/{}.vtt",
                pgs["key"].as_str().unwrap()
            ),
            Some(&guest),
        )
        .await;
    assert_eq!(image_vtt.status, StatusCode::UNPROCESSABLE_ENTITY);
    let external = subs.iter().find(|s| s["external"] == true).unwrap();
    for key in [
        pgs["key"].as_str().unwrap(),
        external["key"].as_str().unwrap(),
    ] {
        let info = h
            .post(
                &format!("/api/v1/items/{st}/playback"),
                Some(&guest),
                json!({"capabilities": browser, "burnSubtitle": key, "subtitleOffsetMs": 1500}),
            )
            .await
            .json();
        assert_eq!(info["mode"], "transcode", "{info:?}");
        assert_eq!(info["burnSubtitle"], key);
        assert!(
            info["reasons"]
                .as_array()
                .unwrap()
                .contains(&json!("subtitle_burn_in"))
        );
        let master = h.get(info["url"].as_str().unwrap(), Some(&guest)).await;
        assert_eq!(master.status, StatusCode::OK, "{key}");
    }
    let out_of_range = h
        .post(
            &format!("/api/v1/items/{st}/playback"),
            Some(&guest),
            json!({"capabilities": browser, "burnSubtitle": pgs["key"], "subtitleOffsetMs": 700_000}),
        )
        .await;
    assert_eq!(out_of_range.status, StatusCode::BAD_REQUEST);
    for bad in ["x99999", "nope"] {
        let r = h
            .post(
                &format!("/api/v1/items/{st}/playback"),
                Some(&guest),
                json!({"capabilities": browser, "burnSubtitle": bad}),
            )
            .await;
        assert!(r.status.is_client_error(), "{bad}: {}", r.status);
    }

    // A player that draws ASS and PGS itself gets the originals, not burn-in.
    let native = json!({
        "containers": ["mp4"], "videoCodecs": ["h264"], "audioCodecs": ["aac"], "hls": true,
        "subtitleFormats": ["ass", "pgs"]
    });
    let info = h
        .post(
            &format!("/api/v1/items/{st}/playback"),
            Some(&guest),
            json!({"capabilities": native, "streamToken": true}),
        )
        .await
        .json();
    let token = info["streamToken"].as_str().unwrap().to_owned();
    let session = info["sessionId"].as_str().unwrap().to_owned();
    let subs = info["subtitles"].as_array().unwrap().clone();
    let pgs = subs.iter().find(|s| s["format"] == "image").unwrap();
    let ass = subs.iter().find(|s| s["codec"] == "ass").unwrap();
    let pgs_url = pgs["nativeUrl"].as_str().unwrap().to_owned();
    let ass_url = ass["nativeUrl"].as_str().unwrap().to_owned();
    assert!(
        pgs_url.ends_with(".sup") && ass_url.ends_with(".ass"),
        "{subs:?}"
    );
    assert!(
        subs.iter()
            .filter(|s| s["codec"] == "subrip")
            .all(|s| s["nativeUrl"].is_null())
    );
    let sup = h.get(&pgs_url, Some(&guest)).await;
    assert_eq!(sup.status, StatusCode::OK);
    assert!(
        sup.body.starts_with(b"PG"),
        "a .sup starts with a PG segment header"
    );
    let ass_file = h.get(&ass_url, Some(&guest)).await;
    assert_eq!(ass_file.status, StatusCode::OK);
    assert!(
        String::from_utf8(ass_file.body)
            .unwrap()
            .contains("[Script Info]")
    );
    // Originals only in their own format.
    let wrong = pgs_url.replace(".sup", ".ass");
    assert_eq!(
        h.get(&wrong, Some(&guest)).await.status,
        StatusCode::NOT_FOUND
    );

    // Stream tokens: no cookie or header, only `?st=`, and only this playback's URLs.
    let master = h
        .get(
            &format!("{}?st={token}", info["url"].as_str().unwrap()),
            None,
        )
        .await;
    assert_eq!(master.status, StatusCode::OK);
    let master = String::from_utf8(master.body).unwrap();
    let variant = master
        .lines()
        .find(|l| l.contains("index.m3u8"))
        .unwrap()
        .to_owned();
    assert!(
        variant.ends_with(&format!("index.m3u8?st={token}")),
        "{master}"
    );
    let base = format!("/api/v1/playback/{session}/");
    let media = h.get(&format!("{base}{variant}"), None).await;
    assert_eq!(media.status, StatusCode::OK);
    let media = String::from_utf8(media.body).unwrap();
    assert!(
        media.contains(&format!("URI=\"init.mp4?st={token}\"")),
        "{media}"
    );
    let rendition = variant.split('/').next().unwrap();
    let seg = media.lines().find(|l| l.contains(".m4s")).unwrap();
    assert_eq!(
        h.get(&format!("{base}{rendition}/{seg}"), None)
            .await
            .status,
        StatusCode::OK
    );
    assert_eq!(
        h.get(&format!("{pgs_url}?st={token}"), None).await.status,
        StatusCode::OK
    );
    for other in [
        format!("/api/v1/playback/{session}?st={token}"),
        format!("/api/v1/items/{st}?st={token}"),
        format!("/api/v1/libraries?st={token}"),
        format!("/api/v1/items/{one}/stream?fileId={file_id}&st={token}"),
    ] {
        let r = h.get(&other, None).await;
        assert!(
            r.status == StatusCode::FORBIDDEN || r.status == StatusCode::UNAUTHORIZED,
            "{other}: {}",
            r.status
        );
    }
    assert_eq!(
        h.get(&format!("{base}master.m3u8?st=forged"), None)
            .await
            .status,
        StatusCode::UNAUTHORIZED
    );
    // It ends with its session.
    h.send(
        Method::DELETE,
        &format!("/api/v1/playback/{session}"),
        Some(&guest),
        None,
        &[],
    )
    .await;
    assert_eq!(
        h.get(&format!("{base}master.m3u8?st={token}"), None)
            .await
            .status,
        StatusCode::UNAUTHORIZED
    );
    // Direct play: the token covers the file it was issued for.
    let info = h
        .post(
            &format!("/api/v1/items/{one}/playback"),
            Some(&guest),
            json!({"capabilities": mp4, "streamToken": true}),
        )
        .await
        .json();
    assert_eq!(info["mode"], "direct");
    let token = info["streamToken"].as_str().unwrap();
    let file = h
        .get(
            &format!("{}&st={token}", info["url"].as_str().unwrap()),
            None,
        )
        .await;
    assert_eq!(file.status, StatusCode::OK);
    // Not asked for, not issued.
    let info = h
        .post(
            &format!("/api/v1/items/{one}/playback"),
            Some(&guest),
            json!({"capabilities": mp4}),
        )
        .await
        .json();
    assert!(info["streamToken"].is_null());
    h.state.transcoder.stop_all().await;
}
#[derive(Debug, PartialEq, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
#[serde(default, deny_unknown_fields)]
struct Demo {
    /// How many.
    #[schemars(extend("x-restart" = true))]
    count: u32,
    /// A password.
    #[schemars(extend("x-secret" = true))]
    secret: Option<String>,
    /// Applies to existing titles after a metadata refresh.
    #[schemars(extend("x-rescan" = true))]
    language: String,
}

impl Default for Demo {
    fn default() -> Self {
        Self {
            count: 3,
            secret: None,
            language: "en-US".into(),
        }
    }
}

impl truckbed_settings::SettingsSection for Demo {
    const KEY: &'static str = "demo";
    const TITLE: &'static str = "Demo";

    fn validate(&self) -> Result<(), String> {
        if self.count > 10 {
            return Err("count must be at most 10".into());
        }
        Ok(())
    }
}

/// A scan only finds files (titles show at once); the index reads them beside it, can be
/// paused and resumed by an admin, and playback analyses a file the index hasn't reached.
#[tokio::test]
#[ignore = "needs TRUCKBED_SAMPLE_MEDIA (dev/truckbed check sets it)"]
async fn scans_are_quick_and_the_index_can_be_paused() {
    let media = std::env::var("TRUCKBED_SAMPLE_MEDIA")
        .expect("TRUCKBED_SAMPLE_MEDIA points at the sample media (dev/truckbed gen-media)");
    let h = harness_with("ffprobe").await;
    let admin = h.admin().await;
    let activity = || async {
        let r = h.get("/api/v1/libraries/activity", Some(&admin)).await;
        assert_eq!(r.status, StatusCode::OK);
        r.json()["index"].clone()
    };

    let paused = h
        .post("/api/v1/libraries/index/pause", Some(&admin), json!({}))
        .await;
    assert_eq!(paused.status, StatusCode::OK, "{:?}", paused.json());
    assert_eq!(paused.json()["index"]["state"], "paused");

    let movies = std::path::Path::new(&media).join("movies");
    let created = h
        .post(
            "/api/v1/libraries",
            Some(&admin),
            json!({"name": "Movies", "kind": "movies", "paths": [movies.to_string_lossy()]}),
        )
        .await;
    assert_eq!(created.status, StatusCode::CREATED, "{:?}", created.json());
    let lib = created.json()["id"].as_i64().unwrap();
    h.state.library.scan(lib, false).await.unwrap();

    // Every title is there, and no file has been read.
    let page = h
        .get(
            &format!("/api/v1/libraries/{lib}/items?sort=title"),
            Some(&admin),
        )
        .await
        .json();
    let files = page["total"].as_u64().unwrap();
    assert!(files >= 4, "{page}");
    let index = activity().await;
    assert_eq!(index["state"], "paused");
    assert_eq!(index["phase"], Value::Null);
    assert_eq!(index["files"], files);
    assert_eq!(index["analysed"], 0);
    assert_eq!(
        index["keyframes"],
        Value::Null,
        "this server doesn't index keyframes"
    );

    // Playing one analyses just that file.
    let item = page["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["title"].as_str().unwrap().starts_with("Test Pattern One"))
        .unwrap()["id"]
        .as_i64()
        .unwrap();
    let played = h
        .post(
            &format!("/api/v1/items/{item}/playback"),
            Some(&admin),
            json!({"capabilities": {"containers": ["mp4"], "videoCodecs": ["h264"], "audioCodecs": ["aac"]}}),
        )
        .await;
    assert_eq!(played.status, StatusCode::OK, "{:?}", played.json());
    assert_eq!(activity().await["analysed"], 1);

    // Resumed, it reads the rest and says when it's done.
    let resumed = h
        .post("/api/v1/libraries/index/resume", Some(&admin), json!({}))
        .await;
    assert_eq!(resumed.status, StatusCode::OK);
    assert_ne!(resumed.json()["index"]["state"], "paused");
    let deadline = std::time::Instant::now() + Duration::from_secs(60);
    loop {
        let index = activity().await;
        if index["state"] == "done" {
            assert_eq!(index["analysed"], files);
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the index never finished: {index}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

#[tokio::test]
async fn settings_are_viewed_validated_and_saved() {
    let dir = tempfile::tempdir().unwrap();
    let config_file = dir.path().join("truckbed.toml");
    let mut registry = truckbed_settings::SettingsRegistry::new();
    registry.register::<Demo>();
    let running = registry.load(None).unwrap().settings.to_json();
    let h = harness_full(
        "/nonexistent/ffprobe",
        Some(truckbed_api::state::SettingsAdmin {
            registry: Arc::new(registry),
            config_file: config_file.clone(),
            running,
            write_lock: tokio::sync::Mutex::new(()),
            account_policy: None,
        }),
    )
    .await;
    let admin = h.admin().await;

    let view = h.get("/api/v1/settings", Some(&admin)).await.json();
    assert_eq!(view["values"]["demo"]["count"], 3);
    assert_eq!(
        view["schema"]["properties"]["demo"]["properties"]["count"]["description"],
        "How many."
    );
    assert_eq!(view["restartRequired"], false);

    let put = |body: Value| {
        h.send(
            Method::PUT,
            "/api/v1/settings/demo",
            Some(&admin),
            Some(body),
            &[],
        )
    };
    let bad = put(json!({"count": 11})).await;
    assert_eq!(bad.status, StatusCode::BAD_REQUEST);
    assert!(
        bad.json()["message"]
            .as_str()
            .unwrap()
            .contains("at most 10")
    );
    assert!(!config_file.exists(), "nothing written");

    let ok = put(json!({"count": 5, "secret": "hunter2"})).await;
    assert_eq!(ok.status, StatusCode::OK, "{:?}", ok.json());
    let view = ok.json();
    assert_eq!(view["values"]["demo"]["count"], 5);
    assert_eq!(
        view["values"]["demo"]["secret"], "********",
        "secrets are never sent back"
    );
    assert_eq!(view["restartRequired"], true);
    // Sending the mask back keeps the secret.
    put(json!({"secret": "********", "count": 6})).await;
    let file = std::fs::read_to_string(&config_file).unwrap();
    assert!(
        file.contains("hunter2") && file.contains("count = 6"),
        "{file}"
    );

    // Versions: a save based on an old version is refused and changes nothing.
    let view = h.get("/api/v1/settings", Some(&admin)).await.json();
    let version = view["versions"]["demo"].as_str().unwrap().to_owned();
    assert_eq!(view["canRestart"], false);
    let saved = h
        .send(
            Method::PUT,
            "/api/v1/settings/demo",
            Some(&admin),
            Some(json!({"count": 7})),
            &[("if-match", &format!("\"{version}\""))],
        )
        .await;
    assert_eq!(saved.status, StatusCode::OK);
    assert_ne!(saved.json()["versions"]["demo"], version.as_str());
    let stale = h
        .send(
            Method::PUT,
            "/api/v1/settings/demo",
            Some(&admin),
            Some(json!({"count": 8})),
            &[("if-match", &version)],
        )
        .await;
    assert_eq!(stale.status, StatusCode::PRECONDITION_FAILED);
    assert_eq!(stale.json()["code"], "settings_changed");
    assert!(
        std::fs::read_to_string(&config_file)
            .unwrap()
            .contains("count = 7")
    );

    // The audit log names who changed what; secrets stay masked.
    let log = h.get("/api/v1/settings/audit", Some(&admin)).await.json();
    let log = log.as_array().unwrap();
    assert_eq!(log.len(), 3, "{log:?}");
    assert_eq!(log[0]["username"], "admin");
    assert_eq!(log[0]["changes"][0]["key"], "count");
    assert_eq!(log[0]["changes"][0]["from"], 6);
    assert_eq!(log[0]["changes"][0]["to"], 7);
    let first = &log[2]["changes"];
    assert!(
        first
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["key"] == "secret" && c["to"] == "********"),
        "{first:?}"
    );
    assert!(!serde_json::to_string(&log).unwrap().contains("hunter2"));

    // Export leaves secrets out; import applies a file and is audited.
    let export = h.get("/api/v1/settings/export", Some(&admin)).await;
    assert_eq!(export.status, StatusCode::OK);
    let text = String::from_utf8(export.body).unwrap();
    assert!(
        text.contains("count = 7") && !text.contains("hunter2"),
        "{text}"
    );
    let bad = h
        .post(
            "/api/v1/settings/import",
            Some(&admin),
            json!({"toml": "[demo]\ncount = 99\n"}),
        )
        .await;
    assert_eq!(bad.status, StatusCode::BAD_REQUEST);
    let imported = h
        .post(
            "/api/v1/settings/import",
            Some(&admin),
            json!({"toml": "[demo]\ncount = 2\n"}),
        )
        .await;
    assert_eq!(imported.status, StatusCode::OK, "{:?}", imported.json());
    assert_eq!(imported.json()["values"]["demo"]["count"], 2);
    let log = h
        .get("/api/v1/settings/audit?limit=1", Some(&admin))
        .await
        .json();
    assert_eq!(log[0]["action"], "import");
    assert!(
        std::fs::read_to_string(&config_file)
            .unwrap()
            .contains("hunter2"),
        "import keeps secrets it doesn't mention"
    );

    // An `x-rescan` setting: with libraries, existing titles need a metadata refresh, which
    // clears the suggestion.
    assert_eq!(imported.json()["metadataRefreshSuggested"], false);
    let lang = put(json!({"language": "de-DE"})).await.json();
    assert_eq!(lang["metadataRefreshSuggested"], false, "no libraries yet");
    let folder = tempfile::tempdir().unwrap();
    h.post(
        "/api/v1/libraries",
        Some(&admin),
        json!({"name": "Films", "kind": "movies", "paths": [folder.path()]}),
    )
    .await;
    assert_eq!(
        put(json!({"count": 4})).await.json()["metadataRefreshSuggested"],
        false,
        "not an x-rescan setting"
    );
    assert_eq!(
        put(json!({"language": "fr-FR"})).await.json()["metadataRefreshSuggested"],
        true
    );
    let view = h.get("/api/v1/settings", Some(&admin)).await.json();
    assert_eq!(view["metadataRefreshSuggested"], true, "remembered");
    let plain = h
        .post("/api/v1/libraries/scan", Some(&admin), json!({}))
        .await;
    assert_eq!(plain.status, StatusCode::ACCEPTED);
    let view = h.get("/api/v1/settings", Some(&admin)).await.json();
    assert_eq!(
        view["metadataRefreshSuggested"], true,
        "a plain scan keeps it"
    );
    h.post(
        "/api/v1/libraries/scan?refreshMetadata=true",
        Some(&admin),
        json!({}),
    )
    .await;
    let view = h.get("/api/v1/settings", Some(&admin)).await.json();
    assert_eq!(view["metadataRefreshSuggested"], false);

    // This harness can't restart itself.
    assert_eq!(
        h.post("/api/v1/system/restart", Some(&admin), json!({}))
            .await
            .status,
        StatusCode::SERVICE_UNAVAILABLE
    );

    assert_eq!(
        h.send(
            Method::PUT,
            "/api/v1/settings/nope",
            Some(&admin),
            Some(json!({})),
            &[]
        )
        .await
        .status,
        StatusCode::NOT_FOUND
    );
    h.post(
        "/api/v1/users",
        Some(&admin),
        json!({"username": "plain", "password": "plain password", "allLibraries": true}),
    )
    .await;
    let user = h.login("plain", "plain password").await.json()["token"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(
        h.get("/api/v1/settings", Some(&user)).await.status,
        StatusCode::FORBIDDEN
    );
}

#[tokio::test]
async fn preferences_round_trip_and_are_per_user() {
    let h = harness().await;
    let admin = h.admin().await;
    let defaults = h.get("/api/v1/me/preferences", Some(&admin)).await;
    assert_eq!(defaults.status, StatusCode::OK);
    let d = defaults.json();
    assert_eq!(d["showTechBadges"], false);
    assert_eq!(d["autoplayNext"], true);
    assert_eq!(d["density"], "comfortable");
    assert_eq!(d["subtitleColor"], "white");
    assert_eq!(d["subtitleEdge"], "outline");

    let saved = h
        .put(
            "/api/v1/me/preferences",
            Some(&admin),
            json!({
                "showTechBadges": true,
                "subtitleColor": "yellow",
                "subtitleEdge": "raised",
                "libraries": {"3": {"view": "list", "sort": "date_added", "order": "desc",
                                    "filters": {"played": false, "resolutions": ["uhd"]}}},
                "unknownField": 1
            }),
        )
        .await;
    assert_eq!(saved.status, StatusCode::OK, "{:?}", saved.json());
    let got = h.get("/api/v1/me/preferences", Some(&admin)).await.json();
    assert_eq!(got["showTechBadges"], true);
    assert_eq!(
        (&got["subtitleColor"], &got["subtitleEdge"]),
        (&json!("yellow"), &json!("raised"))
    );
    assert_eq!(got["autoplayNext"], true, "missing fields keep defaults");
    assert_eq!(got["libraries"]["3"]["view"], "list");
    assert_eq!(got["libraries"]["3"]["filters"]["resolutions"][0], "uhd");
    assert!(
        got.get("unknownField").is_none(),
        "unknown fields are dropped"
    );

    let bad = h
        .put(
            "/api/v1/me/preferences",
            Some(&admin),
            json!({"libraries": {"movies": {}}}),
        )
        .await;
    assert_eq!(bad.status, StatusCode::BAD_REQUEST);
    let bad = h
        .put(
            "/api/v1/me/preferences",
            Some(&admin),
            json!({"density": "huge"}),
        )
        .await;
    assert!(bad.status.is_client_error());

    // Another user starts from defaults.
    let r = h
        .post(
            "/api/v1/users",
            Some(&admin),
            json!({"username": "kid", "password": "kid password 1", "role": "user"}),
        )
        .await;
    assert_eq!(r.status, StatusCode::CREATED, "{:?}", r.json());
    let kid = h.login("kid", "kid password 1").await.json()["token"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(
        h.get("/api/v1/me/preferences", Some(&kid)).await.json()["showTechBadges"],
        false
    );
    assert_eq!(
        h.get("/api/v1/me/preferences", None).await.status,
        StatusCode::UNAUTHORIZED
    );
}

#[tokio::test]
async fn library_filters_similar_and_bad_params() {
    let h = harness().await;
    let admin = h.admin().await;
    let lib = truckbed_db::libraries::create(
        &h.state.db,
        "Movies",
        truckbed_core::model::LibraryKind::Movies,
        &[h.media.path().to_string_lossy().into_owned()],
    )
    .await
    .unwrap();
    for title in ["Alien (1979)", "Aliens (1986)"] {
        let dir = h.media.path().join(title);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(format!("{title}.mkv")), b"x").unwrap();
    }
    h.state.library.scan(lib, false).await.unwrap();
    let movies =
        truckbed_db::items::list_by_kind(&h.state.db, lib, truckbed_core::model::ItemKind::Movie)
            .await
            .unwrap();
    for m in &movies {
        let genres = if m.title.starts_with("Aliens") {
            vec!["Action", "Science Fiction"]
        } else {
            vec!["Horror", "Science Fiction"]
        };
        truckbed_db::items::set_metadata(
            &h.state.db,
            m.id,
            &truckbed_db::items::ItemMetadata {
                genres: Some(genres.into_iter().map(Into::into).collect()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    }

    let page = h
        .get(
            &format!("/api/v1/libraries/{lib}/items?played=false&sort=size&order=desc"),
            Some(&admin),
        )
        .await;
    assert_eq!(page.status, StatusCode::OK, "{:?}", page.json());
    assert_eq!(page.json()["total"], 2);
    assert!(page.json()["items"][0]["media"]["size"].is_i64());
    let none = h
        .get(
            &format!("/api/v1/libraries/{lib}/items?resolution=uhd,fhd"),
            Some(&admin),
        )
        .await;
    assert_eq!(none.json()["total"], 0, "unprobed files have no resolution");
    let bad = h
        .get(
            &format!("/api/v1/libraries/{lib}/items?resolution=8k"),
            Some(&admin),
        )
        .await;
    assert_eq!(bad.status, StatusCode::BAD_REQUEST);
    assert_eq!(bad.json()["code"], "bad_request");

    let options = h
        .get(&format!("/api/v1/libraries/{lib}/filters"), Some(&admin))
        .await;
    assert_eq!(options.status, StatusCode::OK);
    assert_eq!(options.json()["videoCodecs"], json!([]));
    assert_eq!(
        h.get("/api/v1/libraries/999/filters", Some(&admin))
            .await
            .status,
        StatusCode::NOT_FOUND
    );

    let alien = movies.iter().find(|m| m.title == "Alien").unwrap().id;
    let similar = h
        .get(&format!("/api/v1/items/{alien}/similar"), Some(&admin))
        .await;
    assert_eq!(similar.status, StatusCode::OK);
    assert_eq!(similar.json().as_array().unwrap().len(), 1);
    assert_eq!(similar.json()[0]["title"], "Aliens");

    // The filter builder (`filter`, JSON) on top of the chips, and ids for select-all.
    let enc = |s: &str| -> String {
        s.bytes()
            .map(|b| {
                if b.is_ascii_alphanumeric() {
                    (b as char).to_string()
                } else {
                    format!("%{b:02X}")
                }
            })
            .collect()
    };
    let filter = json!({"match": "any", "rules": [
        {"field": "genre", "op": "is", "value": "horror"},
        {"field": "title", "op": "contains", "value": "nope"}
    ]});
    let filtered = h
        .get(
            &format!(
                "/api/v1/libraries/{lib}/items?filter={}",
                enc(&filter.to_string())
            ),
            Some(&admin),
        )
        .await;
    assert_eq!(filtered.status, StatusCode::OK, "{:?}", filtered.json());
    assert_eq!(filtered.json()["total"], 1);
    assert_eq!(filtered.json()["items"][0]["title"], "Alien");
    let ids = h
        .get(
            &format!("/api/v1/libraries/{lib}/items/ids?sort=title&order=desc"),
            Some(&admin),
        )
        .await;
    assert_eq!(ids.status, StatusCode::OK);
    let aliens = movies.iter().find(|m| m.title == "Aliens").unwrap().id;
    assert_eq!(ids.json()["ids"], json!([aliens, alien]));
    for bad in [
        json!({"match": "all", "rules": [{"field": "year", "op": "contains", "value": 1}]}),
        json!({"match": "all", "rules": [{"field": "year", "op": "gt", "value": "x"}]}),
        json!({"match": "all", "rules": [{"field": "resolution", "op": "is", "value": "8k"}]}),
        json!({"match": "all", "groups": [{"match": "all", "groups": [{"match": "all", "groups": [{"match": "all"}]}]}]}),
        json!({"match": "maybe"}),
    ] {
        let r = h
            .get(
                &format!(
                    "/api/v1/libraries/{lib}/items?filter={}",
                    enc(&bad.to_string())
                ),
                Some(&admin),
            )
            .await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{bad}");
    }
    assert_eq!(
        options.json()["genres"],
        json!(["Action", "Horror", "Science Fiction"])
    );

    // Smart views: saved per user, validated, deleted with you.
    let view = json!({"libraryId": lib, "name": "  Horror  ", "query": {
        "sort": "year", "order": "desc", "filters": {"played": false}, "filter": filter
    }});
    let created = h.post("/api/v1/me/views", Some(&admin), view.clone()).await;
    assert_eq!(created.status, StatusCode::CREATED, "{:?}", created.json());
    assert_eq!(created.json()["name"], "Horror");
    assert_eq!(created.json()["query"]["filter"]["rules"], filter["rules"]);
    assert_eq!(created.json()["query"]["filters"]["played"], false);
    let id = created.json()["id"].as_i64().unwrap();
    let mut bad_view = view.clone();
    bad_view["query"]["filter"] =
        json!({"match": "all", "rules": [{"field": "hdr", "op": "gt", "value": true}]});
    assert_eq!(
        h.post("/api/v1/me/views", Some(&admin), bad_view)
            .await
            .status,
        StatusCode::BAD_REQUEST
    );
    let mut no_name = view.clone();
    no_name["name"] = json!(" ");
    assert_eq!(
        h.post("/api/v1/me/views", Some(&admin), no_name)
            .await
            .status,
        StatusCode::BAD_REQUEST
    );
    let mut renamed = view.clone();
    renamed["name"] = json!("Scary");
    let r = h
        .put(&format!("/api/v1/me/views/{id}"), Some(&admin), renamed)
        .await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.json());
    let list = h.get("/api/v1/me/views", Some(&admin)).await;
    assert_eq!(list.json().as_array().unwrap().len(), 1);
    assert_eq!(list.json()[0]["name"], "Scary");
    // Someone else's view is invisible to you.
    h.post(
        "/api/v1/users",
        Some(&admin),
        json!({"username": "sam", "password": "sam password 1", "allLibraries": true}),
    )
    .await;
    let sam = h.login("sam", "sam password 1").await.json()["token"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(
        h.get("/api/v1/me/views", Some(&sam)).await.json(),
        json!([])
    );
    assert_eq!(
        h.send(
            Method::DELETE,
            &format!("/api/v1/me/views/{id}"),
            Some(&sam),
            None,
            &[]
        )
        .await
        .status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        h.send(
            Method::DELETE,
            &format!("/api/v1/me/views/{id}"),
            Some(&admin),
            None,
            &[]
        )
        .await
        .status,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        h.get("/api/v1/me/views", Some(&admin)).await.json(),
        json!([])
    );
}

#[tokio::test]
async fn devices_logs_problems_bulk_and_live_events() {
    use truckbed_events::logs::LogLevel;
    let h = harness().await;
    let admin = h.admin().await;
    h.post(
        "/api/v1/users",
        Some(&admin),
        json!({"username": "sam", "password": "sam password 1", "allLibraries": true}),
    )
    .await;
    let login = |device: &'static str| {
        h.post(
            "/api/v1/auth/login",
            None,
            json!({"username": "sam", "password": "sam password 1", "deviceName": device}),
        )
    };
    let phone = login("Phone").await.json()["token"]
        .as_str()
        .unwrap()
        .to_owned();
    let tv = login("TV").await.json()["token"]
        .as_str()
        .unwrap()
        .to_owned();

    // Devices: yours, the current one marked; sign out one, then (admin) all.
    let mine = h.get("/api/v1/me/sessions", Some(&tv)).await.json();
    let mine = mine.as_array().unwrap();
    assert_eq!(mine.len(), 2);
    let current: Vec<_> = mine.iter().filter(|d| d["current"] == true).collect();
    assert_eq!(current.len(), 1);
    assert_eq!(current[0]["deviceName"], "TV");
    let phone_id = mine.iter().find(|d| d["deviceName"] == "Phone").unwrap()["id"]
        .as_i64()
        .unwrap();
    let r = h
        .send(
            Method::DELETE,
            &format!("/api/v1/me/sessions/{phone_id}"),
            Some(&tv),
            None,
            &[],
        )
        .await;
    assert_eq!(r.status, StatusCode::NO_CONTENT);
    assert_eq!(
        h.get("/api/v1/me/sessions", Some(&phone)).await.status,
        StatusCode::UNAUTHORIZED
    );
    let admin_sessions = h.get("/api/v1/me/sessions", Some(&admin)).await.json();
    let admin_session = admin_sessions[0]["id"].as_i64().unwrap();
    let r = h
        .send(
            Method::DELETE,
            &format!("/api/v1/me/sessions/{admin_session}"),
            Some(&tv),
            None,
            &[],
        )
        .await;
    assert_eq!(r.status, StatusCode::NOT_FOUND, "someone else's session");
    let users = h.get("/api/v1/users", Some(&admin)).await.json();
    let sam = users
        .as_array()
        .unwrap()
        .iter()
        .find(|u| u["username"] == "sam")
        .unwrap()["id"]
        .as_i64()
        .unwrap();
    let listed = h
        .get(&format!("/api/v1/users/{sam}/sessions"), Some(&admin))
        .await
        .json();
    assert_eq!(listed.as_array().unwrap().len(), 1);
    assert_eq!(
        h.get(&format!("/api/v1/users/{sam}/sessions"), Some(&tv))
            .await
            .status,
        StatusCode::FORBIDDEN
    );

    // Live events: the user sees their own watch state, not other users'.
    let req = Request::builder()
        .uri("/api/v1/events")
        .header(header::AUTHORIZATION, format!("Bearer {tv}"))
        .body(Body::empty())
        .unwrap();
    let response = h.app.clone().oneshot(req).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert!(
        response.headers()[header::CONTENT_TYPE]
            .to_str()
            .unwrap()
            .starts_with("text/event-stream")
    );
    let mut body = response.into_body();
    let mut next = async || -> String {
        let frame = tokio::time::timeout(Duration::from_secs(5), body.frame())
            .await
            .expect("an event in time")
            .unwrap()
            .unwrap();
        String::from_utf8(frame.into_data().unwrap().to_vec()).unwrap()
    };
    assert!(next().await.starts_with("event: ready"));
    let admin_id = 1;
    h.state.bus.publish(truckbed_events::Event::ItemPlayed {
        user_id: admin_id,
        item_id: 5,
        played: true,
    });
    h.state
        .bus
        .publish(truckbed_events::Event::UserCreated { user_id: 9 });
    h.state.bus.publish(truckbed_events::Event::ItemPlayed {
        user_id: sam,
        item_id: 6,
        played: true,
    });
    let frame = next().await;
    assert!(frame.starts_with("event: server"), "{frame}");
    assert!(
        frame.contains("\"itemId\":6"),
        "only sam's own event: {frame}"
    );
    // Signed out everywhere: the open stream ends too, and can't be reopened.
    sqlx::query("DELETE FROM sessions WHERE user_id = ?")
        .bind(sam)
        .execute(h.state.db.pool())
        .await
        .unwrap();
    h.state
        .bus
        .publish(truckbed_events::Event::UserUpdated { user_id: sam });
    let end = tokio::time::timeout(Duration::from_secs(5), body.frame())
        .await
        .expect("the stream ends in time");
    assert!(end.is_none(), "{end:?}");
    assert_eq!(
        h.get("/api/v1/events", Some(&tv)).await.status,
        StatusCode::UNAUTHORIZED
    );

    // Logs: filtered by level and text; admins only.
    h.state
        .logs
        .push(1, LogLevel::Info, "truckbed_api".into(), "hello".into());
    h.state.logs.push(
        2,
        LogLevel::Warn,
        "truckbed_transcode".into(),
        "slow encoder".into(),
    );
    let warn = h
        .get("/api/v1/system/logs?level=warn", Some(&admin))
        .await
        .json();
    assert_eq!(warn.as_array().unwrap().len(), 1);
    assert_eq!(warn[0]["message"], "slow encoder");
    assert_eq!(warn[0]["level"], "warn");
    let found = h
        .get("/api/v1/system/logs?q=HELLO", Some(&admin))
        .await
        .json();
    assert_eq!(found[0]["message"], "hello");
    let seq = found[0]["seq"].as_u64().unwrap();
    let newer = h
        .get(&format!("/api/v1/system/logs?after={seq}"), Some(&admin))
        .await
        .json();
    assert!(
        newer
            .as_array()
            .unwrap()
            .iter()
            .all(|l| l["seq"].as_u64().unwrap() > seq)
    );

    // Problems: a library folder that disappeared, and errors in the log.
    assert_eq!(
        h.get("/api/v1/system/problems", Some(&admin)).await.json(),
        json!([])
    );
    let gone = tempfile::tempdir().unwrap();
    let r = h
        .post(
            "/api/v1/libraries",
            Some(&admin),
            json!({"name": "Films", "kind": "movies", "paths": [gone.path()]}),
        )
        .await;
    assert_eq!(r.status, StatusCode::CREATED);
    drop(gone);
    h.state.logs.push(
        truckbed_db::now_ms(),
        LogLevel::Error,
        "x".into(),
        "boom".into(),
    );
    let problems = h.get("/api/v1/system/problems", Some(&admin)).await.json();
    assert_eq!(
        problems[0]["code"], "library_folder_missing",
        "errors first: {problems}"
    );
    assert_eq!(problems[0]["severity"], "error");
    assert_eq!(problems[0]["params"]["library"], "Films");
    assert_eq!(problems[1]["code"], "errors_logged");
    assert_eq!(problems[1]["params"]["count"], "1");

    // Bulk: carries on past failures and reports them.
    let library: i64 = sqlx::query_scalar("SELECT id FROM libraries WHERE name = 'Films'")
        .fetch_one(h.state.db.pool())
        .await
        .unwrap();

    // Files the last scan couldn't handle: a warning until a clean scan. (Wait for the scan
    // that creating the library queued, so it doesn't overwrite the count.)
    for _ in 0..100 {
        let lib = truckbed_db::libraries::get(&h.state.db, library).await;
        if lib.unwrap().unwrap().last_scan_at.is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    truckbed_db::libraries::set_scanned(&h.state.db, library, 2)
        .await
        .unwrap();
    let problems = h.get("/api/v1/system/problems", Some(&admin)).await.json();
    let failures = problems
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["code"] == "scan_failures")
        .unwrap_or_else(|| panic!("{problems}"));
    assert_eq!(failures["severity"], "warning");
    assert_eq!(failures["params"]["count"], "2");
    assert_eq!(failures["params"]["library"], "Films");
    assert_eq!(failures["params"]["libraryId"], library.to_string());
    truckbed_db::libraries::set_scanned(&h.state.db, library, 0)
        .await
        .unwrap();
    let problems = h.get("/api/v1/system/problems", Some(&admin)).await.json();
    assert!(
        !problems.to_string().contains("scan_failures"),
        "{problems}"
    );

    let movie: i64 = sqlx::query_scalar("INSERT INTO items (library_id, kind, identity, title, sort_title, created_at, updated_at) VALUES (?, 'movie', 'm', 'Movie', 'movie', 0, 0) RETURNING id")
        .bind(library)
        .fetch_one(h.state.db.pool())
        .await
        .unwrap();
    let result = h
        .post(
            "/api/v1/items/bulk/played",
            Some(&admin),
            json!({"ids": [movie, 999_999], "played": true}),
        )
        .await
        .json();
    assert_eq!(result["succeeded"], json!([movie]));
    assert_eq!(result["failed"][0]["id"], 999_999);
    assert_eq!(result["failed"][0]["code"], "not_found");
    let item = h
        .get(&format!("/api/v1/items/{movie}"), Some(&admin))
        .await
        .json();
    assert_eq!(item["userData"]["played"], true);
    let refreshed = h
        .post(
            "/api/v1/items/bulk/refresh",
            Some(&admin),
            json!({"ids": [movie]}),
        )
        .await
        .json();
    assert_eq!(refreshed["succeeded"], json!([movie]));
    let too_many: Vec<i64> = (0..1001).collect();
    assert_eq!(
        h.post(
            "/api/v1/items/bulk/played",
            Some(&admin),
            json!({"ids": too_many, "played": true})
        )
        .await
        .status,
        StatusCode::BAD_REQUEST
    );

    // Active sessions now name the user and title (none running here).
    assert_eq!(
        h.get("/api/v1/playback", Some(&admin)).await.json(),
        json!([])
    );
    h.state.transcoder.stop_all().await;
}

#[tokio::test]
async fn own_profile_name_and_picture() {
    let h = harness().await;
    let admin = h.admin().await;
    h.post(
        "/api/v1/users",
        Some(&admin),
        json!({"username": "sam", "password": "sam password 1"}),
    )
    .await;
    let sam = h
        .post(
            "/api/v1/auth/login",
            None,
            json!({"username": "sam", "password": "sam password 1"}),
        )
        .await
        .json()["token"]
        .as_str()
        .unwrap()
        .to_owned();

    // Display name: trimmed, validated.
    let r = h
        .send(
            Method::PATCH,
            "/api/v1/me",
            Some(&sam),
            Some(json!({"displayName": "  Sam Q.  "})),
            &[],
        )
        .await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(r.json()["displayName"], "Sam Q.");
    assert_eq!(
        h.get("/api/v1/auth/me", Some(&sam)).await.json()["displayName"],
        "Sam Q."
    );
    for bad in [
        json!({"displayName": "   "}),
        json!({"displayName": "a\u{7}b"}),
    ] {
        let r = h
            .send(Method::PATCH, "/api/v1/me", Some(&sam), Some(bad), &[])
            .await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST);
    }
    let r = h
        .send(
            Method::PATCH,
            "/api/v1/me",
            Some(&sam),
            Some(json!({"role": "admin"})),
            &[],
        )
        .await;
    assert!(r.status.is_client_error(), "can't change anything else");
    assert_eq!(
        h.get("/api/v1/auth/me", Some(&sam)).await.json()["role"],
        "user"
    );

    // Picture: any shape in, a small upright square JPEG out.
    let mut png = Vec::new();
    image::RgbImage::from_pixel(900, 600, image::Rgb([200, 30, 30]))
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .unwrap();
    let upload = |body: Vec<u8>| {
        let req = Request::builder()
            .method(Method::PUT)
            .uri("/api/v1/me/avatar")
            .header(header::AUTHORIZATION, format!("Bearer {sam}"))
            .header(header::CONTENT_TYPE, "application/octet-stream")
            .body(Body::from(body))
            .unwrap();
        h.app.clone().oneshot(req)
    };
    let r = upload(png).await.unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    let me: Value =
        serde_json::from_slice(&r.into_body().collect().await.unwrap().to_bytes()).unwrap();
    let url = me["avatarUrl"].as_str().unwrap().to_owned();
    assert!(
        url.starts_with("/api/v1/users/") && url.contains("?v="),
        "{url}"
    );
    let pic = h.get(&url, Some(&admin)).await;
    assert_eq!(pic.status, StatusCode::OK, "others see it too");
    let img = image::load_from_memory(&pic.body).unwrap();
    assert_eq!((img.width(), img.height()), (256, 256));
    assert_eq!(
        image::guess_format(&pic.body).unwrap(),
        image::ImageFormat::Jpeg
    );
    assert_eq!(h.get(&url, None).await.status, StatusCode::UNAUTHORIZED);

    let svg = b"<svg xmlns='http://www.w3.org/2000/svg'><script>alert(1)</script></svg>".to_vec();
    let r = upload(svg).await.unwrap();
    assert_eq!(
        r.status(),
        StatusCode::BAD_REQUEST,
        "only real raster pictures"
    );
    let r = upload(b"\x89PNG\r\n\x1a\nnot really".to_vec())
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::BAD_REQUEST);

    let r = h
        .send(Method::DELETE, "/api/v1/me/avatar", Some(&sam), None, &[])
        .await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(r.json()["avatarUrl"], Value::Null);
    assert_eq!(
        h.get(&url, Some(&admin)).await.status,
        StatusCode::NOT_FOUND
    );
}

/// The contract and the server agree on which routes need a sign-in: a route the contract
/// marks as open (`security: []`) answers without one, and every other route answers 401.
#[tokio::test]
async fn the_contract_says_which_routes_need_a_sign_in() {
    let h = harness().await;
    h.admin().await;
    let doc = serde_json::to_value(truckbed_api::openapi()).unwrap();
    let mut open = Vec::new();
    for (path, operations) in doc["paths"].as_object().unwrap() {
        for (method, operation) in operations.as_object().unwrap() {
            let Ok(method) = Method::from_bytes(method.to_uppercase().as_bytes()) else {
                panic!("{path}: unexpected key `{method}`");
            };
            let is_open = operation
                .get("security")
                .is_some_and(|s| s.as_array().is_some_and(Vec::is_empty));
            // Any value does for a path parameter: who's asking is checked first.
            let mut uri = String::new();
            for part in path.split('/').skip(1) {
                uri.push('/');
                uri.push_str(if part.starts_with('{') { "1" } else { part });
            }
            let status = h.send(method.clone(), &uri, None, None, &[]).await.status;
            if is_open {
                assert_ne!(status, StatusCode::UNAUTHORIZED, "{method} {path}");
                open.push(format!("{method} {path}"));
            } else {
                assert_eq!(status, StatusCode::UNAUTHORIZED, "{method} {path}");
            }
        }
    }
    for expected in [
        "GET /api/v1/setup",
        "POST /api/v1/setup",
        "POST /api/v1/auth/login",
        "GET /health",
    ] {
        assert!(open.iter().any(|o| o == expected), "{expected}: {open:?}");
    }
}

/// An account's username and its email address share one throttle, whatever case or padding
/// they're typed with.
#[tokio::test]
async fn sign_in_throttling_follows_the_account() {
    let h = harness().await;
    let admin = h.admin().await;
    let created = h
        .post(
            "/api/v1/users",
            Some(&admin),
            json!({"username": "sam", "password": "sam password 1", "allLibraries": true}),
        )
        .await;
    assert_eq!(created.status, StatusCode::CREATED);
    sqlx::query(
        "UPDATE users SET email = 'sam@example.com', email_verified = 1 WHERE username = 'sam'",
    )
    .execute(h.state.db.pool())
    .await
    .unwrap();
    assert_eq!(
        h.login(" Sam@Example.com ", "sam password 1").await.status,
        StatusCode::OK,
        "the address works as a login, padded or not"
    );

    // The harness allows three failures a minute. Three names for one account:
    for name in ["sam", "sam@example.com", "SAM@EXAMPLE.COM "] {
        assert_eq!(
            h.login(name, "wrong").await.status,
            StatusCode::UNAUTHORIZED,
            "{name}"
        );
    }
    // Locked: the right password is refused like a wrong one, under every name (a 429 here
    // would say which names are the same account).
    for name in ["sam", "sam@example.com"] {
        let r = h.login(name, "sam password 1").await;
        assert_eq!(r.status, StatusCode::UNAUTHORIZED, "{name}");
        assert_eq!(r.json()["code"], "invalid_credentials", "{name}");
    }
    // A name typed wrong too often is refused as such, whoever it belongs to.
    assert_eq!(
        h.login("sam@example.com", "sam password 1").await.status,
        StatusCode::TOO_MANY_REQUESTS
    );
    assert_eq!(
        h.login("nobody", "x").await.status,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        h.login("admin", "correct horse battery").await.status,
        StatusCode::OK,
        "other accounts aren't affected"
    );
}
