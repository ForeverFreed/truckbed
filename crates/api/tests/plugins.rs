//! The plugins API against the real probe plugin (`plugin-api/testing/probe`). The tests
//! that need it are ignored by default (`dev/truckbed check` runs them): `TRUCKBED_TEST_PLUGINS`
//! points at the built plugins.

use std::path::PathBuf;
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
use truckbed_db::Db;
use truckbed_events::EventBus;
use truckbed_library::{LibraryManager, NoMetadata, ScanOptions};

const SETUP_TOKEN: &str = "test-setup-token";

fn probe() -> Vec<u8> {
    let dir = std::env::var_os("TRUCKBED_TEST_PLUGINS")
        .expect("TRUCKBED_TEST_PLUGINS points at the built plugins (dev/scripts/plugins.sh)");
    let file = PathBuf::from(dir).join("truckbed_plugin_probe.wasm");
    std::fs::read(&file).unwrap_or_else(|e| panic!("{}: {e}", file.display()))
}

struct Harness {
    app: Router,
    state: AppState,
    config_file: PathBuf,
    _dir: tempfile::TempDir,
}

async fn harness(with_plugins: bool) -> Harness {
    let dir = tempfile::tempdir().unwrap();
    let config_file = dir.path().join("truckbed.toml");
    let db = Db::in_memory().await.unwrap();
    let bus = EventBus::default();
    let mut registry = truckbed_settings::SettingsRegistry::new();
    registry.reserve("plugin");
    let registry = Arc::new(registry);
    let plugins = if with_plugins {
        let (source_registry, source_file) = (registry.clone(), config_file.clone());
        let host = truckbed_plugin_host::PluginHost::start(
            db.clone(),
            &bus,
            dir.path().join("plugins"),
            Default::default(),
            Arc::new(move |id| {
                source_registry
                    .table(Some(&source_file), "plugin", id)
                    .unwrap()
            }),
        )
        .await
        .unwrap();
        Some(Arc::new(host))
    } else {
        None
    };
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
    let cache = dir.path().join("cache");
    let running = registry.load(None).unwrap().settings.to_json();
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
        image_cache: cache.clone(),
        subtitle_cache: cache.join("subtitles"),
        transcoder: truckbed_transcode::TranscodeManager::start(
            truckbed_transcode::TranscodeConfig {
                work_dir: cache.join("transcodes"),
                ..Default::default()
            },
            Arc::new(truckbed_transcode::Software {
                preset: "ultrafast".into(),
            }),
        )
        .unwrap(),
        max_transcode_height: None,
        hardware: Default::default(),
        settings: Some(truckbed_api::state::SettingsAdmin {
            registry,
            config_file: config_file.clone(),
            running,
            write_lock: tokio::sync::Mutex::new(()),
            account_policy: None,
        }),
        lifecycle: Default::default(),
        logs: Default::default(),
        startup_problems: vec![],
        accounts: Default::default(),
        plugins,
        stream_tokens: Default::default(),
    }));
    Harness {
        app: truckbed_api::router(state.clone()),
        state,
        config_file,
        _dir: dir,
    }
}

struct Resp {
    status: StatusCode,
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
        auth: &str,
        body: Body,
        extra: &[(&str, &str)],
    ) -> Resp {
        let mut req = Request::builder()
            .method(method)
            .uri(uri)
            .header(header::AUTHORIZATION, format!("Bearer {auth}"));
        for (k, v) in extra {
            req = req.header(*k, *v);
        }
        let response = self
            .app
            .clone()
            .oneshot(req.body(body).unwrap())
            .await
            .unwrap();
        let status = response.status();
        let body = response
            .into_body()
            .collect()
            .await
            .unwrap()
            .to_bytes()
            .to_vec();
        Resp { status, body }
    }

    async fn json(&self, method: Method, uri: &str, auth: &str, body: Option<Value>) -> Resp {
        self.json_with(method, uri, auth, body, &[]).await
    }

    async fn json_with(
        &self,
        method: Method,
        uri: &str,
        auth: &str,
        body: Option<Value>,
        extra: &[(&str, &str)],
    ) -> Resp {
        let mut headers = vec![("content-type", "application/json")];
        headers.extend_from_slice(extra);
        let body = body.map(|b| Body::from(b.to_string())).unwrap_or_default();
        self.send(method, uri, auth, body, &headers).await
    }

    async fn admin(&self) -> String {
        let req = Request::builder()
            .method(Method::POST)
            .uri("/api/v1/setup")
            .header("content-type", "application/json")
            .body(Body::from(
                json!({"setupToken": SETUP_TOKEN, "username": "admin", "password": "correct horse battery"})
                    .to_string(),
            ))
            .unwrap();
        let response = self.app.clone().oneshot(req).await.unwrap();
        assert_eq!(response.status(), StatusCode::CREATED);
        let body = response.into_body().collect().await.unwrap().to_bytes();
        let v: Value = serde_json::from_slice(&body).unwrap();
        v["token"].as_str().unwrap().to_owned()
    }

    async fn user(&self, admin: &str) -> String {
        let r = self
            .json(
                Method::POST,
                "/api/v1/users",
                admin,
                Some(json!({"username": "viewer", "password": "viewer password 1", "allLibraries": true})),
            )
            .await;
        assert_eq!(r.status, StatusCode::CREATED, "{:?}", r.json());
        let req = Request::builder()
            .method(Method::POST)
            .uri("/api/v1/auth/login")
            .header("content-type", "application/json")
            .body(Body::from(
                json!({"username": "viewer", "password": "viewer password 1"}).to_string(),
            ))
            .unwrap();
        let response = self.app.clone().oneshot(req).await.unwrap();
        let body = response.into_body().collect().await.unwrap().to_bytes();
        let v: Value = serde_json::from_slice(&body).unwrap();
        v["token"].as_str().unwrap().to_owned()
    }
}

#[tokio::test]
async fn plugins_can_be_turned_off() {
    let h = harness(false).await;
    let admin = h.admin().await;
    let r = h.json(Method::GET, "/api/v1/plugins", &admin, None).await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(
        r.json(),
        json!({"enabled": false, "directory": null, "plugins": [], "broken": []})
    );
    let r = h
        .send(
            Method::POST,
            "/api/v1/plugins",
            &admin,
            Body::from("x"),
            &[],
        )
        .await;
    assert_eq!(r.status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(r.json()["code"], "plugins_disabled");
}

#[tokio::test]
#[ignore = "needs TRUCKBED_TEST_PLUGINS (dev/truckbed check sets it)"]
async fn install_approve_configure_and_remove_a_plugin() {
    let bytes = probe();
    let h = harness(true).await;
    let admin = h.admin().await;
    let viewer = h.user(&admin).await;

    // Admins only.
    let r = h.json(Method::GET, "/api/v1/plugins", &viewer, None).await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
    let r = h
        .send(
            Method::POST,
            "/api/v1/plugins",
            &viewer,
            Body::from(bytes.clone()),
            &[],
        )
        .await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);

    // Not a plugin.
    let r = h
        .send(
            Method::POST,
            "/api/v1/plugins",
            &admin,
            Body::from("junk"),
            &[],
        )
        .await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    assert_eq!(r.json()["code"], "invalid_plugin");

    // Install: bigger than the default body limit is fine.
    let r = h
        .send(
            Method::POST,
            "/api/v1/plugins",
            &admin,
            Body::from(bytes),
            &[("content-type", "application/wasm")],
        )
        .await;
    assert_eq!(r.status, StatusCode::CREATED, "{:?}", r.json());
    let p = r.json();
    assert_eq!(p["id"], "probe");
    assert_eq!(p["state"], "disabled");
    assert_eq!(p["hasSettings"], true);
    assert_eq!(p["provides"], json!(["events", "metadata", "tasks"]));
    assert_eq!(
        p["capabilities"],
        json!({"network": ["127.0.0.1"], "storage": true, "events": ["item_added", "library_scan_finished"]})
    );
    assert_eq!(
        p["tasks"][0],
        json!({"name": "echo", "title": "Echo the settings", "intervalMinutes": 60, "lastRunAt": null})
    );
    let list = h
        .json(Method::GET, "/api/v1/plugins", &admin, None)
        .await
        .json();
    assert_eq!(list["enabled"], true);
    assert_eq!(list["plugins"].as_array().unwrap().len(), 1);

    // Tasks only run while it's on.
    let r = h
        .json(
            Method::POST,
            "/api/v1/plugins/probe/tasks/echo",
            &admin,
            None,
        )
        .await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    assert_eq!(r.json()["code"], "plugin_not_running");

    // Approving less than it asks for is refused.
    let r = h
        .json(
            Method::POST,
            "/api/v1/plugins/probe/enable",
            &admin,
            Some(json!({"capabilities": {"network": ["127.0.0.1"], "storage": true}})),
        )
        .await;
    assert_eq!(r.status, StatusCode::CONFLICT);
    assert_eq!(r.json()["code"], "capabilities_changed");
    let r = h
        .json(
            Method::POST,
            "/api/v1/plugins/probe/enable",
            &admin,
            Some(json!({"capabilities": p["capabilities"]})),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.json());
    assert_eq!(r.json()["state"], "enabled");

    // Settings: schema with env names, defaults, saving with a version, secrets masked.
    let view = h
        .json(Method::GET, "/api/v1/plugins/probe/settings", &admin, None)
        .await
        .json();
    assert_eq!(
        view["schema"]["properties"]["token"]["x-env"],
        "TRUCKBED__PLUGIN__PROBE__TOKEN"
    );
    assert_eq!(view["values"], json!({}));
    assert_eq!(view["error"], Value::Null);
    let version = view["version"].as_str().unwrap().to_owned();
    let r = h
        .json_with(
            Method::PUT,
            "/api/v1/plugins/probe/settings",
            &admin,
            Some(json!({"url": "http://127.0.0.1:1/x", "token": "s3cret", "count": 4})),
            &[("if-match", &version)],
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.json());
    let view = r.json();
    assert_eq!(view["values"]["token"], "********");
    assert_eq!(view["values"]["count"], 4);
    let text = std::fs::read_to_string(&h.config_file).unwrap();
    assert!(
        text.contains("[plugin.probe]") && text.contains("s3cret"),
        "{text}"
    );

    // Someone else saved in between: 412. Invalid values: 400, nothing written.
    let r = h
        .json_with(
            Method::PUT,
            "/api/v1/plugins/probe/settings",
            &admin,
            Some(json!({"count": 5})),
            &[("if-match", &version)],
        )
        .await;
    assert_eq!(r.status, StatusCode::PRECONDITION_FAILED);
    let r = h
        .json(
            Method::PUT,
            "/api/v1/plugins/probe/settings",
            &admin,
            Some(json!({"count": 50, "token": "********"})),
        )
        .await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    assert!(r.json()["message"].as_str().unwrap().contains("at most 10"));
    assert_eq!(std::fs::read_to_string(&h.config_file).unwrap(), text);
    let r = h
        .json(
            Method::PUT,
            "/api/v1/plugins/probe/settings",
            &admin,
            Some(json!({"colour": "red"})),
        )
        .await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);

    // The change is in the settings history, secret masked.
    let audit = h
        .json(Method::GET, "/api/v1/settings/audit", &admin, None)
        .await
        .json();
    let changes = &audit[0]["changes"];
    assert!(
        changes
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["section"] == "plugin.probe"
                && c["key"] == "token"
                && c["to"] == "********"),
        "{audit}"
    );

    // The plugin sees the new settings (echo stores them).
    let r = h
        .json(
            Method::POST,
            "/api/v1/plugins/probe/tasks/echo",
            &admin,
            None,
        )
        .await;
    assert_eq!(r.status, StatusCode::ACCEPTED);
    let mut echoed = None;
    for _ in 0..200 {
        echoed = truckbed_db::plugins::storage_get(&h.state.db, "probe", "settings")
            .await
            .unwrap();
        if echoed.is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    let echoed: Value = serde_json::from_slice(&echoed.expect("task ran")).unwrap();
    assert_eq!(
        echoed,
        json!({"url": "http://127.0.0.1:1/x", "token": "s3cret", "count": 4})
    );
    let r = h
        .json(
            Method::POST,
            "/api/v1/plugins/probe/tasks/nope",
            &admin,
            None,
        )
        .await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);

    // Export: the plugin's settings without the secret.
    let r = h
        .json(Method::GET, "/api/v1/settings/export", &admin, None)
        .await;
    let exported = String::from_utf8(r.body).unwrap();
    assert!(
        exported.contains("[plugin.probe]") && exported.contains("count = 4"),
        "{exported}"
    );
    assert!(!exported.contains("s3cret"), "{exported}");

    // Problems: a failing task leaves it running; invalid settings are reported.
    std::fs::write(&h.config_file, text.replace("count = 4", "count = 40")).unwrap();
    h.state
        .plugins
        .as_ref()
        .unwrap()
        .reload_settings("probe")
        .await;
    let p = h
        .json(Method::GET, "/api/v1/plugins/probe", &admin, None)
        .await
        .json();
    assert_eq!(p["state"], "misconfigured");
    assert!(p["error"].as_str().unwrap().contains("at most 10"));
    let problems = h
        .json(Method::GET, "/api/v1/system/problems", &admin, None)
        .await
        .json();
    let problem = problems
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["code"] == "plugin_misconfigured")
        .unwrap_or_else(|| panic!("{problems}"));
    assert_eq!(problem["params"]["pluginId"], "probe");

    let r = h
        .json(Method::POST, "/api/v1/plugins/probe/disable", &admin, None)
        .await;
    assert_eq!(r.json()["state"], "disabled");
    let r = h
        .json(Method::DELETE, "/api/v1/plugins/probe", &admin, None)
        .await;
    assert_eq!(r.status, StatusCode::NO_CONTENT);
    let r = h
        .json(Method::GET, "/api/v1/plugins/probe", &admin, None)
        .await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    let r = h
        .json(Method::GET, "/api/v1/plugins/probe/settings", &admin, None)
        .await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
}
