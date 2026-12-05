#!/bin/sh
# Builds the Android shell. Runs in the Android toolchain container: dev/android build [task...]
# (Gradle tasks, default assembleDebug). The APK lands in android/app/build/outputs/apk/.
set -eu
cd "$(dirname "$0")"
pnpm install --frozen-lockfile >/dev/null
# Copies www/ into the Android project and writes its capacitor.*.gradle files.
pnpm exec cap sync android
cd android
[ "$#" -gt 0 ] || set -- assembleDebug
./gradlew --no-daemon --console=plain "$@"
find app/build/outputs -name '*.apk' -exec ls -l {} \;
