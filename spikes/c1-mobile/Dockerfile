# Throwaway toolchain for the C1 mobile spike (docs/decisions.md): the TruckBed dev image
# (Rust, node, pnpm) plus a JDK, the Android SDK/NDK, the emulator and an x86_64 system image.
# Built with `spikes/c1-mobile/run image` (host networking: apt over the default bridge stalls).
FROM truckbed-dev:latest

RUN apt-get update \
    && apt-get install -y --no-install-recommends openjdk-21-jdk-headless \
        libpulse0 libxkbfile1 libgl1 libegl1 libxcb-cursor0 libxkbcommon-x11-0 libnss3 \
        libxcomposite1 libxdamage1 libxrandr2 libxtst6 libxi6 libdbus-1-3 file \
    && rm -rf /var/lib/apt/lists/*

ENV ANDROID_HOME=/opt/android-sdk \
    ANDROID_SDK_ROOT=/opt/android-sdk \
    JAVA_HOME=/usr/lib/jvm/java-21-openjdk-amd64
ARG CMDLINE=commandlinetools-linux-13114758_latest.zip
RUN mkdir -p $ANDROID_HOME/cmdline-tools \
    && curl -fsSL -o /tmp/c.zip https://dl.google.com/android/repository/$CMDLINE \
    && unzip -q /tmp/c.zip -d $ANDROID_HOME/cmdline-tools && mv $ANDROID_HOME/cmdline-tools/cmdline-tools $ANDROID_HOME/cmdline-tools/latest \
    && rm /tmp/c.zip \
    && yes | $ANDROID_HOME/cmdline-tools/latest/bin/sdkmanager --licenses >/dev/null \
    && $ANDROID_HOME/cmdline-tools/latest/bin/sdkmanager --install \
        "platform-tools" "platforms;android-35" "platforms;android-36" "build-tools;35.0.0" \
        "ndk;27.2.12479018" "emulator" "system-images;android-35;google_apis;x86_64" >/dev/null \
    # Gradle may fetch more SDK parts as the host uid.
    && chmod -R a+rwX $ANDROID_HOME

# Rust for Tauri's Android target (only x86_64 for the emulator in this spike).
RUN rustup target add x86_64-linux-android aarch64-linux-android

ENV NDK_HOME=/opt/android-sdk/ndk/27.2.12479018 \
    PATH=/opt/android-sdk/cmdline-tools/latest/bin:/opt/android-sdk/platform-tools:/opt/android-sdk/emulator:$PATH \
    GRADLE_USER_HOME=/state/c1/gradle \
    ANDROID_USER_HOME=/state/c1/android-user \
    ANDROID_AVD_HOME=/state/c1/android-user/avd
