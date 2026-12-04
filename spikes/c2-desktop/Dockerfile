# C2 spike toolchain: Tauri 2 (WebKitGTK 4.1) + GStreamer (with the VA plugin) + libmpv, on top of
# the TruckBed dev image (Rust 1.100 on Debian trixie, node, ffmpeg, Mesa VAAPI). Throwaway.
#   docker build --network host -t truckbed-c2-desktop:latest spikes/c2-desktop
FROM truckbed-dev:latest

RUN apt-get update \
    && apt-get install -y --no-install-recommends \
        libwebkit2gtk-4.1-dev libgtk-3-dev libsoup-3.0-dev libjavascriptcoregtk-4.1-dev \
        libayatana-appindicator3-dev librsvg2-dev libxdo-dev libssl-dev build-essential pkg-config file \
        gstreamer1.0-plugins-base gstreamer1.0-plugins-good gstreamer1.0-plugins-bad \
        gstreamer1.0-plugins-ugly gstreamer1.0-libav gstreamer1.0-tools gstreamer1.0-pipewire \
        gstreamer1.0-pulseaudio gstreamer1.0-gl \
        libmpv-dev mpv libepoxy-dev \
        libgl1-mesa-dri libegl1 libegl-mesa0 mesa-vulkan-drivers libvulkan1 \
        libpulse0 pipewire-bin procps time fonts-dejavu fonts-noto-core \
        weston \
    && rm -rf /var/lib/apt/lists/*
