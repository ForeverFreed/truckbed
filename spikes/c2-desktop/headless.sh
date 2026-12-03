#!/usr/bin/env bash
# Runs a command under a headless Weston inside the spike container (run.sh with C2_HEADLESS=1):
# the shell gets a private Wayland socket in the container's /run/c2, nothing reaches the host
# desktop. Weston's GL renderer uses the render node, so linux-dmabuf works as on a real desktop.
#   headless.sh <cmd...>
set -euo pipefail
export XDG_RUNTIME_DIR=/run/c2 WAYLAND_DISPLAY=c2-headless GDK_BACKEND=wayland
# Belt and braces: never talk to an X server either.
unset DISPLAY
weston --backend=headless --renderer="${C2_WESTON_RENDERER:-gl}" --socket="$WAYLAND_DISPLAY" \
    --width=1920 --height=1080 --idle-time=0 --no-config >/tmp/weston.log 2>&1 &
wpid=$!
for _ in $(seq 1 100); do [ -S "$XDG_RUNTIME_DIR/$WAYLAND_DISPLAY" ] && break; sleep 0.1; done
if [ ! -S "$XDG_RUNTIME_DIR/$WAYLAND_DISPLAY" ]; then
    echo "[c2] headless weston did not start:" >&2
    cat /tmp/weston.log >&2
    exit 1
fi
echo "[c2] headless weston on $XDG_RUNTIME_DIR/$WAYLAND_DISPLAY (pid $wpid)"
trap 'kill $wpid 2>/dev/null || true' EXIT
"$@"
