//! End-to-end API flows against an in-memory database and a temp library folder.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::http::{Method, Request, StatusCode, header};
use http_body_util::BodyExt;
use nitrate_api::{AppState, AppStateInner, AuthConfig};
use nitrate_auth::LoginLimiter;
use nitrate_db::Db;
use nitrate_events::EventBus;
use nitrate_library::{LibraryManager, NoMetadata, ScanOptions};
use serde_json::{Value, json};
use tower::ServiceExt;

const SETUP_TOKEN: &str = "test-setup-token";

struct Harness {
    app: Router,
    state: AppState,
    media: tempfile::TempDir,
    _cache: tempfile::TempDir,
}

async fn harness() -> Harness {
    let db = Db::in_memory().await.unwrap();
    let bus = EventBus::default();
    let manager = LibraryManager::start(
        db.clone(),
        bus.clone(),
        ScanOptions {
            ffprobe_path: "/nonexistent/ffprobe".into(),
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
    }));
    Harness {
        app: nitrate_api::router(state.clone()),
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
    // <video src> can't send headers: token in the query works for GET.
    let via_query = h
        .get(&format!("/api/v1/items/{item}/stream?token={admin}"), None)
        .await;
    assert_eq!(via_query.status, StatusCode::OK);
    assert_eq!(via_query.body.len(), 16);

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
    let cookie = format!("nitrate_session={admin}");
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
    let lib = nitrate_db::libraries::create(
        &h.state.db,
        "Movies",
        nitrate_core::model::LibraryKind::Movies,
        &[h.media.path().to_string_lossy().into_owned()],
    )
    .await
    .unwrap();
    h.state.library.scan(lib, false).await.unwrap();
    let item =
        nitrate_db::items::list_by_kind(&h.state.db, lib, nitrate_core::model::ItemKind::Movie)
            .await
            .unwrap()[0]
            .id;
    // NoMetadata is used here, so register the local poster directly.
    nitrate_db::items::set_image(
        &h.state.db,
        item,
        nitrate_core::model::ImageKind::Poster,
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
