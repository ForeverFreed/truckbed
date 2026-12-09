#!/usr/bin/env bash
# Builds the plugin SDK, the example plugins and the test plugin for wasm32-wasip2.
#   dev/scripts/plugins.sh          -> build (release) into <target>/plugins
#   dev/scripts/plugins.sh check    -> rustfmt + clippy + build, as CI does
# Runs on the host and in the dev container. <target> is the server workspace's build folder:
# target/ on the host, /state/target in the container (CARGO_TARGET_DIR). The built plugins are
# in <target>/plugins/wasm32-wasip2/release/*.wasm.
set -euo pipefail
REPO="$(cd "$(dirname "$0")/../.." && pwd)"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$REPO/target}/plugins"
cd "$REPO/plugin-api"

if [[ "${1:-}" == "check" ]]; then
    cargo fmt --all --check
    cargo clippy --workspace --all-targets --locked --target wasm32-wasip2 -- -D warnings
fi
cargo build --workspace --locked --release --target wasm32-wasip2
ls -1 "$CARGO_TARGET_DIR"/wasm32-wasip2/release/*.wasm
