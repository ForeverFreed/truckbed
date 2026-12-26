//! The plugins API against real plugins (`plugin-api/testing/probe`, and
//! `plugin-api/examples/webhook` as one without routes). The tests that need them are
//! ignored by default (`dev/truckbed check` runs them): `TRUCKBED_TEST_PLUGINS` points at the
//! built plugins.

use std::path::PathBuf;
use std::task::Poll;
use std::time::Duration;

use crate::common::{Harness, Resp, wait_for};
use axum::body::Body;
use axum::http::{Method, StatusCode, header};
use serde_json::{Value, json};

fn built(name: &str) -> Vec<u8> {
    let dir = std::env::var_os("TRUCKBED_TEST_PLUGINS")
        .expect("TRUCKBED_TEST_PLUGINS points at the built plugins (dev/scripts/plugins.sh)");
    let file = PathBuf::from(dir).join(format!("truckbed_plugin_{name}.wasm"));
    std::fs::read(&file).unwrap_or_else(|e| panic!("{}: {e}", file.display()))
}

pub fn probe() -> Vec<u8> {
    built("probe")
}

/// The settings API with the `plugin` section, and a plugin host when `with_plugins`.
async fn harness(with_plugins: bool) -> Harness {
    let mut registry = truckbed_settings::SettingsRegistry::new();
    registry.reserve("plugin");
    let builder = Harness::builder().settings(registry);
    if with_plugins {
        builder.plugins().build().await
    } else {
        builder.build().await
    }
}

/// [`harness`] with plugins and these limits.
async fn harness_with(limits: truckbed_plugin_host::Limits) -> Harness {
    let mut registry = truckbed_settings::SettingsRegistry::new();
    registry.reserve("plugin");
    Harness::builder()
        .settings(registry)
        .plugin_limits(limits)
        .build()
        .await
}

/// Creates a user and returns their token.
async fn viewer(h: &Harness, admin: &str) -> String {
    let r = h
        .post(
            "/api/v1/users",
            Some(admin),
            json!({"username": "viewer", "password": "viewer password 1"}),
        )
        .await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text());
    h.login("viewer", "viewer password 1").await.json_ok()["token"]
        .as_str()
        .unwrap()
        .to_owned()
}

#[tokio::test]
async fn plugins_can_be_turned_off() {
    let h = harness(false).await;
    let admin = h.admin().await;
    let r = h
        .send(Method::GET, "/api/v1/plugins", Some(&admin), None, &[])
        .await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(
        r.json(),
        json!({"enabled": false, "directory": null, "plugins": [], "broken": [], "allowScripts": false})
    );
    let r = h
        .send_body(
            Method::POST,
            "/api/v1/plugins",
            Some(&admin),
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
    let viewer = viewer(&h, &admin).await;

    // Admins only.
    let r = h
        .send(Method::GET, "/api/v1/plugins", Some(&viewer), None, &[])
        .await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
    let r = h
        .send_body(
            Method::POST,
            "/api/v1/plugins",
            Some(&viewer),
            Body::from(bytes.clone()),
            &[],
        )
        .await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);

    // Not a plugin.
    let r = h
        .send_body(
            Method::POST,
            "/api/v1/plugins",
            Some(&admin),
            Body::from("junk"),
            &[],
        )
        .await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    assert_eq!(r.json()["code"], "invalid_plugin");

    // Install: bigger than the default body limit is fine.
    let r = h
        .send_body(
            Method::POST,
            "/api/v1/plugins",
            Some(&admin),
            Body::from(bytes),
            &[("content-type", "application/wasm")],
        )
        .await;
    assert_eq!(r.status, StatusCode::CREATED, "{:?}", r.json());
    let p = r.json();
    assert_eq!(p["id"], "probe");
    assert_eq!(p["state"], "disabled");
    assert_eq!(p["hasSettings"], true);
    assert_eq!(
        p["provides"],
        json!(["events", "metadata", "routes", "tasks", "ui"])
    );
    assert_eq!(
        p["capabilities"],
        json!({"network": ["127.0.0.1"], "storage": true, "events": ["item_added", "library_scan_finished"], "routes": true, "ui": true, "scripts": true})
    );
    assert_eq!(p["routes"].as_array().unwrap().len(), 14);
    assert_eq!(
        p["ui"],
        json!({
            "slots": [{"slot": "search_results", "title": "Probe results", "route": "/search"}],
            "pages": [
                {"id": "probe_page", "title": "Probe page", "route": "/ui/page"},
                {"id": "probe_admin", "title": "Probe admin", "route": "/ui/admin"},
            ],
            "scripts": [{"route": "/ui/script.js"}],
        })
    );
    assert_eq!(
        p["routes"][2],
        json!({"path": "/admin", "methods": ["GET"], "permission": "manage_plugins"})
    );
    assert_eq!(
        p["routes"][0],
        json!({"path": "/echo", "methods": ["GET", "POST", "PUT", "PATCH", "DELETE"], "permission": null})
    );
    assert_eq!(
        p["tasks"][0],
        json!({"name": "echo", "title": "Echo the settings", "intervalMinutes": 60, "lastRunAt": null})
    );
    let list = h
        .send(Method::GET, "/api/v1/plugins", Some(&admin), None, &[])
        .await
        .json_ok();
    assert_eq!(list["enabled"], true);
    assert_eq!(list["plugins"].as_array().unwrap().len(), 1);

    // Tasks only run while it's on.
    let r = h
        .send(
            Method::POST,
            "/api/v1/plugins/probe/tasks/echo",
            Some(&admin),
            None,
            &[],
        )
        .await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    assert_eq!(r.json()["code"], "plugin_not_running");

    // Approving less than it asks for is refused.
    let r = h
        .send(
            Method::POST,
            "/api/v1/plugins/probe/enable",
            Some(&admin),
            Some(json!({"capabilities": {"network": ["127.0.0.1"], "storage": true}})),
            &[],
        )
        .await;
    assert_eq!(r.status, StatusCode::CONFLICT);
    assert_eq!(r.json()["code"], "capabilities_changed");
    // Everything but answering requests isn't enough either.
    let mut without_routes = p["capabilities"].clone();
    without_routes["routes"] = false.into();
    let r = h
        .send(
            Method::POST,
            "/api/v1/plugins/probe/enable",
            Some(&admin),
            Some(json!({"capabilities": without_routes})),
            &[],
        )
        .await;
    assert_eq!(r.status, StatusCode::CONFLICT);
    assert_eq!(r.json()["code"], "capabilities_changed");
    let r = h
        .send(
            Method::POST,
            "/api/v1/plugins/probe/enable",
            Some(&admin),
            Some(json!({"capabilities": p["capabilities"]})),
            &[],
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.json());
    assert_eq!(r.json()["state"], "enabled");

    // Settings: schema with env names, defaults, saving with a version, secrets masked.
    let view = h
        .send(
            Method::GET,
            "/api/v1/plugins/probe/settings",
            Some(&admin),
            None,
            &[],
        )
        .await
        .json_ok();
    assert_eq!(
        view["schema"]["properties"]["token"]["x-env"],
        "TRUCKBED__PLUGIN__PROBE__TOKEN"
    );
    assert_eq!(view["values"], json!({}));
    assert_eq!(view["error"], Value::Null);
    let version = view["version"].as_str().unwrap().to_owned();
    let r = h
        .send(
            Method::PUT,
            "/api/v1/plugins/probe/settings",
            Some(&admin),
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
        .send(
            Method::PUT,
            "/api/v1/plugins/probe/settings",
            Some(&admin),
            Some(json!({"count": 5})),
            &[("if-match", &version)],
        )
        .await;
    assert_eq!(r.status, StatusCode::PRECONDITION_FAILED);
    let r = h
        .send(
            Method::PUT,
            "/api/v1/plugins/probe/settings",
            Some(&admin),
            Some(json!({"count": 50, "token": "********"})),
            &[],
        )
        .await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    assert!(r.json()["message"].as_str().unwrap().contains("at most 10"));
    assert_eq!(std::fs::read_to_string(&h.config_file).unwrap(), text);
    let r = h
        .send(
            Method::PUT,
            "/api/v1/plugins/probe/settings",
            Some(&admin),
            Some(json!({"color": "red"})),
            &[],
        )
        .await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);

    // The change is in the settings history, secret masked.
    let audit = h
        .send(
            Method::GET,
            "/api/v1/settings/audit",
            Some(&admin),
            None,
            &[],
        )
        .await
        .json_ok();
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
        .send(
            Method::POST,
            "/api/v1/plugins/probe/tasks/echo",
            Some(&admin),
            None,
            &[],
        )
        .await;
    assert_eq!(r.status, StatusCode::ACCEPTED);
    let echoed = wait_for("the echo task to run", Duration::from_secs(5), async || {
        truckbed_db::plugins::storage_get(&h.state.db, "probe", "settings")
            .await
            .unwrap()
            .ok_or_else(|| "nothing stored yet".to_owned())
    })
    .await;
    let echoed: Value = serde_json::from_slice(&echoed).unwrap();
    assert_eq!(
        echoed,
        json!({"url": "http://127.0.0.1:1/x", "token": "s3cret", "count": 4})
    );
    let r = h
        .send(
            Method::POST,
            "/api/v1/plugins/probe/tasks/nope",
            Some(&admin),
            None,
            &[],
        )
        .await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);

    // Export: the plugin's settings without the secret.
    let r = h
        .send(
            Method::GET,
            "/api/v1/settings/export",
            Some(&admin),
            None,
            &[],
        )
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
        .send(
            Method::GET,
            "/api/v1/plugins/probe",
            Some(&admin),
            None,
            &[],
        )
        .await
        .json_ok();
    assert_eq!(p["state"], "misconfigured");
    assert!(p["error"].as_str().unwrap().contains("at most 10"));
    let problems = h
        .send(
            Method::GET,
            "/api/v1/system/problems",
            Some(&admin),
            None,
            &[],
        )
        .await
        .json_ok();
    let problem = problems
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["code"] == "plugin_misconfigured")
        .unwrap_or_else(|| panic!("{problems}"));
    assert_eq!(problem["params"]["pluginId"], "probe");

    let r = h
        .send(
            Method::POST,
            "/api/v1/plugins/probe/disable",
            Some(&admin),
            None,
            &[],
        )
        .await;
    assert_eq!(r.json_ok()["state"], "disabled");
    let r = h
        .send(
            Method::DELETE,
            "/api/v1/plugins/probe",
            Some(&admin),
            None,
            &[],
        )
        .await;
    assert_eq!(r.status, StatusCode::NO_CONTENT);
    let r = h
        .send(
            Method::GET,
            "/api/v1/plugins/probe",
            Some(&admin),
            None,
            &[],
        )
        .await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    let r = h
        .send(
            Method::GET,
            "/api/v1/plugins/probe/settings",
            Some(&admin),
            None,
            &[],
        )
        .await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
}

/// Installs the probe and turns it on; returns the admin's token.
async fn running_probe(h: &Harness) -> String {
    let admin = h.admin().await;
    let r = h
        .send_body(
            Method::POST,
            "/api/v1/plugins",
            Some(&admin),
            Body::from(probe()),
            &[],
        )
        .await;
    let p = r.json_at(StatusCode::CREATED);
    let r = h
        .send(
            Method::POST,
            "/api/v1/plugins/probe/enable",
            Some(&admin),
            Some(json!({"capabilities": p["capabilities"]})),
            &[],
        )
        .await;
    assert_eq!(r.json_ok()["state"], "enabled");
    admin
}

/// How many times the probe's routes were called (it counts them in its storage).
async fn probe_calls(h: &Harness) -> u32 {
    truckbed_db::plugins::storage_get(&h.state.db, "probe", "http_calls")
        .await
        .unwrap()
        .map_or(0, |v| String::from_utf8(v).unwrap().parse().unwrap())
}

fn header_of<'a>(r: &'a Resp, name: &str) -> Option<&'a str> {
    r.headers.get(name).map(|v| v.to_str().unwrap())
}

#[tokio::test]
#[ignore = "needs TRUCKBED_TEST_PLUGINS (dev/truckbed check sets it)"]
async fn plugin_routes_answer_signed_in_accounts() {
    let h = harness(true).await;
    let admin = h.admin().await;
    let viewer = viewer(&h, &admin).await;
    let get =
        async |path: &str, token: Option<&str>| h.send(Method::GET, path, token, None, &[]).await;

    // Installed but off: unavailable, the plugin isn't asked.
    let r = h
        .send_body(
            Method::POST,
            "/api/v1/plugins",
            Some(&admin),
            Body::from(probe()),
            &[],
        )
        .await;
    let p = r.json_at(StatusCode::CREATED);
    let r = get("/api/v1/plugins/probe/http/echo", Some(&viewer)).await;
    assert_eq!(
        r.json_at(StatusCode::SERVICE_UNAVAILABLE)["code"],
        "plugin_unavailable"
    );
    let r = h
        .send(
            Method::POST,
            "/api/v1/plugins/probe/enable",
            Some(&admin),
            Some(json!({"capabilities": p["capabilities"]})),
            &[],
        )
        .await;
    assert_eq!(r.json_ok()["state"], "enabled");

    // Signed out, an unknown plugin, and what the manifest doesn't list: the plugin isn't asked.
    let r = get("/api/v1/plugins/probe/http/echo", None).await;
    assert_eq!(r.json_at(StatusCode::UNAUTHORIZED)["code"], "unauthorized");
    let r = get("/api/v1/plugins/nope/http/echo", Some(&viewer)).await;
    assert_eq!(r.json_at(StatusCode::NOT_FOUND)["code"], "not_found");
    for (method, path) in [
        (Method::GET, "/api/v1/plugins/probe/http/nope"),
        (Method::GET, "/api/v1/plugins/probe/http/echo/more"),
        (Method::GET, "/api/v1/plugins/probe/http/files/../admin"),
        (Method::GET, "/api/v1/plugins/probe/http/files/%2e%2e/admin"),
        (Method::GET, "/api/v1/plugins/probe/http/"),
        (Method::POST, "/api/v1/plugins/probe/http/admin"),
        (Method::OPTIONS, "/api/v1/plugins/probe/http/echo"),
    ] {
        let r = h.send(method.clone(), path, Some(&viewer), None, &[]).await;
        assert_eq!(
            r.status,
            StatusCode::NOT_FOUND,
            "{method} {path}: {}",
            r.text()
        );
    }
    // A permission the caller doesn't hold.
    let r = get("/api/v1/plugins/probe/http/admin", Some(&viewer)).await;
    assert_eq!(r.json_at(StatusCode::FORBIDDEN)["code"], "forbidden");
    assert_eq!(probe_calls(&h).await, 0, "the plugin was never called");

    // What the plugin sees: method, path, query without stream tokens, three headers, body,
    // and who calls. No cookies, no Authorization.
    let r = h
        .send_body(
            Method::PUT,
            "/api/v1/plugins/probe/http/echo?q=a+b&st=secret-token&x=%26",
            Some(&viewer),
            Body::from("the body"),
            &[
                ("content-type", "text/plain"),
                ("accept", "application/json"),
                ("accept-language", "de-DE"),
                ("cookie", "truckbed_session=a-session"),
                ("x-forwarded-for", "10.0.0.1"),
                ("user-agent", "test"),
            ],
        )
        .await;
    let echoed = r.json_ok();
    assert_eq!(probe_calls(&h).await, 1);
    let me = h.get("/api/v1/auth/me", Some(&viewer)).await.json_ok();
    assert_eq!(
        echoed,
        json!({
            "method": "PUT",
            "path": "/echo",
            "query": "q=a+b&x=%26",
            "headers": [["content-type", "text/plain"], ["accept", "application/json"], ["accept-language", "de-DE"]],
            "body": "the body",
            "caller": {"userId": me["id"], "username": "viewer", "displayName": me["displayName"], "permissions": []},
        })
    );
    // A prefix route gets the whole path, as sent.
    let r = get("/api/v1/plugins/probe/http/files/a/b%20c", Some(&viewer)).await;
    assert_eq!(r.json_ok()["path"], "/files/a/b%20c");
    // The admin holds the permission, and the plugin is told so.
    let r = get("/api/v1/plugins/probe/http/admin", Some(&admin)).await;
    assert_eq!(
        r.json_ok()["caller"]["permissions"],
        json!(["manage_users", "manage_libraries", "manage_plugins"])
    );

    // Cookie sign-in follows the same cross-origin rule as every other route.
    let cookie = format!("truckbed_session={viewer}");
    let r = h
        .send(
            Method::POST,
            "/api/v1/plugins/probe/http/echo",
            None,
            None,
            &[
                ("cookie", &cookie),
                ("origin", "https://evil.example"),
                ("host", "localhost"),
            ],
        )
        .await;
    assert_eq!(r.json_at(StatusCode::FORBIDDEN)["code"], "forbidden");
    let r = h
        .send(
            Method::POST,
            "/api/v1/plugins/probe/http/echo",
            None,
            None,
            &[
                ("cookie", &cookie),
                ("origin", "http://localhost"),
                ("host", "localhost"),
            ],
        )
        .await;
    assert_eq!(r.json_ok()["headers"], json!([]));

    // What the caller gets: only the allowed headers, always sandboxed.
    let r = get("/api/v1/plugins/probe/http/headers", Some(&viewer)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    assert_eq!(r.text(), "headers");
    for dropped in [
        "set-cookie",
        "location",
        "access-control-allow-origin",
        "x-probe",
    ] {
        assert_eq!(header_of(&r, dropped), None, "{dropped}");
    }
    assert_eq!(
        header_of(&r, "content-type"),
        Some("text/plain; charset=utf-8")
    );
    assert_eq!(header_of(&r, "cache-control"), Some("max-age=60"));
    assert_eq!(header_of(&r, "etag"), Some("\"probe\""));
    assert_eq!(header_of(&r, "content-language"), Some("en"));
    assert_eq!(header_of(&r, "content-disposition"), Some("inline"));
    assert_eq!(
        header_of(&r, "last-modified"),
        Some("Mon, 07 Dec 2026 00:00:00 GMT")
    );
    assert_eq!(header_of(&r, "content-security-policy"), Some("sandbox"));
    assert_eq!(
        r.headers
            .get_all(header::CONTENT_SECURITY_POLICY)
            .iter()
            .count(),
        1
    );
    assert_eq!(header_of(&r, "x-content-type-options"), Some("nosniff"));
    let r = get("/api/v1/plugins/probe/http/page", Some(&viewer)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    assert_eq!(
        header_of(&r, "content-type"),
        Some("text/html; charset=utf-8")
    );
    assert_eq!(header_of(&r, "content-security-policy"), Some("sandbox"));
    assert_eq!(header_of(&r, "x-content-type-options"), Some("nosniff"));
    assert!(r.text().contains("Probe page"));

    // Any status but redirects; the plugin's Location never reaches the caller.
    let r = get("/api/v1/plugins/probe/http/status?code=418", Some(&viewer)).await;
    assert_eq!(r.status, StatusCode::IM_A_TEAPOT, "{}", r.text());
    assert_eq!(header_of(&r, "location"), None);
    for code in ["302", "301", "100", "600"] {
        let r = get(
            &format!("/api/v1/plugins/probe/http/status?code={code}"),
            Some(&viewer),
        )
        .await;
        assert_eq!(
            r.json_at(StatusCode::BAD_GATEWAY)["code"],
            "plugin_failed",
            "{code}"
        );
        assert_eq!(header_of(&r, "location"), None);
    }
    // Too large an answer.
    let r = get("/api/v1/plugins/probe/http/huge", Some(&viewer)).await;
    let body = r.json_at(StatusCode::BAD_GATEWAY);
    assert_eq!(body["code"], "plugin_failed");
    assert!(
        body["message"].as_str().unwrap().contains("16 MiB"),
        "{body}"
    );
    // Too large a request: refused before the plugin is asked.
    let before = probe_calls(&h).await;
    let r = h
        .send_body(
            Method::POST,
            "/api/v1/plugins/probe/http/echo",
            Some(&viewer),
            Body::from(vec![b'x'; (1 << 20) + 1]),
            &[],
        )
        .await;
    assert_eq!(
        r.json_at(StatusCode::PAYLOAD_TOO_LARGE)["code"],
        "payload_too_large"
    );
    let r = h
        .send_body(
            Method::POST,
            "/api/v1/plugins/probe/http/echo",
            Some(&viewer),
            Body::from(vec![b'x'; 1 << 20]),
            &[],
        )
        .await;
    assert_eq!(r.json_ok()["body"].as_str().unwrap().len(), 1 << 20);
    assert_eq!(probe_calls(&h).await, before + 1);

    // An error from the plugin is a 502; it keeps running.
    let r = get("/api/v1/plugins/probe/http/fail", Some(&viewer)).await;
    let body = r.json_at(StatusCode::BAD_GATEWAY);
    assert_eq!(body["code"], "plugin_failed");
    assert!(
        body["message"]
            .as_str()
            .unwrap()
            .contains("probe route failed"),
        "{body}"
    );
    let p = get("/api/v1/plugins/probe", Some(&admin)).await.json_ok();
    assert_eq!(
        (p["state"].clone(), p["error"].clone()),
        (json!("enabled"), Value::Null)
    );

    // Crashes count: the third in a row turns it off.
    for _ in 0..3 {
        let r = get("/api/v1/plugins/probe/http/panic", Some(&viewer)).await;
        assert_eq!(r.json_at(StatusCode::BAD_GATEWAY)["code"], "plugin_failed");
    }
    let p = get("/api/v1/plugins/probe", Some(&admin)).await.json_ok();
    assert_eq!(p["state"], "disabled");
    let r = get("/api/v1/plugins/probe/http/echo", Some(&viewer)).await;
    assert_eq!(
        r.json_at(StatusCode::SERVICE_UNAVAILABLE)["code"],
        "plugin_unavailable"
    );
}

/// Sends a request on its own task (the harness can't be shared with one).
fn spawn_get(h: &Harness, uri: &str, token: &str) -> tokio::task::JoinHandle<(StatusCode, Value)> {
    use http_body_util::BodyExt;
    use tower::ServiceExt;
    let app = h.app.clone();
    let request = axum::http::Request::builder()
        .uri(uri)
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .body(Body::empty())
        .unwrap();
    tokio::spawn(async move {
        let response = app.oneshot(request).await.unwrap();
        let status = response.status();
        let body = response.into_body().collect().await.unwrap().to_bytes();
        (status, serde_json::from_slice(&body).unwrap())
    })
}

// One thread: wasm that spins must still let the rest of the server run.
#[tokio::test]
#[ignore = "needs TRUCKBED_TEST_PLUGINS (dev/truckbed check sets it)"]
async fn slow_and_busy_plugin_routes() {
    let h = harness_with(truckbed_plugin_host::Limits {
        route: Duration::from_secs(2),
        route_wait: Duration::from_millis(100),
        ..Default::default()
    })
    .await;
    let admin = running_probe(&h).await;
    let slow = spawn_get(&h, "/api/v1/plugins/probe/http/slow", &admin);
    // The slow call counted itself, then started to spin: the plugin is busy.
    wait_for(
        "the slow call to start",
        Duration::from_secs(10),
        async || match probe_calls(&h).await {
            1 => Ok(()),
            n => Err(format!("{n} calls")),
        },
    )
    .await;
    let r = h
        .send(
            Method::GET,
            "/api/v1/plugins/probe/http/echo",
            Some(&admin),
            None,
            &[],
        )
        .await;
    assert_eq!(
        r.json_at(StatusCode::SERVICE_UNAVAILABLE)["code"],
        "plugin_busy"
    );
    // The slow call runs out of time.
    let (status, body) = slow.await.unwrap();
    assert_eq!(status, StatusCode::BAD_GATEWAY, "{body}");
    assert_eq!(body["code"], "plugin_failed");
    assert!(
        body["message"].as_str().unwrap().contains("out of time"),
        "{body}"
    );
    let r = h
        .send(
            Method::GET,
            "/api/v1/plugins/probe/http/echo",
            Some(&admin),
            None,
            &[],
        )
        .await;
    assert_eq!(r.json_ok()["path"], "/echo");

    // Turned off: unavailable.
    let r = h
        .send(
            Method::POST,
            "/api/v1/plugins/probe/disable",
            Some(&admin),
            None,
            &[],
        )
        .await;
    assert_eq!(r.json_ok()["state"], "disabled");
    let r = h
        .send(
            Method::GET,
            "/api/v1/plugins/probe/http/echo",
            Some(&admin),
            None,
            &[],
        )
        .await;
    assert_eq!(
        r.json_at(StatusCode::SERVICE_UNAVAILABLE)["code"],
        "plugin_unavailable"
    );
}

/// Saving a plugin's settings holds the server's settings lock, so it mustn't wait for the
/// plugin's call: that one is stopped.
#[tokio::test]
#[ignore = "needs TRUCKBED_TEST_PLUGINS (dev/truckbed check sets it)"]
async fn saving_settings_does_not_wait_for_a_running_call() {
    let h = harness(true).await;
    let admin = running_probe(&h).await;
    let slow = spawn_get(&h, "/api/v1/plugins/probe/http/slow", &admin);
    wait_for(
        "the slow call to start",
        Duration::from_secs(10),
        async || match probe_calls(&h).await {
            1 => Ok(()),
            n => Err(format!("{n} calls")),
        },
    )
    .await;
    let save = h.send(
        Method::PUT,
        "/api/v1/plugins/probe/settings",
        Some(&admin),
        Some(json!({"count": 4})),
        &[],
    );
    let r = tokio::time::timeout(Duration::from_secs(10), save)
        .await
        .expect("the settings are saved while the call runs");
    assert_eq!(r.json_ok()["values"]["count"], 4);
    let (status, body) = slow.await.unwrap();
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{body}");
    assert_eq!(body["code"], "plugin_unavailable");

    // It isn't the plugin's failure: no problem is listed, and it runs with the new values.
    let p = h
        .send(
            Method::GET,
            "/api/v1/plugins/probe",
            Some(&admin),
            None,
            &[],
        )
        .await
        .json_ok();
    assert_eq!(
        (p["state"].clone(), p["error"].clone()),
        (json!("enabled"), Value::Null)
    );
}

/// A client that goes away once its settings are in the config file: they are in the settings
/// history too, and the plugin runs with them.
#[tokio::test]
#[ignore = "needs TRUCKBED_TEST_PLUGINS (dev/truckbed check sets it)"]
async fn a_dropped_settings_save_is_not_half_made() {
    let h = harness(true).await;
    let admin = running_probe(&h).await;
    let in_the_file = || {
        let config = std::fs::read_to_string(&h.config_file).unwrap_or_default();
        config.contains("count = 7")
    };
    {
        let uri = "/api/v1/plugins/probe/settings";
        let mut save = std::pin::pin!(h.put(uri, Some(&admin), json!({"count": 7})));
        std::future::poll_fn(|cx| {
            if in_the_file() {
                return Poll::Ready(());
            }
            let answer = save.as_mut().poll(cx);
            answer.map(|r| panic!("answered before it was dropped: {}", r.text()))
        })
        .await;
    }
    let host = h.state.plugins.as_ref().unwrap();
    wait_for("the save to be whole", Duration::from_secs(5), async || {
        let history = truckbed_db::audit::list(&h.state.db, 10, None).await;
        let history: Vec<String> = (history.unwrap().into_iter()).map(|e| e.changes).collect();
        host.run_task("probe", "echo").await.unwrap();
        let echoed = truckbed_db::plugins::storage_get(&h.state.db, "probe", "settings").await;
        let echoed: Value = serde_json::from_slice(&echoed.unwrap().unwrap()).unwrap();
        if history.len() == 1 && echoed["count"] == 7 {
            Ok(())
        } else {
            Err(format!(
                "the history is {history:?}, the plugin runs with {echoed}"
            ))
        }
    })
    .await;
}

/// A plugin that provides neither routes nor UI is listed without any, and nothing answers
/// below its `/http/`.
#[tokio::test]
#[ignore = "needs TRUCKBED_TEST_PLUGINS (dev/truckbed check sets it)"]
async fn a_plugin_without_routes_serves_none() {
    let h = harness(true).await;
    let admin = h.admin().await;
    let r = h
        .send_body(
            Method::POST,
            "/api/v1/plugins",
            Some(&admin),
            Body::from(built("webhook")),
            &[],
        )
        .await;
    let p = r.json_at(StatusCode::CREATED);
    assert_eq!(p["id"], "webhook");
    assert_eq!(p["provides"], json!(["events", "tasks"]));
    assert_eq!(p["routes"], json!([]));
    assert_eq!(
        p["capabilities"],
        json!({"network": ["*"], "storage": false, "events": ["item_added", "item_played", "library_scan_finished", "user_created"], "routes": false, "ui": false, "scripts": false})
    );
    assert_eq!(p["ui"], json!({"slots": [], "pages": [], "scripts": []}));
    let r = h
        .send(
            Method::POST,
            "/api/v1/plugins/webhook/enable",
            Some(&admin),
            Some(json!({"capabilities": p["capabilities"]})),
            &[],
        )
        .await;
    assert_eq!(r.json_ok()["state"], "enabled");
    let r = h
        .send(
            Method::GET,
            "/api/v1/plugins/webhook/http/anything",
            Some(&admin),
            None,
            &[],
        )
        .await;
    assert_eq!(r.json_at(StatusCode::NOT_FOUND)["code"], "not_found");
}

#[tokio::test]
async fn ui_extensions_need_a_sign_in_and_plugins() {
    let h = harness(false).await;
    let admin = h.admin().await;
    let r = h
        .send(Method::GET, "/api/v1/ui/extensions", None, None, &[])
        .await;
    assert_eq!(r.json_at(StatusCode::UNAUTHORIZED)["code"], "unauthorized");
    // Plugins turned off on the server: nothing, not an error.
    let r = h
        .send(
            Method::GET,
            "/api/v1/ui/extensions",
            Some(&admin),
            None,
            &[],
        )
        .await;
    assert_eq!(r.json_at(StatusCode::OK), json!({"plugins": []}));
}

/// `GET /ui/extensions` for `token`.
async fn extensions(h: &Harness, token: &str) -> Value {
    h.send(Method::GET, "/api/v1/ui/extensions", Some(token), None, &[])
        .await
        .json_at(StatusCode::OK)
}

#[tokio::test]
#[ignore = "needs TRUCKBED_TEST_PLUGINS (dev/truckbed check sets it)"]
async fn ui_extensions_list_what_the_caller_may_use() {
    let h = harness(true).await;
    let admin = h.admin().await;
    let viewer = viewer(&h, &admin).await;
    let set_scripts = |on: bool| {
        h.state
            .allow_plugin_scripts
            .store(on, std::sync::atomic::Ordering::Relaxed)
    };

    // Installed but off: not listed.
    let r = h
        .send_body(
            Method::POST,
            "/api/v1/plugins",
            Some(&admin),
            Body::from(probe()),
            &[],
        )
        .await;
    let p = r.json_at(StatusCode::CREATED);
    assert_eq!(extensions(&h, &viewer).await, json!({"plugins": []}));

    // Adding to the app and scripts are capabilities of their own: approving everything but
    // either is refused.
    for flag in ["ui", "scripts"] {
        let mut less = p["capabilities"].clone();
        less[flag] = false.into();
        let r = h
            .send(
                Method::POST,
                "/api/v1/plugins/probe/enable",
                Some(&admin),
                Some(json!({"capabilities": less})),
                &[],
            )
            .await;
        assert_eq!(
            r.json_at(StatusCode::CONFLICT)["code"],
            "capabilities_changed",
            "{flag}"
        );
    }
    let r = h
        .send(
            Method::POST,
            "/api/v1/plugins/probe/enable",
            Some(&admin),
            Some(json!({"capabilities": p["capabilities"]})),
            &[],
        )
        .await;
    assert_eq!(r.json_ok()["state"], "enabled");

    // A plain account: the slot and the page anyone may call; not the page that needs
    // `manage_plugins`, and no scripts while `plugins.allow_scripts` is off.
    let slot = json!({"slot": "search_results", "title": "Probe results", "route": "/search"});
    let page = json!({"id": "probe_page", "title": "Probe page", "route": "/ui/page"});
    let admin_page = json!({"id": "probe_admin", "title": "Probe admin", "route": "/ui/admin"});
    let listed = |pages: Value, scripts: Value| {
        json!({"plugins": [{
            "id": "probe",
            "name": "Probe",
            "slots": [slot.clone()],
            "pages": pages,
            "scripts": scripts,
            "imageHosts": ["127.0.0.1"],
        }]})
    };
    assert_eq!(
        extensions(&h, &viewer).await,
        listed(json!([page.clone()]), json!([]))
    );
    assert_eq!(
        extensions(&h, &admin).await,
        listed(json!([page.clone(), admin_page.clone()]), json!([]))
    );

    // Scripts: the setting and the approval both. Admins see the setting with the plugins.
    let list = h
        .send(Method::GET, "/api/v1/plugins", Some(&admin), None, &[])
        .await
        .json_ok();
    assert_eq!(list["allowScripts"], false);
    set_scripts(true);
    let list = h
        .send(Method::GET, "/api/v1/plugins", Some(&admin), None, &[])
        .await
        .json_ok();
    assert_eq!(list["allowScripts"], true);
    let script = json!([{"route": "/ui/script.js"}]);
    assert_eq!(
        extensions(&h, &viewer).await,
        listed(json!([page.clone()]), script.clone())
    );
    set_scripts(false);
    assert_eq!(
        extensions(&h, &viewer).await,
        listed(json!([page.clone()]), json!([]))
    );
    set_scripts(true);

    // An approval from before the plugin brought scripts (or added to the app): it waits for
    // approval again, and nothing of it is listed.
    for flag in ["scripts", "ui"] {
        let mut granted = p["capabilities"].clone();
        granted[flag] = false.into();
        let granted = serde_json::to_string(&granted).unwrap();
        truckbed_db::plugins::set_enabled(&h.state.db, "probe", true, Some(&granted))
            .await
            .unwrap();
        let r = h
            .send(
                Method::POST,
                "/api/v1/plugins/rescan",
                Some(&admin),
                None,
                &[],
            )
            .await;
        assert_eq!(
            r.json_at(StatusCode::OK)["plugins"][0]["state"],
            "needs_approval",
            "{flag}"
        );
        assert_eq!(
            extensions(&h, &admin).await,
            json!({"plugins": []}),
            "{flag}"
        );
    }
    let r = h
        .send(
            Method::POST,
            "/api/v1/plugins/probe/enable",
            Some(&admin),
            Some(json!({"capabilities": p["capabilities"]})),
            &[],
        )
        .await;
    assert_eq!(r.json_ok()["state"], "enabled");
    assert_eq!(
        extensions(&h, &viewer).await,
        listed(json!([page.clone()]), script.clone())
    );

    // What the probe's extensions answer (the app's own tests draw them).
    let get =
        async |path: &str, token: &str| h.send(Method::GET, path, Some(token), None, &[]).await;
    let r = get(
        "/api/v1/plugins/probe/http/search?q=%3Cb%3Ebold%3C%2Fb%3E",
        &viewer,
    )
    .await;
    let results = r.json_at(StatusCode::OK);
    let items = results["items"].as_array().unwrap();
    assert_eq!(items.len(), 3, "{results}");
    assert_eq!(items[0]["title"], "<b>bold</b>");
    assert_eq!(items[0]["image"], "/files/poster.png");
    assert_eq!(items[1]["status"], "Available");
    assert_eq!(items[1].get("actions"), None);
    assert_eq!(items[2]["actions"].as_array().unwrap().len(), 2);
    let r = get("/api/v1/plugins/probe/http/search?q=empty", &viewer).await;
    assert_eq!(r.json_at(StatusCode::OK), json!({"items": []}));
    let r = get("/api/v1/plugins/probe/http/search?q=fail", &viewer).await;
    assert!(
        r.json_at(StatusCode::INTERNAL_SERVER_ERROR)["message"].is_string(),
        "{}",
        r.text()
    );
    let r = h
        .send(
            Method::POST,
            "/api/v1/plugins/probe/http/search?q=Dune",
            Some(&viewer),
            Some(json!({"action": "request", "item": "with-actions"})),
            &[],
        )
        .await;
    let done = r.json_at(StatusCode::OK);
    assert_eq!(done["message"], "Requested with-actions");
    assert_eq!(done["item"]["title"], "Dune (two actions)");
    assert_eq!(done["item"]["status"], "Requested");
    assert_eq!(done["item"].get("actions"), None);
    let r = h
        .send(
            Method::POST,
            "/api/v1/plugins/probe/http/search",
            Some(&viewer),
            Some(json!({"action": "fail", "item": "with-actions"})),
            &[],
        )
        .await;
    assert_eq!(
        r.json_at(StatusCode::CONFLICT)["message"],
        "Already requested"
    );
    let r = get("/api/v1/plugins/probe/http/ui/script.js", &viewer).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    assert_eq!(
        header_of(&r, "content-type"),
        Some("text/javascript; charset=utf-8")
    );
    assert!(r.text().contains("__truckbedProbeScript"));
    let r = get("/api/v1/plugins/probe/http/ui/page", &viewer).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    assert!(r.text().contains("window.truckbed"));
    let r = get("/api/v1/plugins/probe/http/files/poster.png", &viewer).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    assert_eq!(header_of(&r, "content-type"), Some("image/png"));
    assert!(r.body.starts_with(b"\x89PNG"));
    let r = get("/api/v1/plugins/probe/http/ui/admin", &viewer).await;
    assert_eq!(r.json_at(StatusCode::FORBIDDEN)["code"], "forbidden");

    // Turned off: not listed.
    let r = h
        .send(
            Method::POST,
            "/api/v1/plugins/probe/disable",
            Some(&admin),
            None,
            &[],
        )
        .await;
    assert_eq!(r.json_ok()["state"], "disabled");
    assert_eq!(extensions(&h, &admin).await, json!({"plugins": []}));
}
