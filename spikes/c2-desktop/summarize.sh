#!/usr/bin/env bash
# One line per clip from a harness log: spikes/c2-desktop/run.sh exec bash spikes/c2-desktop/summarize.sh /state/c2/matrix-web.log
set -euo pipefail
grep -o 'RESULT {.*' "$1" | sed 's/^RESULT //' | jq -r '
  [ .title + (if .force then " [forced]" else "" end),
    (.sessions // [] | join(" -> ")),
    ("start=" + (.start // "-" | tostring | .[0:40]) + " " + ((.startupMs // 0) | tostring) + "ms"),
    ("h=" + ((.height // 0) | tostring)),
    ("rate=" + ((.rate // 0) | tostring)),
    ("drop=" + ((.dropped // "-") | tostring) + "/" + ((.decoded // "-") | tostring)),
    ("cpu=" + ((.res.cpuPct // "-") | tostring) + "% pss=" + ((.res.pssMb // "-") | tostring) + "MB gpuBusy=" + ((.res.gpuBusy // "-") | tostring)),
    ("webproc=" + ((.res.byProcess.WebKitWebProces // {}) | tostring) + " shell=" + ((.res.byProcess["truckbed-c2-shel"] // {}) | tostring)),
    ("seek=" + ((.seek // {}) | tostring) + " back=" + ((.seekBack // {}) | tostring)),
    ("audioOut=" + ((.audioOut // []) | tostring)),
    ("extra=" + ((.extra // {}) | tostring)),
    ("abr=" + ((.abr // []) | map(.which + ":" + (.before|tostring) + "->" + (.after|tostring) + (if .err then "!" + .err else "" end)) | join(","))),
    ("sub=" + ((.cues // []) | tostring)),
    ("err=" + ((.errorAfter // .error // "") | tostring | .[0:120])),
    ("diag=" + ((.diag // []) | map(.[0:140]) | join(" | ")))
  ] | join("  ")'
