#!/usr/bin/env bash
# C2 spike runner (host side; everything runs in containers as your uid, nothing installed on the host).
#   spikes/c2-desktop/run.sh image           build truckbed-c2-desktop:latest (Tauri/WebKitGTK/GStreamer/libmpv)
#   spikes/c2-desktop/run.sh gen-media       synthetic codec clips -> dev/state/c2/media
#   spikes/c2-desktop/run.sh server          throwaway server on 127.0.0.1:8422 (own data dir, seeded admin)
#   spikes/c2-desktop/run.sh server-stop
#   spikes/c2-desktop/run.sh build [--release]  build the shell (target in dev/state/c2/target)
#   spikes/c2-desktop/run.sh shell [env...]  run the shell on your Wayland desktop, e.g.
#        C2_PLAYER=mpv-embed C2_HARNESS=/src/spikes/c2-desktop/plans/matrix.json spikes/c2-desktop/run.sh shell
#   spikes/c2-desktop/run.sh exec <cmd...>   one-off command in the spike image (GPU + Wayland + audio)
#   C2_HEADLESS=1 before shell/exec: a headless Weston inside the container instead of your desktop
#        (no host Wayland socket mounted, no window anywhere); C2_PRINT=1 prints the docker command
# Needs the UI and server built first: dev/truckbed ui && dev/truckbed cargo build -p truckbed-server
set -euo pipefail
SPIKE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO="$(cd "$SPIKE/../.." && pwd)"
STATE="$REPO/dev/state"
C2="$STATE/c2"
IMAGE=truckbed-c2-desktop:latest
PORT=8422
mkdir -p "$C2/shots" "$C2/server" "$C2/target"
RUNTIME="${XDG_RUNTIME_DIR:-/run/user/$(id -u)}"
WL="${WAYLAND_DISPLAY:-wayland-1}"
RENDER=/dev/dri/renderD128

base=(--rm --init --user "$(id -u):$(id -g)" -v "$REPO:/src" -v "$STATE:/state" -e HOME=/state/home -w /src)
gpu=(--device "$RENDER" --group-add "$(stat -c %g "$RENDER")")
# Desktop session pieces the owner approved for spike containers: Wayland, PipeWire/Pulse, render node.
desktop=(
    --network host --shm-size 1g
    --tmpfs "/run/c2:mode=0700,uid=$(id -u),gid=$(id -g)"
    -v "$RUNTIME/$WL:/run/c2/$WL"
    -v "$RUNTIME/pipewire-0:/run/c2/pipewire-0"
    -v "$RUNTIME/pulse/native:/run/c2/pulse/native"
    -e XDG_RUNTIME_DIR=/run/c2 -e WAYLAND_DISPLAY="$WL" -e GDK_BACKEND=wayland
    -e PULSE_SERVER=unix:/run/c2/pulse/native -e NO_AT_BRIDGE=1
    -e CARGO_TARGET_DIR=/state/c2/target
)
wrap=()
if [ "${C2_HEADLESS:-0}" = 1 ]; then
    # Same session minus the display: no host Wayland socket, headless.sh starts a private Weston.
    desktop=(
        --network host --shm-size 1g
        --tmpfs "/run/c2:mode=0700,uid=$(id -u),gid=$(id -g)"
        -v "$RUNTIME/pipewire-0:/run/c2/pipewire-0"
        -v "$RUNTIME/pulse/native:/run/c2/pulse/native"
        -e XDG_RUNTIME_DIR=/run/c2 -e C2_HEADLESS=1
        -e PULSE_SERVER=unix:/run/c2/pulse/native -e NO_AT_BRIDGE=1
        -e CARGO_TARGET_DIR=/state/c2/target
    )
    wrap=(bash /src/spikes/c2-desktop/headless.sh)
fi
dockerrun() {
    if [ "${C2_PRINT:-0}" = 1 ]; then printf '%q ' docker run "$@"; echo; exit 0; fi
    exec docker run "$@"
}

case "${1:-}" in
image) exec docker build --network host -t "$IMAGE" "$SPIKE" ;;
gen-media) exec docker run "${base[@]}" "$IMAGE" bash spikes/c2-desktop/gen-media.sh /state/c2/media ;;
server)
    docker rm -f truckbed-c2-server >/dev/null 2>&1 || true
    docker run -d --name truckbed-c2-server "${base[@]}" "${gpu[@]}" -p "127.0.0.1:$PORT:$PORT" \
        -e TRUCKBED__SERVER__BIND="0.0.0.0:$PORT" -e TRUCKBED__SERVER__WEB_DIR=/src/apps/ui/dist \
        -e TRUCKBED__METADATA__TMDB_ENABLED=false \
        truckbed-dev:latest /state/target/debug/truckbed-server \
        --config-dir /state/c2/server/config --data-dir /state/c2/server/data --cache-dir /state/c2/server/cache >/dev/null
    BASE="http://127.0.0.1:$PORT"
    for _ in $(seq 1 100); do curl -sf "$BASE/health" >/dev/null && break; sleep 0.2; done
    curl -sf "$BASE/health" >/dev/null || { docker logs truckbed-c2-server; exit 1; }
    if [ ! -f "$C2/admin.env" ]; then
        PASS="c2-$(head -c 12 /dev/urandom | od -An -tx1 | tr -d ' \n')"
        TOKEN="$(cat "$C2/server/config/setup-token")"
        curl -sf -X POST "$BASE/api/v1/setup" -H 'content-type: application/json' \
            -d "{\"setupToken\":\"$TOKEN\",\"username\":\"admin\",\"password\":\"$PASS\",\"displayName\":\"C2 Admin\"}" >/dev/null
        printf 'C2_USER=admin\nC2_PASSWORD=%s\n' "$PASS" >"$C2/admin.env"
        . "$C2/admin.env"
        JAR="$C2/cookies"
        curl -sf -c "$JAR" -X POST "$BASE/api/v1/auth/login" -H 'content-type: application/json' \
            -d "{\"username\":\"admin\",\"password\":\"$PASS\"}" >/dev/null
        api() { curl -sf -b "$JAR" -H 'content-type: application/json' "$@"; }
        api -X POST "$BASE/api/v1/libraries" -d '{"name":"Movies","kind":"movies","paths":["/state/media/movies"]}' >/dev/null
        api -X POST "$BASE/api/v1/libraries" -d '{"name":"Codecs","kind":"movies","paths":["/state/c2/media"]}' >/dev/null
        api -X POST "$BASE/api/v1/libraries" -d '{"name":"Shows","kind":"shows","paths":["/state/media/tv"]}' >/dev/null
    fi
    echo "server up on $BASE (admin credentials in dev/state/c2/admin.env)"
    ;;
server-stop) docker rm -f truckbed-c2-server ;;
build)
    shift
    exec docker run "${base[@]}" -e CARGO_TARGET_DIR=/state/c2/target -w /src/spikes/c2-desktop/shell "$IMAGE" cargo build "$@"
    ;;
shell)
    shift
    profile=debug
    [ "${C2_RELEASE:-0}" = 1 ] && profile=release
    envs=()
    for v in C2_PLAYER C2_HWDEC C2_HARNESS C2_SHIM C2_MPV_OPTS GST_DEBUG WEBKIT_DISABLE_DMABUF_RENDERER WEBKIT_DISABLE_COMPOSITING_MODE LIBVA_DRIVER_NAME GST_PLUGIN_FEATURE_RANK; do
        [ -n "${!v:-}" ] && envs+=(-e "$v=${!v}")
    done
    [ -f "$C2/admin.env" ] && envs+=(--env-file "$C2/admin.env")
    [ "${C2_PRINT:-0}" = 1 ] || docker rm -f truckbed-c2-shell >/dev/null 2>&1 || true
    dockerrun --name truckbed-c2-shell "${base[@]}" "${gpu[@]}" "${desktop[@]}" "${envs[@]}" \
        -e C2_SERVER="${C2_SERVER:-http://127.0.0.1:$PORT}" -e C2_SHOTS=/state/c2/shots \
        "$IMAGE" "${wrap[@]}" "/state/c2/target/$profile/truckbed-c2-shell" "$@"
    ;;
exec)
    shift
    dockerrun "${base[@]}" "${gpu[@]}" "${desktop[@]}" "$IMAGE" "${wrap[@]}" "$@"
    ;;
*) sed -n '2,14p' "$0"; exit 2 ;;
esac
