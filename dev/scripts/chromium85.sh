#!/usr/bin/env bash
# Fetches the Chromium 85 build the UI smoke test runs in (Samsung Tizen 6.5, 2022 TVs, is
# Chromium M85: the oldest engine TruckBed supports; see DESIGN.md §18.1). Unpacked into
# /state/chromium85 (dev/state on the host), checksum-pinned, fetched once.
#   dev/truckbed dev/scripts/chromium85.sh   -> prints the path to the chrome binary
set -euo pipefail

REV=782797 # 85.0.4183.0
SHA256=390be82d423fb23830aaf87260cf88afdde975448ca8f587572b052838bc0ba6
DIR=/state/chromium85
BIN="$DIR/chrome-linux/chrome"

if [[ ! -x "$BIN" ]]; then
    mkdir -p "$DIR"
    zip="$DIR/chrome-linux.zip"
    if [[ ! -f "$zip" ]] || ! echo "$SHA256  $zip" | sha256sum -c --status; then
        echo "chromium85: downloading snapshot r$REV" >&2
        curl -fsSL -o "$zip.part" \
            "https://commondatastorage.googleapis.com/chromium-browser-snapshots/Linux_x64/$REV/chrome-linux.zip"
        mv "$zip.part" "$zip"
    fi
    echo "$SHA256  $zip" | sha256sum -c --status || { echo "chromium85: checksum mismatch" >&2; exit 1; }
    rm -rf "$DIR/chrome-linux"
    unzip -q "$zip" -d "$DIR"
fi
echo "$BIN"
