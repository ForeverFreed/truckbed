//! Helpers shared by the integration tests in this folder.

use std::path::PathBuf;
use std::time::Duration;

/// A plugin built for `wasm32-wasip2` by `dev/scripts/plugins.sh`
/// (`truckbed_plugin_<name>.wasm`), from the folder `TRUCKBED_TEST_PLUGINS` points at.
pub fn plugin(name: &str) -> Vec<u8> {
    let dir = std::env::var_os("TRUCKBED_TEST_PLUGINS")
        .expect("TRUCKBED_TEST_PLUGINS points at the built plugins (dev/scripts/plugins.sh)");
    let file = PathBuf::from(dir).join(format!("truckbed_plugin_{name}.wasm"));
    std::fs::read(&file).unwrap_or_else(|e| panic!("{}: {e}", file.display()))
}

/// Polls `check` until it returns a value; fails the test after about 5 seconds.
pub async fn eventually<T>(mut check: impl AsyncFnMut() -> Option<T>) -> T {
    for _ in 0..200 {
        if let Some(v) = check().await {
            return v;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("timed out");
}
