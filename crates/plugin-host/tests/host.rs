//! The plugin host against a real plugin: `plugin-api/testing/probe`, built for
//! `wasm32-wasip2` by `dev/scripts/plugins.sh`. `TRUCKBED_TEST_PLUGINS` points at the folder with
//! the built `.wasm` files. The tests are ignored by default; `dev/truckbed check` runs them.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Map, Value, json};
use truckbed_db::{Db, plugins as db};
use truckbed_events::{Event, EventBus};
use truckbed_plugin_host::{
    CallError, Capabilities, Limits, LookupQuery, MediaKind, PluginError, PluginHost, PluginState,
};
use wiremock::matchers::{body_partial_json, header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn probe() -> Vec<u8> {
    let dir = std::env::var_os("TRUCKBED_TEST_PLUGINS")
        .expect("TRUCKBED_TEST_PLUGINS points at the built plugins (dev/scripts/plugins.sh)");
    let file = PathBuf::from(dir).join("truckbed_plugin_probe.wasm");
    std::fs::read(&file).unwrap_or_else(|e| panic!("{}: {e}", file.display()))
}

struct Fixture {
    host: PluginHost,
    db: Db,
    bus: EventBus,
    settings: Arc<Mutex<Map<String, Value>>>,
    _dir: tempfile::TempDir,
}

async fn fixture(limits: Limits) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let db = Db::in_memory().await.unwrap();
    let bus = EventBus::default();
    let settings = Arc::new(Mutex::new(Map::new()));
    let source = settings.clone();
    let host = PluginHost::start(
        db.clone(),
        &bus,
        dir.path().join("plugins"),
        limits,
        Arc::new(move |id| {
            assert_eq!(id, "probe");
            source.lock().unwrap().clone()
        }),
    )
    .await
    .unwrap();
    Fixture {
        host,
        db,
        bus,
        settings,
        _dir: dir,
    }
}

fn asked() -> Capabilities {
    Capabilities {
        network: ["127.0.0.1".to_owned()].into(),
        storage: true,
        events: ["item_added".to_owned(), "library_scan_finished".to_owned()].into(),
    }
}

async fn stored(f: &Fixture, key: &str) -> Option<String> {
    db::storage_get(&f.db, "probe", key)
        .await
        .unwrap()
        .map(|v| String::from_utf8(v).unwrap())
}

async fn eventually<T>(mut check: impl AsyncFnMut() -> Option<T>) -> T {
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
async fn install_approve_enable_and_remove() {
    let bytes = probe();
    let f = fixture(Limits::default()).await;

    let info = f.host.install(bytes).await.unwrap();
    assert_eq!(info.manifest.id, "probe");
    assert_eq!(info.manifest.version, "1.2.3");
    assert_eq!(info.state, PluginState::Disabled);
    assert_eq!(info.file, "probe.wasm");
    assert_eq!(info.manifest.capabilities, asked());
    assert!(f.host.dir().join("probe.wasm").is_file());

    // Disabled plugins don't run.
    let err = f.host.run_task("probe", "echo").await.unwrap_err();
    assert!(matches!(err, PluginError::Invalid(_)), "{err}");

    // Approving less than the manifest asks for isn't enough.
    let mut less = asked();
    less.storage = false;
    let err = f.host.enable("probe", less).await.unwrap_err();
    assert!(matches!(err, PluginError::NotApproved(_)), "{err}");

    let info = f.host.enable("probe", asked()).await.unwrap();
    assert_eq!(info.state, PluginState::Enabled);
    f.host.run_task("probe", "storage").await.unwrap();
    assert_eq!(
        stored(&f, "seen").await.as_deref(),
        Some(r#"None Some("2")"#)
    );
    let runs = f.host.info("probe").await.unwrap().task_runs;
    assert!(
        runs.contains_key("storage") && !runs.contains_key("fetch"),
        "{runs:?}"
    );
    let err = f.host.run_task("probe", "nope").await.unwrap_err();
    assert!(matches!(err, PluginError::NotFound(_)), "{err}");

    // Restarting the server keeps it enabled.
    f.host.rescan().await.unwrap();
    assert_eq!(
        f.host.info("probe").await.unwrap().state,
        PluginState::Enabled
    );

    // A version that asks for more than was approved waits for approval.
    db::set_enabled(&f.db, "probe", true, Some(r#"{"storage":true}"#))
        .await
        .unwrap();
    f.host.rescan().await.unwrap();
    assert_eq!(
        f.host.info("probe").await.unwrap().state,
        PluginState::NeedsApproval
    );
    assert!(f.host.run_task("probe", "echo").await.is_err());

    f.host.disable("probe").await.unwrap();
    assert_eq!(
        f.host.info("probe").await.unwrap().state,
        PluginState::Disabled
    );

    f.host.remove("probe").await.unwrap();
    assert!(f.host.list().await.is_empty());
    assert!(!f.host.dir().join("probe.wasm").exists());
    assert_eq!(stored(&f, "seen").await, None);
    assert!(matches!(
        f.host.info("probe").await.unwrap_err(),
        PluginError::NotFound(_)
    ));
}

#[tokio::test]
#[ignore = "needs TRUCKBED_TEST_PLUGINS (dev/truckbed check sets it)"]
async fn files_that_are_not_plugins_are_reported() {
    let bytes = probe();
    let f = fixture(Limits::default()).await;
    std::fs::write(f.host.dir().join("garbage.wasm"), b"not wasm").unwrap();
    std::fs::write(f.host.dir().join("a-probe.wasm"), &bytes).unwrap();
    std::fs::write(f.host.dir().join("b-probe.wasm"), &bytes).unwrap();
    std::fs::write(f.host.dir().join("notes.txt"), b"ignored").unwrap();
    f.host.rescan().await.unwrap();

    let list = f.host.list().await;
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].file, "a-probe.wasm");
    let broken = f.host.broken();
    assert_eq!(broken.len(), 2, "{broken:?}");
    assert_eq!(broken[0].file, "b-probe.wasm");
    assert!(
        broken[0].error.contains("already has the plugin id"),
        "{broken:?}"
    );
    assert_eq!(broken[1].file, "garbage.wasm");
    assert!(broken[1].error.contains("not a plugin"), "{broken:?}");

    let err = f.host.install(b"junk".to_vec()).await.unwrap_err();
    assert!(err.to_string().contains("not a plugin"), "{err}");

    // Uploading the same plugin replaces the file it was loaded from.
    f.host.install(bytes).await.unwrap();
    assert!(!f.host.dir().join("a-probe.wasm").exists());
    assert!(!f.host.dir().join("b-probe.wasm").exists());
    assert_eq!(f.host.list().await[0].file, "probe.wasm");
    assert_eq!(f.host.broken().len(), 1);
}

#[tokio::test]
#[ignore = "needs TRUCKBED_TEST_PLUGINS (dev/truckbed check sets it)"]
async fn host_functions_follow_settings_and_capabilities() {
    let bytes = probe();
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/data"))
        .and(header("x-probe", "1"))
        .respond_with(ResponseTemplate::new(200).set_body_string("hello"))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/away"))
        .respond_with(
            ResponseTemplate::new(302).insert_header("location", "http://localhost:1/elsewhere"),
        )
        .mount(&server)
        .await;
    let f = fixture(Limits::default()).await;
    f.host.install(bytes).await.unwrap();
    f.host.enable("probe", asked()).await.unwrap();

    // Defaults, then the saved values on top.
    f.host.run_task("probe", "echo").await.unwrap();
    let echoed: Value = serde_json::from_str(&stored(&f, "settings").await.unwrap()).unwrap();
    assert_eq!(echoed, json!({ "url": "", "token": "", "count": 3 }));

    let set = |url: String| {
        let mut s = f.settings.lock().unwrap();
        s.insert("url".into(), Value::String(url));
        s.insert("count".into(), json!(5));
    };
    set(format!("{}/data", server.uri()));
    f.host.reload_settings("probe").await;
    f.host.run_task("probe", "fetch").await.unwrap();
    assert_eq!(stored(&f, "fetched").await.as_deref(), Some("200 hello"));
    f.host.run_task("probe", "echo").await.unwrap();
    let echoed: Value = serde_json::from_str(&stored(&f, "settings").await.unwrap()).unwrap();
    assert_eq!(echoed["count"], 5);

    // Hosts that weren't approved can't be reached, directly or through a redirect.
    let port = server.address().port();
    set(format!("http://localhost:{port}/data"));
    f.host.reload_settings("probe").await;
    let err = f.host.run_task("probe", "fetch").await.unwrap_err();
    assert!(err.to_string().contains("allowed to reach"), "{err}");
    set(format!("{}/away", server.uri()));
    f.host.reload_settings("probe").await;
    let err = f.host.run_task("probe", "fetch").await.unwrap_err();
    assert!(err.to_string().contains("request failed"), "{err}");
    set("file:///etc/passwd".into());
    f.host.reload_settings("probe").await;
    let err = f.host.run_task("probe", "fetch").await.unwrap_err();
    assert!(err.to_string().contains("only http and https"), "{err}");

    // Invalid settings keep it from running, and say why.
    f.settings.lock().unwrap().insert("count".into(), json!(99));
    f.host.reload_settings("probe").await;
    let info = f.host.info("probe").await.unwrap();
    assert_eq!(info.state, PluginState::Misconfigured);
    assert!(info.error.unwrap().contains("at most 10"));
    f.settings.lock().unwrap().remove("count");
    f.host.reload_settings("probe").await;

    // stdout and stderr go to the log; errors from a task are just errors.
    f.host.run_task("probe", "stdout").await.unwrap();
    let err = f.host.run_task("probe", "fail").await.unwrap_err();
    assert_eq!(err.to_string(), "probe failed");
    let info = f.host.info("probe").await.unwrap();
    assert_eq!(info.state, PluginState::Enabled);
    assert_eq!(info.error.as_deref(), Some("probe failed"));
}

#[tokio::test]
#[ignore = "needs TRUCKBED_TEST_PLUGINS (dev/truckbed check sets it)"]
async fn events_reach_subscribed_plugins_with_their_details() {
    let bytes = probe();
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/hook"))
        .and(body_partial_json(
            json!({ "kind": "item_added", "payload": { "itemId": 42 } }),
        ))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;
    let f = fixture(Limits::default()).await;
    f.settings.lock().unwrap().insert(
        "url".into(),
        Value::String(format!("{}/hook", server.uri())),
    );
    f.host.install(bytes).await.unwrap();

    // Nothing is delivered while it's disabled.
    f.bus.publish(Event::LibraryScanFinished {
        library_id: 1,
        added: 1,
        updated: 0,
        removed: 0,
        failed: 0,
    });
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(stored(&f, "last_event").await, None);

    f.host.enable("probe", asked()).await.unwrap();
    // Not subscribed: ignored.
    f.bus.publish(Event::UserCreated { user_id: 1 });
    f.bus.publish(Event::ItemAdded {
        item_id: 42,
        library_id: 1,
        kind: truckbed_core::model::ItemKind::Movie,
    });
    let last = eventually(async || {
        let v = stored(&f, "last_event").await?;
        v.contains("item_added").then_some(v)
    })
    .await;
    let last: Value = serde_json::from_str(&last).unwrap();
    assert_eq!(last["payload"]["itemId"], 42);
    assert_eq!(last["payload"]["libraryId"], 1);
    server.verify().await;
}

#[tokio::test]
#[ignore = "needs TRUCKBED_TEST_PLUGINS (dev/truckbed check sets it)"]
async fn metadata_lookups_ask_running_providers() {
    let bytes = probe();
    let f = fixture(Limits::default()).await;
    f.host.install(bytes).await.unwrap();
    let query = LookupQuery {
        kind: MediaKind::Movie,
        title: "Big Buck Bunny".into(),
        year: Some(2008),
        ids: vec![],
        series_ids: vec![],
        season_number: None,
        episode_number: None,
        language: "en-US".into(),
    };
    assert!(f.host.lookup(&query).await.is_empty());
    assert!(!f.host.has_metadata_providers());
    f.host.enable("probe", asked()).await.unwrap();
    assert!(f.host.has_metadata_providers());
    let found = f.host.lookup(&query).await;
    assert_eq!(found.len(), 1);
    let (id, m) = &found[0];
    assert_eq!(id, "probe");
    assert_eq!(m.original_title.as_deref(), Some("BIG BUCK BUNNY"));
    assert_eq!(m.overview.as_deref(), Some("MediaKind::Movie in en-US"));
    assert_eq!((m.year, m.runtime_minutes), (Some(2008), Some(42)));
    assert_eq!(
        m.ids,
        vec![("probe".to_owned(), "big buck bunny".to_owned())]
    );
    let unknown = LookupQuery {
        title: "Unknown".into(),
        ..query
    };
    assert!(f.host.lookup(&unknown).await.is_empty());
}

#[tokio::test]
#[ignore = "needs TRUCKBED_TEST_PLUGINS (dev/truckbed check sets it)"]
async fn misbehaving_plugins_are_stopped() {
    let bytes = probe();
    let f = fixture(Limits {
        memory_bytes: 64 << 20,
        task: Duration::from_millis(500),
        ..Limits::default()
    })
    .await;
    f.host.install(bytes).await.unwrap();
    f.host.enable("probe", asked()).await.unwrap();

    // In-memory state lives as long as the sandbox.
    f.host.run_task("probe", "counter").await.unwrap();
    f.host.run_task("probe", "counter").await.unwrap();
    assert_eq!(stored(&f, "counter").await.as_deref(), Some("2"));

    let started = std::time::Instant::now();
    let err = f.host.run_task("probe", "spin").await.unwrap_err();
    assert!(started.elapsed() < Duration::from_secs(5));
    assert!(
        matches!(&err, PluginError::Call(CallError::Trap(m)) if m.contains("out of time")),
        "{err}"
    );
    // The crashed sandbox was replaced: memory starts over.
    f.host.run_task("probe", "counter").await.unwrap();
    assert_eq!(stored(&f, "counter").await.as_deref(), Some("1"));

    let err = f.host.run_task("probe", "alloc").await.unwrap_err();
    assert!(
        matches!(&err, PluginError::Call(CallError::Trap(m)) if m.contains("out of memory")),
        "{err}"
    );
    let err = f.host.run_task("probe", "panic").await.unwrap_err();
    assert!(
        matches!(&err, PluginError::Call(CallError::Trap(m)) if m.contains("panic")),
        "{err}"
    );
    // A success in between resets the count; three crashes in a row turn it off.
    f.host.run_task("probe", "counter").await.unwrap();
    let mut events = f.bus.subscribe();
    for _ in 0..3 {
        let _ = f.host.run_task("probe", "panic").await;
    }
    // Turning it off is announced once, after the third crash only.
    let stopped: Vec<Event> = std::iter::from_fn(|| events.try_recv().ok())
        .map(|e| (*e).clone())
        .filter(|e| matches!(e, Event::PluginStopped { .. }))
        .collect();
    assert!(
        matches!(&stopped[..], [Event::PluginStopped { plugin_id, error }]
            if plugin_id == "probe" && error.contains("panic")),
        "{stopped:?}"
    );
    let info = f.host.info("probe").await.unwrap();
    assert_eq!(info.state, PluginState::Disabled);
    assert!(
        info.error
            .unwrap()
            .contains("Turned off after crashing 3 times")
    );
    assert!(!db::get(&f.db, "probe").await.unwrap().unwrap().enabled);
}
