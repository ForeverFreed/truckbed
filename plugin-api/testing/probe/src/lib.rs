//! Test plugin for the plugin host's tests (`crates/plugin-host/tests`, `crates/api/tests`).
//! Each task and route exercises one host function or one way of misbehaving.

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
            "alloc" => {
                let mut blocks = Vec::new();
                loop {
                    blocks.push(vec![1u8; 16 << 20]);
                    if blocks.len() > 1000 {
                        return Ok(());
                    }
                }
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
            _ if path.starts_with("/files") => Ok(echo()),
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

export_plugin!(Probe);
