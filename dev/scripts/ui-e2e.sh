#!/usr/bin/env bash
# End-to-end UI checks against a real, throwaway server :
#   1. builds and starts truckbed-server on a temp config/data/cache, serving apps/ui/dist;
#   2. creates the admin through the first-run setup API and adds the synthetic sample
#      libraries (dev/scripts/gen-media.sh), then waits for the scan;
#   3. runs the Chromium 85 smoke test (the 2022-TV floor, DESIGN.md §18.1) and the
#      Playwright suite (axe + screenshots at xs/md/lg/TV) in two phases against the same
#      server: the tier projects (and `logic`, the pure-logic specs) in parallel, then the
#      `alone` project (`*.alone.spec.ts`: tests that change the server for everyone) one test
#      at a time. Both phases always run; the script fails if either did, and says which.
# Runs inside the dev container (dev/truckbed ui-e2e, and from dev/scripts/check.sh). Needs the UI
# built first; the server's license notices (dev/scripts/notices.sh) are added when missing.
# Screenshots land in /state/screens/e2e; each phase's failures (traces, error
# context) in /state/playwright-results and /state/playwright-results-alone, and its JSON
# report in /state/playwright-report-<phase>.json.
#
# With no arguments this is a full run, shaped like a hosted CI runner (4 cores) wherever it
# runs, so ordering and load match CI: Playwright uses 4 workers and a 15 s expect timeout
# (E2E_FULL_RUN=1, read by apps/ui/playwright.config.ts), and on a machine with more than 4 CPUs
# the server (with its ffmpeg children) and Playwright run on CPUs 0-3 only.
#
# Arguments go to Playwright and narrow the run to what a change touches:
#   dev/truckbed ui-e2e tests/player.spec.ts
#   dev/truckbed ui-e2e tests/pixels.spec.ts --update-snapshots    (then review the PNGs)
# E2E_PW_ARGS does the same, for callers inside the container. A narrowed run skips the
# Chromium 85 smoke and keeps the development machine's shape: 8 workers, a 5 s expect timeout,
# every CPU. The arguments narrow both phases; one phase may match nothing, but a run that
# matches no test at all fails (a mistyped path doesn't pass). With --project, the run is one
# Playwright invocation with the projects given.
set -euo pipefail
cd "$(dirname "$0")/../.."

PORT="${E2E_PORT:-8431}"
BASE="http://127.0.0.1:$PORT"
MEDIA="${TRUCKBED_SAMPLE_MEDIA:-/state/media}"
TMP="$(mktemp -d /state/e2e.XXXXXX)"
export E2E_BASE="$BASE" E2E_USER=admin E2E_PASSWORD="e2e-$(head -c 12 /dev/urandom | od -An -tx1 | tr -d ' \n')"

if [ "$#" -eq 0 ] && [ -z "${E2E_PW_ARGS:-}" ]; then
    export E2E_FULL_RUN=1
    CONFINE=()
    if [ "$(nproc)" -gt 4 ]; then CONFINE=(taskset -c 0-3); fi
else
    export E2E_FULL_RUN=0
    CONFINE=()
fi

[ -f apps/ui/dist/index.html ] || { echo "build the UI first (pnpm --filter @truckbed/ui build)" >&2; exit 1; }
# The UI build empties dist and writes only the npm packages' license notices; About links to the
# server's too, so they are written here when missing (after a quick check, say).
[ -f apps/ui/dist/licenses/third-party-server.html ] || dev/scripts/notices.sh
dev/scripts/gen-media.sh --ensure "$MEDIA"
# The test plugin the plugins pages install (tests/plugins.alone.spec.ts), built by dev/scripts/plugins.sh.
export E2E_PROBE_PLUGIN="${E2E_PROBE_PLUGIN:-${CARGO_TARGET_DIR:-target}/plugins/wasm32-wasip2/release/truckbed_plugin_probe.wasm}"
[ -f "$E2E_PROBE_PLUGIN" ] || dev/scripts/plugins.sh >/dev/null

cargo build -q -p truckbed-server --locked
# TMDB off: the built-in project key would otherwise look up every synthetic title online,
# making the run slow, rate-limited and the pixel baselines dependent on TMDB's data.
# Every playback goes into the watch history, however short: the samples last 20 s, under the
# default minute (tests/history.spec.ts). Nothing else reads the history.
TRUCKBED__SERVER__BIND="127.0.0.1:$PORT" TRUCKBED__SERVER__WEB_DIR="$PWD/apps/ui/dist" \
TRUCKBED__METADATA__TMDB_ENABLED=false TRUCKBED__PLAYBACK__HISTORY_MIN_SECONDS=0 \
    "${CONFINE[@]}" "${CARGO_TARGET_DIR:-target}/debug/truckbed-server" \
    --config-dir "$TMP/config" --data-dir "$TMP/data" --cache-dir "$TMP/cache" >"$TMP/server.log" 2>&1 &
SERVER=$!
cleanup() {
    local status=$?
    kill "$SERVER" 2>/dev/null || true
    wait "$SERVER" 2>/dev/null || true
    # Keep the server's side of a failed run (scan, decisions, errors) for diagnosis.
    if [ "$status" -ne 0 ]; then
        cp "$TMP/server.log" /state/e2e-server-failed.log 2>/dev/null || true
        echo "server log: dev/state/e2e-server-failed.log" >&2
    fi
    rm -rf "$TMP"
}
trap cleanup EXIT

healthy=
for _ in $(seq 1 100); do
    if curl -sf "$BASE/health" >/dev/null; then healthy=1; break; fi
    kill -0 "$SERVER" 2>/dev/null || { cat "$TMP/server.log" >&2; exit 1; }
    sleep 0.2
done
[ -n "$healthy" ] || { echo "the server didn't answer /health within 20 s" >&2; cat "$TMP/server.log" >&2; exit 1; }

# First-run setup, then a session for the API calls below (the tests sign in through the UI).
TOKEN="$(cat "$TMP/config/setup-token")"
curl -sf -X POST "$BASE/api/v1/setup" -H 'content-type: application/json' \
    -d "{\"setupToken\":\"$TOKEN\",\"username\":\"$E2E_USER\",\"password\":\"$E2E_PASSWORD\",\"displayName\":\"E2E Admin\"}" >/dev/null
JAR="$TMP/cookies"
curl -sf -c "$JAR" -X POST "$BASE/api/v1/auth/login" -H 'content-type: application/json' \
    -d "{\"username\":\"$E2E_USER\",\"password\":\"$E2E_PASSWORD\"}" >/dev/null
api() { curl -sf -b "$JAR" -H 'content-type: application/json' "$@"; }
api -X POST "$BASE/api/v1/libraries" -d "{\"name\":\"Movies\",\"kind\":\"movies\",\"paths\":[\"$MEDIA/movies\"]}" >/dev/null
api -X POST "$BASE/api/v1/libraries" -d "{\"name\":\"Shows\",\"kind\":\"shows\",\"paths\":[\"$MEDIA/tv\"]}" >/dev/null
api -X POST "$BASE/api/v1/libraries" -d "{\"name\":\"Catalog\",\"kind\":\"movies\",\"paths\":[\"$MEDIA/many\"]}" >/dev/null
# One viewer per tier for the browse tests (tests/browse.spec.ts): they change remembered
# preferences, which must not leak into other tiers' runs.
for tier in xs md lg tv; do
    api -X POST "$BASE/api/v1/users" -d "{\"username\":\"viewer-$tier\",\"password\":\"$E2E_PASSWORD\"}" >/dev/null
done
scanned=
for _ in $(seq 1 300); do
    activity="$(api "$BASE/api/v1/libraries/activity")"
    # Scanned, and every file read by the library index (tests play and seek them).
    case "$activity" in *'"queued":[]'*'"state":"done"'*) case "$activity" in *'"running":{'*) ;; *) scanned=1; break ;; esac ;; esac
    sleep 0.2
done
[ -n "$scanned" ] || { echo "the sample libraries weren't scanned and indexed within 60 s: $activity" >&2; exit 1; }

mkdir -p /state/screens/e2e
echo "==> Chromium 85 smoke"
if [ -n "${E2E_SKIP_C85:-}" ]; then
    echo "skipped: E2E_SKIP_C85 is set"
elif [ "$E2E_FULL_RUN" != 1 ]; then
    echo "skipped: the run is narrowed to: ${E2E_PW_ARGS:-} $*"
elif [ "$(uname -m)" = x86_64 ]; then
    # Chromium only published x86_64 Linux snapshots of M85.
    CHROME85="$(dev/scripts/chromium85.sh)" node apps/ui/tests/chromium85.cjs
else
    echo "skipped: no Chromium 85 build for $(uname -m)"
fi
if [ -z "${E2E_SKIP_PLAYWRIGHT:-}" ]; then
    if [ "$E2E_FULL_RUN" = 1 ]; then
        echo "==> Playwright (axe + screenshots), runner-shaped: 4 workers${CONFINE[*]:+, on CPUs 0-3}"
    else
        echo "==> Playwright (axe + screenshots), narrowed"
    fi
    # Playwright's own Chromium, cached in the container's HOME (/state/home).
    pnpm --filter @truckbed/ui exec playwright install chromium >/dev/null
    # shellcheck disable=SC2206
    ARGS=(${E2E_PW_ARGS:-} "$@")
    # A narrowed run may match nothing in one phase; it must match something in one of them.
    EMPTY_OK=()
    [ "$E2E_FULL_RUN" = 1 ] || EMPTY_OK=(--pass-with-no-tests)
    # One phase: its projects, the run's arguments, its own results and JSON report
    # (apps/ui/playwright.config.ts reads E2E_PHASE).
    phase() {
        local name="$1"
        shift
        rm -f "/state/playwright-report-$name.json"
        E2E_PHASE="$name" "${CONFINE[@]}" pnpm --filter @truckbed/ui exec playwright test "$@" "${EMPTY_OK[@]}" "${ARGS[@]}" || return
        [ "$(matched "$name")" -gt 0 ] || echo "no test in this phase matches: ${ARGS[*]}"
    }
    # How many tests a phase matched, from its JSON report (none without one).
    matched() {
        local report="/state/playwright-report-$1.json"
        [ -f "$report" ] || { echo 0; return; }
        node -e 'const s = require(process.argv[1]).stats; console.log(s.expected + s.unexpected + s.flaky + s.skipped)' "$report"
    }
    case " ${ARGS[*]} " in
        *" --project"*)
            # The caller picked the projects: one run, as asked. No other phase can match, so
            # Playwright itself fails when nothing does.
            echo "==> Playwright: the projects given"
            EMPTY_OK=()
            phase all
            ;;
        *)
            # The tier projects in parallel, then the tests that change the shared server, one at
            # a time. Both phases run even when the first fails, so one push shows every failure.
            failed=()
            echo "==> Playwright phase 1: tiers (xs, md, lg, tv, and logic)"
            phase tiers --project=xs --project=md --project=lg --project=tv --project=logic || failed+=(tiers)
            echo "==> Playwright phase 2: alone (*.alone.spec.ts, one test at a time)"
            phase alone --project=alone || failed+=(alone)
            if [ "${#failed[@]}" -gt 0 ]; then
                echo "Playwright failed in phase(s): ${failed[*]}" >&2
                exit 1
            fi
            if [ "$E2E_FULL_RUN" != 1 ] && [ "$(($(matched tiers) + $(matched alone)))" -eq 0 ]; then
                echo "no test matches: ${ARGS[*]}" >&2
                exit 1
            fi
            ;;
    esac
fi