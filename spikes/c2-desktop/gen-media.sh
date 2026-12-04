#!/usr/bin/env bash
# Synthetic codec-matrix clips for the C2 spike (never real media, never committed).
# Runs inside truckbed-dev (ffmpeg): spikes/c2-desktop/run.sh gen-media
set -euo pipefail
OUT="${1:-/state/c2/media}"
DUR="${C2_SECONDS:-30}"
mkdir -p "$OUT"
ff() { ffmpeg -hide_banner -loglevel error -y "$@" 2> >(grep -v set_mempolicy >&2); }

# A moving test pattern (frame drops and stutter are visible) + a tone per channel layout.
src() { # src <WxH>
    echo -f lavfi -i "testsrc2=size=$1:rate=24000/1001:duration=$DUR"
}
aud() { # aud <layout>
    echo -f lavfi -i "sine=frequency=440:sample_rate=48000:duration=$DUR,aformat=channel_layouts=$1"
}
clip() { # clip <title> <ext> <args...>
    local title="$1" ext="$2"; shift 2
    local d="$OUT/$title"
    mkdir -p "$d"
    [ -f "$d/$title.$ext" ] && { echo "have $title"; return; }
    echo "make $title"
    ff "$@" "$d/$title.$ext"
}
hdr10="colorprim=bt2020:transfer=smpte2084:colormatrix=bt2020nc:hdr10=1:master-display=G(13250,34500)B(7500,3000)R(34000,16000)WP(15635,16450)L(10000000,50):max-cll=1000,400"

# shellcheck disable=SC2046
clip "C2 H264 AAC51 (2030)" mp4 $(src 1920x1080) $(aud 5.1) -c:v libx264 -preset veryfast -crf 23 -pix_fmt yuv420p -c:a aac -b:a 384k
clip "C2 H264 4K (2030)" mp4 $(src 3840x2160) $(aud stereo) -c:v libx264 -preset veryfast -crf 26 -pix_fmt yuv420p -c:a aac -b:a 160k
clip "C2 HEVC8 AC3 (2030)" mp4 $(src 1920x1080) $(aud 5.1) -c:v libx265 -preset ultrafast -crf 26 -pix_fmt yuv420p -tag:v hvc1 -x265-params log-level=error -c:a ac3 -b:a 448k
clip "C2 HEVC10 EAC3 (2030)" mp4 $(src 1920x1080) $(aud 5.1) -c:v libx265 -preset ultrafast -crf 26 -pix_fmt yuv420p10le -tag:v hvc1 -x265-params log-level=error -c:a eac3 -b:a 640k
clip "C2 AV1 Opus51 (2030)" mkv $(src 1920x1080) $(aud 5.1) -c:v libsvtav1 -preset 10 -crf 35 -pix_fmt yuv420p10le -c:a libopus -b:a 256k -mapping_family 1
clip "C2 VP9 Opus (2030)" webm $(src 1920x1080) $(aud stereo) -c:v libvpx-vp9 -deadline realtime -cpu-used 8 -row-mt 1 -b:v 4M -pix_fmt yuv420p -c:a libopus -b:a 128k
clip "C2 AV1 HDR10 4K (2030)" mkv $(src 3840x2160) $(aud stereo) -c:v libsvtav1 -preset 12 -crf 40 -pix_fmt yuv420p10le -svtav1-params "enable-hdr=1:color-primaries=9:transfer-characteristics=16:matrix-coefficients=9:mastering-display=G(0.17,0.797)B(0.131,0.046)R(0.708,0.292)WP(0.3127,0.329)L(1000,0.005):content-light=1000,400" -color_primaries bt2020 -color_trc smpte2084 -colorspace bt2020nc -c:a aac
clip "C2 HEVC HDR10 1080p (2030)" mp4 $(src 1920x1080) $(aud stereo) -c:v libx265 -preset ultrafast -crf 26 -pix_fmt yuv420p10le -tag:v hvc1 -x265-params "log-level=error:$hdr10" -color_primaries bt2020 -color_trc smpte2084 -colorspace bt2020nc -c:a aac
clip "C2 FLAC71 (2030)" mkv $(src 1920x1080) $(aud 7.1) -c:v libx264 -preset veryfast -crf 23 -pix_fmt yuv420p -c:a flac
clip "C2 AAC71 (2030)" mp4 $(src 1920x1080) $(aud 7.1) -c:v libx264 -preset veryfast -crf 23 -pix_fmt yuv420p -c:a aac -b:a 512k
clip "C2 TrueHD71 (2030)" mkv $(src 1920x1080) $(aud 7.1) -c:v libx264 -preset veryfast -crf 23 -pix_fmt yuv420p -c:a truehd -strict -2
clip "C2 DTS51 (2030)" mkv $(src 1920x1080) $(aud 5.1) -c:v libx264 -preset veryfast -crf 23 -pix_fmt yuv420p -c:a dca -strict -2 -b:a 1509k
ls -la "$OUT"/*/
