#!/usr/bin/env bash
# Builds the plugin SDK, the example plugins and the test plugin for wasm32-wasip2.
#   dev/truckbed dev/scripts/plugins.sh          -> build (release) into /state/plugin-target
#   dev/truckbed dev/scripts/plugins.sh check    -> rustfmt + clippy + build, as CI does
# The built plugins are in /state/plugin-target/wasm32-wasip2/release/*.wasm.
set -euo pipefail
cd "$(dirname "$0")/../../plugin-api"
export CARGO_TARGET_DIR=/state/plugin-target

if [[ "${1:-}" == "check" ]]; then
    cargo fmt --all --check
    cargo clippy --workspace --all-targets --locked --target wasm32-wasip2 -- -D warnings
fi
cargo build --workspace --locked --release --target wasm32-wasip2
ls -1 "$CARGO_TARGET_DIR"/wasm32-wasip2/release/*.wasm
