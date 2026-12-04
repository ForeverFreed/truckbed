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
//! The server runs each plugin in its own sandbox and calls it one call at a time, so plain
//! `static` state (a `Mutex`, `OnceLock`) is fine. The sandbox may be restarted at any time
//! (after an error, an update, a settings change), so keep anything that must survive in
//! [`storage`].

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

        $crate::bindings::__export_raw!(__TruckBedPluginExport);
    };
}

/// The server log. Lines are tagged with the plugin's id.
pub mod log {
    use super::host::{self, LogLevel};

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
