#!/usr/bin/env bash
# Everything CI checks, in one place, so `dev/truckbed check` locally == CI.
#   check.sh          the full check: what CI runs, and what must pass before a push
#   check.sh quick    the same without the browser tests and the licence notices: for each commit
set -euo pipefail
cd "$(dirname "$0")/../.."

mode="${1:-full}"
case "$mode" in
    full | quick) ;;
    *) echo "usage: check.sh [quick]" >&2; exit 2 ;;
esac

step() { printf '\n\033[1;35m==> %s\033[0m\n' "$*"; }
skipped() { printf '\n\033[1;33m==> skipped by the quick check: %s\033[0m\n' "$*"; }

step "rustfmt"
cargo fmt --all --check

step "clippy"
cargo clippy --workspace --all-targets --locked -- -D warnings

# Lints the cfg(windows) code the Linux build never compiles (and flags what only cfg(unix) code
# uses). CI's Windows job (MSVC) is still the one that builds the workspace and runs its tests.
step "clippy (Windows target, x86_64-pc-windows-gnu)"
cargo clippy --workspace --all-targets --locked --target x86_64-pc-windows-gnu -- -D warnings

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
# Regenerated when it predates the newest samples (the subtitle clip, the many/ library's .nfo
# files).
if [ ! -f "/state/media/movies/Subtitle Test (2022)/Subtitle Test (2022).mkv" ] || [ ! -f "/state/media/many/Amber Archive (1980)/movie.nfo" ]; then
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
# Every package: the UI, the API client, and the Android shell's JavaScript against the UI's bridge types.
pnpm -r typecheck
pnpm --filter @truckbed/capacitor test
pnpm --filter @truckbed/ui lint
pnpm --filter @truckbed/ui build

if [ "$mode" = full ]; then
    step "third-party licence notices (the server's crates)"
    dev/scripts/notices.sh
else
    skipped "third-party licence notices"
fi

step "UI size report (budgets report-only) + Chromium 85 CSS guards"
pnpm --filter @truckbed/ui budget

if [ "$mode" = full ]; then
    step "UI end-to-end (Chromium 85 smoke, Playwright axe + layout at xs/md/lg/TV)"
    dev/scripts/ui-e2e.sh
else
    skipped "UI end-to-end (run the specs your change touches: dev/truckbed ui-e2e tests/<spec>.ts)"
fi

step "clippy (embed-ui, needs the UI build)"
cargo clippy -p truckbed-server --features embed-ui --locked -- -D warnings

if [ "$mode" = full ]; then
    step "all checks passed"
else
    step "quick check passed (the full check runs before a push and in CI)"
fi