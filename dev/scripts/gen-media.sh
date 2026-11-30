#!/usr/bin/env bash
# Generate a small sample library for development and tests (dev/state/media by default).
# Synthetic test patterns only: no copyrighted content, reproducible, ~30 MB total.
#
#   movies/  H.264 1080p 23.976 with 2 audio tracks + embedded and external subtitles
#            HEVC 10-bit 4K HDR10 (PQ/BT.2020 tagged)
#            MPEG-4 Part 2 in AVI (needs transcoding everywhere)
#   tv/      a 2-episode season, H.264 720p 25 fps, standard naming
set -euo pipefail

OUT="${1:-/state/media}"
DUR="${MF_MEDIA_SECONDS:-20}"
mkdir -p "$OUT"
# libnuma inside the container prints harmless "set_mempolicy" noise from x265; drop it.
ff() { ffmpeg -hide_banner -loglevel error -y "$@" 2> >(grep -v "set_mempolicy" >&2); }

srt() { # srt <file> <lang-word>
    cat > "$1" <<EOF
1
00:00:01,000 --> 00:00:04,000
[$2] Subtitle line one.

2
00:00:05,000 --> 00:00:09,000
[$2] Subtitle line two.
EOF
}

movie() { printf '%s/movies/%s/%s' "$OUT" "$1" "$1"; }

m="$(movie "Test Pattern One (2024)")"
mkdir -p "$(dirname "$m")"
srt "$OUT/sub-en.srt" English
srt "$m.es.srt" Spanish
ff -f lavfi -i "testsrc2=size=1920x1080:rate=24000/1001:duration=$DUR" \
   -f lavfi -i "sine=frequency=440:sample_rate=48000:duration=$DUR" \
   -f lavfi -i "sine=frequency=660:sample_rate=48000:duration=$DUR" \
   -i "$OUT/sub-en.srt" \
   -map 0:v -map 1:a -map 2:a -map 3:s \
   -c:v libx264 -preset veryfast -crf 23 -pix_fmt yuv420p \
   -c:a:0 aac -b:a:0 160k -ac:a:0 2 \
   -c:a:1 ac3 -b:a:1 384k -ac:a:1 6 \
   -c:s srt \
   -metadata:s:a:0 language=eng -metadata:s:a:0 title="Stereo" \
   -metadata:s:a:1 language=ger -metadata:s:a:1 title="5.1" \
   -metadata:s:s:0 language=eng \
   "$m.mkv"
rm "$OUT/sub-en.srt"

m="$(movie "HDR Test Pattern (2023)")"
mkdir -p "$(dirname "$m")"
ff -f lavfi -i "testsrc2=size=3840x2160:rate=24000/1001:duration=$DUR" \
   -f lavfi -i "sine=frequency=330:sample_rate=48000:duration=$DUR" \
   -c:v libx265 -preset ultrafast -crf 28 -pix_fmt yuv420p10le \
   -x265-params "log-level=error:colorprim=bt2020:transfer=smpte2084:colormatrix=bt2020nc:hdr10=1:master-display=G(13250,34500)B(7500,3000)R(34000,16000)WP(15635,16450)L(10000000,50):max-cll=1000,400" \
   -color_primaries bt2020 -color_trc smpte2084 -colorspace bt2020nc \
   -c:a eac3 -b:a 640k -ac 6 -metadata:s:a:0 language=eng \
   "$m.mkv"

m="$(movie "Legacy Codec Test (2001)")"
mkdir -p "$(dirname "$m")"
ff -f lavfi -i "testsrc=size=720x480:rate=30000/1001:duration=$DUR" \
   -f lavfi -i "sine=frequency=550:sample_rate=44100:duration=$DUR" \
   -c:v mpeg4 -q:v 5 -c:a libmp3lame -b:a 128k \
   "$m.avi"

show="$OUT/tv/Test Pattern Show (2020)/Season 01"
mkdir -p "$show"
for ep in 1 2; do
    ff -f lavfi -i "smptehdbars=size=1280x720:rate=25:duration=$DUR" \
       -f lavfi -i "sine=frequency=$((300 + ep * 100)):sample_rate=48000:duration=$DUR" \
       -c:v libx264 -preset veryfast -crf 23 -pix_fmt yuv420p \
       -c:a aac -b:a 128k -metadata:s:a:0 language=eng \
       -metadata title="Episode $ep" \
       "$show/Test Pattern Show - S01E0$ep - Episode $ep.mkv"
done

echo "sample media in $OUT:"
find "$OUT" -type f | sort | sed "s|^$OUT/|  |"
