#!/usr/bin/env bash
# Writes the license notices of every crate in the server binary into the UI build, next to the
# ones the UI build writes for its npm packages. Server -> About links to both, and the binary
# embeds them with the rest of the UI. Run it after the UI build, which empties the folder.
#   dev/scripts/notices.sh [output folder, default apps/ui/dist/licenses]
# Runs in the dev container (dev/truckbed ui, check.sh image, and ui-e2e.sh when the file is
# missing), which has cargo-about.
set -euo pipefail
cd "$(dirname "$0")/../.."

out="${1:-apps/ui/dist/licenses}"
mkdir -p "$out"
# Offline after the fetch: only the license files inside the crates are read, so the result
# depends on Cargo.lock alone.
cargo fetch --locked
cargo about generate --manifest-path crates/server/Cargo.toml --features embed-ui --locked --offline \
    dev/scripts/third-party-server.hbs --output-file "$out/third-party-server.html"
