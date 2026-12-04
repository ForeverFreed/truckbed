#!/bin/sh
# Builds the Capacitor shell APK. Run through `spikes/c1-mobile/run capacitor`.
set -e
[ -f /state/c1/spike.keystore ] || keytool -genkeypair -keystore /state/c1/spike.keystore -alias spike \
    -storepass spikespike -keypass spikespike -keyalg RSA -validity 3650 -dname CN=truckbed-c1-spike >/dev/null
cd "$(dirname "$0")"
pnpm install --ignore-workspace >/dev/null
npx cap sync android
cd android && ./gradlew --no-daemon -q assembleRelease "$@"
find app/build/outputs/apk -name '*.apk' -exec ls -l {} \;
