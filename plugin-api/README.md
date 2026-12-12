# TruckBed plugin API

Everything needed to write a TruckBed plugin. Licensed **MIT OR Apache-2.0** (`LICENSE-MIT`, `LICENSE-APACHE`), so plugins can use any license. The server itself is GPL-3.0-or-later, and plugins talk to it only through the interface defined here.

Contributions to `plugin-api/` are licensed the same way, under MIT OR Apache-2.0 ([`CONTRIBUTING.md`](../CONTRIBUTING.md#license)).

- `wit/plugin.wit`: the interface, `truckbed:plugin@1.1.0`. A plugin is a WebAssembly component (WASI 0.2) that targets the `truckbed-plugin` world. 1.1 added the `routes` export (answering HTTP requests); plugins built against 1.0 keep loading.
- `sdk/`: the Rust SDK (`truckbed-plugin-sdk`): a `Plugin` trait with defaults, the `export_plugin!` macro, and helpers for the log, settings, HTTP requests out (`http`), HTTP routes in (`routes`) and storage.
- `examples/`: example plugins: `webhook` (events to a webhook, Discord or Slack), `wikidata` (metadata from Wikidata), `tvdb` (show and episode metadata from TheTVDB, with your own key) and `seerr` (requests in Seerr from search, a Requests page: a slot and a page on the bridge). [`docs/plugins.md`](../docs/plugins.md#example-plugins) describes them.
- `testing/probe/`: the plugin the server's tests run (`crates/plugin-host/tests`, `crates/api/tests`).
- `testing/legacy/`: a test plugin built against a frozen copy of interface 1.0.0 (`testing/legacy/wit/`, never edited) without the SDK, so the tests show 1.0 plugins keep loading.

The manifest format, capabilities, settings and limits are described in [`docs/plugins.md`](../docs/plugins.md).

## Building

This folder is a Cargo workspace of its own, built for `wasm32-wasip2`:

```sh
dev/scripts/plugins.sh
```

(`dev/truckbed dev/scripts/plugins.sh` runs it in the dev container.) The `.wasm` files land in `target/plugins/wasm32-wasip2/release/` (`dev/state/target/plugins/wasm32-wasip2/release/` in the container). Install one by uploading it in Server → Plugins, or by copying it into the server's plugins folder.

## Answering HTTP requests

A plugin that lists `routes` in its manifest (and `"routes"` in `provides`) answers them in `Plugin::handle`. The server has already checked the method, the path and the caller's permission; [`docs/plugins.md`](../docs/plugins.md#routes) says what the plugin gets and what it may answer.

```rust
use truckbed_plugin_sdk::{Plugin, export_plugin, routes, serde_json};

struct Hello;

impl Plugin for Hello {
    const MANIFEST: &'static str = include_str!("../plugin.json");

    fn handle(request: routes::Request) -> Result<routes::Response, String> {
        match request.path.as_str() {
            "/hello" => Ok(routes::Response::json(
                200,
                &serde_json::json!({ "hello": request.caller.display_name }),
            )),
            _ => Ok(routes::Response::not_found()),
        }
    }
}

export_plugin!(Hello);
```

## Adding to the app

A plugin that provides `ui` names in its manifest what it adds to the app: a slot (a section of results in search), pages, or scripts, each served by one of its routes. There's nothing to export for it beyond `routes`. The manifest's `ui` section, the JSON a slot's route answers, and the trust rules for scripts are in [`docs/plugins.md`](../docs/plugins.md#ui-extensions). The app shows pages and loads scripts; drawing slots is *(planned)*.

```json
"provides": ["routes", "ui"],
"routes": [{ "path": "/search", "methods": ["GET", "POST"] }],
"ui": { "slots": [{ "slot": "search_results", "title": "My results", "route": "/search" }] }
```

`testing/probe/` has one of each, with the answers the app's tests expect.

### Writing a page

A page is an HTML document a `GET` route answers (`routes::Response::html`), listed under `ui.pages` with an `id` and a `title`. The app shows it in a sandboxed frame under its own navigation entry. Inside the frame the page has no network of its own: inline `<script>` and `<style>` only, and everything else goes through `window.truckbed`, the bridge the app puts in place before the page's scripts run.

- **Its own routes:** `await truckbed.fetch("/requests", { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify(data) })`. Only this plugin's routes, with the viewer's session; the plugin's `handle` sees who's calling as with any route.
- **Pictures:** `<img data-truckbed-src="/files/poster.png">` (or `await truckbed.imageUrl(path)`) for a picture from its routes; `https` pictures from the plugin's approved hosts work as plain `<img src>`.
- **The app's look:** the theme's tokens are CSS variables on the page's `<html>` (`var(--bg)`, `var(--text-1)`, `var(--accent)`, `var(--text-body)`, `var(--space-4)`, `var(--radius-md)`), kept up to date; `truckbed.onTheme` says when they change.
- **The app:** `truckbed.navigate("/search?q=dune")`, `truckbed.toast("Requested")`, `truckbed.back()`.
- **Keys:** Escape and a remote's Back go back unless the page calls `preventDefault()`. On a TV, arrows inside the page are the page's: make its controls reachable with them.

The whole bridge, its limits and a complete example page are in [`docs/plugins.md`](../docs/plugins.md#pages). The probe's page (`testing/probe/src/lib.rs`, `PAGE`) uses each part.

### Writing a script

> **A script runs inside the app with the full access of whoever is signed in, and nothing sandboxes it.** It's only for plugins the server's owner trusts completely: it loads only with `plugins.allow_scripts` on and the plugin's scripts approved.

A script is JavaScript a `GET` route answers with a JavaScript content type (`routes::Response::new(200, "text/javascript; charset=utf-8", source)`), listed under `ui.scripts`. The app runs it once per page load for every signed-in account that may call the route. There's no script API: a script gets the page and the HTTP API (`/api/v1/…`, with the viewer's session). The app's DOM, class names and internals are not a stable interface and change between releases, so a script that leans on them can break with any update. See [`docs/plugins.md`](../docs/plugins.md#scripts).

## A plugin outside this repo

The SDK isn't on crates.io yet, so depend on it from git. A plugin is a `cdylib` crate:

```toml
[lib]
crate-type = ["cdylib"]

[dependencies]
truckbed-plugin-sdk = { git = "https://github.com/ForeverFreed/truckbed" }
```

Add `rev = "<commit>"` to stay on one version of the interface; there are no release tags yet. Build with `cargo build --release --target wasm32-wasip2` (`rustup target add wasm32-wasip2` once). The crates in `examples/` are complete plugins to start from.
