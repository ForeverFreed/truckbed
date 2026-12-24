//! Test plugin for the plugin host's tests (`crates/plugin-host/tests`, `crates/api/tests`).
//! Each task and route exercises one host function or one way of misbehaving. Its UI
//! extensions (a `search_results` slot, two pages, a script) are what the app's tests draw.

use truckbed_plugin_sdk::{
    Event, Image, ImageKind, ItemMetadata, LookupQuery, Plugin, export_plugin, http, log, routes,
    serde_json, settings_json, storage,
};

struct Probe;

impl Plugin for Probe {
    const MANIFEST: &'static str = include_str!("../plugin.json");

    fn on_event(event: Event) -> Result<(), String> {
        let record = serde_json::json!({ "kind": event.kind, "payload": event.payload });
        storage::set("last_event", record.to_string().as_bytes())?;
        // Every kind it got, in order, so tests can tell what never arrived.
        let mut kinds = storage::get_string("event_kinds").unwrap_or_default();
        if !kinds.is_empty() {
            kinds.push(' ');
        }
        kinds.push_str(&event.kind);
        storage::set("event_kinds", kinds.as_bytes())?;
        if event.kind == "item_added" {
            let url = settings_json()["url"]
                .as_str()
                .unwrap_or_default()
                .to_owned();
            if !url.is_empty() {
                http::post_json(&url, &[], &record)?;
            }
        }
        Ok(())
    }

    fn run_task(name: &str) -> Result<(), String> {
        match name {
            "echo" => {
                let settings = settings_json();
                log::info(&format!("settings: {settings}"));
                storage::set("settings", settings.to_string().as_bytes())
            }
            "fetch" => {
                let url = settings_json()["url"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned();
                let response = http::get(&url, &[("x-probe", "1")])?;
                storage::set(
                    "fetched",
                    format!("{} {}", response.status, response.text()).as_bytes(),
                )
            }
            "storage" => {
                storage::set("a", b"1")?;
                storage::set("b", b"2")?;
                storage::delete("a")?;
                let seen = format!(
                    "{:?} {:?}",
                    storage::get_string("a"),
                    storage::get_string("b")
                );
                storage::set("seen", seen.as_bytes())
            }
            "counter" => {
                // Kept in memory: shows whether the sandbox was restarted.
                static COUNT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
                let n = COUNT.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
                storage::set("counter", n.to_string().as_bytes())
            }
            "stdout" => {
                println!("hello from stdout");
                eprintln!("hello from stderr");
                Ok(())
            }
            "spin" => loop {
                std::hint::spin_loop();
            },
            // Waits in the host: no wasm runs meanwhile.
            "sleep" => {
                std::thread::sleep(std::time::Duration::from_secs(3600));
                Ok(())
            }
            "alloc" => {
                let mut blocks = Vec::new();
                loop {
                    blocks.push(vec![1u8; 16 << 20]);
                    if blocks.len() > 1000 {
                        return Ok(());
                    }
                }
            }
            "out_of_bounds" => {
                // A read past the end of linear memory (which never grows anywhere near
                // 4 GiB here) traps: a guest bug, not a lack of memory.
                let address = (u32::MAX - 8) as usize as *const u64;
                // SAFETY: none; reading out of bounds on purpose is the point of the task.
                let value = unsafe { std::ptr::read_volatile(address) };
                Err(format!("read {value} out of bounds"))
            }
            "panic" => panic!("probe panicked"),
            "fail" => Err("probe failed".into()),
            other => Err(format!("no task named `{other}`")),
        }
    }

    fn lookup(query: LookupQuery) -> Result<Option<ItemMetadata>, String> {
        if query.title == "Unknown" {
            return Ok(None);
        }
        if query.title == "Unavailable" {
            return Err("the probe has no answer right now".into());
        }
        Ok(Some(ItemMetadata {
            ids: vec![("probe".into(), query.title.to_lowercase())],
            title: None,
            original_title: Some(query.title.to_uppercase()),
            overview: Some(format!("{:?} in {}", query.kind, query.language)),
            tagline: None,
            premiere_date: None,
            year: query.year,
            runtime_minutes: Some(42),
            community_rating: None,
            official_rating: None,
            genres: vec!["Probe".into()],
            studios: vec![],
            // The poster comes from the `url` setting, so tests can serve it.
            images: match settings_json()["url"].as_str().filter(|u| !u.is_empty()) {
                Some(url) => vec![Image {
                    kind: ImageKind::Poster,
                    url: url.to_owned(),
                }],
                None => vec![],
            },
        }))
    }

    fn handle(request: routes::Request) -> Result<routes::Response, String> {
        // Counts every call, so tests can tell the server answered without calling it.
        let calls = storage::get_string("http_calls")
            .and_then(|n| n.parse::<u32>().ok())
            .unwrap_or(0);
        storage::set("http_calls", (calls + 1).to_string().as_bytes())?;
        let echo = || {
            routes::Response::json(
                200,
                &serde_json::json!({
                    "method": request.method,
                    "path": request.path,
                    "query": request.query,
                    "headers": request.headers,
                    "body": request.text(),
                    "caller": {
                        "userId": request.caller.user_id,
                        "username": request.caller.username,
                        "displayName": request.caller.display_name,
                        "permissions": request.caller.permissions,
                    },
                }),
            )
        };
        let path = request.path.as_str();
        match path {
            "/echo" | "/admin" => Ok(echo()),
            "/files/poster.png" => Ok(routes::Response::new(200, "image/png", POSTER.to_vec())
                .with_header("cache-control", "max-age=3600")),
            _ if path.starts_with("/files") => Ok(echo()),
            "/search" if request.method == "POST" => Ok(search_action(&request)),
            "/search" => Ok(search(&request.query_param("q").unwrap_or_default())),
            "/ui/page" => Ok(routes::Response::html(PAGE)),
            "/ui/admin" => Ok(routes::Response::html(
                "<!doctype html><title>Probe admin</title><p>Probe admin page</p>",
            )),
            "/ui/script.js" => Ok(routes::Response::new(
                200,
                "text/javascript; charset=utf-8",
                "window.__truckbedProbeScript = true;\n",
            )),
            "/slow" => loop {
                std::hint::spin_loop();
            },
            "/panic" => panic!("probe panicked in a route"),
            "/fail" => Err("probe route failed".into()),
            // Any status, `?code=302`.
            "/status" => {
                let code = request
                    .query_param("code")
                    .and_then(|c| c.parse().ok())
                    .unwrap_or(200);
                Ok(routes::Response::text(code, "status")
                    .with_header("location", "https://example.com/"))
            }
            "/headers" => Ok(routes::Response::text(200, "headers")
                .with_header("set-cookie", "truckbed_session=stolen")
                .with_header("location", "https://example.com/")
                .with_header("content-security-policy", "default-src *")
                .with_header("access-control-allow-origin", "*")
                .with_header("x-probe", "1")
                .with_header("Cache-Control", "max-age=60")
                .with_header("etag", "\"probe\"")
                .with_header("content-language", "en")
                .with_header("content-disposition", "inline")
                .with_header("last-modified", "Mon, 07 Dec 2026 00:00:00 GMT")),
            "/page" => Ok(routes::Response::html(
                "<!doctype html><title>Probe</title><script>document.title = 'ran'</script><p>Probe page</p>",
            )),
            // One byte over the 16 MiB a route may answer.
            "/huge" => Ok(routes::Response::new(
                200,
                "application/octet-stream",
                vec![b'x'; (16 << 20) + 1],
            )),
            _ => Ok(routes::Response::not_found()),
        }
    }
}

/// The `search_results` slot's answer for `q`: three items, each showing one part of the
/// item shape (`docs/plugins.md`, Slots). `fail` is a 500, `empty` has no items.
fn search(q: &str) -> routes::Response {
    match q {
        "fail" => routes::Response::json(
            500,
            &serde_json::json!({ "message": "The probe failed on purpose" }),
        ),
        "empty" => routes::Response::json(200, &serde_json::json!({ "items": [] })),
        _ => routes::Response::json(200, &serde_json::json!({ "items": items(q) })),
    }
}

/// The items for `q`. The first one's title is `q` itself, markup and all, so a test can see
/// it shown as text.
fn items(q: &str) -> Vec<serde_json::Value> {
    vec![
        serde_json::json!({
            "id": "with-image",
            "title": q,
            "subtitle": "A poster from the plugin's own route",
            "image": "/files/poster.png",
            "actions": [{ "id": "request", "label": "Request" }],
        }),
        serde_json::json!({
            "id": "with-status",
            "title": format!("{q} (available)"),
            "status": "Available",
        }),
        serde_json::json!({
            "id": "with-actions",
            "title": format!("{q} (two actions)"),
            "subtitle": "2026",
            "actions": [
                { "id": "request", "label": "Request" },
                { "id": "fail", "label": "Request again" },
            ],
            "unknownField": "ignored",
        }),
    ]
}

/// `POST /search` with `{ "action": "<id>", "item": "<id>" }` (and the search's `?q=`): the
/// item, now requested. Action `fail` is a 409.
fn search_action(request: &routes::Request) -> routes::Response {
    let message = |status: u16, text: &str| {
        routes::Response::json(status, &serde_json::json!({ "message": text }))
    };
    let body: serde_json::Value = match request.json() {
        Ok(body) => body,
        Err(e) => return message(400, &e),
    };
    let (Some(action), Some(id)) = (body["action"].as_str(), body["item"].as_str()) else {
        return message(400, "send { \"action\": \"<id>\", \"item\": \"<id>\" }");
    };
    if action == "fail" {
        return message(409, "Already requested");
    }
    let q = request.query_param("q").unwrap_or_default();
    let Some(mut item) = items(&q).into_iter().find(|item| item["id"] == id) else {
        return message(404, &format!("No item `{id}`"));
    };
    item["status"] = "Requested".into();
    if let Some(item) = item.as_object_mut() {
        item.remove("actions");
    }
    routes::Response::json(
        200,
        &serde_json::json!({ "message": format!("Requested {id}"), "item": item }),
    )
}

/// The page extension: one document with inline CSS and JS only. It uses the bridge the app
/// hands to pages (`window.truckbed`: `fetch` to its own routes, a picture from them,
/// `navigate`, `toast`, the theme as CSS variables) and says so when there's none. Each button
/// writes what happened to its own status line, for the UI's tests.
const PAGE: &str = r#"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<title>Probe page</title>
<style>
  body { font: var(--text-body, 16px sans-serif); margin: var(--space-4, 16px); background: var(--bg, #fff); color: var(--text-1, #000); }
  h1 { font: var(--text-h2, bold 20px sans-serif); margin: 0 0 var(--space-3, 12px); }
  .swatch { display: inline-block; width: 48px; height: 24px; vertical-align: middle; border: 1px solid var(--border, #888); border-radius: var(--radius-sm, 4px); }
  #bg { background: var(--bg, transparent); }
  #fg { background: var(--text-1, transparent); }
  #accent { background: var(--accent, transparent); }
  .row { display: flex; flex-wrap: wrap; align-items: center; gap: var(--space-2, 8px); margin: var(--space-2, 8px) 0; }
  button { font: inherit; color: var(--on-accent, #000); background: var(--accent, #ccc); border: 0; border-radius: var(--radius-md, 8px); padding: var(--space-2, 8px) var(--space-4, 16px); }
  button:focus { outline: 2px solid var(--text-1, #000); outline-offset: 2px; }
  output { font: var(--text-mono, 13px monospace); color: var(--text-2, #444); overflow-wrap: anywhere; }
</style>
</head>
<body>
<h1>Probe page</h1>
<p id="bridge">Checking for the bridge…</p>
<p>Theme: <span id="scheme">unknown</span> <span class="swatch" id="bg"></span> <span class="swatch" id="fg"></span> <span class="swatch" id="accent"></span></p>
<div class="row"><button id="fetch" type="button">Fetch /echo</button> <output id="fetch-status"></output></div>
<div class="row"><button id="direct" type="button">Fetch example.com directly</button> <output id="direct-status"></output></div>
<div class="row"><button id="navigate" type="button">Go to search</button> <output id="navigate-status"></output></div>
<div class="row"><button id="toast" type="button">Show a toast</button> <output id="toast-status"></output></div>
<p><img id="poster" data-truckbed-src="/files/poster.png" alt="Probe poster" width="40" height="60"></p>
<script>
  (function () {
    var bridge = window.truckbed;
    var status = function (id, text) { document.getElementById(id + "-status").textContent = text; };
    document.getElementById("bridge").textContent = bridge ? "Bridge: present" : "Bridge: missing";
    if (bridge) {
      bridge.ready.then(function () { document.getElementById("bridge").textContent = "Bridge: ready"; });
      bridge.onTheme(function (theme) { document.getElementById("scheme").textContent = theme.colorScheme; });
    }
    var need = function (id) { if (!bridge) { status(id, "no bridge"); return false; } return true; };
    document.getElementById("fetch").addEventListener("click", function () {
      if (!need("fetch")) return;
      bridge.fetch("/echo?x=1").then(function (r) {
        return r.json().then(function (body) { status("fetch", "fetch: " + r.status + " " + body.method + " " + body.path + " " + body.query); });
      }, function (e) { status("fetch", "fetch failed: " + e.message); });
    });
    document.getElementById("direct").addEventListener("click", function () {
      try {
        fetch("https://example.com").then(function () { status("direct", "direct: allowed"); }, function () { status("direct", "direct: blocked"); });
      } catch (e) { status("direct", "direct: blocked"); }
    });
    document.getElementById("navigate").addEventListener("click", function () {
      if (need("navigate")) bridge.navigate("/search").then(function () { status("navigate", "navigate: done"); }, function (e) { status("navigate", "navigate failed: " + e.message); });
    });
    document.getElementById("toast").addEventListener("click", function () {
      if (need("toast")) bridge.toast("Hello from the probe").then(function () { status("toast", "toast: shown"); }, function (e) { status("toast", "toast failed: " + e.message); });
    });
  })();
</script>
</body>
</html>
"#;

/// A 2×3 PNG for the slot item's and the page's picture.
const POSTER: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x02, 0x00, 0x00, 0x00, 0x03, 0x08, 0x02, 0x00, 0x00, 0x00, 0x36, 0x88, 0x49,
    0xd6, 0x00, 0x00, 0x00, 0x10, 0x49, 0x44, 0x41, 0x54, 0x78, 0xda, 0x63, 0xb0, 0x6e, 0xfa, 0x06,
    0x44, 0x0c, 0x28, 0x14, 0x00, 0x66, 0xc0, 0x0a, 0x33, 0x8b, 0xf2, 0x3a, 0xe9, 0x00, 0x00, 0x00,
    0x00, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
];

export_plugin!(Probe);
