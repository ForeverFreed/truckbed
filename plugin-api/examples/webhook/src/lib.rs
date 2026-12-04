//! Example plugin: sends server events to a webhook (docs/plugins.md).
//!
//! The URL is the admin's choice, so the manifest asks for any host (`*`).

use serde::Deserialize;
use serde_json::{Value, json};
use truckbed_plugin_sdk::{Event, Plugin, export_plugin, http, log, serde_json, settings};

#[derive(Deserialize)]
struct Settings {
    url: String,
    format: String,
    events: Vec<String>,
    authorization: String,
    episodes: bool,
}

struct Webhook;

impl Plugin for Webhook {
    const MANIFEST: &'static str = include_str!("../plugin.json");

    fn on_event(event: Event) -> Result<(), String> {
        let s: Settings = settings()?;
        if !s.events.contains(&event.kind) {
            return Ok(());
        }
        let Some(text) = describe(&event, s.episodes) else {
            return Ok(());
        };
        send(&s, &event.kind, &text, &event.payload)
    }

    fn run_task(name: &str) -> Result<(), String> {
        match name {
            "test" => {
                let s: Settings = settings()?;
                send(&s, "test", "TruckBed can reach this webhook.", &json!({}))?;
                log::info("test message sent");
                Ok(())
            }
            other => Err(format!("no task named `{other}`")),
        }
    }
}

/// The message for an event, or `None` when it isn't worth one.
fn describe(event: &Event, episodes: bool) -> Option<String> {
    let p = &event.payload;
    let title = || {
        let item = &p["item"];
        let title = item["title"].as_str().unwrap_or("Something");
        match item["year"].as_i64() {
            Some(year) => format!("{title} ({year})"),
            None => title.to_owned(),
        }
    };
    let user = || {
        let u = &p["user"];
        u["displayName"]
            .as_str()
            .filter(|n| !n.is_empty())
            .or(u["username"].as_str())
            .unwrap_or("Someone")
            .to_owned()
    };
    let library = || {
        p["library"]["name"]
            .as_str()
            .unwrap_or("a library")
            .to_owned()
    };
    match event.kind.as_str() {
        "item_added" => {
            let kind = p["kind"].as_str().unwrap_or_default();
            let what = match kind {
                "movie" => "New movie",
                "series" => "New show",
                "season" if episodes => "New season",
                "episode" if episodes => "New episode",
                _ => return None,
            };
            Some(format!("{what} in {}: {}", library(), title()))
        }
        "item_played" => p["played"]
            .as_bool()
            .unwrap_or(false)
            .then(|| format!("{} finished {}", user(), title())),
        "library_scan_finished" => Some(format!(
            "Scan of {} finished: {} added, {} updated, {} removed",
            library(),
            p["added"].as_u64().unwrap_or(0),
            p["updated"].as_u64().unwrap_or(0),
            p["removed"].as_u64().unwrap_or(0)
        )),
        "user_created" => Some(format!(
            "New account: {}",
            p["user"]["username"].as_str().unwrap_or("someone")
        )),
        _ => None,
    }
}

fn send(s: &Settings, kind: &str, text: &str, payload: &Value) -> Result<(), String> {
    if s.url.trim().is_empty() {
        return Err("no webhook URL is set".into());
    }
    let body = match s.format.as_str() {
        "discord" => json!({ "content": text }),
        "slack" => json!({ "text": text }),
        _ => json!({ "event": kind, "text": text, "data": payload }),
    };
    let mut headers = Vec::new();
    if !s.authorization.is_empty() {
        headers.push(("authorization", s.authorization.as_str()));
    }
    let response = http::post_json(s.url.trim(), &headers, &body)?;
    if !response.is_success() {
        return Err(format!("the webhook answered HTTP {}", response.status));
    }
    Ok(())
}

export_plugin!(Webhook);
