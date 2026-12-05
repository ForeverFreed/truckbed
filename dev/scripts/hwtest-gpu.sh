#!/bin/sh
# Runs the GPU tests on this machine's card, in a container with the release image's ffmpeg
# and drivers. dev/hwtest copies this script next to what it needs (ffmpeg-tests,
# hwtest.Dockerfile, media/) and starts it, here or over ssh.
#   hwtest-gpu.sh nvenc                  NVIDIA (needs the NVIDIA Container Toolkit)
#   hwtest-gpu.sh vaapi [render node]    AMD/Intel (default /dev/dri/renderD128)
#
# The machine may be busy with other things, so the container is kept to itself: no network,
# a read-only root, no capabilities, the folder mounted read-only, low CPU priority and a
# memory cap. It writes only to a tmpfs and is removed when the tests end.
set -eu
dir="$(cd "$(dirname "$0")" && pwd)"
backend="${1:-}"

# "$@" becomes the docker options that hand over the card; `tests` the test-name filters.
case "$backend" in
    nvenc)
        set -- --gpus all -e NVIDIA_DRIVER_CAPABILITIES=compute,video,utility -e TRUCKBED_NVENC=1
        tests="nvenc abr_switching failing_gpu"
        ;;
    vaapi)
        node="${2:-/dev/dri/renderD128}"
        [ -e "$node" ] || { echo "no such device: $node" >&2; exit 1; }
        set -- --device "$node" --group-add "$(stat -c %g "$node")" -e TRUCKBED_VAAPI_DEVICE="$node"
        tests="vaapi abr_switching failing_gpu"
        ;;
    *) echo "usage: hwtest-gpu.sh nvenc | vaapi [render node]" >&2; exit 2 ;;
esac

echo '== image'
docker build --network host -q -t truckbed-hwtest - < "$dir/hwtest.Dockerfile"

run() {
    docker run --rm \
        --network none --read-only --tmpfs /tmp --cap-drop ALL --security-opt no-new-privileges \
        --cpu-shares 128 --memory 3g --user "$(id -u):$(id -g)" \
        -v "$dir:/hwtest:ro" -e TRUCKBED_SAMPLE_MEDIA=/hwtest/media \
        "$@"
}

echo '== card'
if [ "$backend" = nvenc ]; then
    run "$@" truckbed-hwtest nvidia-smi \
        --query-gpu=name,driver_version,memory.used,memory.total,encoder.stats.sessionCount \
        --format=csv
else
    # Not finding a driver for the card is the answer this step exists for, so it fails here.
    run "$@" truckbed-hwtest vainfo --display drm --device "$node" 2>&1 | grep -E 'Driver version|VAEntrypoint(VLD|EncSlice)'
fi
echo '== tests'
# shellcheck disable=SC2086
run "$@" --name truckbed-hwtest truckbed-hwtest /hwtest/ffmpeg-tests --include-ignored --nocapture $tests
