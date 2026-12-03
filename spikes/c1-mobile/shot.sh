#!/bin/sh
# Screenshot from the spike emulator into dev/state/c1/shots/<name>.png
d="$(dirname "$0")"; mkdir -p "$d/../../dev/state/c1/shots"
"$d/run" adb exec-out screencap -p > "$d/../../dev/state/c1/shots/$1.png" && echo "dev/state/c1/shots/$1.png"
