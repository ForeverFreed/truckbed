//! Write TruckBed plugins in Rust.
//!
//! A plugin is a `cdylib` crate built for `wasm32-wasip2`. It implements [`Plugin`] and
//! names its type in [`export_plugin!`]:
//!
//! ```ignore
//! use truckbed_plugin_sdk::{Event, Plugin, export_plugin, log};
//!
//! struct Hello;
//!
//! impl Plugin for Hello {
//!     const MANIFEST: &'static str = include_str!("../plugin.json");
//!
//!     fn on_event(event: Event) -> Result<(), String> {
//!         log::info(&format!("got {}", event.kind));
//!         Ok(())
//!     }
//! }
//!
//! export_plugin!(Hello);
//! ```
//!
//! Build it with `cargo build --release --target wasm32-wasip2`; the `.wasm` file in
//! `target/wasm32-wasip2/release` is the plugin. `docs/plugins.md` describes the manifest.
//!
//! A plugin that provides `routes` answers HTTP requests in [`Plugin::handle`]; see
//! [`routes`] for the request and response and a few helpers.
//!
//! The server runs each plugin in its own sandbox and calls it one call at a time, so plain
//! `static` state (a `Mutex`, `OnceLock`) is fine. The sandbox may be restarted at any time
//! (after a crash, an update, a settings change), in the middle of a call too, so keep
//! anything that must survive in [`storage`].

#[doc(hidden)]
pub mod bindings {
    wit_bindgen::generate!({
        world: "truckbed-plugin",
        path: "../wit",
        pub_export_macro: true,
        export_macro_name: "__export_raw",
        default_bindings_module: "truckbed_plugin_sdk::bindings",
    });
}

pub use bindings::exports::truckbed::plugin::metadata::{
    Image, ImageKind, ItemMetadata, LookupQuery, MediaKind,
};
use bindings::truckbed::plugin::host;
pub use serde_json;

/// An event from the server. `payload` is the event as JSON: its fields (`itemId`, ...)
/// plus `item`, `user` and `library` objects when the event is about one (docs/plugins.md).
/// Ignore fields you don't know.
#[derive(Debug, Clone)]
pub struct Event {
    /// The event's name: `item_added`, `item_played`, `library_scan_finished`, ...
    pub kind: String,
    pub payload: serde_json::Value,
}

/// What a plugin implements. Every method has a default, so implement only what the
/// manifest says the plugin provides.
pub trait Plugin {
    /// The manifest, as JSON (usually `include_str!("../plugin.json")`).
    const MANIFEST: &'static str;

    /// An event the manifest subscribed to.
    fn on_event(event: Event) -> Result<(), String> {
        let _ = event;
        Ok(())
    }

    /// A scheduled task from the manifest.
    fn run_task(name: &str) -> Result<(), String> {
        Err(format!("no task named `{name}`"))
    }

    /// Metadata lookup (`provides: ["metadata"]`). `Ok(None)` means not found.
    fn lookup(query: LookupQuery) -> Result<Option<ItemMetadata>, String> {
        let _ = query;
        Ok(None)
    }

    /// An HTTP request to one of the manifest's `routes` (`provides: ["routes"]`). The server
    /// has already checked the method, the path and the caller's permission. An error is
    /// sent to the caller as 502 `plugin_failed`. Without an implementation: 404.
    fn handle(request: routes::Request) -> Result<routes::Response, String> {
        let _ = request;
        Ok(routes::Response::not_found())
    }
}

/// Exports a [`Plugin`] implementation as the component's entry points. Use it once, at the
/// crate root.
#[macro_export]
macro_rules! export_plugin {
    ($plugin:ty) => {
        #[doc(hidden)]
        pub struct __TruckBedPluginExport;

        impl $crate::bindings::exports::truckbed::plugin::plugin::Guest for __TruckBedPluginExport {
            fn manifest() -> ::std::string::String {
                <$plugin as $crate::Plugin>::MANIFEST.into()
            }

            fn on_event(
                kind: ::std::string::String,
                payload: ::std::string::String,
            ) -> ::std::result::Result<(), ::std::string::String> {
                let payload = $crate::serde_json::from_str(&payload)
                    .map_err(|e| ::std::format!("bad event payload: {e}"))?;
                <$plugin as $crate::Plugin>::on_event($crate::Event { kind, payload })
            }

            fn run_task(
                name: ::std::string::String,
            ) -> ::std::result::Result<(), ::std::string::String> {
                <$plugin as $crate::Plugin>::run_task(&name)
            }
        }

        impl $crate::bindings::exports::truckbed::plugin::metadata::Guest
            for __TruckBedPluginExport
        {
            fn lookup(
                query: $crate::LookupQuery,
            ) -> ::std::result::Result<
                ::std::option::Option<$crate::ItemMetadata>,
                ::std::string::String,
            > {
                <$plugin as $crate::Plugin>::lookup(query)
            }
        }

        impl $crate::bindings::exports::truckbed::plugin::routes::Guest for __TruckBedPluginExport {
            fn handle(
                request: $crate::routes::Request,
            ) -> ::std::result::Result<$crate::routes::Response, ::std::string::String> {
                <$plugin as $crate::Plugin>::handle(request)
            }
        }

        $crate::bindings::__export_raw!(__TruckBedPluginExport);
    };
}

/// The server log. Lines are tagged with the plugin's id.
pub mod log {
    use super::host::{self, LogLevel};

    pub fn trace(message: &str) {
        host::log(LogLevel::Trace, message);
    }
    pub fn debug(message: &str) {
        host::log(LogLevel::Debug, message);
    }
    pub fn info(message: &str) {
        host::log(LogLevel::Info, message);
    }
    pub fn warn(message: &str) {
        host::log(LogLevel::Warn, message);
    }
    pub fn error(message: &str) {
        host::log(LogLevel::Error, message);
    }
}

/// The plugin's settings (the `settings` schema in the manifest), defaults filled in.
pub fn settings<T: serde::de::DeserializeOwned>() -> Result<T, String> {
    serde_json::from_str(&host::settings()).map_err(|e| format!("bad settings: {e}"))
}

/// The plugin's settings as JSON.
pub fn settings_json() -> serde_json::Value {
    serde_json::from_str(&host::settings()).unwrap_or_default()
}

/// HTTP requests, to the hosts in the manifest's `network` capability.
pub mod http {
    use super::host;

    pub use host::{HttpRequest as Request, HttpResponse as Response};

    impl Response {
        /// The body as text (lossy UTF-8).
        pub fn text(&self) -> String {
            String::from_utf8_lossy(&self.body).into_owned()
        }

        /// The body parsed as JSON.
        pub fn json<T: serde::de::DeserializeOwned>(&self) -> Result<T, String> {
            serde_json::from_slice(&self.body).map_err(|e| format!("bad JSON response: {e}"))
        }

        pub fn header(&self, name: &str) -> Option<&str> {
            self.headers
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(name))
                .map(|(_, v)| v.as_str())
        }

        pub fn is_success(&self) -> bool {
            (200..300).contains(&self.status)
        }
    }

    /// Sends `request` and waits for the whole response.
    pub fn send(request: &Request) -> Result<Response, String> {
        host::http_fetch(request)
    }

    pub fn get(url: &str, headers: &[(&str, &str)]) -> Result<Response, String> {
        send(&Request {
            method: "GET".into(),
            url: url.into(),
            headers: owned(headers),
            body: None,
        })
    }

    /// POSTs `body` as JSON.
    pub fn post_json(
        url: &str,
        headers: &[(&str, &str)],
        body: &serde_json::Value,
    ) -> Result<Response, String> {
        let mut headers = owned(headers);
        headers.push(("content-type".into(), "application/json".into()));
        send(&Request {
            method: "POST".into(),
            url: url.into(),
            headers,
            body: Some(body.to_string().into_bytes()),
        })
    }

    /// Percent-encodes `s` for a URL's path segment or query value (everything but
    /// `A-Z a-z 0-9 - . _ ~`).
    pub fn encode(s: &str) -> String {
        let mut out = String::with_capacity(s.len());
        for b in s.bytes() {
            if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
                out.push(b as char);
            } else {
                out.push_str(&format!("%{b:02X}"));
            }
        }
        out
    }

    fn owned(headers: &[(&str, &str)]) -> Vec<(String, String)> {
        headers
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect()
    }
}

/// Answering HTTP requests (`provides: ["routes"]`, the manifest's `routes`). The server
/// serves them at `/api/v1/plugins/<id>/http/<path>` to signed-in accounts.
pub mod routes {
    pub use super::bindings::exports::truckbed::plugin::routes::{Caller, Request, Response};

    impl Request {
        /// A request header (`content-type`, `accept` or `accept-language`; the server passes
        /// no others).
        pub fn header(&self, name: &str) -> Option<&str> {
            self.headers
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(name))
                .map(|(_, v)| v.as_str())
        }

        /// The body as text (lossy UTF-8).
        pub fn text(&self) -> String {
            String::from_utf8_lossy(&self.body).into_owned()
        }

        /// The body parsed as JSON.
        pub fn json<T: serde::de::DeserializeOwned>(&self) -> Result<T, String> {
            serde_json::from_slice(&self.body).map_err(|e| format!("bad JSON body: {e}"))
        }

        /// A query parameter's first value, decoded (`+` is a space).
        pub fn query_param(&self, name: &str) -> Option<String> {
            self.query.split('&').find_map(|pair| {
                let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
                (decode(key) == name).then(|| decode(value))
            })
        }
    }

    impl Response {
        /// `status` with `body` of type `content_type`.
        pub fn new(status: u16, content_type: &str, body: impl Into<Vec<u8>>) -> Self {
            Self {
                status,
                headers: vec![("content-type".into(), content_type.into())],
                body: body.into(),
            }
        }

        /// `status` with `value` as JSON.
        pub fn json(status: u16, value: &serde_json::Value) -> Self {
            Self::new(status, "application/json", value.to_string())
        }

        /// `status` with plain text.
        pub fn text(status: u16, text: &str) -> Self {
            Self::new(status, "text/plain; charset=utf-8", text)
        }

        /// 200 with an HTML document. The server serves it sandboxed: no scripts, and no
        /// access to the viewer's session.
        pub fn html(html: &str) -> Self {
            Self::new(200, "text/html; charset=utf-8", html)
        }

        /// 404 with a JSON body like the server's own (`{"code":"not_found",...}`).
        pub fn not_found() -> Self {
            Self::json(
                404,
                &serde_json::json!({ "code": "not_found", "message": "not found" }),
            )
        }

        /// Adds a header (only the ones the server passes on reach the caller: see the WIT).
        pub fn with_header(mut self, name: &str, value: &str) -> Self {
            self.headers.push((name.into(), value.into()));
            self
        }
    }

    /// Percent-decodes a query component (`+` is a space). Invalid escapes are kept as they are.
    pub fn decode(s: &str) -> String {
        let bytes = s.as_bytes();
        let mut out = Vec::with_capacity(bytes.len());
        let mut i = 0;
        let hex = |b: u8| (b as char).to_digit(16);
        while i < bytes.len() {
            match bytes[i] {
                b'+' => out.push(b' '),
                b'%' if i + 2 < bytes.len() => match (hex(bytes[i + 1]), hex(bytes[i + 2])) {
                    (Some(high), Some(low)) => {
                        out.push((high * 16 + low) as u8);
                        i += 2;
                    }
                    _ => out.push(b'%'),
                },
                b => out.push(b),
            }
            i += 1;
        }
        String::from_utf8_lossy(&out).into_owned()
    }
}

/// Key-value storage kept by the server for this plugin (capability `storage`).
pub mod storage {
    use super::host;

    pub fn get(key: &str) -> Option<Vec<u8>> {
        host::storage_get(key)
    }

    pub fn get_string(key: &str) -> Option<String> {
        get(key).and_then(|v| String::from_utf8(v).ok())
    }

    pub fn set(key: &str, value: &[u8]) -> Result<(), String> {
        host::storage_set(key, value)
    }

    pub fn delete(key: &str) -> Result<(), String> {
        host::storage_delete(key)
    }
}
