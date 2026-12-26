//! The plugin host against real plugins: `plugin-api/testing/probe`, and
//! `plugin-api/examples/webhook` where a second one is needed, built for `wasm32-wasip2` by
//! `dev/scripts/plugins.sh`. `TRUCKBED_TEST_PLUGINS` points at the folder with
//! the built `.wasm` files. The tests are ignored by default; `dev/truckbed check` runs them.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::task::Poll;
use std::time::Duration;

use serde_json::{Map, Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use truckbed_db::{Db, plugins as db};
use truckbed_events::{Event, EventBus};
use truckbed_plugin_host::{
    CallError, Capabilities, Limits, LookupQuery, MediaKind, PluginError, PluginHost, PluginState,
    RouteCaller, RouteError, RouteRequest,
};
use wiremock::matchers::{body_partial_json, header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

mod common;
use common::{eventually, plugin};

struct Fixture {
    host: PluginHost,
    db: Db,
    bus: EventBus,
    settings: Arc<Mutex<Map<String, Value>>>,
    held: Arc<Mutex<Option<Held>>>,
    _dir: tempfile::TempDir,
}

/// The next read of a plugin's settings waits: it reports that it began, then blocks until
/// it's let go. That holds the host in the middle of loading that plugin.
struct Held {
    id: &'static str,
    began: tokio::sync::oneshot::Sender<()>,
    release: std::sync::mpsc::Receiver<()>,
}

async fn fixture(limits: Limits) -> Fixture {
    fixture_with(limits, Db::in_memory().await.unwrap()).await
}

async fn fixture_with(limits: Limits, db: Db) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let bus = EventBus::default();
    let settings = Arc::new(Mutex::new(Map::new()));
    let source = settings.clone();
    let held: Arc<Mutex<Option<Held>>> = Arc::default();
    let hold = held.clone();
    let host = PluginHost::start(
        db.clone(),
        &bus,
        dir.path().join("plugins"),
        limits,
        Arc::new(move |id| {
            assert!(id == "probe" || id == "webhook", "{id}");
            let held = hold.lock().unwrap().take_if(|h| h.id == id);
            if let Some(held) = held {
                held.began.send(()).unwrap();
                held.release
                    .recv_timeout(Duration::from_secs(30))
                    .expect("the test lets the read go");
            }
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
        held,
        _dir: dir,
    }
}

/// Runs `switch` while a rescan is held where it loads the plugin `id`. Whether the switch
/// gets through at once or waits for the rescan is the host's business: the rescan goes on
/// once the switch is done, or has had half a second to be.
async fn during_a_rescan<T>(f: &Fixture, id: &'static str, switch: impl Future<Output = T>) -> T {
    let (began, has_begun) = tokio::sync::oneshot::channel();
    let (let_go, release) = std::sync::mpsc::channel();
    *f.held.lock().unwrap() = Some(Held { id, began, release });
    let rescan = async { f.host.rescan().await.unwrap() };
    let switch = async {
        has_begun.await.unwrap();
        let mut switch = std::pin::pin!(switch);
        let done = tokio::time::timeout(Duration::from_millis(500), &mut switch).await;
        let_go.send(()).unwrap();
        match done {
            Ok(done) => done,
            Err(_) => switch.await,
        }
    };
    tokio::join!(rescan, switch).1
}

fn asked() -> Capabilities {
    Capabilities {
        network: ["127.0.0.1".to_owned()].into(),
        storage: true,
        events: ["item_added".to_owned(), "library_scan_finished".to_owned()].into(),
        routes: true,
        ui: true,
        scripts: true,
    }
}

async fn stored(f: &Fixture, key: &str) -> Option<String> {
    db::storage_get(&f.db, "probe", key)
        .await
        .unwrap()
        .map(|v| String::from_utf8(v).unwrap())
}

#[tokio::test]
#[ignore = "needs TRUCKBED_TEST_PLUGINS (dev/truckbed check sets it)"]
async fn install_approve_enable_and_remove() {
    let bytes = plugin("probe");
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

    // A version that starts to answer requests waits for approval.
    let without_routes = serde_json::to_string(&Capabilities {
        routes: false,
        ..asked()
    })
    .unwrap();
    db::set_enabled(&f.db, "probe", true, Some(&without_routes))
        .await
        .unwrap();
    f.host.rescan().await.unwrap();
    assert_eq!(
        f.host.info("probe").await.unwrap().state,
        PluginState::NeedsApproval
    );

    // So does one that starts to add to the app, or to bring scripts: an approval stored
    // before either existed has neither.
    for without in [
        Capabilities {
            ui: false,
            ..asked()
        },
        Capabilities {
            scripts: false,
            ..asked()
        },
    ] {
        let without = serde_json::to_string(&without).unwrap();
        db::set_enabled(&f.db, "probe", true, Some(&without))
            .await
            .unwrap();
        f.host.rescan().await.unwrap();
        assert_eq!(
            f.host.info("probe").await.unwrap().state,
            PluginState::NeedsApproval,
            "{without}"
        );
        assert!(f.host.running_ui().is_empty(), "{without}");
    }
    f.host.enable("probe", asked()).await.unwrap();
    let running = f.host.running_ui();
    assert_eq!(running.len(), 1);
    assert_eq!(running[0].0.id, "probe");
    assert!(running[0].1.ui && running[0].1.scripts);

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

/// Turning a plugin on or off while a rescan loads another one: memory and database agree
/// afterwards, on what was switched last.
#[tokio::test]
#[ignore = "needs TRUCKBED_TEST_PLUGINS (dev/truckbed check sets it)"]
async fn a_switch_during_a_rescan_stays() {
    let f = fixture(Limits::default()).await;
    // Files load in name order: the probe is done when the rescan is held at `webhook`.
    std::fs::write(f.host.dir().join("a-probe.wasm"), plugin("probe")).unwrap();
    std::fs::write(f.host.dir().join("webhook.wasm"), plugin("webhook")).unwrap();
    f.host.rescan().await.unwrap();
    let state = async || {
        let on = db::get(&f.db, "probe").await.unwrap().unwrap().enabled;
        (f.host.info("probe").await.unwrap().state, on)
    };

    let info = during_a_rescan(&f, "webhook", f.host.enable("probe", asked())).await;
    assert_eq!(info.unwrap().state, PluginState::Enabled);
    assert_eq!(state().await, (PluginState::Enabled, true), "turned on");

    let info = during_a_rescan(&f, "webhook", f.host.disable("probe")).await;
    assert_eq!(info.unwrap().state, PluginState::Disabled);
    assert_eq!(state().await, (PluginState::Disabled, false), "turned off");

    f.host.enable("probe", asked()).await.unwrap();
    during_a_rescan(&f, "webhook", async {
        for _ in 0..3 {
            f.host.run_task("probe", "panic").await.unwrap_err();
        }
    })
    .await;
    assert_eq!(state().await, (PluginState::Disabled, false), "crashed");
}

/// Polls `change` this many times, then drops it where it waits next, at the moment it could go
/// on. A request handler is dropped like that when its client goes away. What the change came
/// to, when it was over by then.
async fn dropped_after<T>(polls: usize, change: impl Future<Output = T>) -> Option<T> {
    let mut change = std::pin::pin!(change);
    let mut left = polls;
    std::future::poll_fn(|cx| {
        if left == 0 {
            return Poll::Ready(None);
        }
        left -= 1;
        change.as_mut().poll(cx).map(Some)
    })
    .await
}

/// Where the database and the running host differ about the probe.
async fn split_from_the_database(f: &Fixture) -> Option<String> {
    let row = db::get(&f.db, "probe").await.unwrap().map(|r| {
        let granted: Capabilities = serde_json::from_str(&r.granted).unwrap();
        (r.version, r.enabled, granted)
    });
    let running = f.host.info("probe").await.ok().map(|i| {
        let on = i.state != PluginState::Disabled;
        (i.manifest.version, on, i.granted)
    });
    (row != running).then(|| format!("the database has {row:?}, the host {running:?}"))
}

/// [`split_from_the_database`], or where the plugins folder and the host differ.
async fn split_from_the_folder(f: &Fixture) -> Option<String> {
    let files: Vec<String> = std::fs::read_dir(f.host.dir())
        .unwrap()
        .map(|file| file.unwrap().file_name().into_string().unwrap())
        .collect();
    let loaded: Vec<String> = f.host.list().await.into_iter().map(|i| i.file).collect();
    let split = (files != loaded).then(|| format!("the folder has {files:?}, the host {loaded:?}"));
    split_from_the_database(f).await.or(split)
}

/// Makes `change` again and again, dropped at its first wait, then at its second, and so on
/// until it gets to its end. The first time that leaves it half made (`split`) is the answer.
/// `prepare` puts the host where the change changes something.
async fn half_made<T: std::fmt::Debug>(
    f: &Fixture,
    what: &str,
    prepare: impl AsyncFn(),
    change: impl AsyncFn() -> Result<T, PluginError>,
    split: impl AsyncFn(&Fixture) -> Option<String>,
) -> Option<String> {
    for polls in 1.. {
        prepare().await;
        let end = dropped_after(polls, change()).await;
        if let Some(split) = split(f).await {
            return Some(format!("{what}, dropped at wait {polls}: {split}"));
        }
        if let Some(end) = end {
            end.unwrap();
            assert!(
                polls > 1,
                "{what}: it never waited, so it was never dropped"
            );
            break;
        }
    }
    None
}

/// Whoever asks for a change can go away in the middle of it. It is made whole then: the
/// database, the plugins folder and the running host never differ.
#[tokio::test]
#[ignore = "needs TRUCKBED_TEST_PLUGINS (dev/truckbed check sets it)"]
async fn a_dropped_change_is_not_half_made() {
    // On disk: a connection that is dropped in use is closed, and a database in memory is gone
    // with its only one.
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open(&dir.path().join("test.db")).await.unwrap();
    let f = fixture_with(Limits::default(), db).await;
    let host = &f.host;
    let probe = plugin("probe");

    // The probe is the only file in the folder, under this name, and loaded.
    let loaded = async |name: &str| {
        for file in std::fs::read_dir(host.dir()).unwrap() {
            std::fs::remove_file(file.unwrap().path()).unwrap();
        }
        std::fs::write(host.dir().join(name), &probe).unwrap();
        host.rescan().await.unwrap();
    };
    let on = async || {
        loaded("probe.wasm").await;
        host.enable("probe", asked()).await.unwrap();
    };
    let off = async || {
        loaded("probe.wasm").await;
        host.disable("probe").await.unwrap();
    };
    let elsewhere = async || loaded("a-probe.wasm").await;
    let gone = async || {
        loaded("probe.wasm").await;
        host.remove("probe").await.unwrap();
    };
    let put_there = async || {
        gone().await;
        std::fs::write(host.dir().join("probe.wasm"), &probe).unwrap();
    };

    let enable = async || host.enable("probe", asked()).await;
    let disable = async || host.disable("probe").await;
    let install = async || host.install(probe.clone()).await;
    let update = async || host.install(updated("probe", "1.2.3", "1.2.4")).await;
    let remove = async || host.remove("probe").await;
    let rescan = async || host.rescan().await;
    let (database, folder) = (split_from_the_database, split_from_the_folder);
    let half_made: Vec<String> = [
        half_made(&f, "turned on", off, enable, folder).await,
        half_made(&f, "turned off", on, disable, folder).await,
        half_made(&f, "installed", gone, install, folder).await,
        half_made(&f, "uploaded over another file", elsewhere, install, folder).await,
        half_made(&f, "updated", on, update, folder).await,
        half_made(&f, "removed", on, remove, folder).await,
        // Until it begins, the folder has a file the host doesn't know.
        half_made(&f, "found by a rescan", put_there, rescan, database).await,
    ]
    .into_iter()
    .flatten()
    .collect();
    assert!(half_made.is_empty(), "{half_made:#?}");

    // Dropped as soon as it was asked for, a change is still made.
    off().await;
    {
        let mut change = std::pin::pin!(enable());
        let first = std::future::poll_fn(|cx| Poll::Ready(change.as_mut().poll(cx))).await;
        assert!(first.is_pending(), "{first:?}");
    }
    eventually(async || {
        let on = db::get(&f.db, "probe").await.unwrap().unwrap().enabled;
        let state = host.info("probe").await.unwrap().state;
        (on && state == PluginState::Enabled).then_some(())
    })
    .await;
}

#[tokio::test]
#[ignore = "needs TRUCKBED_TEST_PLUGINS (dev/truckbed check sets it)"]
async fn files_that_are_not_plugins_are_reported() {
    let bytes = plugin("probe");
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

/// A WebAssembly component that isn't a plugin (here one with nothing in it) is refused like
/// any other file.
#[tokio::test]
async fn a_component_that_is_not_a_plugin_is_refused() {
    let f = fixture(Limits::default()).await;
    let err = f.host.install(b"\0asm\x0d\0\x01\0".to_vec()).await;
    let err = err.unwrap_err().to_string();
    assert!(err.starts_with("not a plugin: "), "{err}");
}

/// The test plugin `name` without the interface's export `export`: it's there under another
/// name (of the same length).
fn without_export(name: &str, export: &str) -> Vec<u8> {
    let from = format!("truckbed:plugin/{export}@1.0.0").into_bytes();
    let last = from.len() - "@1.0.0".len() - 1;
    let mut bytes = plugin(name);
    let mut renamed = 0;
    for at in 0..bytes.len() - from.len() {
        if bytes[at..].starts_with(&from) {
            bytes[at + last] = b'x';
            renamed += 1;
        }
    }
    assert!(renamed > 0, "{name} exports `{export}`");
    bytes
}

/// Every export of the interface has to be there, also one the manifest makes no use of.
#[tokio::test]
#[ignore = "needs TRUCKBED_TEST_PLUGINS (dev/truckbed check sets it)"]
async fn a_component_that_lacks_an_export_is_refused() {
    let f = fixture(Limits::default()).await;
    for (name, export) in [
        ("probe", "plugin"),
        ("probe", "metadata"),
        ("probe", "routes"),
        ("webhook", "routes"),
    ] {
        let missing =
            format!("not a plugin: no exported instance named `truckbed:plugin/{export}@1.0.0`");
        let bytes = without_export(name, export);
        let err = f.host.install(bytes.clone()).await.unwrap_err();
        assert_eq!(err.to_string(), missing, "{name}");
        std::fs::write(f.host.dir().join("dropped.wasm"), bytes).unwrap();
        f.host.rescan().await.unwrap();
        let broken = f.host.broken();
        assert_eq!(broken.len(), 1, "{broken:?}");
        assert_eq!(
            (broken[0].file.as_str(), broken[0].error.as_str()),
            ("dropped.wasm", missing.as_str())
        );
        assert!(f.host.list().await.is_empty());
    }
}

/// `/away` on `server` redirects to the same server under a name the probe wasn't approved
/// for. That address answers, and [`MockServer::verify`] fails once anything asked it.
async fn mock_redirect_to_localhost(server: &MockServer) {
    let elsewhere = format!("http://localhost:{}/elsewhere", server.address().port());
    Mock::given(method("GET"))
        .and(path("/away"))
        .respond_with(ResponseTemplate::new(302).insert_header("location", elsewhere))
        .expect(1)
        .mount(server)
        .await;
    Mock::given(path("/elsewhere"))
        .respond_with(ResponseTemplate::new(200).set_body_string("reached"))
        .expect(0)
        .named("a host that wasn't approved")
        .mount(server)
        .await;
}

#[tokio::test]
#[ignore = "needs TRUCKBED_TEST_PLUGINS (dev/truckbed check sets it)"]
async fn downloads_stay_within_the_approved_hosts() {
    let server = MockServer::start().await;
    mock_redirect_to_localhost(&server).await;
    let f = fixture(Limits::default()).await;
    f.host.install(plugin("probe")).await.unwrap();
    f.host.enable("probe", asked()).await.unwrap();

    let direct = format!("http://localhost:{}/elsewhere", server.address().port());
    let err = f.host.download("probe", &direct, 1024).await.unwrap_err();
    assert!(err.contains("allowed to reach"), "{err}");
    let redirected = format!("{}/away", server.uri());
    let answer = f.host.download("probe", &redirected, 1024).await;
    assert!(answer.is_err(), "{answer:?}");
    server.verify().await;
}

#[tokio::test]
#[ignore = "needs TRUCKBED_TEST_PLUGINS (dev/truckbed check sets it)"]
async fn host_functions_follow_settings_and_capabilities() {
    let bytes = plugin("probe");
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/data"))
        .and(header("x-probe", "1"))
        .respond_with(ResponseTemplate::new(200).set_body_string("hello"))
        .mount(&server)
        .await;
    mock_redirect_to_localhost(&server).await;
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
    server.verify().await;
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

/// What a request's failure tells a plugin comes back in the plugin's own error, which the
/// dashboard, the database and the log get: it doesn't hold the address.
#[tokio::test]
#[ignore = "needs TRUCKBED_TEST_PLUGINS (dev/truckbed check sets it)"]
async fn a_plugins_error_does_not_hold_its_address() {
    let f = fixture(Limits::default()).await;
    f.host.install(plugin("probe")).await.unwrap();
    f.host.enable("probe", asked()).await.unwrap();
    // Nobody listens on that port.
    for (url, says) in [
        ("http://127.0.0.1:1/s3cret?key=s3cret", "(127.0.0.1)"),
        ("http://s3cret@example.com/s3cret", "`example.com`"),
        ("hooks.example.com/s3cret", "bad URL"),
        ("ftp://s3cret@example.com/s3cret", "http and https"),
    ] {
        (f.settings.lock().unwrap()).insert("url".into(), url.into());
        f.host.reload_settings("probe").await;
        let told = f.host.run_task("probe", "fetch").await.unwrap_err();
        let shown = f.host.info("probe").await.unwrap().error.unwrap();
        let row = db::get(&f.db, "probe").await.unwrap().unwrap();
        for error in [told.to_string(), shown, row.last_error.unwrap()] {
            assert!(!error.contains("s3cret"), "{error}");
            assert!(error.contains(says), "`{says}`: {error}");
        }
    }
}

/// An HTTP/1.1 server on 127.0.0.1 that answers every request with `ok` and keeps the
/// connection open. Its URL, and how many connections it has accepted.
async fn counting_server() -> (String, Arc<AtomicUsize>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let connections = Arc::new(AtomicUsize::new(0));
    let accepted = connections.clone();
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            accepted.fetch_add(1, Ordering::SeqCst);
            tokio::spawn(async move {
                let mut received = Vec::new();
                let mut chunk = [0; 4096];
                loop {
                    // Requests without a body: each ends with an empty line.
                    while let Some(end) = received.windows(4).position(|w| w == b"\r\n\r\n") {
                        received.drain(..end + 4);
                        let answer = b"HTTP/1.1 200 OK\r\ncontent-length: 2\r\n\r\nok";
                        if socket.write_all(answer).await.is_err() {
                            return;
                        }
                    }
                    match socket.read(&mut chunk).await {
                        Ok(0) | Err(_) => return,
                        Ok(n) => received.extend_from_slice(&chunk[..n]),
                    }
                }
            });
        }
    });
    (url, connections)
}

/// An HTTP server on 127.0.0.1 whose answers wait for the test, so a plugin that asks it
/// stays in the middle of its call.
struct HeldServer {
    listener: tokio::net::TcpListener,
    url: String,
}

/// A request [`HeldServer`] got and hasn't answered.
struct Asked(tokio::net::TcpStream);

impl HeldServer {
    async fn start() -> Self {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/held", listener.local_addr().unwrap());
        Self { listener, url }
    }

    /// The next request, once all of it has arrived.
    async fn asked(&self) -> Asked {
        within("a request", async {
            let (mut socket, _) = self.listener.accept().await.unwrap();
            let mut received = Vec::new();
            loop {
                let text = String::from_utf8_lossy(&received).to_lowercase();
                if let Some((head, body)) = text.split_once("\r\n\r\n") {
                    let length = head
                        .lines()
                        .find_map(|l| l.strip_prefix("content-length:"))
                        .map_or(0, |n| n.trim().parse().unwrap());
                    if body.len() >= length {
                        return Asked(socket);
                    }
                }
                let n = socket.read_buf(&mut received).await.unwrap();
                assert_ne!(n, 0, "the request ended early: {text}");
            }
        })
        .await
    }
}

impl Asked {
    async fn answer(mut self) {
        let answer = b"HTTP/1.1 200 OK\r\ncontent-length: 2\r\nconnection: close\r\n\r\nok";
        self.0.write_all(answer).await.unwrap();
    }

    /// Waits until the plugin's side has closed the connection.
    async fn hung_up(mut self) {
        let read = within("the request to be dropped", self.0.read(&mut [0; 64])).await;
        assert!(matches!(read, Ok(0) | Err(_)), "{read:?}");
    }
}

/// `future`'s output; fails the test when it takes longer than 10 seconds.
async fn within<T>(what: &str, future: impl Future<Output = T>) -> T {
    tokio::time::timeout(Duration::from_secs(10), future)
        .await
        .unwrap_or_else(|_| panic!("timed out waiting for {what}"))
}

/// The test plugin `name`, whose version is `from`, as version `to` (of the same length).
fn updated(name: &str, from: &str, to: &str) -> Vec<u8> {
    let [old, new] = [from, to].map(|v| format!("\"version\": \"{v}\"").into_bytes());
    let mut bytes = plugin(name);
    let at = bytes
        .windows(old.len())
        .position(|w| w == old)
        .expect("the manifest is in the file as it is");
    bytes[at..at + new.len()].copy_from_slice(&new);
    bytes
}

fn item_added(item_id: i64) -> Event {
    Event::ItemAdded {
        item_id,
        library_id: 1,
        kind: truckbed_core::model::ItemKind::Movie,
    }
}

fn scan_finished() -> Event {
    Event::LibraryScanFinished {
        library_id: 1,
        added: 1,
        updated: 0,
        removed: 0,
        failed: 0,
    }
}

/// Installing, updating and removing one plugin while another is in the middle of an event
/// with a second one queued: the call finishes, the queued event arrives, and the plugin
/// still has what it kept in memory.
#[tokio::test]
#[ignore = "needs TRUCKBED_TEST_PLUGINS (dev/truckbed check sets it)"]
async fn changing_one_plugin_leaves_the_others_running() {
    let server = HeldServer::start().await;
    let f = fixture(Limits::default()).await;
    (f.settings.lock().unwrap()).insert("url".into(), Value::String(server.url.clone()));
    f.host.install(plugin("probe")).await.unwrap();
    f.host.enable("probe", asked()).await.unwrap();
    f.host.run_task("probe", "counter").await.unwrap();

    f.bus.publish(item_added(42));
    let call = server.asked().await;
    f.bus.publish(scan_finished());

    let info = f.host.install(plugin("webhook")).await.unwrap();
    assert_eq!(info.manifest.version, "1.0.0");
    let info = f
        .host
        .install(updated("webhook", "1.0.0", "1.0.1"))
        .await
        .unwrap();
    assert_eq!(info.manifest.version, "1.0.1");
    f.host.rescan().await.unwrap();
    f.host.remove("webhook").await.unwrap();
    assert_eq!(f.host.list().await.len(), 1);

    call.answer().await;
    eventually(async || {
        let kinds = stored(&f, "event_kinds").await?;
        (kinds == "item_added library_scan_finished").then_some(())
    })
    .await;
    f.host.run_task("probe", "counter").await.unwrap();
    assert_eq!(stored(&f, "counter").await.as_deref(), Some("2"));
    assert_eq!(f.host.info("probe").await.unwrap().error, None);
}

/// A host with the probe running, whose requests (task `fetch`, event `item_added`) go to
/// `server`.
async fn held_probe(server: &HeldServer) -> Fixture {
    let f = fixture(Limits::default()).await;
    (f.settings.lock().unwrap()).insert("url".into(), Value::String(server.url.clone()));
    f.host.install(plugin("probe")).await.unwrap();
    f.host.enable("probe", asked()).await.unwrap();
    f
}

/// Makes `change` while the probe waits for an answer in its `fetch` task. The change must
/// not wait for the task, and the task must be over.
async fn change_during_a_call<T>(
    f: &Fixture,
    server: &HeldServer,
    change: impl Future<Output = T>,
) -> T {
    let (task, changed) = tokio::join!(f.host.run_task("probe", "fetch"), async {
        let call = server.asked().await;
        let changed = within("the change to be made", change).await;
        call.hung_up().await;
        changed
    });
    let stopped = matches!(task, Err(PluginError::Call(CallError::Stopped)));
    assert!(stopped, "{task:?}");
    changed
}

/// Turning a plugin off, new settings, an update and removal stop the call that is under way.
/// That isn't the plugin's failure: nothing is recorded or announced as one.
#[tokio::test]
#[ignore = "needs TRUCKBED_TEST_PLUGINS (dev/truckbed check sets it)"]
async fn a_change_stops_the_running_call() {
    let server = HeldServer::start().await;
    let f = held_probe(&server).await;
    let mut events = f.bus.subscribe();
    // How often `counter` ran in this sandbox.
    let count = async || {
        f.host.run_task("probe", "counter").await.unwrap();
        stored(&f, "counter").await.unwrap()
    };
    assert_eq!(count().await, "1");

    let info = change_during_a_call(&f, &server, f.host.disable("probe")).await;
    let info = info.unwrap();
    assert_eq!((info.state, info.error), (PluginState::Disabled, None));
    let row = db::get(&f.db, "probe").await.unwrap().unwrap();
    assert_eq!((row.enabled, row.last_error), (false, None));
    f.host.enable("probe", asked()).await.unwrap();
    assert_eq!(count().await, "1", "a new sandbox");

    (f.settings.lock().unwrap()).insert("count".into(), json!(7));
    change_during_a_call(&f, &server, f.host.reload_settings("probe")).await;
    f.host.run_task("probe", "echo").await.unwrap();
    let echoed: Value = serde_json::from_str(&stored(&f, "settings").await.unwrap()).unwrap();
    assert_eq!(echoed["count"], 7);

    let update = f.host.install(updated("probe", "1.2.3", "1.2.4"));
    let info = change_during_a_call(&f, &server, update).await.unwrap();
    assert_eq!(info.manifest.version, "1.2.4");
    assert_eq!((info.state, info.error), (PluginState::Enabled, None));
    assert_eq!(count().await, "1", "the new version's sandbox");

    let removed = change_during_a_call(&f, &server, f.host.remove("probe")).await;
    removed.unwrap();
    assert!(f.host.list().await.is_empty());
    assert_eq!(stored(&f, "counter").await, None);
    assert!(events.try_recv().is_err(), "nothing was announced");
}

/// Every event reaches the plugin once: one that waits is kept through a restart and an
/// update, and one the plugin was in the middle of isn't sent again.
#[tokio::test]
#[ignore = "needs TRUCKBED_TEST_PLUGINS (dev/truckbed check sets it)"]
async fn events_outlast_a_restart_and_an_update() {
    let server = HeldServer::start().await;
    let f = held_probe(&server).await;
    let kinds = async |expected: &str| {
        eventually(async || {
            let kinds = stored(&f, "event_kinds").await?;
            (kinds.split(' ').count() >= expected.split(' ').count()).then_some(kinds)
        })
        .await
    };

    // In the middle of the first event, with the second one queued.
    f.bus.publish(item_added(1));
    let call = server.asked().await;
    f.bus.publish(scan_finished());
    within("the restart", f.host.reload_settings("probe")).await;
    call.hung_up().await;
    let expected = "item_added library_scan_finished";
    assert_eq!(kinds(expected).await, expected);

    f.bus.publish(item_added(2));
    let call = server.asked().await;
    f.bus.publish(scan_finished());
    let update = f.host.install(updated("probe", "1.2.3", "1.2.4"));
    within("the update", update).await.unwrap();
    call.hung_up().await;
    let expected = "item_added library_scan_finished item_added library_scan_finished";
    assert_eq!(kinds(expected).await, expected);

    // The event waits for a task: the update comes before the plugin saw any of it.
    let update = async {
        f.bus.publish(scan_finished());
        f.host
            .install(updated("probe", "1.2.3", "1.2.5"))
            .await
            .unwrap()
    };
    change_during_a_call(&f, &server, update).await;
    let expected = format!("{expected} library_scan_finished");
    assert_eq!(kinds(&expected).await, expected);
}

/// An upstream that never answers is an error the plugin gets in time to end its call: it
/// doesn't run out of time, which would count as a crash.
#[tokio::test]
#[ignore = "needs TRUCKBED_TEST_PLUGINS (dev/truckbed check sets it)"]
async fn a_slow_upstream_is_not_a_crash() {
    let server = HeldServer::start().await;
    let f = fixture(Limits {
        task: Duration::from_secs(2),
        ..Limits::default()
    })
    .await;
    (f.settings.lock().unwrap()).insert("url".into(), Value::String(server.url.clone()));
    f.host.install(plugin("probe")).await.unwrap();
    f.host.enable("probe", asked()).await.unwrap();
    f.host.run_task("probe", "counter").await.unwrap();

    let (task, call) = tokio::join!(
        within("the task to end", f.host.run_task("probe", "fetch")),
        server.asked()
    );
    assert!(
        matches!(&task, Err(PluginError::Call(CallError::Plugin(m))) if m == "the request timed out"),
        "{task:?}"
    );
    call.hung_up().await;
    f.host.run_task("probe", "counter").await.unwrap();
    assert_eq!(stored(&f, "counter").await.as_deref(), Some("2"));
}

/// A caller that goes away in the middle of a call doesn't leave a sandbox behind that fails
/// the next one.
#[tokio::test]
#[ignore = "needs TRUCKBED_TEST_PLUGINS (dev/truckbed check sets it)"]
async fn a_dropped_call_leaves_the_plugin_usable() {
    let server = HeldServer::start().await;
    let f = held_probe(&server).await;
    let call = tokio::select! {
        done = f.host.run_task("probe", "fetch") => panic!("not answered yet: {done:?}"),
        call = server.asked() => call,
    };
    call.hung_up().await;
    f.host.run_task("probe", "counter").await.unwrap();
    assert_eq!(f.host.info("probe").await.unwrap().error, None);
}

/// Uploading a plugin over the file another one was loaded from replaces that one.
#[tokio::test]
#[ignore = "needs TRUCKBED_TEST_PLUGINS (dev/truckbed check sets it)"]
async fn an_upload_replaces_what_its_file_held() {
    let f = fixture(Limits::default()).await;
    std::fs::write(f.host.dir().join("probe.wasm"), plugin("webhook")).unwrap();
    f.host.rescan().await.unwrap();
    assert_eq!(f.host.list().await[0].manifest.id, "webhook");
    f.host.install(plugin("probe")).await.unwrap();
    let list = f.host.list().await;
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].manifest.id, "probe");
    let files = std::fs::read_dir(f.host.dir()).unwrap().count();
    assert_eq!(files, 1, "no temporary file stays");
}

/// Removing a plugin that is in the folder twice loads the second file, as a new plugin.
#[tokio::test]
#[ignore = "needs TRUCKBED_TEST_PLUGINS (dev/truckbed check sets it)"]
async fn removing_a_plugin_leaves_its_second_file() {
    let f = fixture(Limits::default()).await;
    for name in ["a-probe.wasm", "b-probe.wasm"] {
        std::fs::write(f.host.dir().join(name), plugin("probe")).unwrap();
    }
    f.host.rescan().await.unwrap();
    f.host.enable("probe", asked()).await.unwrap();
    f.host.remove("probe").await.unwrap();
    let list = f.host.list().await;
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].file, "b-probe.wasm");
    assert_eq!(list[0].state, PluginState::Disabled);
    assert!(f.host.broken().is_empty());
}

#[tokio::test]
#[ignore = "needs TRUCKBED_TEST_PLUGINS (dev/truckbed check sets it)"]
async fn a_plugins_requests_and_downloads_share_its_connections() {
    let bytes = plugin("probe");
    let (url, connections) = counting_server().await;
    let f = fixture(Limits::default()).await;
    f.host.install(bytes).await.unwrap();
    f.host.enable("probe", asked()).await.unwrap();

    let poster = format!("{url}/poster.png");
    assert_eq!(
        f.host.download("probe", &poster, 1024).await.unwrap(),
        b"ok"
    );
    assert_eq!(
        f.host.download("probe", &poster, 1024).await.unwrap(),
        b"ok"
    );
    f.settings
        .lock()
        .unwrap()
        .insert("url".into(), Value::String(format!("{url}/data")));
    f.host.reload_settings("probe").await;
    f.host.run_task("probe", "fetch").await.unwrap();
    assert_eq!(stored(&f, "fetched").await.as_deref(), Some("200 ok"));
    assert_eq!(connections.load(Ordering::SeqCst), 1);
}

#[tokio::test]
#[ignore = "needs TRUCKBED_TEST_PLUGINS (dev/truckbed check sets it)"]
async fn events_reach_subscribed_plugins_with_their_details() {
    let bytes = plugin("probe");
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

    f.host.enable("probe", asked()).await.unwrap();
    // Not subscribed: ignored.
    f.bus.publish(Event::UserCreated { user_id: 1 });
    f.bus.publish(Event::ItemAdded {
        item_id: 42,
        library_id: 1,
        kind: truckbed_core::model::ItemKind::Movie,
    });
    // Events reach a plugin in order: once the last one arrived, the earlier ones were
    // either delivered before it or not at all.
    let last = eventually(async || {
        let v = stored(&f, "last_event").await?;
        v.contains("item_added").then_some(v)
    })
    .await;
    assert_eq!(
        stored(&f, "event_kinds").await.as_deref(),
        Some("item_added")
    );
    let last: Value = serde_json::from_str(&last).unwrap();
    assert_eq!(last["payload"]["itemId"], 42);
    assert_eq!(last["payload"]["libraryId"], 1);
    server.verify().await;
}

fn movie(title: &str) -> LookupQuery {
    LookupQuery {
        kind: MediaKind::Movie,
        title: title.into(),
        year: Some(2008),
        ids: vec![],
        series_ids: vec![],
        season_number: None,
        episode_number: None,
        language: "en-US".into(),
    }
}

#[tokio::test]
#[ignore = "needs TRUCKBED_TEST_PLUGINS (dev/truckbed check sets it)"]
async fn metadata_lookups_ask_running_providers() {
    let bytes = plugin("probe");
    let f = fixture(Limits::default()).await;
    f.host.install(bytes).await.unwrap();
    let query = movie("Big Buck Bunny");
    assert!(f.host.lookup(&query).await.found.is_empty());
    assert!(!f.host.has_metadata_providers());
    f.host.enable("probe", asked()).await.unwrap();
    assert!(f.host.has_metadata_providers());
    let lookup = f.host.lookup(&query).await;
    assert_eq!((lookup.found.len(), lookup.retry.len()), (1, 0));
    let (id, m) = &lookup.found[0];
    assert_eq!(id, "probe");
    assert_eq!(m.original_title.as_deref(), Some("BIG BUCK BUNNY"));
    assert_eq!(m.overview.as_deref(), Some("MediaKind::Movie in en-US"));
    assert_eq!((m.year, m.runtime_minutes), (Some(2008), Some(42)));
    assert_eq!(
        m.ids,
        vec![("probe".to_owned(), "big buck bunny".to_owned())]
    );
}

/// "Not found" is an answer; an error means the title should be looked up again.
#[tokio::test]
#[ignore = "needs TRUCKBED_TEST_PLUGINS (dev/truckbed check sets it)"]
async fn a_failed_lookup_asks_for_another_try() {
    let f = fixture(Limits::default()).await;
    f.host.install(plugin("probe")).await.unwrap();
    f.host.enable("probe", asked()).await.unwrap();

    let lookup = f.host.lookup(&movie("Unknown")).await;
    assert!(lookup.found.is_empty() && lookup.retry.is_empty());
    let lookup = f.host.lookup(&movie("Unavailable")).await;
    assert!(lookup.found.is_empty());
    assert_eq!(lookup.retry, ["probe"]);
}

/// A plugin that has only failed for longer than the limit has no titles kept for it, until
/// it answers again.
#[tokio::test]
#[ignore = "needs TRUCKBED_TEST_PLUGINS (dev/truckbed check sets it)"]
async fn a_plugin_that_only_fails_stops_asking_for_another_try() {
    let f = fixture(Limits {
        lookup_retry: Duration::ZERO,
        ..Limits::default()
    })
    .await;
    f.host.install(plugin("probe")).await.unwrap();
    f.host.enable("probe", asked()).await.unwrap();
    let lookup = f.host.lookup(&movie("Unavailable")).await;
    assert!(lookup.found.is_empty() && lookup.retry.is_empty());
    let info = f.host.info("probe").await.unwrap();
    assert_eq!(info.state, PluginState::Enabled);
    assert_eq!(
        info.error.as_deref(),
        Some("the probe has no answer right now")
    );
}

#[tokio::test]
#[ignore = "needs TRUCKBED_TEST_PLUGINS (dev/truckbed check sets it)"]
async fn misbehaving_plugins_are_stopped() {
    let bytes = plugin("probe");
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

    // Waiting in the host counts like computing.
    let err = within("the sleep to be cut off", f.host.run_task("probe", "sleep")).await;
    assert!(
        matches!(&err, Err(PluginError::Call(CallError::Trap(m))) if m.contains("out of time")),
        "{err:?}"
    );
    f.host.run_task("probe", "counter").await.unwrap();
    assert_eq!(stored(&f, "counter").await.as_deref(), Some("1"));

    let err = f.host.run_task("probe", "alloc").await.unwrap_err();
    assert!(
        matches!(&err, PluginError::Call(CallError::Trap(m)) if m.contains("out of memory")),
        "{err}"
    );
    // A guest bug that touches memory is a crash, not a lack of memory.
    f.host.run_task("probe", "counter").await.unwrap();
    let err = f.host.run_task("probe", "out_of_bounds").await.unwrap_err();
    assert!(
        matches!(&err, PluginError::Call(CallError::Trap(m))
            if m.contains("out of bounds") && !m.contains("out of memory")),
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

fn request(method: &str, path: &str) -> RouteRequest {
    RouteRequest {
        method: method.into(),
        path: path.into(),
        query: "q=1".into(),
        headers: vec![("accept".into(), "application/json".into())],
        body: b"hello".to_vec(),
        caller: RouteCaller {
            user_id: 7,
            username: "ann".into(),
            display_name: "Ann".into(),
            permissions: vec!["manage_plugins".into()],
        },
    }
}

#[tokio::test]
#[ignore = "needs TRUCKBED_TEST_PLUGINS (dev/truckbed check sets it)"]
async fn routes_answer_requests() {
    let f = fixture(Limits {
        route: Duration::from_millis(500),
        ..Limits::default()
    })
    .await;
    let info = f.host.install(plugin("probe")).await.unwrap();
    assert!(info.manifest.capabilities.routes);
    assert_eq!(info.manifest.routes.len(), 14);
    let (routes, state) = f.host.routes("probe").unwrap();
    assert_eq!(state, PluginState::Disabled);
    assert_eq!(routes[2].permission.as_deref(), Some("manage_plugins"));
    assert!(f.host.routes("nope").is_none());

    // Off: not called.
    let err = f.host.handle_http("probe", request("GET", "/echo")).await;
    assert_eq!(
        err.err(),
        Some(RouteError::Unavailable(PluginState::Disabled))
    );
    assert_eq!(stored(&f, "http_calls").await, None);
    let err = f.host.handle_http("nope", request("GET", "/echo")).await;
    assert_eq!(err.err(), Some(RouteError::NotFound("nope".into())));

    f.host.enable("probe", asked()).await.unwrap();
    let answer = f
        .host
        .handle_http("probe", request("POST", "/echo"))
        .await
        .unwrap();
    assert_eq!(answer.status, 200);
    let echoed: Value = serde_json::from_slice(&answer.body).unwrap();
    assert_eq!(
        echoed,
        json!({
            "method": "POST", "path": "/echo", "query": "q=1",
            "headers": [["accept", "application/json"]], "body": "hello",
            "caller": {"userId": 7, "username": "ann", "displayName": "Ann", "permissions": ["manage_plugins"]},
        })
    );
    assert_eq!(stored(&f, "http_calls").await.as_deref(), Some("1"));

    // An error is the plugin's answer: it isn't recorded as a failure and isn't a crash.
    let err = f.host.handle_http("probe", request("GET", "/fail")).await;
    assert_eq!(
        err.err(),
        Some(RouteError::Failed(CallError::Plugin(
            "probe route failed".into()
        )))
    );
    let info = f.host.info("probe").await.unwrap();
    assert_eq!((info.state, info.error), (PluginState::Enabled, None));

    // Out of time, and a panic: crashes, which count towards turning it off.
    let err = f.host.handle_http("probe", request("GET", "/slow")).await;
    assert!(
        matches!(&err, Err(RouteError::Failed(CallError::Trap(m))) if m.contains("out of time")),
        "{err:?}"
    );
    let mut events = f.bus.subscribe();
    for _ in 0..2 {
        let err = f.host.handle_http("probe", request("GET", "/panic")).await;
        assert!(
            matches!(&err, Err(RouteError::Failed(CallError::Trap(m))) if m.contains("panic")),
            "{err:?}"
        );
    }
    let info = f.host.info("probe").await.unwrap();
    assert_eq!(info.state, PluginState::Disabled);
    assert!(
        info.error
            .unwrap()
            .contains("Turned off after crashing 3 times"),
    );
    assert!(matches!(
        events.try_recv().map(|e| (*e).clone()),
        Ok(Event::PluginStopped { .. })
    ));
    let err = f.host.handle_http("probe", request("GET", "/echo")).await;
    assert_eq!(
        err.err(),
        Some(RouteError::Unavailable(PluginState::Disabled))
    );
}

/// A route call that computes is stopped too, and its caller is told why.
#[tokio::test]
#[ignore = "needs TRUCKBED_TEST_PLUGINS (dev/truckbed check sets it)"]
async fn a_stopped_route_call_is_unavailable() {
    let f = fixture(Limits::default()).await;
    f.host.install(plugin("probe")).await.unwrap();
    f.host.enable("probe", asked()).await.unwrap();
    let (answer, ()) = tokio::join!(
        f.host.handle_http("probe", request("GET", "/slow")),
        async {
            // It counted itself, then started to spin.
            eventually(async || stored(&f, "http_calls").await).await;
            within("the restart", f.host.reload_settings("probe")).await;
        }
    );
    assert_eq!(
        answer.err(),
        Some(RouteError::Unavailable(PluginState::Enabled))
    );
    let (answer, ()) = tokio::join!(
        f.host.handle_http("probe", request("GET", "/slow")),
        async {
            eventually(async || stored(&f, "http_calls").await.filter(|n| n == "2")).await;
            within("the plugin to be off", f.host.disable("probe"))
                .await
                .unwrap();
        }
    );
    assert_eq!(
        answer.err(),
        Some(RouteError::Unavailable(PluginState::Disabled))
    );
}

// One thread: wasm that spins must still let the rest of the server run.
#[tokio::test]
#[ignore = "needs TRUCKBED_TEST_PLUGINS (dev/truckbed check sets it)"]
async fn a_busy_plugin_turns_route_calls_away() {
    let f = fixture(Limits {
        route: Duration::from_secs(3),
        route_wait: Duration::from_millis(100),
        ..Limits::default()
    })
    .await;
    f.host.install(plugin("probe")).await.unwrap();
    f.host.enable("probe", asked()).await.unwrap();
    let host = Arc::new(f.host);
    let slow = tokio::spawn({
        let host = host.clone();
        async move { host.handle_http("probe", request("GET", "/slow")).await }
    });
    // The slow call counted itself before it started to spin: it holds the plugin now.
    eventually(async || {
        db::storage_get(&f.db, "probe", "http_calls")
            .await
            .unwrap()
            .filter(|v| v == b"1")
    })
    .await;
    let started = std::time::Instant::now();
    let err = host.handle_http("probe", request("GET", "/echo")).await;
    assert_eq!(err.err(), Some(RouteError::Busy));
    assert!(started.elapsed() < Duration::from_secs(2));
    // The slow call runs out of time; then the plugin answers again.
    assert!(matches!(
        slow.await.unwrap(),
        Err(RouteError::Failed(CallError::Trap(_)))
    ));
    let answer = host
        .handle_http("probe", request("GET", "/echo"))
        .await
        .unwrap();
    assert_eq!(answer.status, 200);
}

/// A plugin whose manifest lists no routes has none to call. It runs beside one that has some.
#[tokio::test]
#[ignore = "needs TRUCKBED_TEST_PLUGINS (dev/truckbed check sets it)"]
async fn a_plugin_without_routes_serves_none() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/hook"))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;
    let f = fixture(Limits::default()).await;
    let hook = Value::String(format!("{}/hook", server.uri()));
    (f.settings.lock().unwrap()).insert("url".into(), hook);
    let manifest = f.host.install(plugin("webhook")).await.unwrap().manifest;
    assert!(manifest.routes.is_empty() && !manifest.capabilities.routes);
    let info = f.host.enable("webhook", manifest.capabilities).await;
    assert_eq!(info.unwrap().state, PluginState::Enabled);
    assert_eq!(f.host.routes("webhook").unwrap().0, vec![]);
    let err = f.host.handle_http("webhook", request("GET", "/echo")).await;
    assert_eq!(err.err(), Some(RouteError::NotFound("webhook".into())));

    f.host.install(plugin("probe")).await.unwrap();
    f.host.enable("probe", asked()).await.unwrap();
    let answer = f.host.handle_http("probe", request("GET", "/echo")).await;
    assert_eq!(answer.unwrap().status, 200);
    f.host.run_task("webhook", "test").await.unwrap();
    server.verify().await;
}
