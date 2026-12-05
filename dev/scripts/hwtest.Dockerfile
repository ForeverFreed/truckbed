# Where dev/hwtest runs the GPU tests on the machine with the card: the release image's base,
# ffmpeg and VAAPI drivers (docker/Dockerfile), without TruckBed. The test program is mounted in.
FROM debian:trixie-slim
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates ffmpeg \
        mesa-va-drivers vainfo \
    && if [ "$(dpkg --print-architecture)" = amd64 ]; then \
        apt-get install -y --no-install-recommends intel-media-va-driver; fi \
    && rm -rf /var/lib/apt/lists/*
