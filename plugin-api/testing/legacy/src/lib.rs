//! Test plugin built against interface 1.0.0 (`wit/plugin.wit`, a frozen copy), without the
//! SDK, which follows the newest interface. The host's tests load it to show that plugins
//! built for 1.0 keep loading and running: it has no `routes` export.

wit_bindgen::generate!({
    world: "truckbed-plugin",
    path: "wit",
});

use exports::truckbed::plugin::metadata::{ItemMetadata, LookupQuery};
use truckbed::plugin::host;

struct Legacy;

const MANIFEST: &str = r#"{
  "id": "legacy",
  "name": "Legacy",
  "version": "1.0.0",
  "description": "Built against plugin interface 1.0.",
  "provides": ["tasks"],
  "capabilities": { "storage": true },
  "tasks": [{ "name": "store", "title": "Store something" }]
}"#;

impl exports::truckbed::plugin::plugin::Guest for Legacy {
    fn manifest() -> String {
        MANIFEST.into()
    }

    fn on_event(_kind: String, _payload: String) -> Result<(), String> {
        Ok(())
    }

    fn run_task(name: String) -> Result<(), String> {
        match name.as_str() {
            "store" => host::storage_set("ran", b"1.0"),
            other => Err(format!("no task named `{other}`")),
        }
    }
}

impl exports::truckbed::plugin::metadata::Guest for Legacy {
    fn lookup(_query: LookupQuery) -> Result<Option<ItemMetadata>, String> {
        Ok(None)
    }
}

export!(Legacy);
