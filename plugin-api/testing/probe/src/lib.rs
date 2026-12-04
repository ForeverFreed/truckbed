//! Test plugin for the plugin host's tests (`crates/plugin-host/tests`). Each task exercises
//! one host function or one way of misbehaving.

use truckbed_plugin_sdk::{
    Event, Image, ImageKind, ItemMetadata, LookupQuery, Plugin, export_plugin, http, log,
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
}

export_plugin!(Probe);
