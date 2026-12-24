#!/usr/bin/env bash
# Generate a small sample library for development and tests (dev/state/media by default).
# Synthetic test patterns only: no copyrighted content, reproducible, ~30 MB total.
# Runs in the dev container (dev/truckbed gen-media, check.sh image), with the dev image's ffmpeg.
#
#   movies/  H.264 1080p 23.976 with 2 audio tracks + embedded and external subtitles
#            HEVC 10-bit 4K HDR10 (PQ/BT.2020, white at 203 nits)
#            MPEG-4 Part 2 in AVI (needs transcoding everywhere)
#   tv/      a 2-episode season, H.264 720p 25 fps, standard naming
#   many/    260 one-second movies sharing one file (hard links): a library big enough to
#            scroll, page and virtualize in UI tests; a movie.nfo gives each a release date
#            and genres (none for the Garden titles), so it can be grouped by genre
#   conversion/  clips of a few seconds for the conversion tests, in no library:
#            av1.mkv (10-bit) and hevc.mkv, which are repackaged into HLS as they are
#            utf16le.srt and utf16be.srt, subtitles as Windows editors write them
#            image-subs.mkv, a 960x400 film (its bars cropped) with PGS tracks: a 960x540
#            canvas with captions at the bottom, the same at the top, and a 720x576 canvas
#            from-zero.mkv, late-start.ts and far-start.ts, the same clip with its first
#            timestamp at 0, 1.4 s and 100 s, as in files from discs and broadcasts
#            long-sound.mkv, 11.8 s of the same with 14 s of sound
#            all-intra.mkv, 12 s in which every frame is a keyframe, as cameras record
#
# A stamp file (.version) in the output folder records which sample set the folder holds, and is
# written last. `gen-media.sh --ensure [dir]` generates only when the stamp is missing or differs
# from MEDIA_VERSION, which is bumped whenever the samples change. check.sh, ui-e2e.sh and
# dev/hwtest use it.
set -euo pipefail

MEDIA_VERSION=2

ENSURE=
if [ "${1:-}" = --ensure ]; then
    ENSURE=1
    shift
fi
OUT="${1:-/state/media}"
if [ -n "$ENSURE" ] && [ "$(cat "$OUT/.version" 2>/dev/null || true)" = "$MEDIA_VERSION" ]; then
    exit 0
fi
# An interrupted run must not look current.
rm -f "$OUT/.version"
DUR="${TRUCKBED_DEV_MEDIA_SECONDS:-20}"
mkdir -p "$OUT"
# libnuma inside the container prints harmless "set_mempolicy" noise from x265; drop it.
ff() { ffmpeg -hide_banner -loglevel error -y "$@" 2> >(grep -v "set_mempolicy" >&2); }
# Every H.264 clip. Scene-cut detection is off: where it puts a keyframe depends on how many
# threads the encoder gets, and tests count on a keyframe every 250 frames and nowhere else.
X264=(-c:v libx264 -preset veryfast -pix_fmt yuv420p -sc_threshold 0)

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
   "${X264[@]}" -crf 23 \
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
# Real HDR levels, not an SDR picture with HDR tags: the pattern is converted to PQ with its
# white at 203 nits (the reference white of BT.2408), so tone-mapping it gives the pattern back.
ff -f lavfi -i "testsrc2=size=3840x2160:rate=24000/1001:duration=$DUR" \
   -f lavfi -i "sine=frequency=330:sample_rate=48000:duration=$DUR" \
   -vf "format=gbrpf32le,zscale=tin=iec61966-2-1:pin=bt709:rin=full:t=smpte2084:p=bt2020:m=bt2020nc:r=tv:npl=203" \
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

# Subtitle formats: styled ASS and image-based PGS embedded, plus an external .ass. Plain
# background so tests can see burned-in subtitles.
m="$(movie "Subtitle Test (2022)")"
mkdir -p "$(dirname "$m")"
cat > "$OUT/subs.ass" <<EOF
[Script Info]
ScriptType: v4.00+
PlayResX: 1280
PlayResY: 720

[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Default,DejaVu Sans,64,&H00FFFFFF,&H00FFFFFF,&H00000000,&H00000000,1,0,0,0,100,100,0,0,3,8,0,2,40,40,60,1

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
EOF
# Short captions every 2 s, so a seek anywhere lands near one.
for ((s = 1; s + 2 <= DUR; s += 2)); do
    printf 'Dialogue: 0,0:%02d:%02d.00,0:%02d:%02d.80,Default,,0,0,0,,STYLED ASS SUBTITLE\n' \
        $((s / 60)) $((s % 60)) $(((s + 1) / 60)) $(((s + 1) % 60)) >> "$OUT/subs.ass"
done
python3 "$(dirname "$0")/make-pgs.py" "$OUT/subs.sup" 1280 720 "$DUR"
# -copyts: ffmpeg otherwise shifts the .sup input to start at 0 (its first caption is at 1 s).
ff -copyts -f lavfi -i "color=c=0x203040:size=1280x720:rate=25:duration=$DUR" \
   -f lavfi -i "sine=frequency=770:sample_rate=48000:duration=$DUR" \
   -i "$OUT/subs.ass" -i "$OUT/subs.sup" \
   -map 0:v -map 1:a -map 2:s -map 3:s \
   "${X264[@]}" -crf 23 -c:a aac -b:a 128k \
   -c:s:0 ass -c:s:1 copy \
   -metadata:s:a:0 language=eng \
   -metadata:s:s:0 language=eng -metadata:s:s:0 title="Styled" \
   -metadata:s:s:1 language=eng -metadata:s:s:1 title="PGS" \
   "$m.mkv"
first_pgs="$(ffprobe -v error -select_streams s:1 -show_entries packet=pts_time -read_intervals '%+#1' -of csv=p=0 "$m.mkv")"
if [[ "${first_pgs%%.*}" != "1" ]]; then
    echo "gen-media: PGS track starts at $first_pgs s, expected 1 s" >&2
    exit 1
fi
sed 's/STYLED ASS SUBTITLE/SOUS-TITRE EXTERNE/' "$OUT/subs.ass" > "$m.fr.ass"
rm "$OUT/subs.ass" "$OUT/subs.sup"

show="$OUT/tv/Test Pattern Show (2020)/Season 01"
mkdir -p "$show"
for ep in 1 2; do
    ff -f lavfi -i "smptehdbars=size=1280x720:rate=25:duration=$DUR" \
       -f lavfi -i "sine=frequency=$((300 + ep * 100)):sample_rate=48000:duration=$DUR" \
       "${X264[@]}" -crf 23 \
       -c:a aac -b:a 128k -metadata:s:a:0 language=eng \
       -metadata title="Episode $ep" \
       "$show/Test Pattern Show - S01E0$ep - Episode $ep.mkv"
done

# 260 titles: 26 words x 10 nouns, years 1980-2005. One 1 s clip, hard-linked (copied where
# the file system can't link), so the folder costs one file's space. Genres go by the noun:
# the Voyage titles spell Sci-Fi in small letters (grouping ignores case). The release date is
# in the folder's year. The Garden titles have no .nfo: no genre, only the folder's year.
seed="$OUT/many-seed.mkv"
ff -f lavfi -i "testsrc2=size=640x360:rate=25:duration=1" -f lavfi -i "sine=duration=1" \
   "${X264[@]}" -crf 30 -c:a aac -b:a 64k "$seed"
rm -rf "$OUT/many"
n=0
for adj in Amber Azure Bronze Cedar Coral Crimson Dusk Ember Frost Golden Hollow Ivory Jade \
           Lunar Maple Misty Onyx Pale Quiet Rust Silver Solar Tidal Umber Velvet Winter; do
    for noun in Archive Atlas Canyon Harbor Meridian Orchard River Signal Voyage Garden; do
        year=$((1980 + n % 26))
        title="$adj $noun ($year)"
        mkdir -p "$OUT/many/$title"
        ln "$seed" "$OUT/many/$title/$title.mkv" 2>/dev/null || cp "$seed" "$OUT/many/$title/$title.mkv"
        case "$noun" in
            Archive) genres=(Documentary) ;;
            Atlas | River) genres=(Adventure Drama) ;;
            Canyon) genres=(Western) ;;
            Harbor | Orchard) genres=(Drama Romance) ;;
            Meridian | Signal) genres=(Sci-Fi Thriller) ;;
            Voyage) genres=(sci-fi) ;;
            Garden) genres=() ;;
        esac
        if [ "${#genres[@]}" -gt 0 ]; then
            {
                printf '<movie>\n  <premiered>%d-%02d-%02d</premiered>\n' "$year" $((n % 12 + 1)) $((n % 28 + 1))
                printf '  <genre>%s</genre>\n' "${genres[@]}"
                printf '</movie>\n'
            } > "$OUT/many/$title/movie.nfo"
        fi
        n=$((n + 1))
    done
done
rm "$seed"

# Clips for the conversion tests, a keyframe every 2 s. Their length is fixed: the tests count
# segments.
clips="$OUT/conversion"
mkdir -p "$clips"
pattern="testsrc2=size=640x360:rate=25"
ff -f lavfi -i "$pattern:duration=6" -f lavfi -i "sine=duration=6" \
   -c:v libsvtav1 -preset 12 -crf 40 -g 50 -svtav1-params "scd=0" -pix_fmt yuv420p10le \
   -c:a aac -b:a 96k "$clips/av1.mkv" 2> >(grep -v "^Svt\[" >&2)
ff -f lavfi -i "$pattern:duration=6" -f lavfi -i "sine=duration=6" \
   -c:v libx265 -preset ultrafast -crf 30 -pix_fmt yuv420p \
   -x265-params "log-level=error:keyint=50:min-keyint=50:scenecut=0:open-gop=0" \
   -c:a aac -b:a 96k "$clips/hevc.mkv"
# UTF-16 with a byte-order mark.
{
    printf '\xff\xfe'
    printf '1\r\n00:00:01,000 --> 00:00:04,000\r\nПривет, 你好\r\n' | iconv -f UTF-8 -t UTF-16LE
} > "$clips/utf16le.srt"
{
    printf '\xfe\xff'
    printf '1\r\n00:00:01,000 --> 00:00:04,000\r\nΚαλημέρα\r\n' | iconv -f UTF-8 -t UTF-16BE
} > "$clips/utf16be.srt"
python3 "$(dirname "$0")/make-pgs.py" "$clips/bottom.sup" 960 540 6
python3 "$(dirname "$0")/make-pgs.py" "$clips/sd.sup" 720 576 6
# The caption box of the first moved from line 441 to line 30 of its canvas.
python3 - "$clips/bottom.sup" "$clips/top.sup" <<'EOF'
import struct
import sys

data = open(sys.argv[1], "rb").read()
at = [struct.pack(">HH", 240, line) for line in (441, 30)]
if at[0] not in data:
    sys.exit("gen-media: the caption box isn't at 240,441")
open(sys.argv[2], "wb").write(data.replace(*at))
EOF
ff -copyts -f lavfi -i "color=c=0x203040:size=960x400:rate=25:duration=6" \
   -i "$clips/bottom.sup" -i "$clips/top.sup" -i "$clips/sd.sup" \
   -map 0:v -map 1:s -map 2:s -map 3:s "${X264[@]}" -crf 23 -g 50 -c:s copy "$clips/image-subs.mkv"
rm "$clips/bottom.sup" "$clips/top.sup" "$clips/sd.sup"
# 480p, so there is a lower quality to switch to, and brighter from second to second, so a
# picture tells its time. The sound ends first: its padding would make the file longer than 12 s.
ff -f lavfi -i "testsrc2=size=854x480:rate=25:duration=12,eq=brightness=t/15-0.4:eval=frame" \
   -f lavfi -i "sine=sample_rate=48000:duration=11.9" \
   "${X264[@]}" -crf 28 -g 50 -c:a aac -b:a 96k "$clips/from-zero.mkv"
# The same video, ended just before 12 s, with 14 s of sound.
ff -t 11.8 -i "$clips/from-zero.mkv" -f lavfi -i "sine=sample_rate=48000:duration=14" \
   -map 0:v -map 1:a -c:v copy -c:a aac -b:a 96k "$clips/long-sound.mkv"
ff -f lavfi -i "testsrc2=size=854x480:rate=24000/1001:duration=12" \
   -f lavfi -i "sine=sample_rate=48000:duration=11.9" \
   "${X264[@]}" -crf 30 -g 1 -c:a aac -b:a 96k "$clips/all-intra.mkv"
# MPEG-TS starts at 1.4 s where the muxer isn't told otherwise.
ff -i "$clips/from-zero.mkv" -c copy "$clips/late-start.ts"
ff -i "$clips/from-zero.mkv" -c copy -output_ts_offset 100 "$clips/far-start.ts"

echo "sample media in $OUT:"
find "$OUT" -type f -not -path "$OUT/many/*" | sort | sed "s|^$OUT/|  |"
echo "  many/: $n one-second titles"
echo "$MEDIA_VERSION" >"$OUT/.version"
