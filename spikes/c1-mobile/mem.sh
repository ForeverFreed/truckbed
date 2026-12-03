#!/bin/sh
# PSS of the shell app and its WebView renderer (run with only one shell app alive).
d="$(dirname "$0")"
"$d/run" adb shell "echo app \$(dumpsys meminfo $1 | grep 'TOTAL PSS' | awk '{print \$3}') KB; for p in \$(pgrep -f sandboxed_process); do echo renderer \$(dumpsys meminfo \$p | grep 'TOTAL PSS' | awk '{print \$3}') KB; done"
