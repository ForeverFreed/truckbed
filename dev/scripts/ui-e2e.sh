#!/usr/bin/env bash
# End-to-end UI checks against a real, throwaway server :
#   1. builds and starts truckbed-server on a temp config/data/cache, serving apps/ui/dist;
#   2. creates the admin through the first-run setup API and adds the synthetic sample
#      libraries (dev/scripts/gen-media.sh), then waits for the scan;
#   3. runs the Chromium 85 smoke test (the 2022-TV floor, DESIGN.md §18.1) and the
#      Playwright suite (axe + screenshots at xs/md/lg/TV) in three phases. Two use that server:
#      the tier projects (and `logic`, the pure-logic specs) in parallel, then the `alone`
#      project (`*.alone.spec.ts`: tests that change the server for everyone) one test at a
#      time. The third, `firstrun` (`*.firstrun.spec.ts`), sets a server up through the UI: each
#      of its projects gets a throwaway server of its own that nobody has set up, on the ports
#      after the first server's. Every phase always runs; the script fails if one did, and says
#      which. A phase on the shared server also fails when a playback is left there after it, and
#      the script names each (its user, title and how it plays).
# Runs inside the dev container (dev/truckbed ui-e2e, and from dev/scripts/check.sh). Needs the UI
# built first; the server's license notices (dev/scripts/notices.sh) are added when missing.
# Screenshots land in /state/screens/e2e; each phase's failures (traces, error
# context) in /state/playwright-results, /state/playwright-results-alone and
# /state/playwright-results-firstrun, and its JSON report in /state/playwright-report-<phase>.json.
# After a failure the servers' logs are in /state/e2e-server-failed.log and
# /state/e2e-server-<firstrun project>-failed.log.
#
# With no arguments this is a full run (E2E_FULL_RUN=1, read by apps/ui/playwright.config.ts):
# every test, with a 15 s expect timeout. It has one of two shapes:
#   - the development machine's: 8 Playwright workers, every CPU. The default.
#   - a hosted CI runner's (4 cores), so ordering and load match CI: 4 workers, and on a machine
#     with more than 4 CPUs the servers (with their ffmpeg children) and Playwright run on CPUs
#     0-3 only. Taken in CI (`CI` is set) and when E2E_RUNNER_SHAPE=1, which
#     `dev/truckbed check push` sets: the check before a push.
#
# Arguments go to Playwright and narrow the run to what a change touches:
#   dev/truckbed ui-e2e tests/player.spec.ts
#   dev/truckbed ui-e2e tests/pixels.spec.ts --update-snapshots    (then review the PNGs)
# E2E_PW_ARGS does the same, for callers inside the container. A narrowed run skips the
# Chromium 85 smoke and has a 5 s expect timeout. It takes the runner's shape too when asked
# (to see one spec as CI runs it: dev/truckbed sh -c 'E2E_RUNNER_SHAPE=1 dev/scripts/ui-e2e.sh
# tests/<spec>.ts'). The arguments narrow every phase; a phase may match nothing, but a run that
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
else
    export E2E_FULL_RUN=0
fi
CONFINE=()
if [ -n "${CI:-}" ] || [ "${E2E_RUNNER_SHAPE:-}" = 1 ]; then
    export E2E_RUNNER_SHAPE=1
    if [ "$(nproc)" -gt 4 ]; then CONFINE=(taskset -c 0-3); fi
else
    export E2E_RUNNER_SHAPE=0
fi

[ -f apps/ui/dist/index.html ] || { echo "build the UI first (pnpm --filter @truckbed/ui build)" >&2; exit 1; }
# The UI build empties dist and writes only the npm packages' license notices; About links to the
# server's too, so they are written here when missing (after a UI build alone, say).
[ -f apps/ui/dist/licenses/third-party-server.html ] || dev/scripts/notices.sh
dev/scripts/gen-media.sh --ensure "$MEDIA"
# The test plugin the plugins pages install (tests/plugins.alone.spec.ts), built by dev/scripts/plugins.sh.
export E2E_PROBE_PLUGIN="${E2E_PROBE_PLUGIN:-${CARGO_TARGET_DIR:-target}/plugins/wasm32-wasip2/release/truckbed_plugin_probe.wasm}"
[ -f "$E2E_PROBE_PLUGIN" ] || dev/scripts/plugins.sh >/dev/null

cargo build -q -p truckbed-server --locked
SERVERS=()
# Starts a throwaway server that isn't set up yet, on a config, data and cache folder of its own
# under $TMP/<name>, and waits until it answers.
#   start_server <name> <port>
# TMDB off: the built-in project key would otherwise look up every synthetic title online,
# making the run slow, rate-limited and the pixel baselines dependent on TMDB's data.
# Every playback goes into the watch history, however short: the samples last 20 s, under the
# default minute (tests/history.spec.ts). Nothing else reads the history.
start_server() {
    local dir="$TMP/$1" port="$2" pid
    mkdir -p "$dir"
    # With host networking (dev/truckbed) the ports are the host's: another program that has this one
    # would answer the wait below in the server's place.
    if curl -s -o /dev/null --max-time 5 "http://127.0.0.1:$port/"; then
        echo "port $port, for the $1 server, is taken: another program answers on it (set E2E_PORT)" >&2
        return 1
    fi
    TRUCKBED__SERVER__BIND="127.0.0.1:$port" TRUCKBED__SERVER__WEB_DIR="$PWD/apps/ui/dist" \
    TRUCKBED__METADATA__TMDB_ENABLED=false TRUCKBED__PLAYBACK__HISTORY_MIN_SECONDS=0 \
        "${CONFINE[@]}" "${CARGO_TARGET_DIR:-target}/debug/truckbed-server" \
        --config-dir "$dir/config" --data-dir "$dir/data" --cache-dir "$dir/cache" >"$dir/server.log" 2>&1 &
    pid=$!
    SERVERS+=("$pid")
    for _ in $(seq 1 100); do
        if curl -sf "http://127.0.0.1:$port/health" >/dev/null; then return 0; fi
        kill -0 "$pid" 2>/dev/null || { echo "the $1 server ended before it answered on port $port:" >&2; cat "$dir/server.log" >&2; return 1; }
        sleep 0.2
    done
    echo "the $1 server didn't answer /health on port $port within 20 s:" >&2
    cat "$dir/server.log" >&2
    return 1
}
cleanup() {
    local status=$? pid log name
    for pid in "${SERVERS[@]}"; do kill "$pid" 2>/dev/null || true; done
    for pid in "${SERVERS[@]}"; do wait "$pid" 2>/dev/null || true; done
    # Keep the servers' side of a failed run (scan, decisions, errors) for diagnosis.
    if [ "$status" -ne 0 ]; then
        for log in "$TMP"/*/server.log; do
            [ -f "$log" ] || continue
            name="$(basename "$(dirname "$log")")"
            if [ "$name" = main ]; then name=e2e-server-failed.log; else name="e2e-server-$name-failed.log"; fi
            cp "$log" "/state/$name" 2>/dev/null || true
            echo "server log: dev/state/$name" >&2
        done
    fi
    rm -rf "$TMP"
}
trap cleanup EXIT

start_server main "$PORT" || exit 1

# First-run setup, then a session for the API calls below (the tests sign in through the UI;
# tests/setup.firstrun.spec.ts goes through the setup itself there).
TOKEN="$(cat "$TMP/main/config/setup-token")"
curl -sf -X POST "$BASE/api/v1/setup" -H 'content-type: application/json' \
    -d "{\"setupToken\":\"$TOKEN\",\"username\":\"$E2E_USER\",\"password\":\"$E2E_PASSWORD\",\"displayName\":\"E2E Admin\"}" >/dev/null
JAR="$TMP/cookies"
sign_in() {
    curl -sf -c "$JAR" -X POST "$BASE/api/v1/auth/login" -H 'content-type: application/json' \
        -d "{\"username\":\"$E2E_USER\",\"password\":\"$E2E_PASSWORD\"}" >/dev/null
}
sign_in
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
# On a quiet machine this takes a few seconds. The limit is for one busy with other builds, where
# the scan and the index share the processors with them.
for _ in $(seq 1 1500); do
    activity="$(api "$BASE/api/v1/libraries/activity")"
    # Scanned, and every file read by the library index (tests play and seek them).
    case "$activity" in *'"queued":[]'*'"state":"done"'*) case "$activity" in *'"running":{'*) ;; *) scanned=1; break ;; esac ;; esac
    sleep 0.2
done
[ -n "$scanned" ] || { echo "the sample libraries weren't scanned and indexed within 5 minutes: $activity" >&2; exit 1; }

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
    run=narrowed
    [ "$E2E_FULL_RUN" != 1 ] || run="full run"
    if [ "$E2E_RUNNER_SHAPE" = 1 ]; then
        echo "==> Playwright (axe + screenshots), $run, runner-shaped: 4 workers${CONFINE[*]:+, on CPUs 0-3}"
    else
        echo "==> Playwright (axe + screenshots), $run, on every CPU: 8 workers"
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
        local name="$1" status=0
        shift
        rm -f "/state/playwright-report-$name.json"
        E2E_PHASE="$name" "${CONFINE[@]}" pnpm --filter @truckbed/ui exec playwright test "$@" "${EMPTY_OK[@]}" "${ARGS[@]}" || status=$?
        [ "$status" -ne 0 ] || [ "$(matched "$name")" -gt 0 ] || echo "no test in this phase matches: ${ARGS[*]}"
        # The first-run servers are thrown away with their one test.
        [ "$name" = firstrun ] || nothing_plays "$name" || status=1
        return "$status"
    }
    # Fails when a playback is left on the shared server, and names each: every playback ends with
    # the test that started it (apps/ui/tests/test.ts), and one that doesn't can hold one of the
    # server's four conversions, which the tests after it are then refused. Test users are named
    # after their tests. A phase answers for what started since the last time this was asked.
    PLAYS_SINCE=0
    nothing_plays() {
        local playing since="$PLAYS_SINCE"
        PLAYS_SINCE="$(date +%s%3N)"
        # A new sign-in: a test may have ended the admin's other sessions.
        sign_in && playing="$(api "$BASE/api/v1/playback")" || { echo "couldn't ask the server what still plays after phase $1" >&2; return 1; }
        node -e '
            const [phase, since] = process.argv.slice(1);
            const left = JSON.parse(process.argv[3]).filter((p) => p.startedAt >= Number(since));
            if (left.length === 0) process.exit(0);
            console.error(`${left.length} playback(s) left on the server after phase ${phase} (what ends one: apps/ui/tests/test.ts):`);
            for (const p of left) {
                const title = [p.seriesTitle, p.itemTitle].filter(Boolean).join(", ");
                console.error(`  - user ${p.username}: ${title}, ${p.mode} (${p.rendition}), ${p.state}, started ${Math.round((Date.now() - p.startedAt) / 1000)} s ago`);
            }
            process.exit(1);
        ' "$1" "$since" "$playing"
    }
    # How many tests a phase matched, from its JSON report (none without one).
    matched() {
        local report="/state/playwright-report-$1.json"
        [ -f "$report" ] || { echo 0; return; }
        node -e 'const s = require(process.argv[1]).stats; console.log(s.expected + s.unexpected + s.flaky + s.skipped)' "$report"
    }
    # The servers of the firstrun projects (apps/ui/playwright.config.ts): setting a server up works
    # once, so each project has its own. The spec gets their addresses and setup tokens.
    firstrun_servers() {
        start_server firstrun "$((PORT + 1))" && start_server firstrun-xs "$((PORT + 2))" || return
        export E2E_FIRSTRUN_BASE="http://127.0.0.1:$((PORT + 1))" E2E_FIRSTRUN_XS_BASE="http://127.0.0.1:$((PORT + 2))"
        E2E_FIRSTRUN_TOKEN="$(cat "$TMP/firstrun/config/setup-token")" || return
        E2E_FIRSTRUN_XS_TOKEN="$(cat "$TMP/firstrun-xs/config/setup-token")" || return
        export E2E_FIRSTRUN_TOKEN E2E_FIRSTRUN_XS_TOKEN E2E_MEDIA="$MEDIA"
    }
    case " ${ARGS[*]} " in
        *" --project"*)
            # The caller picked the projects: one run, as asked. No other phase can match, so
            # Playwright itself fails when nothing does.
            echo "==> Playwright: the projects given"
            EMPTY_OK=()
            case "${ARGS[*]}" in *firstrun*) firstrun_servers ;; esac
            phase all
            ;;
        *)
            # The tier projects in parallel, then the tests that change the shared server, one at
            # a time, then the first run of new servers. Every phase runs even when one before it
            # fails, so one push shows every failure.
            failed=()
            echo "==> Playwright phase 1: tiers (xs, md, lg, tv, and logic)"
            phase tiers --project=xs --project=md --project=lg --project=tv --project=logic || failed+=(tiers)
            echo "==> Playwright phase 2: alone (*.alone.spec.ts, one test at a time)"
            phase alone --project=alone || failed+=(alone)
            echo "==> Playwright phase 3: firstrun (*.firstrun.spec.ts, servers nobody has set up)"
            { firstrun_servers && phase firstrun --project=firstrun --project=firstrun-xs --workers=1; } || failed+=(firstrun)
            if [ "${#failed[@]}" -gt 0 ]; then
                echo "failed phase(s): ${failed[*]} (by a test, or by a playback left on the server: the end of each says)" >&2
                exit 1
            fi
            if [ "$E2E_FULL_RUN" != 1 ] && [ "$(($(matched tiers) + $(matched alone) + $(matched firstrun)))" -eq 0 ]; then
                echo "no test matches: ${ARGS[*]}" >&2
                exit 1
            fi
            ;;
    esac
fi