//! The plugins API against the real probe plugin (`plugin-api/testing/probe`). The tests
//! that need it are ignored by default (`dev/truckbed check` runs them): `TRUCKBED_TEST_PLUGINS`
//! points at the built plugins.

mod common;

use std::path::PathBuf;
use std::time::Duration;

use axum::body::Body;
use axum::http::{Method, StatusCode};
use common::{Harness, wait_for};
use serde_json::{Value, json};

fn built(name: &str) -> Vec<u8> {
    let dir = std::env::var_os("TRUCKBED_TEST_PLUGINS")
        .expect("TRUCKBED_TEST_PLUGINS points at the built plugins (dev/scripts/plugins.sh)");
    let file = PathBuf::from(dir).join(format!("truckbed_plugin_{name}.wasm"));
    std::fs::read(&file).unwrap_or_else(|e| panic!("{}: {e}", file.display()))
}

fn probe() -> Vec<u8> {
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

/// Creates a user and returns their token.
async fn viewer(h: &Harness, admin: &str) -> String {
    let r = h
        .post(
            "/api/v1/users",
            Some(admin),
            json!({"username": "viewer", "password": "viewer password 1", "allLibraries": true}),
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
        json!({"enabled": false, "directory": null, "plugins": [], "broken": []})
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
        json!(["events", "metadata", "routes", "tasks"])
    );
    assert_eq!(
        p["capabilities"],
        json!({"network": ["127.0.0.1"], "storage": true, "events": ["item_added", "library_scan_finished"], "routes": true})
    );
    assert_eq!(p["routes"].as_array().unwrap().len(), 10);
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
            Some(json!({"colour": "red"})),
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
