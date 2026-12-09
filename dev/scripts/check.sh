#!/usr/bin/env bash
# Everything CI checks, in one place, so `dev/truckbed check` locally == CI. Two parts:
#   check.sh quick    the host part: what needs only the pinned toolchain (rust-toolchain.toml,
#                     .node-version, packageManager). For each commit. Runs on the host
#                     (dev/truckbed check quick) and in the dev container alike.
#   check.sh image    the dev image part: the tests that run the real ffmpeg and ffprobe, the
#                     licence notices and the browser tests. Runs only in the dev container
#                     (dev/truckbed check image), and builds everything it uses itself.
#   check.sh          both parts, one after the other, in the dev container.
# The full check, what must pass before a push, is `dev/truckbed check`: the quick check on the
# host, then the image part in the dev container.
set -euo pipefail
cd "$(dirname "$0")/../.."

mode="${1:-full}"
case "$mode" in
    full | quick | image) ;;
    *) echo "usage: check.sh [quick|image]" >&2; exit 2 ;;
esac

step() { printf '\n\033[1;35m==> %s\033[0m\n' "$*"; }
skipped() { printf '\n\033[1;33m==> skipped by the quick check: %s\033[0m\n' "$*"; }

quick_part() {
    step "toolchain versions (rust-toolchain.toml and .node-version against the Dockerfiles)"
    local rust node file found v mismatch=0
    rust="$(sed -n 's/^channel *= *"\([^"]*\)".*/\1/p' rust-toolchain.toml)"
    node="$(tr -d '[:space:]' <.node-version)"
    node="${node#v}"
    node="${node%%.*}"
    [ -n "$rust" ] || { echo "rust-toolchain.toml names no channel" >&2; exit 1; }
    [ -n "$node" ] || { echo ".node-version is empty" >&2; exit 1; }
    for file in dev/Dockerfile docker/Dockerfile; do
        found=
        while read -r v; do
            found=1
            if [ "$v" != "$rust" ]; then
                echo "$file builds from rust:$v-..., but rust-toolchain.toml pins Rust $rust." >&2
                mismatch=1
            fi
        done < <(sed -n 's/^FROM rust:\([^-[:space:]]*\)-.*/\1/p' "$file")
        [ -n "$found" ] || { echo "$file has no FROM rust:<version>-... line to compare" >&2; exit 1; }
        found=
        while read -r v; do
            found=1
            if [ "$v" != "$node" ]; then
                echo "$file builds from node:$v-..., but .node-version pins Node $node." >&2
                mismatch=1
            fi
        done < <(sed -n 's/^FROM node:\([^-[:space:]]*\)-.*/\1/p' "$file")
        [ -n "$found" ] || { echo "$file has no FROM node:<major>-... line to compare" >&2; exit 1; }
    done
    if [ "$mismatch" -ne 0 ]; then
        echo "Change the pin and the Dockerfiles' FROM lines together." >&2
        exit 1
    fi
    echo "Rust $rust, Node $node"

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
    cargo test --workspace --locked

    step "codegen drift"
    dev/scripts/codegen.sh
    if ! git diff --exit-code -- openapi.json settings.schema.json packages/api-client-ts/src/schema.d.ts; then
        echo "Generated files are stale. Run dev/truckbed codegen and commit the result." >&2
        exit 1
    fi

    step "UI typecheck + lint + build"
    # Every package: the UI, the API client, and the Android shell's JavaScript against the UI's bridge types.
    pnpm install --frozen-lockfile
    pnpm -r typecheck
    pnpm --filter @truckbed/capacitor test
    pnpm --filter @truckbed/ui lint
    pnpm --filter @truckbed/ui build

    step "UI size report (budgets report-only) + Chromium 85 CSS guards"
    pnpm --filter @truckbed/ui budget

    step "clippy (embed-ui, needs the UI build)"
    cargo clippy -p truckbed-server --features embed-ui --locked -- -D warnings
}

image_part() {
    # The sample media and the browser tests' output live in the container's /state (dev/state).
    if [ ! -d /state ]; then
        echo "check.sh image runs in the dev container: dev/truckbed check image" >&2
        exit 2
    fi

    step "tests that need real tools (ffmpeg, ffprobe, the built plugins)"
    # Synthetic sample media for the tests that run the real ffprobe and ffmpeg.
    # Regenerated when it predates the newest samples (the subtitle clip, the many/ library's .nfo
    # files).
    if [ ! -f "/state/media/movies/Subtitle Test (2022)/Subtitle Test (2022).mkv" ] || [ ! -f "/state/media/many/Amber Archive (1980)/movie.nfo" ]; then
        dev/scripts/gen-media.sh /state/media
    fi
    dev/scripts/plugins.sh
    # These are #[ignore]d, so a plain `cargo test` shows them as ignored instead of passed. Three
    # stay out, by name: two need a GPU (dev/hwtest runs them), one needs the network.
    TRUCKBED_SAMPLE_MEDIA=/state/media TRUCKBED_TEST_PLUGINS="${CARGO_TARGET_DIR:-target}/plugins/wasm32-wasip2/release" \
        cargo test --workspace --locked --tests -- --ignored \
        --skip vaapi_transcodes_on_the_gpu --skip nvenc_transcodes_on_the_gpu --skip wikidata_live

    step "UI build + third-party licence notices (the server's crates)"
    pnpm install --frozen-lockfile
    pnpm --filter @truckbed/ui build
    dev/scripts/notices.sh

    step "UI end-to-end (Chromium 85 smoke, Playwright axe + layout at xs/md/lg/TV)"
    dev/scripts/ui-e2e.sh
}

case "$mode" in
    quick)
        quick_part
        skipped "tests that need real tools, third-party licence notices, UI end-to-end (the dev image part: dev/truckbed check image, or the specs your change touches: dev/truckbed ui-e2e tests/<spec>.ts)"
        step "quick check passed (the full check runs before a push and in CI)"
        ;;
    image)
        image_part
        step "dev image part passed"
        ;;
    full)
        quick_part
        image_part
        step "all checks passed"
        ;;
esac
