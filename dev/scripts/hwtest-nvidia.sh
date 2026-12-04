#!/bin/sh
# Runs the NVENC tests on this machine's NVIDIA card. dev/hwtest copies this script next to
# what it needs (ffmpeg-tests, hwtest.Dockerfile, media/) and starts it, here or over ssh.
#
# The machine may be busy with other things, so the container is kept to itself: no network,
# a read-only root, no capabilities, the folder mounted read-only, low CPU priority and a
# memory cap. It writes only to a tmpfs and is removed when the tests end.
set -eu
dir="$(cd "$(dirname "$0")" && pwd)"

echo '== image'
docker build --network host -q -t truckbed-hwtest - < "$dir/hwtest.Dockerfile"

run() {
    docker run --rm --gpus all -e NVIDIA_DRIVER_CAPABILITIES=compute,video,utility \
        --network none --read-only --tmpfs /tmp --cap-drop ALL --security-opt no-new-privileges \
        --cpu-shares 128 --memory 3g --user "$(id -u):$(id -g)" \
        -v "$dir:/hwtest:ro" -e TRUCKBED_SAMPLE_MEDIA=/hwtest/media -e TRUCKBED_NVENC=1 \
        "$@"
}

echo '== card'
run truckbed-hwtest nvidia-smi \
    --query-gpu=name,driver_version,memory.used,memory.total,encoder.stats.sessionCount \
    --format=csv
echo '== tests'
run --name truckbed-hwtest truckbed-hwtest /hwtest/ffmpeg-tests \
    --include-ignored --nocapture nvenc abr_switching failing_gpu
