#!/usr/bin/env bash
# End-to-end UI checks against a real, throwaway server :
#   1. builds and starts truckbed-server on a temp config/data/cache, serving apps/ui/dist;
#   2. creates the admin through the first-run setup API and adds the synthetic sample
#      libraries (dev/scripts/gen-media.sh), then waits for the scan;
#   3. runs the Chromium 85 smoke test (the 2022-TV floor, DESIGN.md §18.1) and the
#      Playwright suite (axe + screenshots at xs/md/lg/TV).
# Runs inside the dev container (dev/truckbed ui-e2e, and from dev/scripts/check.sh). Needs the UI
# built first. Screenshots land in /state/screens/e2e.
#
# Arguments go to Playwright and narrow the run to what a change touches:
#   dev/truckbed ui-e2e tests/player.spec.ts
#   dev/truckbed ui-e2e tests/pixels.spec.ts --update-snapshots    (then review the PNGs)
# A narrowed run skips the Chromium 85 smoke.
set -euo pipefail
cd "$(dirname "$0")/../.."

PORT="${E2E_PORT:-8431}"
BASE="http://127.0.0.1:$PORT"
MEDIA="${TRUCKBED_SAMPLE_MEDIA:-/state/media}"
TMP="$(mktemp -d /state/e2e.XXXXXX)"
export E2E_BASE="$BASE" E2E_USER=admin E2E_PASSWORD="e2e-$(head -c 12 /dev/urandom | od -An -tx1 | tr -d ' \n')"

[ -f apps/ui/dist/index.html ] || { echo "build the UI first (pnpm --filter @truckbed/ui build)" >&2; exit 1; }
[ -f "$MEDIA/many/Amber Archive (1980)/movie.nfo" ] || dev/scripts/gen-media.sh "$MEDIA"
# The test plugin the plugins pages install (tests/plugins.spec.ts), built by dev/scripts/plugins.sh.
export E2E_PROBE_PLUGIN="${E2E_PROBE_PLUGIN:-/state/plugin-target/wasm32-wasip2/release/truckbed_plugin_probe.wasm}"
[ -f "$E2E_PROBE_PLUGIN" ] || dev/scripts/plugins.sh >/dev/null

cargo build -q -p truckbed-server --locked
# TMDB off: the built-in project key would otherwise look up every synthetic title online,
# making the run slow, rate-limited and the pixel baselines dependent on TMDB's data.
# Every playback goes into the watch history, however short: the samples last 20 s, under the
# default minute (tests/history.spec.ts). Nothing else reads the history.
TRUCKBED__SERVER__BIND="127.0.0.1:$PORT" TRUCKBED__SERVER__WEB_DIR="$PWD/apps/ui/dist" \
TRUCKBED__METADATA__TMDB_ENABLED=false TRUCKBED__PLAYBACK__HISTORY_MIN_SECONDS=0 \
    "${CARGO_TARGET_DIR:-target}/debug/truckbed-server" \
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
elif [ "$#" -gt 0 ]; then
    echo "skipped: the run is narrowed to: $*"
elif [ "$(uname -m)" = x86_64 ]; then
    # Chromium only published x86_64 Linux snapshots of M85.
    CHROME85="$(dev/scripts/chromium85.sh)" node apps/ui/tests/chromium85.cjs
else
    echo "skipped: no Chromium 85 build for $(uname -m)"
fi
if [ -z "${E2E_SKIP_PLAYWRIGHT:-}" ]; then
    echo "==> Playwright (axe + screenshots)"
    # Playwright's own Chromium, cached in the container's HOME (/state/home).
    pnpm --filter @truckbed/ui exec playwright install chromium >/dev/null
    # E2E_PW_ARGS does the same as the arguments, for callers inside the container.
    # shellcheck disable=SC2086
    pnpm --filter @truckbed/ui exec playwright test ${E2E_PW_ARGS:-} "$@"
fi