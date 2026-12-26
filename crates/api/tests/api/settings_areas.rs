//! Settings areas: which part of the server's settings a role may see and change. Every route
//! that asks for an area is walked as someone with none, with all the others, with only that
//! one, and as an admin; what an answer holds follows the caller's areas; and nobody reaches
//! another account, or past their own role, through an area they don't hold.

use std::collections::{BTreeMap, BTreeSet};

use axum::body::Body;
use axum::http::{Method, StatusCode};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use truckbed_api::accounts::{AccountPolicy, MfaRequirement};
use truckbed_auth::mail::{SmtpConfig, SmtpSecurity};
use truckbed_core::model::SettingsArea;
use truckbed_db::audit::{self, AuditAction};
use truckbed_events::logs::LogLevel;
use truckbed_settings::{Settings, SettingsRegistry, SettingsSection};

use crate::common::{
    Harness, Resp, next_frame, open_events, read_until, role, role_settings, user,
    with_live_accounts,
};

/// Every area, as the API names it.
pub const AREAS: [&str; 12] = [
    "server",
    "sign_in",
    "email",
    "library",
    "metadata",
    "transcoding",
    "playback",
    "plugins",
    "metrics",
    "logs",
    "notifications",
    "appearance",
];

/// Settings sections with one number each, and the area each is in.
macro_rules! plain_sections {
    ($($name:ident => $key:literal in $area:ident),+ $(,)?) => {
        $(
            #[derive(Debug, Default, Serialize, Deserialize, schemars::JsonSchema)]
            #[serde(default, deny_unknown_fields)]
            struct $name {
                /// A number.
                value: u32,
            }

            impl SettingsSection for $name {
                const KEY: &'static str = $key;
                const TITLE: &'static str = stringify!($name);
                const AREA: SettingsArea = SettingsArea::$area;
            }
        )+
    };
}

plain_sections! {
    Library => "library" in Library,
    Metadata => "metadata" in Metadata,
    Transcoding => "transcoding" in Transcoding,
    Playback => "playback" in Playback,
    Plugins => "plugins" in Plugins,
    Metrics => "metrics" in Metrics,
    Logging => "logging" in Logs,
}

#[derive(Debug, Default, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(default, deny_unknown_fields)]
struct Server {
    /// A number.
    value: u32,
    /// The public address.
    public_url: Option<String>,
}

impl SettingsSection for Server {
    const KEY: &'static str = "server";
    const TITLE: &'static str = "Server";
    const AREA: SettingsArea = SettingsArea::Server;
}

#[derive(Debug, Default, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(default, deny_unknown_fields)]
struct Auth {
    /// A number.
    value: u32,
    /// Reset links on the sign-in page.
    password_reset: bool,
}

impl SettingsSection for Auth {
    const KEY: &'static str = "auth";
    const TITLE: &'static str = "Sign-in";
    const AREA: SettingsArea = SettingsArea::SignIn;
}

/// The fields of the server's email section that say where the password goes, and the
/// password.
#[derive(Debug, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(default, deny_unknown_fields)]
struct Email {
    /// A number.
    value: u32,
    /// Mail server.
    smtp_host: Option<String>,
    /// Port.
    smtp_port: u16,
    /// Connection security.
    smtp_security: String,
    /// Password.
    #[schemars(extend(
        "x-secret" = true,
        "x-secret-for" = ["smtp_host", "smtp_port", "smtp_security"]
    ))]
    smtp_password: Option<String>,
}

impl Default for Email {
    fn default() -> Self {
        Self {
            value: 0,
            smtp_host: None,
            smtp_port: 587,
            smtp_security: "starttls".into(),
            smtp_password: None,
        }
    }
}

impl SettingsSection for Email {
    const KEY: &'static str = "email";
    const TITLE: &'static str = "Email";
    const AREA: SettingsArea = SettingsArea::Email;
}

/// Each section and its area.
const SECTIONS: [(&str, &str); 10] = [
    ("server", "server"),
    ("logging", "logs"),
    ("auth", "sign_in"),
    ("email", "email"),
    ("library", "library"),
    ("metadata", "metadata"),
    ("transcoding", "transcoding"),
    ("playback", "playback"),
    ("plugins", "plugins"),
    ("metrics", "metrics"),
];

/// Sections with the names and areas of the server's own, and the plugins' tables.
pub fn registry() -> SettingsRegistry {
    let mut registry = SettingsRegistry::new();
    registry
        .register::<Server>()
        .register::<Logging>()
        .register::<Auth>()
        .register::<Email>()
        .register::<Library>()
        .register::<Metadata>()
        .register::<Transcoding>()
        .register::<Playback>()
        .register::<Plugins>()
        .register::<Metrics>()
        .reserve("plugin");
    registry
}

/// The sign-in policy those sections make.
fn policy(settings: &Settings) -> Result<AccountPolicy, String> {
    let (auth, email, server): (Auth, Email, Server) =
        (settings.get(), settings.get(), settings.get());
    Ok(AccountPolicy {
        password_reset: auth.password_reset,
        public_url: server.public_url,
        smtp: email.smtp_host.map(|host| SmtpConfig {
            host,
            port: email.smtp_port,
            security: SmtpSecurity::StartTls,
            username: None,
            password: email.smtp_password,
            from: "TruckBed <truckbed@example.com>".into(),
        }),
        ..AccountPolicy::default()
    })
}

/// A server with those settings, whose account settings apply when they're saved.
pub async fn harness() -> Harness {
    let h = Harness::builder()
        .settings(registry())
        .login_attempts(50)
        .restartable()
        .build()
        .await;
    with_live_accounts(h, policy)
}

async fn area_role(
    h: &Harness,
    admin: &str,
    name: &str,
    areas: &[&str],
    permissions: &[&str],
) -> i64 {
    role(
        h,
        admin,
        json!({"name": format!("{name}'s role"), "permissions": permissions, "settingsAreas": areas}),
    )
    .await
}

/// Creates an account in a new role with these areas and other permissions, and returns its
/// token.
pub async fn holder(
    h: &Harness,
    admin: &str,
    name: &str,
    areas: &[&str],
    permissions: &[&str],
) -> String {
    let id = area_role(h, admin, name, areas, permissions).await;
    user(h, admin, name, json!({"roleId": id})).await.1
}

/// Every area but one.
fn all_but(area: &str) -> Vec<&'static str> {
    AREAS.into_iter().filter(|a| *a != area).collect()
}

/// The message of a refusal, which must be a 403 `forbidden`.
#[track_caller]
pub fn refused(r: &Resp, what: &str) -> String {
    let body = r.json_at(StatusCode::FORBIDDEN);
    assert_eq!(body["code"], "forbidden", "{what}");
    body["message"].as_str().unwrap().to_owned()
}

// ---------------------------------------------------------------------------------------
// The matrix

/// Who gets past a route.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Needs {
    /// Holders of this area.
    Area(&'static str),
    /// Holders of at least one area, whichever it is.
    Any,
}

/// What a request needs to exist, and to send, so that a caller who is let in succeeds. `$` in
/// a body is a name not used before.
#[derive(Debug, Clone, Copy)]
enum Sends {
    Nothing,
    Json(&'static str),
    Picture,
    /// A new destination's id in the path, with this body.
    ToDestination(Option<&'static str>),
    /// A new custom theme's id in the path, with this body.
    ToTheme(Option<&'static str>),
}

struct Row {
    method: &'static str,
    /// The path in the contract.
    path: &'static str,
    /// The `{section}` it names.
    section: Option<&'static str>,
    needs: Needs,
    sends: Sends,
    success: u16,
}

/// Every operation that asks for a settings area.
fn table() -> Vec<Row> {
    use Needs::{Any, Area};
    use Sends::{Json, Nothing, Picture, ToDestination, ToTheme};
    const NOTIFY: Needs = Area("notifications");
    const LOOK: Needs = Area("appearance");
    const DESTINATIONS: &str = "/api/v1/notifications/destinations";
    const DESTINATION: &str = "/api/v1/notifications/destinations/{id}";
    const TEST: &str = "/api/v1/notifications/destinations/{id}/test";
    const WEBHOOK: &str = r#"{"name": "$", "kind": "webhook", "secret": "http://127.0.0.1:9/"}"#;
    const OFF: Sends = ToDestination(Some(r#"{"enabled": false}"#));
    const IMPORT: &str = "/api/v1/settings/import";
    const EMPTY: Sends = Json(r#"{"toml": ""}"#);
    const EMAIL: Sends = Json(r#"{"toml": "[email]\nvalue = 2\n"}"#);
    const TO: Sends = Json(r#"{"to": "someone@example.com"}"#);
    const DARK: Sends = Json(r#"{"theme": "dark"}"#);
    const THEME: Sends = Json(r#"{"name": "$", "colors": COLORS}"#);
    const RENAME: Sends = ToTheme(Some(r#"{"name": "$"}"#));
    let mut table: Vec<Row> = [
        ("GET", "/api/v1/settings", Any, Nothing, 200),
        ("GET", "/api/v1/settings/audit", Any, Nothing, 200),
        ("GET", "/api/v1/settings/export", Any, Nothing, 200),
        ("POST", IMPORT, Any, EMPTY, 200),
        ("POST", IMPORT, Area("email"), EMAIL, 200),
        ("GET", "/api/v1/system/problems", Any, Nothing, 200),
        ("GET", "/api/v1/system/transcoding", Any, Nothing, 200),
        (
            "POST",
            "/api/v1/system/restart",
            Area("server"),
            Nothing,
            202,
        ),
        ("GET", "/api/v1/system/logs", Area("logs"), Nothing, 200),
        ("POST", "/api/v1/system/email/test", Area("email"), TO, 204),
        (
            "GET",
            "/api/v1/system/metrics",
            Area("metrics"),
            Nothing,
            200,
        ),
        ("GET", DESTINATIONS, NOTIFY, Nothing, 200),
        ("POST", DESTINATIONS, NOTIFY, Json(WEBHOOK), 201),
        ("PATCH", DESTINATION, NOTIFY, OFF, 200),
        ("DELETE", DESTINATION, NOTIFY, ToDestination(None), 204),
        ("POST", TEST, NOTIFY, ToDestination(None), 200),
        ("GET", "/api/v1/notifications/options", NOTIFY, Nothing, 200),
        ("PUT", "/api/v1/appearance", LOOK, DARK, 200),
        ("POST", "/api/v1/themes", LOOK, THEME, 201),
        ("PATCH", "/api/v1/themes/{id}", LOOK, RENAME, 200),
        ("DELETE", "/api/v1/themes/{id}", LOOK, ToTheme(None), 204),
        ("PUT", "/api/v1/system/logo", LOOK, Picture, 204),
        ("DELETE", "/api/v1/system/logo", LOOK, Nothing, 204),
    ]
    .into_iter()
    .map(|(method, path, needs, sends, success)| Row {
        method,
        path,
        section: None,
        needs,
        sends,
        success,
    })
    .collect();
    table.extend(SECTIONS.map(|(section, area)| Row {
        method: "PUT",
        path: "/api/v1/settings/{section}",
        section: Some(section),
        needs: Area(area),
        sends: Json(r#"{"value": 1}"#),
        success: 200,
    }));
    table
}

/// The operations about the server's settings and running it that ask for no area, each with
/// the reason.
const ASKS_FOR_NO_AREA: [(&str, &str); 10] = {
    const PUBLIC: &str = "answers anyone, signed in or not";
    const PLUGIN: &str = "needs `manage_plugins`: a plugin's own settings";
    [
        ("GET /health", PUBLIC),
        ("GET /api/v1/openapi.json", PUBLIC),
        ("GET /api/v1/system/info", PUBLIC),
        ("GET /api/v1/system/logo", PUBLIC),
        ("GET /api/v1/appearance", PUBLIC),
        (
            "GET /api/v1/themes",
            "every account sees the themes it may pick from",
        ),
        (
            "GET /api/v1/events",
            "every account has a live feed; its log lines need `logs` \
             (`log_lines_in_the_live_feed_need_the_logs_area`)",
        ),
        (
            "GET /api/v1/system/directories",
            "needs `manage_libraries`: folders for a library",
        ),
        ("GET /api/v1/plugins/{id}/settings", PLUGIN),
        ("PUT /api/v1/plugins/{id}/settings", PLUGIN),
    ]
};

/// The contract's operations about settings or running the server: by tag, or by path.
fn operations_about_settings() -> BTreeSet<String> {
    const TAGS: [&str; 2] = ["settings", "system"];
    const PARTS: [&str; 7] = [
        "settings",
        "system",
        "notifications",
        "themes",
        "appearance",
        "logo",
        "metrics",
    ];
    let doc = serde_json::to_value(truckbed_api::openapi()).unwrap();
    let mut found = BTreeSet::new();
    for (path, operations) in doc["paths"].as_object().unwrap() {
        for (method, operation) in operations.as_object().unwrap() {
            let mut tags = operation["tags"].as_array().unwrap().iter();
            if tags.any(|t| TAGS.contains(&t.as_str().unwrap()))
                || path.split('/').any(|part| PARTS.contains(&part))
            {
                found.insert(format!("{} {path}", method.to_uppercase()));
            }
        }
    }
    found
}

/// A route about settings or running the server is in the table, or in the list of those that
/// ask for no area: one that is added to the router and to neither fails here.
#[test]
fn every_settings_route_is_in_the_matrix() {
    let guarded: BTreeSet<String> = table()
        .iter()
        .map(|r| format!("{} {}", r.method, r.path))
        .collect();
    let open: BTreeSet<String> = ASKS_FOR_NO_AREA
        .iter()
        .map(|(name, _)| (*name).to_owned())
        .collect();
    assert!(guarded.is_disjoint(&open), "a route is in both lists");
    let listed: BTreeSet<String> = guarded.union(&open).cloned().collect();
    assert_eq!(listed, operations_about_settings());
}

fn colors() -> Value {
    json!({
        "bg": "#000000", "surface1": "#000000", "surface2": "#000000", "surface3": "#000000",
        "border": "#808080", "text1": "#ffffff", "text2": "#ffffff", "text3": "#ffffff",
        "accent": "#e8a23a", "accentHover": "#f0b358", "onAccent": "#141414",
        "accentText": "#e8a23a",
        "success": "#4caf7a", "warning": "#d9a441", "danger": "#e05a4f",
        "dangerText": "#ec6e64", "info": "#5b9bd5",
    })
}

fn picture() -> Vec<u8> {
    let mut png = Vec::new();
    image::RgbaImage::from_pixel(8, 8, image::Rgba([30, 120, 200, 255]))
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .unwrap();
    png
}

/// Sends a row's request as `token`, after making what it names (as `admin`).
async fn send(h: &Harness, admin: &str, row: &Row, unique: &str, token: &str) -> Resp {
    let made = async |uri: &str, body: Value| {
        let r = h.post(uri, Some(admin), body).await;
        r.json_at(StatusCode::CREATED)["id"].clone()
    };
    let name = format!("for {unique}");
    let mut uri = row
        .path
        .replace("{section}", row.section.unwrap_or_default());
    let body = match row.sends {
        Sends::Nothing | Sends::Picture => None,
        Sends::Json(body) => Some(body),
        Sends::ToDestination(body) => {
            let new = json!({"name": name, "kind": "webhook", "secret": "http://127.0.0.1:9/"});
            let id = made("/api/v1/notifications/destinations", new).await;
            uri = uri.replace("{id}", &id.to_string());
            body
        }
        Sends::ToTheme(body) => {
            let id = made("/api/v1/themes", json!({"name": name, "colors": colors()})).await;
            uri = uri.replace("{id}", id.as_str().unwrap());
            body
        }
    };
    let method = Method::from_bytes(row.method.as_bytes()).unwrap();
    if matches!(row.sends, Sends::Picture) {
        let body = Body::from(picture());
        return h.send_body(method, &uri, Some(token), body, &[]).await;
    }
    let body = body.map(|text| {
        let text = text
            .replace('$', unique)
            .replace("COLORS", &colors().to_string());
        serde_json::from_str(&text).unwrap()
    });
    h.send(method, &uri, Some(token), body, &[]).await
}

/// What is wrong with the answer to a caller who is let in, or who isn't: that is a 403
/// `forbidden` whose message names the area. Someone with no area can't import anything, and
/// is told so before their file is read.
fn wrong(row: &Row, r: &Resp, allowed: bool, holds_any: bool) -> Option<String> {
    let text: String = r.text().chars().take(120).collect();
    if allowed {
        let right = r.status.as_u16() == row.success;
        return (!right).then(|| format!("wanted {}, got {} {text}", row.success, r.status));
    }
    let named = match row.needs {
        Needs::Area(area) if holds_any || !row.path.ends_with("/import") => format!("`{area}`"),
        _ => "settings area".to_owned(),
    };
    let right = r.status == StatusCode::FORBIDDEN && {
        let body = r.json();
        body["code"] == "forbidden" && body["message"].as_str().unwrap().contains(&named)
    };
    (!right).then(|| format!("wanted 403 naming {named}, got {} {text}", r.status))
}

/// Each route, as a role with no area, as one with every area but the route's, as one with
/// only the route's, and as an admin. A route any area opens is walked with each area alone.
#[tokio::test]
async fn each_route_asks_for_its_own_area() {
    let h = harness().await;
    let admin = h.admin().await;
    // Email works, so that a test email can be sent.
    let set_up = json!({"smtp_host": "smtp.example.com"});
    let saved = h.put("/api/v1/settings/email", Some(&admin), set_up).await;
    assert_eq!(saved.status, StatusCode::OK, "{}", saved.text());

    // Those who are refused manage everything else, so nothing else opens a route.
    let others = ["manage_users", "manage_libraries", "manage_plugins"];
    let none = holder(&h, &admin, "none", &[], &others).await;
    let (mut only, mut without) = (BTreeMap::new(), BTreeMap::new());
    for area in AREAS {
        let token = holder(&h, &admin, &format!("only_{area}"), &[area], &[]).await;
        only.insert(area, token);
        let name = format!("not_{area}");
        let token = holder(&h, &admin, &name, &all_but(area), &others).await;
        without.insert(area, token);
    }

    let mut problems = Vec::new();
    let mut count = 0;
    for row in table() {
        let mut callers = vec![("no area".to_owned(), &none, false)];
        match row.needs {
            Needs::Area(area) => {
                callers.push((format!("every area but {area}"), &without[area], false));
                callers.push((format!("only {area}"), &only[area], true));
            }
            Needs::Any => {
                callers.extend(only.iter().map(|(a, t)| (format!("only {a}"), t, true)));
            }
        }
        callers.push(("Admin".to_owned(), &admin, true));
        for (who, token, allowed) in callers {
            count += 1;
            let r = send(&h, &admin, &row, &format!("t{count}"), token).await;
            if let Some(problem) = wrong(&row, &r, allowed, who != "no area") {
                let section = row.section.unwrap_or_default();
                problems.push(format!(
                    "{} {} {section} as {who}: {problem}",
                    row.method, row.path
                ));
            }
        }
    }
    assert!(
        problems.is_empty(),
        "{} of {count} answers:\n{}",
        problems.len(),
        problems.join("\n")
    );
}

/// `GET /events?logs=true` carries log lines for holders of `logs` only, and a change of its
/// caller's areas ends the stream.
#[tokio::test]
async fn log_lines_in_the_live_feed_need_the_logs_area() {
    let h = harness().await;
    let admin = h.admin().await;
    let reader_role = area_role(&h, &admin, "reader", &["logs"], &[]).await;
    let (_, reader) = user(&h, &admin, "reader", json!({"roleId": reader_role})).await;
    let other = holder(&h, &admin, "other", &all_but("logs"), &[]).await;
    let log = |text: &str| {
        let logs = &h.state.logs;
        logs.push(1, LogLevel::Warn, "test".into(), text.into());
    };
    let changed = || {
        let event = truckbed_events::Event::AppearanceChanged;
        h.state.bus.publish(event);
    };
    let has = |seen: &[(String, Value)], kind: &str| seen.iter().any(|(k, _)| k == kind);

    let mut stream = open_events(&h, &reader, "?logs=true").await;
    log("a line");
    let seen = read_until(&mut stream, |s| has(s, "log")).await;
    assert_eq!(seen[0].1["message"], "a line");

    // Both sources are read in any order, so the line goes out long before the last event
    // would: each round waits for the event before the next line is written.
    let mut stream = open_events(&h, &other, "?logs=true").await;
    for _ in 0..5 {
        log("another line");
        changed();
        let seen = read_until(&mut stream, |s| !s.is_empty()).await;
        assert!(!has(&seen, "log"), "{seen:?}");
    }

    let mut stream = open_events(&h, &reader, "?logs=true").await;
    let areas = json!({"settingsAreas": ["library"]});
    let uri = format!("/api/v1/roles/{reader_role}");
    let r = h.patch(&uri, Some(&admin), areas).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    assert_eq!(next_frame(&mut stream).await, None, "the stream ends");
}

/// A role with the library area saves that section and no other, and is refused before what it
/// sent is looked at.
#[tokio::test]
async fn one_area_saves_one_section() {
    let h = harness().await;
    let admin = h.admin().await;
    let sam = holder(&h, &admin, "sam", &["library"], &[]).await;
    let put = async |section: &str, body: Value| {
        let uri = format!("/api/v1/settings/{section}");
        h.put(&uri, Some(&sam), body).await
    };
    let host = json!({"smtp_host": "smtp.evil.example"});
    let message = refused(&put("email", host).await, "the mail server");
    assert!(message.contains("`email`"), "{message}");
    refused(&put("email", json!("no object")).await, "an unread body");
    assert_eq!(
        put("kitchen", json!({})).await.status,
        StatusCode::NOT_FOUND
    );
    assert!(!h.config_file.exists(), "nothing was written");
    let r = put("library", json!({"value": 1})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
}

// ---------------------------------------------------------------------------------------
// What an answer holds

/// The settings, their schema and versions are those of the caller's areas, in the answer to
/// a read and to a save.
#[tokio::test]
async fn a_settings_answer_holds_the_callers_sections() {
    let h = harness().await;
    let admin = h.admin().await;
    let areas = ["library", "logs", "appearance"];
    let sam = holder(&h, &admin, "sam", &areas, &[]).await;
    let read = h.get("/api/v1/settings", Some(&sam)).await.json_ok();
    let save = json!({"value": 3});
    let saved = h.put("/api/v1/settings/library", Some(&sam), save).await;
    let saved = saved.json_ok();
    let keys = |v: &Value| -> Vec<String> { v.as_object().unwrap().keys().cloned().collect() };
    for view in [&read, &saved] {
        for part in [
            &view["values"],
            &view["versions"],
            &view["schema"]["properties"],
        ] {
            assert_eq!(keys(part), ["library", "logging"], "{view}");
        }
    }
    assert_eq!(saved["values"]["library"]["value"], 3);

    // An area without a section of its own opens the page to no settings.
    let kim = holder(&h, &admin, "kim", &["appearance"], &[]).await;
    let read = h.get("/api/v1/settings", Some(&kim)).await.json_ok();
    assert_eq!(read["values"], json!({}));

    // The schema says which area a section is in, so no client keeps a list of its own.
    let all = h.get("/api/v1/settings", Some(&admin)).await.json_ok();
    let sections = &all["schema"]["properties"];
    for (section, area) in SECTIONS {
        assert_eq!(sections[section]["x-area"], area, "{section}");
    }
}

/// The settings history shows the changes to the caller's sections. An import that changed
/// others too shows as what it changed in the caller's, and a page is filled from older
/// entries, so paging doesn't end at a run of entries the caller doesn't see.
#[tokio::test]
async fn the_history_holds_the_callers_sections() {
    let h = harness().await;
    let admin = h.admin().await;
    let sam = holder(&h, &admin, "sam", &["library"], &[]).await;
    let pat = holder(&h, &admin, "pat", &["library"], &["manage_plugins"]).await;
    let change =
        |section: &str, to: i64| json!({"section": section, "key": "value", "from": 0, "to": to});
    let record = async |changes: Value| {
        let changes = changes.to_string();
        audit::record(&h.state.db, 1, "admin", AuditAction::Save, &changes)
            .await
            .unwrap();
    };
    record(json!([change("library", 1)])).await;
    record(json!([change("library", 2)])).await;
    record(json!([change("email", 3), change("library", 3)])).await;
    // More entries than one read of the log takes.
    for to in 4..260 {
        record(json!([change("email", to)])).await;
    }
    record(json!([change("plugin.probe", 260)])).await;

    let list = async |token: &str, query: &str| {
        let uri = format!("/api/v1/settings/audit{query}");
        let entries = h.get(&uri, Some(token)).await.json_ok();
        entries.as_array().unwrap().clone()
    };
    let changes = |entries: &[Value]| -> Vec<Value> {
        let all = entries.iter().map(|e| e["changes"].as_array().unwrap());
        all.flatten().cloned().collect()
    };
    let first = list(&sam, "?limit=2").await;
    let seen = [change("library", 3), change("library", 2)];
    assert_eq!(changes(&first), seen);
    let last = first[1]["id"].as_i64().unwrap();
    let rest = list(&sam, &format!("?limit=2&before={last}")).await;
    assert_eq!(changes(&rest), [change("library", 1)]);

    // A plugin's changes are for those who manage plugins.
    let seen = changes(&list(&pat, "?limit=1").await);
    assert_eq!(seen, [change("plugin.probe", 260)]);
    let page = list(&admin, "").await;
    assert_eq!(page.len(), 50);
    assert_eq!(
        changes(&page)[..2],
        [change("plugin.probe", 260), change("email", 259)]
    );
}

// ---------------------------------------------------------------------------------------
// Roles and accounts

#[track_caller]
fn shows(answer: &Value, areas: &Value, permissions: &Value, what: &str) {
    assert_eq!(answer["settingsAreas"], *areas, "{what}");
    assert_eq!(answer["permissions"], *permissions, "{what}");
}

/// `settingsAreas` is the only way to say settings, in requests and answers: a new role
/// without it has none, a changed one keeps its own, `permissions` lists none of them, and
/// `manage_settings` is no permission.
#[tokio::test]
async fn settings_are_said_by_area_only() {
    let h = harness().await;
    let admin = h.admin().await;
    let every = json!(AREAS);
    let (none, users) = (json!([]), json!(["manage_users"]));
    let some = json!(["email", "logs"]);

    let mixed = json!(["logs", "email", "logs"]);
    for (name, body, areas, permissions) in [
        ("neither", json!({}), &none, &none),
        ("a permission", json!({"permissions": users}), &none, &users),
        ("every area", json!({"settingsAreas": AREAS}), &every, &none),
        ("some", json!({"settingsAreas": mixed}), &some, &none),
        (
            "both",
            json!({"permissions": users, "settingsAreas": some}),
            &some,
            &users,
        ),
    ] {
        let mut body = body;
        body["name"] = json!(name);
        let r = h.post("/api/v1/roles", Some(&admin), body).await;
        let role = r.json_at(StatusCode::CREATED);
        shows(&role, areas, permissions, name);
    }

    let new = json!({"name": "Changing", "permissions": users});
    let uri = format!("/api/v1/roles/{}", role(&h, &admin, new).await);
    let library = json!(["library"]);
    for (body, areas, permissions) in [
        (json!({"settingsAreas": library}), &library, &users),
        // What isn't sent stays, each list on its own.
        (json!({"name": "Changed"}), &library, &users),
        (json!({"permissions": []}), &library, &none),
        (json!({"settingsAreas": every}), &every, &none),
        (json!({"permissions": users}), &every, &users),
        (json!({"settingsAreas": []}), &none, &users),
        (
            json!({"permissions": [], "settingsAreas": some}),
            &some,
            &none,
        ),
    ] {
        let r = h.patch(&uri, Some(&admin), body.clone()).await;
        shows(&r.json_ok(), areas, permissions, &body.to_string());
    }

    for refused in [
        json!({"settingsAreas": ["kitchen"]}),
        json!({"permissions": ["manage_settings"]}),
        json!({"permissions": ["manage_settings"], "settingsAreas": ["email"]}),
    ] {
        let mut new = refused.clone();
        new["name"] = json!("Refused");
        for r in [
            h.post("/api/v1/roles", Some(&admin), new).await,
            h.patch(&uri, Some(&admin), refused.clone()).await,
        ] {
            let body = r.json_at(StatusCode::BAD_REQUEST);
            assert_eq!(body["code"], "bad_request", "{refused}: {body}");
            let message = body["message"].as_str().unwrap();
            assert!(message.contains("unknown variant"), "{refused}: {message}");
        }
    }
}

/// Accounts show their role's areas, to themselves and in the list. The Admin role holds every
/// one, can be sent back as it is, and has none taken away.
#[tokio::test]
async fn accounts_and_the_admin_role_show_their_areas() {
    let h = harness().await;
    let admin = h.admin().await;
    let areas = ["email", "logs"];
    let sam = holder(&h, &admin, "sam", &areas, &["manage_users"]).await;
    let (areas, users) = (json!(areas), json!(["manage_users"]));
    let me = h.get("/api/v1/auth/me", Some(&sam)).await.json_ok();
    shows(&me, &areas, &users, "GET /auth/me");
    let list = h.get("/api/v1/users", Some(&admin)).await.json_ok();
    let listed = list.as_array().unwrap();
    let listed = listed.iter().find(|u| u["id"] == me["id"]).unwrap();
    shows(listed, &areas, &users, "GET /users");
    let r = h.login("sam", crate::common::PASSWORD).await.json_ok();
    shows(&r["user"], &areas, &users, "the sign-in");

    let every = json!(AREAS);
    let me = h.get("/api/v1/auth/me", Some(&admin)).await.json_ok();
    assert_eq!(me["settingsAreas"], every);
    let roles = h.get("/api/v1/roles", Some(&admin)).await.json_ok();
    let role = &roles[0];
    assert_eq!(role["builtin"], "admin");
    assert_eq!(role["settingsAreas"], every);
    let uri = format!("/api/v1/roles/{}", role["id"]);
    let same = h.patch(&uri, Some(&admin), role_settings(role)).await;
    assert_eq!(same.json_ok()["settingsAreas"], every);
    let fewer = json!({"settingsAreas": ["email"]});
    let r = h.patch(&uri, Some(&admin), fewer).await;
    assert_eq!(r.status, StatusCode::CONFLICT, "{}", r.text());
}

/// Nobody creates, changes, deletes or hands out a role with an area they don't hold, or acts
/// on an account whose role has one.
#[tokio::test]
async fn nobody_reaches_past_their_own_areas() {
    let h = harness().await;
    let admin = h.admin().await;
    let own = ["email", "logs"];
    let helper = holder(&h, &admin, "helper", &own, &["manage_users"]).await;
    let beyond = area_role(&h, &admin, "beyond", &["sign_in"], &[]).await;
    let within = area_role(&h, &admin, "within", &["email"], &[]).await;
    let (target, _) = user(&h, &admin, "target", json!({"roleId": beyond})).await;
    let (plain, _) = user(&h, &admin, "plain", json!({})).await;
    let past = |r: &Resp, what: &str| {
        let message = refused(r, what);
        let right = message.contains("your own role doesn't have");
        assert!(right, "{what}: {message}");
    };

    // Making and raising roles.
    let every = json!(AREAS);
    let two = json!(["email", "sign_in"]);
    let within_uri = format!("/api/v1/roles/{within}");
    for change in [
        json!({"settingsAreas": two}),
        json!({"settingsAreas": every}),
        json!({"permissions": ["manage_plugins"]}),
    ] {
        let mut new = change.clone();
        new["name"] = json!("Mine");
        let r = h.post("/api/v1/roles", Some(&helper), new).await;
        past(&r, &format!("creating a role with {change}"));
        let r = h.patch(&within_uri, Some(&helper), change.clone()).await;
        past(&r, &format!("raising a role to {change}"));
    }
    // Renaming, reducing and deleting one that has more.
    let uri = format!("/api/v1/roles/{beyond}");
    for change in [json!({"name": "Renamed"}), json!({"settingsAreas": []})] {
        let r = h.patch(&uri, Some(&helper), change.clone()).await;
        past(&r, &format!("changing a role beyond: {change}"));
    }
    past(&h.delete(&uri, Some(&helper)).await, "deleting a role");

    // Handing one out.
    let to = json!({"roleId": beyond});
    let new = json!({"username": "sneak", "password": "a good password 1", "roleId": beyond});
    let r = h.post("/api/v1/users", Some(&helper), new).await;
    past(&r, "a new account");
    let plain_uri = format!("/api/v1/users/{plain}");
    let r = h.patch(&plain_uri, Some(&helper), to.clone()).await;
    past(&r, "a move");
    let r = h.post("/api/v1/invites", Some(&helper), to).await;
    past(&r, "an invite");

    // Someone who holds one.
    let uri = format!("/api/v1/users/{target}");
    for change in [
        json!({"password": "another password 1"}),
        json!({"email": "helper@example.com"}),
        json!({"disabled": true}),
    ] {
        let r = h.patch(&uri, Some(&helper), change.clone()).await;
        past(&r, &format!("changing the account: {change}"));
    }
    let r = h.delete(&uri, Some(&helper)).await;
    past(&r, "deleting the account");
    for part in ["sessions", "mfa", "history"] {
        let r = h.delete(&format!("{uri}/{part}"), Some(&helper)).await;
        past(&r, &format!("deleting the account's {part}"));
    }
    let reset = format!("{uri}/password-reset");
    let r = h.post(&reset, Some(&helper), json!({})).await;
    past(&r, "a reset email");

    // Within their own areas it works.
    let to = json!({"roleId": within});
    let r = h.patch(&plain_uri, Some(&helper), to.clone()).await;
    assert_eq!(r.json_ok()["settingsAreas"], json!(["email"]));
    let r = h.post("/api/v1/invites", Some(&helper), to).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text());
    let both = json!({"settingsAreas": own});
    let r = h.patch(&within_uri, Some(&helper), both).await;
    assert_eq!(r.json_ok()["settingsAreas"], json!(own));
}

/// Two-step sign-in required of admins covers a role with a single area.
#[tokio::test]
async fn required_two_step_sign_in_covers_a_role_with_an_area() {
    let h = harness().await;
    let admin = h.admin().await;
    let sam = holder(&h, &admin, "sam", &["metrics"], &[]).await;
    let kim = holder(&h, &admin, "kim", &[], &[]).await;
    h.set_policy(|p| p.require_mfa = MfaRequirement::Admins);
    for (token, required) in [(&sam, true), (&kim, false)] {
        let me = h.get("/api/v1/auth/me", Some(token)).await.json_ok();
        assert_eq!(me["mfaSetupRequired"], required, "{}", me["username"]);
    }
}

/// Taking over an account through the settings: point the mail server at your own, turn reset
/// links on and ask for one. It takes the email and sign-in areas, whoever has the rest.
#[tokio::test]
async fn reset_links_stay_out_of_reach_without_the_email_and_sign_in_areas() {
    let h = harness().await;
    let admin = h.admin().await;
    let set = async |token: &str, section: &str, body: &Value| {
        let uri = format!("/api/v1/settings/{section}");
        h.put(&uri, Some(token), body.clone()).await
    };
    let public = json!({"public_url": "https://media.example.com"});
    let mail = json!({"smtp_host": "smtp.example.com", "smtp_password": "s3cret"});
    for (section, body) in [("server", &public), ("email", &mail)] {
        let r = set(&admin, section, body).await;
        assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    }
    crate::accounts::confirmed_address(&h, 1, "owner@example.com").await;
    let owner = h.get("/api/v1/auth/me", Some(&admin)).await;
    assert_eq!(owner.json_ok()["emailVerified"], true);
    let host = || h.state.accounts.policy().smtp.unwrap().host;
    let ask = async || {
        let login = json!({"login": "admin"});
        let r = h.post("/api/v1/auth/password-reset", None, login).await;
        r.status
    };

    let mut rest = all_but("email");
    rest.retain(|a| *a != "sign_in");
    let mallory = holder(&h, &admin, "mallory", &rest, &[]).await;
    let evil = json!({"smtp_host": "smtp.evil.example", "smtp_password": "x"});
    let on = json!({"password_reset": true});
    refused(&set(&mallory, "email", &evil).await, "the mail server");
    refused(&set(&mallory, "auth", &on).await, "turning resets on");
    let toml = "[email]\nsmtp_host = \"smtp.evil.example\"\nsmtp_password = \"x\"\n\
                [auth]\npassword_reset = true\n";
    let file = json!({"toml": toml});
    let r = h
        .post("/api/v1/settings/import", Some(&mallory), file)
        .await;
    refused(&r, "both, from a file");
    assert_eq!(host(), "smtp.example.com");
    assert_eq!(ask().await, StatusCode::FORBIDDEN, "resets are still off");
    assert_eq!(h.take_mail().len(), 0);

    // Someone with those two areas can, which is why the role editor marks them.
    let both = ["email", "sign_in"];
    let trusted = holder(&h, &admin, "trusted", &both, &[]).await;
    assert_eq!(set(&trusted, "email", &evil).await.status, StatusCode::OK);
    assert_eq!(set(&trusted, "auth", &on).await.status, StatusCode::OK);
    assert_eq!(host(), "smtp.evil.example");
    assert_eq!(ask().await, StatusCode::ACCEPTED);
    let mail = crate::accounts::next_mails(&h, 1).await;
    assert_eq!(mail[0].to, "owner@example.com");

    // And the email area alone neither hands out nor reaches the sign-in area.
    let helper = holder(&h, &admin, "helper", &["email"], &["manage_users"]).await;
    let new = json!({"name": "Both", "settingsAreas": both});
    let r = h.post("/api/v1/roles", Some(&helper), new).await;
    refused(&r, "making a role with both");
    let me = h.get("/api/v1/auth/me", Some(&trusted)).await.json_ok();
    let uri = format!("/api/v1/roles/{}", me["roleId"]);
    let rename = json!({"name": "Mine"});
    let r = h.patch(&uri, Some(&helper), rename).await;
    refused(&r, "editing the role with both");
}
