#!/usr/bin/env bash
# Everything CI checks, in one place, so `dev/truckbed check` locally == CI.
set -euo pipefail
cd "$(dirname "$0")/../.."

step() { printf '\n\033[1;35m==> %s\033[0m\n' "$*"; }

step "rustfmt"
cargo fmt --all --check

step "clippy"
cargo clippy --workspace --all-targets --locked -- -D warnings

step "dependency licences and sources (deny.toml)"
cargo deny check licenses bans sources
cargo deny --manifest-path plugin-api/Cargo.toml check licenses bans sources
# about.toml (the licence notices) lists the same licences as deny.toml.
licences() { sed -n "/^$2 = \\[/,/^\\]/p" "$1" | grep -o '"[^"]*"' | sort; }
if ! diff <(licences deny.toml allow) <(licences about.toml accepted); then
    echo "about.toml's accepted list differs from deny.toml's allow list." >&2
    exit 1
fi

step "plugins (SDK, examples, test plugin for wasm32-wasip2)"
dev/scripts/plugins.sh check

step "tests"
# Synthetic sample media for the tests that run the real ffprobe and ffmpeg.
# Regenerated when it predates the newest samples (the subtitle clip, the many/ library).
if [ ! -f "/state/media/movies/Subtitle Test (2022)/Subtitle Test (2022).mkv" ] || [ ! -d /state/media/many ]; then
    dev/scripts/gen-media.sh /state/media
fi
cargo test --workspace --locked

step "tests that need real tools (ffmpeg, ffprobe, the built plugins)"
# These are #[ignore]d, so a plain `cargo test` shows them as ignored instead of passed. Three
# stay out, by name: two need a GPU (dev/hwtest runs them), one needs the network.
TRUCKBED_SAMPLE_MEDIA=/state/media TRUCKBED_TEST_PLUGINS=/state/plugin-target/wasm32-wasip2/release \
    cargo test --workspace --locked --tests -- --ignored \
    --skip vaapi_transcodes_on_the_gpu --skip nvenc_transcodes_on_the_gpu --skip wikidata_live

step "codegen drift"
dev/scripts/codegen.sh
if ! git diff --exit-code -- openapi.json settings.schema.json packages/api-client-ts/src/schema.d.ts; then
    echo "Generated files are stale. Run dev/truckbed codegen and commit the result." >&2
    exit 1
fi

step "UI typecheck + lint + build"
pnpm -r typecheck
pnpm --filter @truckbed/ui lint
pnpm --filter @truckbed/ui build

step "third-party licence notices (the server's crates)"
dev/scripts/notices.sh

step "UI size report (budgets report-only) + Chromium 85 CSS guards"
pnpm --filter @truckbed/ui budget

step "UI end-to-end (Chromium 85 smoke, Playwright axe + layout at xs/md/lg/TV)"
dev/scripts/ui-e2e.sh

step "clippy (embed-ui, needs the UI build)"
cargo clippy -p truckbed-server --features embed-ui --locked -- -D warnings

step "all checks passed"