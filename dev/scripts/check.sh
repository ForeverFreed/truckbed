#!/usr/bin/env bash
# The project's check, in one place, so `dev/truckbed check push` locally is what CI runs on Linux x86_64.
#   check.sh          every step once, the quick ones first and the browser tests last. Runs only in
#                     the dev container (dev/truckbed check), which has every tool it needs.
#   check.sh docs     only the two checks that read the docs: the spelling, and the settings' help
#                     links naming headings that exist. Runs on the host, without the dev image
#                     (dev/truckbed check docs): CI runs it for a change that touches only docs.
# `dev/truckbed check` must pass before work is merged, `dev/truckbed check push` before a push: the
# same steps, with the browser tests in a hosted CI runner's shape (dev/scripts/ui-e2e.sh).
# In CI (`CI` is set) the Windows lint is left to the Windows job, which lints on Windows itself.
# A check that passes ends by deleting build output no build has used for a week
# (dev/scripts/prune-target.sh), so the build folder doesn't keep every old version of every crate.
set -euo pipefail
cd "$(dirname "$0")/../.."

# Prints a step's name, and first how long the step before it took.
step_started=
step() {
    [ -z "$step_started" ] || printf '\n    took %d s\n' "$((SECONDS - step_started))"
    step_started=$SECONDS
    printf '\n\033[1;35m==> %s\033[0m\n' "$*"
}

spelling() {
    step "spelling (US English in docs, comments and copy)"
    dev/scripts/check-spelling.sh
}

docs_check() {
    spelling

    step "the settings' help links name headings that exist"
    local out test=config::tests::docs_links_name_existing_headings
    out="$(cargo test -p truckbed-server --locked --lib -- --exact "$test")" || { echo "$out"; exit 1; }
    echo "$out"
    # A renamed test would match nothing, and cargo calls that a pass.
    grep -q '^test result: ok\. 1 passed' <<<"$out" || { echo "the test $test didn't run" >&2; exit 1; }
}

full_check() {
    # The sample media and the browser tests' output live in the container's /state (dev/state).
    if [ ! -d /state ]; then
        echo "check.sh runs in the dev container: dev/truckbed check" >&2
        exit 2
    fi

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

    step "dependency licenses and sources (deny.toml)"
    cargo deny check licenses bans sources
    cargo deny --manifest-path plugin-api/Cargo.toml check licenses bans sources
    # about.toml (the license notices) lists the same licenses as deny.toml.
    licenses() { sed -n "/^$2 = \\[/,/^\\]/p" "$1" | grep -o '"[^"]*"' | sort; }
    if ! diff <(licenses deny.toml allow) <(licenses about.toml accepted); then
        echo "about.toml's accepted list differs from deny.toml's allow list." >&2
        exit 1
    fi

    step "clippy"
    cargo clippy --workspace --all-targets --locked -- -D warnings

    # Lints the cfg(windows) code the Linux build never compiles, and flags what only cfg(unix) code
    # uses. CI's Windows job builds the workspace there and runs its tests.
    if [ -z "${CI:-}" ]; then
        step "clippy (Windows target, x86_64-pc-windows-gnu)"
        cargo clippy --workspace --all-targets --locked --target x86_64-pc-windows-gnu -- -D warnings
    else
        step "skipped in CI: clippy for the Windows target (the Windows job lints on Windows)"
    fi

    step "plugins (SDK, examples, test plugin for wasm32-wasip2)"
    dev/scripts/plugins.sh check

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

    step "sample media (synthetic, for the tests that run the real ffmpeg and ffprobe)"
    # Regenerated when its version stamp is missing or differs from gen-media.sh's.
    dev/scripts/gen-media.sh --ensure /state/media

    step "tests (with those that need ffmpeg, ffprobe and the built plugins)"
    # The tests that need those are #[ignore]d, so a plain `cargo test` shows them as ignored
    # instead of passed. Four stay out, by name: two need a GPU (dev/hwtest runs them), one needs
    # the network, one needs the network and dev/seerr-test.
    TRUCKBED_SAMPLE_MEDIA=/state/media TRUCKBED_TEST_PLUGINS="${CARGO_TARGET_DIR:-target}/plugins/wasm32-wasip2/release" \
        cargo test --workspace --locked --tests -- --include-ignored \
        --skip vaapi_transcodes_on_the_gpu --skip nvenc_transcodes_on_the_gpu --skip wikidata_live \
        --skip seerr_live
    # On their own: an example marked `ignore` isn't meant to compile, and --include-ignored would try.
    cargo test --workspace --locked --doc

    step "codegen drift"
    dev/scripts/codegen.sh --no-install
    if ! git diff --exit-code -- openapi.json settings.schema.json packages/api-client-ts/src/schema.d.ts; then
        echo "Generated files are stale. Run dev/truckbed codegen and commit the result." >&2
        exit 1
    fi

    step "third-party license notices (the server's crates)"
    dev/scripts/notices.sh

    step "UI end-to-end (Chromium 85 smoke, Playwright axe + layout at xs/md/lg/TV)"
    dev/scripts/ui-e2e.sh
}

prune() {
    step "build output no build has used for a week"
    dev/scripts/prune-target.sh
}

case "$#:${1:-}" in
    0:)
        full_check
        prune
        if [ -n "${CI:-}" ] || [ "${E2E_RUNNER_SHAPE:-}" = 1 ]; then
            step "all checks passed, with the browser tests in a CI runner's shape"
        else
            step "all checks passed, on every CPU (before a push: dev/truckbed check push)"
        fi
        ;;
    1:docs)
        docs_check
        prune
        step "docs checks passed"
        ;;
    *) echo "usage: check.sh [docs]" >&2; exit 2 ;;
esac
