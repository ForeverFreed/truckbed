#!/bin/sh
# Cold start to UI interactive: force-stop, launch, then the time from the launch intent
# (ActivityTaskManager START) to shell.js's "ui-interactive" mark (login form or home links).
d="$(dirname "$0")"; pkg="$1"; act="$2"; n="${3:-3}"
for i in $(seq 1 "$n"); do
    "$d/run" adb shell "am force-stop $pkg; logcat -c"
    sleep 2
    "$d/run" adb shell "am start -W -n $pkg/$act" | grep -E "TotalTime" | tr '\n' ' '
    sleep 12
    "$d/run" adb shell "logcat -d -v epoch" | awk '/ActivityTaskManager: START/ && !s {s=$1} /ui-interactive/ {u=$1} END {printf "start->ui-interactive: %.0f ms\n", (u-s)*1000}'
done
