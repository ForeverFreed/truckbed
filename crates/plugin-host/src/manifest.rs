//! The plugin manifest: who a plugin is, what it provides and what it may do.
//!
//! A plugin returns it as JSON from its `manifest` export (docs/plugins.md). The server
//! checks it before anything else runs, and shows the capabilities to the admin, who
//! approves them when enabling the plugin.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::settings;

/// Event kinds plugins can subscribe to: the server's events by name (`Event`'s `type`).
pub const EVENT_KINDS: &[&str] = &[
    "user_created",
    "user_updated",
    "user_deleted",
    "role_created",
    "role_updated",
    "role_deleted",
    "appearance_changed",
    "library_created",
    "library_updated",
    "library_deleted",
    "library_scan_started",
    "library_scan_finished",
    "item_added",
    "item_updated",
    "item_removed",
    "metadata_refreshed",
    "playback_progress",
    "item_played",
    "playback_started",
    "playback_paused",
    "playback_resumed",
    "playback_stopped",
    "watch_history_cleared",
    "playback_message",
    "user_signed_up",
    "sign_in_locked_out",
    "library_scan_failed",
    "transcode_failed",
    "plugin_stopped",
];

/// What a plugin can provide.
pub const EXTENSION_POINTS: &[&str] = &["events", "metadata", "routes", "tasks"];

/// Methods a route can answer.
pub const ROUTE_METHODS: &[&str] = &["GET", "POST", "PUT", "PATCH", "DELETE"];
/// Most routes one plugin can list.
pub const MAX_ROUTES: usize = 64;
/// Longest route path.
const MAX_ROUTE_PATH: usize = 200;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Manifest {
    /// `snake_case` (lowercase letters, digits, `_`), starting with a letter; unique on a
    /// server. It's also the plugin's settings table (`[plugin.<id>]`) and env-var name.
    pub id: String,
    pub name: String,
    pub version: String,
    #[serde(default)]
    pub description: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub homepage: Option<String>,
    /// Oldest server version the plugin works with (`major.minor.patch`). An older server
    /// refuses the plugin.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_server_version: Option<String>,
    /// Extension points: `events`, `metadata`, `routes`, `tasks`.
    #[serde(default)]
    pub provides: BTreeSet<String>,
    /// What it may do. `routes` isn't written in the manifest: it follows from [`Self::routes`].
    #[serde(default)]
    pub capabilities: Capabilities,
    #[serde(default)]
    pub tasks: Vec<TaskSpec>,
    /// HTTP routes it answers under `/api/v1/plugins/<id>/http`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub routes: Vec<RouteSpec>,
    /// JSON Schema of the plugin's settings (docs/plugins.md lists what's supported).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settings: Option<Value>,
}

/// What a plugin may do beyond computing. Everything is off unless asked for and approved.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Capabilities {
    /// Hosts it may send requests to (any port); `*` means any host.
    #[serde(default)]
    pub network: BTreeSet<String>,
    /// Key-value storage kept by the server.
    #[serde(default)]
    pub storage: bool,
    /// Events it receives.
    #[serde(default)]
    pub events: BTreeSet<String>,
    /// Answering HTTP requests from signed-in accounts (its manifest lists `routes`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub routes: bool,
}

impl Capabilities {
    /// Whether these are all within `granted`.
    pub fn within(&self, granted: &Capabilities) -> bool {
        (granted.network.contains("*") || self.network.is_subset(&granted.network))
            && (!self.storage || granted.storage)
            && self.events.is_subset(&granted.events)
            && (!self.routes || granted.routes)
    }

    /// Whether a request to `host` is allowed.
    pub fn allows_host(&self, host: &str) -> bool {
        self.network.contains("*") || self.network.iter().any(|h| h.eq_ignore_ascii_case(host))
    }

    pub fn is_empty(&self) -> bool {
        self.network.is_empty() && !self.storage && self.events.is_empty() && !self.routes
    }
}

/// One HTTP route a plugin answers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RouteSpec {
    /// `/search` (exactly that path), or `/items/*` (`/items` and every path below it).
    pub path: String,
    /// From [`ROUTE_METHODS`].
    pub methods: BTreeSet<String>,
    /// A permission the caller must hold (`manage_users`, ...); without one, every signed-in
    /// account may call it.
    #[serde(default)]
    pub permission: Option<String>,
}

impl RouteSpec {
    /// Whether `path` (below `/http`, as sent) is this route's.
    pub fn matches_path(&self, path: &str) -> bool {
        match self.path.strip_suffix("/*") {
            // `/*`: every path.
            Some("") => true,
            Some(prefix) => {
                path == prefix
                    || path
                        .strip_prefix(prefix)
                        .is_some_and(|rest| rest.starts_with('/'))
            }
            None => path == self.path,
        }
    }

    fn validate(&self) -> Result<(), String> {
        let path = &self.path;
        let fixed = path.strip_suffix("/*").unwrap_or(path);
        let segments_ok = fixed.is_empty() && path == "/*"
            || fixed.starts_with('/')
                && fixed[1..].split('/').all(|segment| {
                    !segment.is_empty()
                        && segment != "."
                        && segment != ".."
                        && segment.bytes().all(|b| {
                            b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~')
                        })
                });
        if path.len() > MAX_ROUTE_PATH || !segments_ok {
            return Err(format!(
                "route `{path}`: a path is `/` and segments of letters, digits, `-`, `_`, `.` or `~` (at most {MAX_ROUTE_PATH} characters), optionally ending in `/*`"
            ));
        }
        if self.methods.is_empty() {
            return Err(format!("route `{path}` needs at least one method"));
        }
        for method in &self.methods {
            if !ROUTE_METHODS.contains(&method.as_str()) {
                return Err(format!(
                    "route `{path}`: unknown method `{method}` (known: {})",
                    ROUTE_METHODS.join(", ")
                ));
            }
        }
        if let Some(permission) = &self.permission
            && permission
                .parse::<truckbed_core::model::Permission>()
                .is_err()
        {
            return Err(format!(
                "route `{path}`: unknown permission `{permission}` (known: {})",
                truckbed_core::model::Permission::ALL
                    .iter()
                    .map(|p| p.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TaskSpec {
    /// Passed to `run-task`; lowercase letters, digits and `_`.
    pub name: String,
    /// Shown in the dashboard.
    pub title: String,
    /// Runs this often (minutes). Without it, the task only runs when an admin starts it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interval_minutes: Option<u32>,
}

impl Manifest {
    /// Parses and checks a manifest. The settings' order is kept as `x-order` (the names in
    /// the order the manifest lists them), since JSON objects here are sorted by key.
    pub fn parse(json: &str) -> Result<Self, String> {
        let mut manifest: Manifest =
            serde_json::from_str(json).map_err(|e| format!("invalid manifest: {e}"))?;
        if manifest.capabilities.routes {
            return Err(
                "`capabilities.routes` isn't written by hand: list the routes in `routes`".into(),
            );
        }
        manifest.capabilities.routes = !manifest.routes.is_empty();
        if let Some(Value::Object(schema)) = &mut manifest.settings {
            schema.remove("x-order");
        }
        manifest.validate()?;
        let order: SettingsOrder = serde_json::from_str(json).unwrap_or_default();
        if let (Some(Value::Object(schema)), Some(settings)) =
            (&mut manifest.settings, order.settings)
        {
            schema.insert("x-order".into(), settings.properties.0.into());
        }
        Ok(manifest)
    }

    pub fn validate(&self) -> Result<(), String> {
        if !is_name(&self.id, 48) {
            return Err(format!(
                "plugin id `{}` must be 1-48 lowercase letters, digits or `_`, starting with a letter",
                self.id
            ));
        }
        if self.name.trim().is_empty() || self.name.chars().count() > 80 {
            return Err("the plugin's name must be 1-80 characters".into());
        }
        if self.version.trim().is_empty()
            || self.version.len() > 40
            || self.version.chars().any(char::is_whitespace)
        {
            return Err(format!("invalid version `{}`", self.version));
        }
        if let Some(min) = &self.min_server_version {
            let needed = version_triple(min)
                .ok_or_else(|| format!("invalid minServerVersion `{min}` (use 1.2.3)"))?;
            if version_triple(truckbed_core::SERVER_VERSION).is_some_and(|server| server < needed) {
                return Err(format!(
                    "this plugin needs TruckBed {min} or newer (this server is {})",
                    truckbed_core::SERVER_VERSION
                ));
            }
        }
        if self.description.chars().count() > 500 {
            return Err("the description must be at most 500 characters".into());
        }
        for point in &self.provides {
            if !EXTENSION_POINTS.contains(&point.as_str()) {
                return Err(format!(
                    "unknown extension point `{point}` (known: {})",
                    EXTENSION_POINTS.join(", ")
                ));
            }
        }
        for host in &self.capabilities.network {
            if host != "*" && !is_host_name(host) {
                return Err(format!("`{host}` is not a host name"));
            }
        }
        for kind in &self.capabilities.events {
            if !EVENT_KINDS.contains(&kind.as_str()) {
                return Err(format!("unknown event `{kind}`"));
            }
        }
        if self.provides.contains("events") != !self.capabilities.events.is_empty() {
            return Err("a plugin that provides `events` must subscribe to at least one event, and only such a plugin may".into());
        }
        if self.provides.contains("tasks") == self.tasks.is_empty() {
            return Err("a plugin that provides `tasks` must list at least one task, and only such a plugin may".into());
        }
        if self.provides.contains("routes") == self.routes.is_empty() {
            return Err("a plugin that provides `routes` must list at least one route, and only such a plugin may".into());
        }
        if self.routes.len() > MAX_ROUTES {
            return Err(format!("at most {MAX_ROUTES} routes"));
        }
        let mut paths = BTreeSet::new();
        for route in &self.routes {
            route.validate()?;
            if !paths.insert(&route.path) {
                return Err(format!("route `{}` is listed twice", route.path));
            }
        }
        let mut names = BTreeSet::new();
        for task in &self.tasks {
            if !is_name(&task.name, 48) {
                return Err(format!("invalid task name `{}`", task.name));
            }
            if !names.insert(&task.name) {
                return Err(format!("task `{}` is listed twice", task.name));
            }
            if task.title.trim().is_empty() {
                return Err(format!("task `{}` needs a title", task.name));
            }
            if task.interval_minutes == Some(0) {
                return Err(format!(
                    "task `{}`: intervalMinutes must be at least 1",
                    task.name
                ));
            }
        }
        if let Some(schema) = &self.settings {
            settings::check_schema(schema)?;
        }
        Ok(())
    }

    pub fn provides(&self, point: &str) -> bool {
        self.provides.contains(point)
    }

    /// The route that answers `method` on `path`: the first listed one whose path matches
    /// and that lists the method.
    pub fn route(&self, method: &str, path: &str) -> Option<&RouteSpec> {
        self.routes
            .iter()
            .find(|r| r.matches_path(path) && r.methods.contains(method))
    }
}

/// Just the order of `settings.properties` in a manifest.
#[derive(Default, Deserialize)]
struct SettingsOrder {
    #[serde(default)]
    settings: Option<PropertiesOrder>,
}

#[derive(Default, Deserialize)]
struct PropertiesOrder {
    #[serde(default)]
    properties: KeyOrder,
}

/// The keys of a JSON object, in document order.
#[derive(Default)]
struct KeyOrder(Vec<String>);

impl<'de> Deserialize<'de> for KeyOrder {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct Keys;
        impl<'de> serde::de::Visitor<'de> for Keys {
            type Value = KeyOrder;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("an object")
            }
            fn visit_map<A: serde::de::MapAccess<'de>>(
                self,
                mut map: A,
            ) -> Result<KeyOrder, A::Error> {
                let mut keys = Vec::new();
                while let Some(key) = map.next_key::<String>()? {
                    map.next_value::<serde::de::IgnoredAny>()?;
                    keys.push(key);
                }
                Ok(KeyOrder(keys))
            }
        }
        d.deserialize_map(Keys)
    }
}

/// `major.minor.patch` as numbers. A pre-release or build suffix (`-rc.1`, `+abc`) is
/// ignored: `1.2.0-rc.1` counts as `1.2.0`.
fn version_triple(version: &str) -> Option<(u64, u64, u64)> {
    let core = version.split(['-', '+']).next()?;
    let mut parts = core.split('.').map(|part| {
        (!part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
            .then(|| part.parse::<u64>().ok())
            .flatten()
    });
    let triple = (parts.next()??, parts.next()??, parts.next()??);
    parts.next().is_none().then_some(triple)
}

fn is_name(s: &str, max: usize) -> bool {
    s.len() <= max
        && s.starts_with(|c: char| c.is_ascii_lowercase())
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

/// A DNS name or an IP address (no port, scheme or path).
fn is_host_name(s: &str) -> bool {
    if s.parse::<std::net::IpAddr>().is_ok() {
        return true;
    }
    !s.is_empty()
        && s.len() <= 253
        && s.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && label
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
                && !label.starts_with('-')
                && !label.ends_with('-')
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base() -> Value {
        serde_json::json!({
            "id": "probe",
            "name": "Probe",
            "version": "1.0.0",
            "provides": ["events", "tasks"],
            "capabilities": { "network": ["example.com"], "events": ["item_added"] },
            "tasks": [{ "name": "sync", "title": "Sync", "intervalMinutes": 60 }],
        })
    }

    fn parse(value: &Value) -> Result<Manifest, String> {
        Manifest::parse(&value.to_string())
    }

    #[test]
    fn settings_keep_their_order() {
        let json = r#"{"id":"p","name":"P","version":"1","settings":{"type":"object","x-order":["x"],
            "properties":{"url":{"type":"string"},"token":{"type":"string"},"count":{"type":"integer"}}}}"#;
        let m = Manifest::parse(json).unwrap();
        let schema = m.settings.unwrap();
        // The plugin's own `x-order` is replaced by the real one.
        assert_eq!(
            schema["x-order"],
            serde_json::json!(["url", "token", "count"])
        );
    }

    #[test]
    fn min_server_version_is_checked() {
        assert_eq!(version_triple("1.2.3"), Some((1, 2, 3)));
        assert_eq!(version_triple("1.2.0-rc.1+build"), Some((1, 2, 0)));
        for bad in ["1.2", "1.2.3.4", "v1.2.3", "1.x.0", "", "1..2"] {
            assert_eq!(version_triple(bad), None, "{bad}");
        }
        assert!((0, 10, 0) > (0, 9, 9), "numbers, not text");

        let with = |min: &str| {
            let mut m = base();
            m["minServerVersion"] = min.into();
            parse(&m)
        };
        with("0.0.1").unwrap();
        with(truckbed_core::SERVER_VERSION).unwrap();
        let err = with("9999.0.0").unwrap_err();
        assert!(err.contains("needs TruckBed 9999.0.0 or newer"), "{err}");
        let err = with("soon").unwrap_err();
        assert!(err.contains("invalid minServerVersion"), "{err}");
    }

    #[test]
    fn a_good_manifest_parses() {
        let m = parse(&base()).unwrap();
        assert!(m.provides("events") && !m.provides("metadata"));
        assert_eq!(m.tasks[0].interval_minutes, Some(60));
    }

    #[test]
    fn bad_manifests_say_what_is_wrong() {
        let cases: &[(&str, Value, &str)] = &[
            ("id", serde_json::json!("Probe!"), "plugin id"),
            ("id", serde_json::json!("my-plugin"), "plugin id"),
            ("id", serde_json::json!("1x"), "plugin id"),
            ("name", serde_json::json!(" "), "name"),
            ("version", serde_json::json!("1 0"), "version"),
            (
                "provides",
                serde_json::json!(["events", "tasks", "ui"]),
                "extension point",
            ),
            (
                "capabilities",
                serde_json::json!({ "network": ["https://example.com"], "events": ["item_added"] }),
                "host name",
            ),
            (
                "capabilities",
                serde_json::json!({ "events": ["item_eaten"] }),
                "unknown event",
            ),
            ("capabilities", serde_json::json!({}), "subscribe"),
            ("tasks", serde_json::json!([]), "at least one task"),
            (
                "tasks",
                serde_json::json!([{ "name": "a", "title": "A" }, { "name": "a", "title": "A" }]),
                "twice",
            ),
            (
                "tasks",
                serde_json::json!([{ "name": "a", "title": "A", "intervalMinutes": 0 }]),
                "at least 1",
            ),
            ("unknownField", serde_json::json!(1), "unknown field"),
            (
                "routes",
                serde_json::json!([{ "path": "/a", "methods": ["GET"] }]),
                "provides `routes`",
            ),
        ];
        for (field, value, expected) in cases {
            let mut m = base();
            m[*field] = value.clone();
            let err = parse(&m).unwrap_err();
            assert!(err.contains(expected), "{field}: {err}");
        }
    }

    fn with_routes(routes: Value) -> Result<Manifest, String> {
        let mut m = base();
        m["provides"] = serde_json::json!(["events", "routes", "tasks"]);
        m["routes"] = routes;
        parse(&m)
    }

    #[test]
    fn routes_are_checked() {
        let m = with_routes(serde_json::json!([
            { "path": "/search", "methods": ["GET"] },
            { "path": "/requests/*", "methods": ["GET", "POST"], "permission": "manage_users" },
        ]))
        .unwrap();
        assert!(m.capabilities.routes, "routes are a capability");
        assert_eq!(m.routes[1].permission.as_deref(), Some("manage_users"));

        // Every permission the server has can be named.
        for p in truckbed_core::model::Permission::ALL {
            with_routes(
                serde_json::json!([{ "path": "/a", "methods": ["GET"], "permission": p.as_str() }]),
            )
            .unwrap();
        }

        let route =
            |path: &str, methods: Value| serde_json::json!([{ "path": path, "methods": methods }]);
        let cases: &[(Value, &str)] = &[
            (serde_json::json!([]), "at least one route"),
            (route("search", serde_json::json!(["GET"])), "a path is"),
            (route("/", serde_json::json!(["GET"])), "a path is"),
            (route("/a//b", serde_json::json!(["GET"])), "a path is"),
            (route("/a/", serde_json::json!(["GET"])), "a path is"),
            (route("/a/../b", serde_json::json!(["GET"])), "a path is"),
            (route("/a/./b", serde_json::json!(["GET"])), "a path is"),
            (route("/a b", serde_json::json!(["GET"])), "a path is"),
            (route("/a%2F", serde_json::json!(["GET"])), "a path is"),
            (route("/a?x=1", serde_json::json!(["GET"])), "a path is"),
            (route("/a*", serde_json::json!(["GET"])), "a path is"),
            (route("/*/a", serde_json::json!(["GET"])), "a path is"),
            (
                route(&format!("/{}", "a".repeat(200)), serde_json::json!(["GET"])),
                "a path is",
            ),
            (route("/a", serde_json::json!([])), "at least one method"),
            (route("/a", serde_json::json!(["get"])), "unknown method"),
            (route("/a", serde_json::json!(["HEAD"])), "unknown method"),
            (
                route("/a", serde_json::json!(["OPTIONS"])),
                "unknown method",
            ),
            (
                serde_json::json!([{ "path": "/a", "methods": ["GET"], "permission": "admin" }]),
                "unknown permission",
            ),
            (
                serde_json::json!([{ "path": "/a", "methods": ["GET"] }, { "path": "/a", "methods": ["POST"] }]),
                "listed twice",
            ),
            (
                serde_json::json!([{ "path": "/a", "methods": ["GET"], "auth": false }]),
                "unknown field",
            ),
            (
                serde_json::Value::Array(
                    (0..=MAX_ROUTES)
                        .map(
                            |i| serde_json::json!({ "path": format!("/r{i}"), "methods": ["GET"] }),
                        )
                        .collect(),
                ),
                "at most 64 routes",
            ),
        ];
        for (routes, expected) in cases {
            let err = with_routes(routes.clone()).unwrap_err();
            assert!(err.contains(expected), "{routes}: {err}");
        }

        // `routes` isn't a capability to write by hand.
        let mut m = base();
        m["capabilities"]["routes"] = true.into();
        let err = parse(&m).unwrap_err();
        assert!(err.contains("capabilities.routes"), "{err}");
    }

    #[test]
    fn routes_match_exact_paths_and_prefixes() {
        let m = with_routes(serde_json::json!([
            { "path": "/search", "methods": ["GET"] },
            { "path": "/items/*", "methods": ["GET", "DELETE"], "permission": "manage_libraries" },
        ]))
        .unwrap();
        let found = |method: &str, path: &str| m.route(method, path).map(|r| r.path.as_str());
        assert_eq!(found("GET", "/search"), Some("/search"));
        assert_eq!(found("POST", "/search"), None);
        assert_eq!(found("GET", "/search/"), None);
        assert_eq!(found("GET", "/searches"), None);
        assert_eq!(found("GET", "/items"), Some("/items/*"));
        assert_eq!(found("DELETE", "/items/1/2"), Some("/items/*"));
        assert_eq!(found("GET", "/itemsx"), None);
        assert_eq!(found("PUT", "/items/1"), None);
        let all = RouteSpec {
            path: "/*".into(),
            methods: ["GET".to_owned()].into(),
            permission: None,
        };
        assert!(all.matches_path("/") && all.matches_path("/anything/at/all"));
    }

    #[test]
    fn capabilities_compare_against_what_was_granted() {
        let asked = Capabilities {
            network: ["a.example".to_owned()].into(),
            storage: true,
            events: ["item_added".to_owned()].into(),
            routes: true,
        };
        assert!(asked.within(&asked));
        assert!(!asked.within(&Capabilities::default()));
        let mut more = asked.clone();
        more.network.insert("b.example".into());
        assert!(!more.within(&asked));
        let any = Capabilities {
            network: ["*".to_owned()].into(),
            ..asked.clone()
        };
        assert!(more.within(&any));
        // A version that starts to answer requests needs approval again.
        let without_routes = Capabilities {
            routes: false,
            ..asked.clone()
        };
        assert!(!asked.within(&without_routes));
        assert!(without_routes.within(&asked));
        assert!(asked.allows_host("A.Example") && !asked.allows_host("b.example"));
        assert!(any.allows_host("anything.example"));
    }
}
