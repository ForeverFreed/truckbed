# Toolchain for the Android shell (apps/capacitor): the TruckBed dev image (Node, pnpm) plus a JDK
# and the Android SDK. dev/android builds and runs it; nothing is installed on the host.
#
# Two targets:
#   build      what a build needs (the default for `dev/android image`)
#   emulator   build + the emulator and one x86_64 system image, for running the shell headless
FROM truckbed-dev:latest AS build

RUN apt-get update \
    && apt-get install -y --no-install-recommends openjdk-21-jdk-headless \
    && rm -rf /var/lib/apt/lists/*

ENV ANDROID_HOME=/opt/android-sdk \
    ANDROID_SDK_ROOT=/opt/android-sdk \
    JAVA_HOME=/usr/lib/jvm/java-21-openjdk-amd64

# The command-line tools, pinned by checksum. The platform and build tools are the ones
# apps/capacitor/android/variables.gradle and its Android Gradle plugin ask for; sdkmanager
# has no way to pin platform-tools, so that one is whatever is current when the image is built.
ARG CMDLINE_TOOLS=13114758
ARG CMDLINE_TOOLS_SHA256=7ec965280a073311c339e571cd5de778b9975026cfcbe79f2b1cdcb1e15317ee
RUN mkdir -p $ANDROID_HOME/cmdline-tools \
    && curl -4 -fsSL -o /tmp/cmdline.zip \
        "https://dl.google.com/android/repository/commandlinetools-linux-${CMDLINE_TOOLS}_latest.zip" \
    && echo "${CMDLINE_TOOLS_SHA256}  /tmp/cmdline.zip" | sha256sum -c - \
    && unzip -q /tmp/cmdline.zip -d $ANDROID_HOME/cmdline-tools \
    && mv $ANDROID_HOME/cmdline-tools/cmdline-tools $ANDROID_HOME/cmdline-tools/latest \
    && rm /tmp/cmdline.zip
ENV PATH=/opt/android-sdk/cmdline-tools/latest/bin:/opt/android-sdk/platform-tools:/opt/android-sdk/emulator:$PATH

ARG ANDROID_PLATFORM=37.0
ARG ANDROID_BUILD_TOOLS=36.0.0
RUN yes | sdkmanager --licenses >/dev/null \
    && sdkmanager --install "platform-tools" "platforms;android-${ANDROID_PLATFORM}" \
        "build-tools;${ANDROID_BUILD_TOOLS}" >/dev/null \
    # The container runs as the host uid, and Gradle may fetch an SDK part this list misses.
    && chmod -R a+rwX $ANDROID_HOME

# Gradle's caches and the emulator's devices live in dev/state, like every other cache.
ENV GRADLE_USER_HOME=/state/android/gradle \
    ANDROID_USER_HOME=/state/android/android-user \
    ANDROID_AVD_HOME=/state/android/android-user/avd

FROM build AS emulator

# What the headless emulator links against.
RUN apt-get update \
    && apt-get install -y --no-install-recommends libpulse0 libxkbfile1 libgl1 libegl1 \
        libxcb-cursor0 libxkbcommon-x11-0 libxi6 libdbus-1-3 \
    && rm -rf /var/lib/apt/lists/*

ARG ANDROID_SYSTEM_IMAGE="system-images;android-35;google_apis;x86_64"
ENV ANDROID_SYSTEM_IMAGE=$ANDROID_SYSTEM_IMAGE
RUN sdkmanager --install "emulator" "$ANDROID_SYSTEM_IMAGE" >/dev/null \
    && chmod -R a+rwX $ANDROID_HOME
