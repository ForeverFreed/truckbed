#!/usr/bin/env bash
# Everything CI checks, in one place, so `dev/truckbed check push` locally == CI. Two parts:
#   check.sh host     the host part: what needs only the pinned toolchain (rust-toolchain.toml,
#                     .node-version, packageManager). Runs on the host
#                     (dev/truckbed check host) and in the dev container alike. It lints the
#                     Windows build where that lint's tools are installed, and otherwise says
#                     that it skipped it.
#   check.sh image    the dev image part: the Windows lint (required here), the tests that run
#                     the real ffmpeg and ffprobe, the license notices and the browser tests.
#                     Runs only in the dev container (dev/truckbed check image), and builds
#                     everything it uses itself.
#   check.sh docs     only the two checks of the host part that read the docs: the spelling,
#                     and the settings' help links naming headings that exist. CI runs it for a
#                     change that touches only docs (dev/truckbed check docs).
#   check.sh          both parts, one after the other, in the dev container.
# The full check is `dev/truckbed check`: the host part on the host, then the image part in the
# dev container, on every CPU. It must pass before work is merged. What must pass before a push is
# `dev/truckbed check push`: the same, with the browser tests in a hosted CI runner's shape
# (dev/scripts/ui-e2e.sh). The host part alone is for CI's jobs, a machine without Docker and
# several worktrees building at once.
# A part that passes ends by deleting build output no build has used for a week
# (dev/scripts/prune-target.sh), so the build folder doesn't keep every old version of every crate.
set -euo pipefail
cd "$(dirname "$0")/../.."

mode="${1:-full}"
case "$mode" in
    full | host | image | docs) ;;
    *) echo "usage: check.sh [host|image|docs]" >&2; exit 2 ;;
esac

step() { printf '\n\033[1;35m==> %s\033[0m\n' "$*"; }
skipped() { printf '\n\033[1;33m==> skipped by the host part: %s\033[0m\n' "$*"; }

# The Windows lint is clippy for x86_64-pc-windows-gnu: it lints the cfg(windows) code the Linux
# build never compiles (and flags what only cfg(unix) code uses). CI's Windows job (MSVC) is the one
# that builds the workspace and runs its tests. The lint needs the Rust target and the MinGW-w64 C
# compiler (some build scripts compile C even for a check).
# Prints what is missing here; nothing when the lint can run.
windows_lint_missing() {
    local libdir
    libdir="$(rustc --print target-libdir --target x86_64-pc-windows-gnu)"
    if ! compgen -G "$libdir/libcore-*.rlib" >/dev/null; then
        echo "the Rust target x86_64-pc-windows-gnu isn't installed (rustup target add x86_64-pc-windows-gnu)"
    elif ! command -v x86_64-w64-mingw32-gcc >/dev/null; then
        echo "the MinGW-w64 C compiler (x86_64-w64-mingw32-gcc) isn't installed"
    fi
}
windows_lint() {
    step "clippy (Windows target, x86_64-pc-windows-gnu)"
    cargo clippy --workspace --all-targets --locked --target x86_64-pc-windows-gnu -- -D warnings
}
# Why the host part left the Windows lint out; empty when it ran.
windows_skip=

spelling() {
    step "spelling (US English in docs, comments and copy)"
    dev/scripts/check-spelling.sh
}

docs_part() {
    spelling

    step "the settings' help links name headings that exist"
    local out test=config::tests::docs_links_name_existing_headings
    out="$(cargo test -p truckbed-server --locked --lib -- --exact "$test")" || { echo "$out"; exit 1; }
    echo "$out"
    # A renamed test would match nothing, and cargo calls that a pass.
    grep -q '^test result: ok\. 1 passed' <<<"$out" || { echo "the test $test didn't run" >&2; exit 1; }
}

host_part() {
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

    spelling

    step "rustfmt"
    cargo fmt --all --check

    step "clippy"
    cargo clippy --workspace --all-targets --locked -- -D warnings

    windows_skip="$(windows_lint_missing)"
    [ -n "$windows_skip" ] || windows_lint

    step "dependency licenses and sources (deny.toml)"
    cargo deny check licenses bans sources
    cargo deny --manifest-path plugin-api/Cargo.toml check licenses bans sources
    # about.toml (the license notices) lists the same licenses as deny.toml.
    licenses() { sed -n "/^$2 = \\[/,/^\\]/p" "$1" | grep -o '"[^"]*"' | sort; }
    if ! diff <(licenses deny.toml allow) <(licenses about.toml accepted); then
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

    # The image has the lint's tools, so their absence is a failure, not a skip.
    local missing
    missing="$(windows_lint_missing)"
    if [ -n "$missing" ]; then
        echo "the dev image can't run the Windows lint: $missing" >&2
        exit 1
    fi
    windows_lint

    step "tests that need real tools (ffmpeg, ffprobe, the built plugins)"
    # Synthetic sample media for the tests that run the real ffprobe and ffmpeg.
    # Regenerated when its version stamp is missing or differs from gen-media.sh's.
    dev/scripts/gen-media.sh --ensure /state/media
    dev/scripts/plugins.sh
    # These are #[ignore]d, so a plain `cargo test` shows them as ignored instead of passed. Four
    # stay out, by name: two need a GPU (dev/hwtest runs them), one needs the network, one needs
    # the network and dev/seerr-test.
    TRUCKBED_SAMPLE_MEDIA=/state/media TRUCKBED_TEST_PLUGINS="${CARGO_TARGET_DIR:-target}/plugins/wasm32-wasip2/release" \
        cargo test --workspace --locked --tests -- --ignored \
        --skip vaapi_transcodes_on_the_gpu --skip nvenc_transcodes_on_the_gpu --skip wikidata_live \
        --skip seerr_live

    step "UI build + third-party license notices (the server's crates)"
    pnpm install --frozen-lockfile
    pnpm --filter @truckbed/ui build
    dev/scripts/notices.sh

    step "UI end-to-end (Chromium 85 smoke, Playwright axe + layout at xs/md/lg/TV)"
    dev/scripts/ui-e2e.sh
}

prune() {
    step "build output no build has used for a week"
    dev/scripts/prune-target.sh
}

case "$mode" in
    host)
        host_part
        prune
        [ -z "$windows_skip" ] || skipped "the Windows lint (clippy for x86_64-pc-windows-gnu): $windows_skip"
        skipped "tests that need real tools, third-party license notices, UI end-to-end (the dev image part: dev/truckbed check image, or the specs your change touches: dev/truckbed ui-e2e tests/<spec>.ts)"
        step "host part passed (the full check is dev/truckbed check; before a push, dev/truckbed check push)"
        ;;
    image)
        image_part
        prune
        step "dev image part passed"
        ;;
    docs)
        docs_part
        prune
        step "docs checks passed"
        ;;
    full)
        host_part
        image_part
        prune
        step "all checks passed"
        ;;
esac
