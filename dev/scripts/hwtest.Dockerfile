# Where dev/hwtest runs the GPU tests on a machine with an NVIDIA card: the release image's base
# and ffmpeg (docker/Dockerfile), without TruckBed. The test program is mounted in.
FROM debian:trixie-slim
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates ffmpeg \
    && rm -rf /var/lib/apt/lists/*
