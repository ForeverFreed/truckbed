#!/bin/sh
# Builds the Tauri shell APK (x86_64 for the emulator). Run through `spikes/c1-mobile/run tauri`.
set -e
export CARGO_TARGET_DIR=/state/c1/cargo-target
[ -f /state/c1/spike.keystore ] || keytool -genkeypair -keystore /state/c1/spike.keystore -alias spike \
    -storepass spikespike -keypass spikespike -keyalg RSA -validity 3650 -dname CN=truckbed-c1-spike >/dev/null
cd "$(dirname "$0")"
pnpm install --ignore-workspace >/dev/null
pnpm tauri android build --apk --target ${TARGET:-x86_64} --ci "$@"
find src-tauri/gen/android/app/build/outputs/apk -name '*.apk' -exec ls -l {} \;
