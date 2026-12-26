//! Building ffmpeg command lines for HLS jobs.

use std::path::Path;

use truckbed_library::probe::INPUT_PROTOCOLS;

use crate::decision::{AudioPlan, Burn, Decision, VideoPlan};

/// File name of a text subtitle prepared for burn-in, in the job's working directory.
pub const BURN_ASS: &str = "burn.ass";
/// Folder (in the job's working directory) of fonts extracted for [`BURN_ASS`].
pub const BURN_FONTS: &str = "fonts";

/// A subtitle drawn into the picture, as the filter graph sees it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Overlay<'a> {
    /// An image subtitle stream, by filter-graph label (`[0:3]`).
    Image { label: &'a str, offset_ms: i64 },
    /// A text subtitle prepared as [`BURN_ASS`] in the working directory, rendered with
    /// libass. Frames after an input seek start at zero, but the subtitle file's times don't.
    /// A positive offset makes subtitles appear later.
    Text { start_secs: f64, offset_ms: i64 },
}

/// The picture a subtitle is drawn on: its size at that point of the graph, and the source's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    pub source_width: u32,
    pub source_height: u32,
}

/// Draws the image subtitles `subs` on `[base]`, up to the end of the overlay filter.
///
/// Their canvas is the disc's or the broadcast's whole frame, while the video often has its
/// black bars cropped. So the canvas is scaled to the picture's width and keeps its shape,
/// and what doesn't fit in height is taken out between its two parts: the upper one is
/// aligned with the top of the picture and the rest with the bottom, so captions stay inside
/// it wherever they were. The parts meet a third down the canvas, where captions rarely are.
fn draw_canvas(subs: &str, picture: Picture) -> String {
    const OVERLAY: &str = "eof_action=pass:repeatlast=0";
    let Picture {
        width,
        height,
        source_width,
        source_height,
    } = picture;
    if width == 0 || height == 0 {
        return format!("[base]{subs}overlay=(W-w)/2:H-h:{OVERLAY}");
    }
    let own_shape = format!("{width}*ih/iw");
    let scaled = if source_width > 720 {
        // A DVD's or DVB canvas under a larger picture: its pixels aren't square, and it
        // covers a 16:9 or a 4:3 frame.
        let frame = if source_width * 2 >= source_height * 3 {
            "9/16"
        } else {
            "3/4"
        };
        format!("if(gt(iw,720),{own_shape},{width}*{frame})")
    } else {
        own_shape
    };
    let upper = format!("2*trunc(max(ih/3,ih-{height})/2)");
    format!(
        "{subs}scale=w={width}:h='{scaled}',split[sub0][sub1];\
         [sub0]crop=iw:'{upper}':0:0[upper];\
         [sub1]crop=iw:'ih-{upper}':0:'{upper}'[lower];\
         [base][upper]overlay=0:0:{OVERLAY}[drawn];\
         [drawn][lower]overlay=0:H-h:{OVERLAY}"
    )
}

/// Builds `[video] → pre → subtitle → post → [vout]` for CPU frames, which are `picture` when
/// the subtitle is drawn. That is after tone-mapping, so subtitles keep their brightness.
pub fn burn_graph(
    video: &str,
    pre: &str,
    overlay: Option<Overlay<'_>>,
    post: &str,
    picture: Picture,
) -> String {
    let chain = |parts: &[&str]| {
        parts
            .iter()
            .filter(|p| !p.is_empty())
            .copied()
            .collect::<Vec<_>>()
            .join(",")
    };
    match overlay {
        None => format!("{video}{}[vout]", chain(&[pre, post])),
        Some(Overlay::Image { label, offset_ms }) => {
            let shift = if offset_ms == 0 {
                String::new()
            } else {
                format!(
                    "{label}setpts=PTS{:+.3}/TB[shifted];",
                    offset_ms as f64 / 1000.0
                )
            };
            let subs = if offset_ms == 0 { label } else { "[shifted]" };
            let pre = if pre.is_empty() { "null" } else { pre };
            let drawn = draw_canvas(subs, picture);
            format!("{shift}{video}{pre}[base];{}[vout]", chain(&[&drawn, post]))
        }
        Some(Overlay::Text {
            start_secs,
            offset_ms,
        }) => {
            let render = format!("subtitles={BURN_ASS}:fontsdir={BURN_FONTS}");
            let shift = start_secs - offset_ms as f64 / 1000.0;
            let render = if shift != 0.0 {
                format!(
                    "setpts=PTS{shift:+.3}/TB,{render},setpts=PTS{:+.3}/TB",
                    -shift
                )
            } else {
                render
            };
            format!("{video}{}[vout]", chain(&[pre, &render, post]))
        }
    }
}

/// What the video encoder is asked to produce.
#[derive(Debug, Clone, PartialEq)]
pub struct EncodeTarget {
    pub width: u32,
    pub height: u32,
    pub bitrate: u64,
    pub tonemap: bool,
    /// Keyframe every this many seconds, exactly on segment boundaries (unless `keyframes`
    /// says to follow the source).
    pub segment_secs: f64,
    /// Where keyframes (and so segment boundaries) go.
    pub keyframes: Keyframes,
    /// How many segments the job has to write, with [`Keyframes::Fixed`]: the last one runs
    /// to the end, however long that is.
    pub segments: usize,
    /// That last segment is longer than the others, so nothing but a forced keyframe may cut it.
    pub long_end: bool,
    pub source_width: u32,
    pub source_height: u32,
    /// Source codec (ffprobe name) and bit depth: decides GPU or CPU decoding.
    pub source_codec: String,
    pub source_bit_depth: u32,
    pub frame_rate: Option<f64>,
}

/// Where an encoder puts keyframes, which is where segments are cut.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Keyframes {
    /// Every `segment_secs`: equal segments (sessions whose best rendition is re-encoded, or
    /// copied from a file with a keyframe every few frames).
    Fixed,
    /// On the source's keyframes: segments line up with a stream-copied rendition of the
    /// same file, so players can switch between them (ABR on top of a remux).
    Source,
}

/// Ticks per second of copied video that is cut at set times. ffmpeg's hls muxer counts them
/// from the timestamp of the first packet, whichever stream it is of, in that stream's ticks. It
/// goes over to the video's first timestamp only if that is the lower number, so sound that comes
/// first needs more ticks per second than the video, or the first segment is one frame long.
/// These are fewer than any sound's, and a whole number per millisecond.
const GROUPED_COPY_TIMESCALE: u32 = 6_000;

impl EncodeTarget {
    /// The picture a subtitle is drawn on: the output's size where frames were scaled before
    /// that (`scaled`), else the source's.
    pub fn picture(&self, scaled: bool) -> Picture {
        let (width, height) = if scaled {
            (self.width, self.height)
        } else {
            (self.source_width, self.source_height)
        };
        Picture {
            width,
            height,
            source_width: self.source_width,
            source_height: self.source_height,
        }
    }

    /// `-force_key_frames` value.
    pub fn force_key_frames(&self) -> String {
        match self.keyframes {
            Keyframes::Fixed => format!(
                "expr:gte(t,n_forced*{})*lt(n_forced,{})",
                self.segment_secs, self.segments
            ),
            Keyframes::Source => "source".into(),
        }
    }

    /// GOP length cap in frames: one segment (two where the last one is longer than that), or,
    /// following the source, whose GOPs can be long, far enough out that only the forced
    /// keyframes count.
    pub fn gop_frames(&self) -> u64 {
        let secs = match self.keyframes {
            Keyframes::Fixed if self.long_end => self.segment_secs * 2.0,
            Keyframes::Fixed => self.segment_secs,
            Keyframes::Source => 600.0,
        };
        (self.frame_rate.unwrap_or(25.0) * secs).round().max(1.0) as u64
    }
}

/// What does the encoding: the processor or the graphics card. Each kind has its own cap on
/// videos converted at once ([`crate::slots`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EncoderKind {
    Cpu,
    Gpu,
}

impl EncoderKind {
    /// Every kind, in the order slot counts are kept.
    pub const ALL: [Self; 2] = [Self::Cpu, Self::Gpu];

    pub(crate) fn index(self) -> usize {
        match self {
            Self::Cpu => 0,
            Self::Gpu => 1,
        }
    }
}

impl std::fmt::Display for EncoderKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Cpu => "processor",
            Self::Gpu => "graphics card",
        })
    }
}

/// A video encoding backend: software, VAAPI, NVENC, ... Each decides how frames are decoded,
/// filtered (scale, tone-map, subtitle overlay) and encoded.
pub trait VideoEncoder: Send + Sync + std::fmt::Debug {
    /// Short name for logs and the API (`software`, `vaapi`, `nvenc`).
    fn name(&self) -> &'static str;
    /// Whether the processor or the graphics card encodes.
    fn kind(&self) -> EncoderKind;
    /// Arguments placed before `-i` (hardware device and decoding setup).
    fn input_args(&self, target: &EncodeTarget) -> Vec<String>;
    /// A `-filter_complex` graph from `video` (a label like `[0:0]`), with an optional
    /// burned-in subtitle, to `[vout]`.
    fn filter_graph(
        &self,
        video: &str,
        overlay: Option<Overlay<'_>>,
        target: &EncodeTarget,
    ) -> String;
    /// Encoder arguments (`-c:v ...`).
    fn encoder_args(&self, target: &EncodeTarget) -> Vec<String>;
    /// Environment variables its ffmpeg jobs need, on top of the server's own.
    fn env(&self) -> Vec<(String, String)> {
        Vec::new()
    }
    /// This backend decoding on the CPU instead, if it would decode this source on the GPU.
    /// A card can refuse a file in a codec it otherwise decodes (4:2:2 video, odd sizes), so
    /// a job that fails before producing anything is tried this way before the encoding
    /// leaves the GPU too.
    fn cpu_decode_fallback(
        &self,
        _source_codec: &str,
        _source_bit_depth: u32,
    ) -> Option<std::sync::Arc<dyn VideoEncoder>> {
        None
    }
}

/// libx264: the reference backend, available everywhere.
#[derive(Debug, Clone)]
pub struct Software {
    /// x264 preset: `ultrafast` … `veryslow`.
    pub preset: String,
}

/// HDR (PQ/HLG) to SDR BT.709 with the Hable curve, in software.
pub const SOFTWARE_TONEMAP: &str = "zscale=t=linear:npl=100,format=gbrpf32le,zscale=p=bt709,\
     tonemap=tonemap=hable:desat=0,zscale=t=bt709:m=bt709:r=tv";

impl VideoEncoder for Software {
    fn name(&self) -> &'static str {
        "software"
    }

    fn kind(&self) -> EncoderKind {
        EncoderKind::Cpu
    }

    fn input_args(&self, _: &EncodeTarget) -> Vec<String> {
        Vec::new()
    }

    fn filter_graph(&self, video: &str, overlay: Option<Overlay<'_>>, t: &EncodeTarget) -> String {
        let pre = if t.tonemap {
            format!("{SOFTWARE_TONEMAP},format=yuv420p")
        } else {
            String::new()
        };
        let mut post = Vec::new();
        if (t.width, t.height) != (t.source_width, t.source_height) {
            post.push(format!("scale={}:{}:flags=bicubic", t.width, t.height));
        }
        post.push("format=yuv420p".into());
        burn_graph(video, &pre, overlay, &post.join(","), t.picture(false))
    }

    fn encoder_args(&self, t: &EncodeTarget) -> Vec<String> {
        let rate = t.bitrate.max(100_000);
        strings(&[
            "-c:v",
            "libx264",
            "-preset",
            &self.preset,
            "-profile:v",
            "high",
            "-crf",
            "22",
            "-maxrate",
            &rate.to_string(),
            "-bufsize",
            &(rate * 2).to_string(),
            "-g",
            "9999",
            "-sc_threshold",
            "0",
            "-force_key_frames",
            &t.force_key_frames(),
        ])
    }
}

fn strings(args: &[&str]) -> Vec<String> {
    args.iter().map(|s| (*s).to_owned()).collect()
}

/// How far every job's media timestamps run ahead of the playlist time they cover: every
/// rendition, and every restarted job, carries the source's timestamps plus this. It is larger
/// than any encoder's start delay (frame reordering, audio priming), so the muxer never shifts a
/// stream that would start below zero, and all renditions of a ladder agree on every timestamp.
/// Players tolerate the constant offset: they map the first segment's time to its playlist time.
pub const MEDIA_TIME_OFFSET_MS: i64 = 10_000;

fn secs(ms: i64) -> String {
    format!("{}.{:03}", ms / 1000, ms % 1000)
}

/// One ffmpeg run producing segments `start_index..` of a rendition.
#[derive(Debug, Clone)]
pub struct JobSpec<'a> {
    pub input: &'a Path,
    pub decision: &'a Decision,
    pub encoder: &'a dyn VideoEncoder,
    pub job_id: u32,
    pub start_index: usize,
    /// Segments from there to the end of the plan.
    pub segments: usize,
    /// The plan's last segment is longer than the others.
    pub long_end: bool,
    pub start_ms: i64,
    /// How far before the start to begin reading. Re-encoded video: everything before the
    /// start is decoded and dropped. Copied: it goes into segments of its own.
    pub preroll_ms: i64,
    pub segment_secs: f64,
    pub source_width: u32,
    pub source_height: u32,
    pub source_codec: &'a str,
    pub source_bit_depth: u32,
    pub source_audio_codec: Option<&'a str>,
    pub frame_rate: Option<f64>,
    /// Re-encoded video: keyframes on the source's (to align with a copied rendition).
    pub keyframes: Keyframes,
    pub out_dir: &'a Path,
}

impl JobSpec<'_> {
    pub fn playlist_name(&self) -> String {
        format!("job{}.m3u8", self.job_id)
    }

    pub fn init_name(&self) -> String {
        format!("job{}-init.mp4", self.job_id)
    }

    /// ffmpeg's arguments (without the program).
    pub fn args(&self) -> Vec<String> {
        let d = self.decision;
        let copy_video = d.video == VideoPlan::Copy;
        let mut a = strings(&[
            "-hide_banner",
            "-nostdin",
            "-loglevel",
            "error",
            "-nostats",
            "-progress",
            "pipe:1",
        ]);
        let target = match &d.video {
            VideoPlan::Copy => None,
            VideoPlan::Encode {
                width,
                height,
                bitrate,
                tonemap,
                ..
            } => Some(EncodeTarget {
                width: *width,
                height: *height,
                bitrate: *bitrate,
                tonemap: *tonemap,
                segment_secs: self.segment_secs,
                keyframes: self.keyframes,
                segments: self.segments,
                long_end: self.long_end,
                source_width: self.source_width,
                source_height: self.source_height,
                source_codec: self.source_codec.to_owned(),
                source_bit_depth: self.source_bit_depth,
                frame_rate: self.frame_rate,
            }),
        };
        if let Some(target) = &target {
            a.extend(self.encoder.input_args(target));
        }
        a.extend(strings(&INPUT_PROTOCOLS));
        let read_from = self.start_ms - self.preroll_ms;
        if read_from > 0 {
            // Copy jobs seek just past the boundary keyframe so the demuxer doesn't go one
            // GOP back for a frame that's a millisecond earlier.
            let at = if copy_video { read_from + 1 } else { read_from };
            a.extend(["-ss".into(), secs(at)]);
            if copy_video {
                a.push("-noaccurate_seek".into());
            }
        }
        a.extend(["-i".into(), self.input.to_string_lossy().into_owned()]);
        if self.start_ms > 0 && !copy_video {
            // The input seek lands on the keyframe before the start; decoded video is trimmed
            // to the start, but stream-copied audio would keep the packets in between (seconds
            // early, out of sync). Dropping everything before the start fixes that.
            a.extend(["-ss".into(), secs(self.preroll_ms)]);
        }
        a.extend(strings(&["-map_metadata", "-1", "-map_chapters", "-1"]));

        match &target {
            None => {
                a.extend([
                    "-map".into(),
                    format!("0:{}", d.video_index),
                    "-c:v".into(),
                    "copy".into(),
                ]);
                // Apple's rules for HLS ask for this tag; the MP4 muxer's own choice is `hev1`.
                if self.source_codec.eq_ignore_ascii_case("hevc") {
                    a.extend(strings(&["-tag:v", "hvc1"]));
                }
            }
            Some(target) => {
                let video = format!("[0:{}]", d.video_index);
                let image = match &d.burn {
                    Some(Burn::Image { index }) => format!("[0:{index}]"),
                    _ => String::new(),
                };
                let overlay = d.burn.as_ref().map(|b| match b {
                    Burn::Image { .. } => Overlay::Image {
                        label: &image,
                        offset_ms: d.subtitle_offset_ms,
                    },
                    Burn::TextStream { .. } | Burn::TextFile { .. } => Overlay::Text {
                        start_secs: read_from as f64 / 1000.0,
                        offset_ms: d.subtitle_offset_ms,
                    },
                });
                let graph = self.encoder.filter_graph(&video, overlay, target);
                a.extend([
                    "-filter_complex".into(),
                    graph,
                    "-map".into(),
                    "[vout]".into(),
                ]);
                a.extend(self.encoder.encoder_args(target));
            }
        }
        if let (Some(index), Some(plan)) = (d.audio_index, &d.audio) {
            a.extend(["-map".into(), format!("0:{index}")]);
            match plan {
                AudioPlan::Copy => {
                    a.extend(strings(&["-c:a", "copy"]));
                    // MPEG-TS has AAC with a header in every packet, which MP4 doesn't take.
                    // The filter leaves other AAC as it is.
                    if self.source_audio_codec == Some("aac") {
                        a.extend(strings(&["-bsf:a", "aac_adtstoasc"]));
                    }
                }
                AudioPlan::Encode {
                    codec,
                    channels,
                    bitrate,
                } => a.extend([
                    "-c:a".into(),
                    codec.clone(),
                    "-ac".into(),
                    channels.to_string(),
                    "-b:a".into(),
                    bitrate.to_string(),
                ]),
            }
        }
        // Identical init segments from every job, so restarted jobs splice seamlessly.
        a.extend(strings(&[
            "-fflags",
            "+bitexact",
            "-flags:v",
            "+bitexact",
            "-flags:a",
            "+bitexact",
            "-max_muxing_queue_size",
            "4096",
        ]));
        // The hls muxer starts every job at t=0. This (with frag_discont below) keeps
        // segments on the source timeline wherever the job started, `MEDIA_TIME_OFFSET_MS` on.
        let output_from = if copy_video { read_from } else { self.start_ms };
        a.extend([
            "-output_ts_offset".into(),
            secs(output_from + MEDIA_TIME_OFFSET_MS),
        ]);
        let mut segment_options = "movflags=+frag_discont".to_owned();
        let hls_time = match self.keyframes {
            // Cut at every keyframe, however close: segments are the file's GOPs. (ffmpeg cuts
            // at the first keyframe after this times the number of segments so far.)
            Keyframes::Source => "0.001".to_owned(),
            Keyframes::Fixed => {
                if copy_video {
                    segment_options
                        .push_str(&format!(":video_track_timescale={GROUPED_COPY_TIMESCALE}"));
                }
                format!("{}", self.segment_secs)
            }
        };
        a.extend([
            "-f".into(),
            "hls".into(),
            "-hls_time".into(),
            hls_time,
            "-hls_segment_type".into(),
            "fmp4".into(),
            "-hls_fmp4_init_filename".into(),
            self.init_name(),
            "-hls_segment_options".into(),
            segment_options,
            "-hls_playlist_type".into(),
            "event".into(),
            "-hls_list_size".into(),
            "0".into(),
            "-start_number".into(),
            self.start_index.to_string(),
            "-hls_segment_filename".into(),
            self.out_dir
                .join(format!("job{}-%d.m4s", self.job_id))
                .to_string_lossy()
                .into_owned(),
            self.out_dir
                .join(self.playlist_name())
                .to_string_lossy()
                .into_owned(),
        ]);
        a
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::decision::PlayMode;

    fn decision(video: VideoPlan, audio: AudioPlan) -> Decision {
        Decision {
            mode: PlayMode::Transcode,
            reasons: vec![],
            video_index: 0,
            video,
            audio_index: Some(2),
            audio: Some(audio),
            burn: None,
            subtitle_offset_ms: 0,
        }
    }

    const HD: Picture = Picture {
        width: 1920,
        height: 1080,
        source_width: 1920,
        source_height: 1080,
    };

    fn joined(spec: &JobSpec) -> String {
        spec.args().join(" ")
    }

    #[test]
    fn subtitle_offsets_shift_cues_without_shifting_video() {
        let text = burn_graph(
            "[v]",
            "",
            Some(Overlay::Text {
                start_secs: 12.0,
                offset_ms: 1500,
            }),
            "",
            HD,
        );
        assert_eq!(
            text,
            "[v]setpts=PTS+10.500/TB,subtitles=burn.ass:fontsdir=fonts,setpts=PTS-10.500/TB[vout]"
        );
        let image = burn_graph(
            "[v]",
            "",
            Some(Overlay::Image {
                label: "[s]",
                offset_ms: -1500,
            }),
            "",
            HD,
        );
        assert!(
            image.starts_with(
                "[s]setpts=PTS-1.500/TB[shifted];[v]null[base];[shifted]scale=w=1920:"
            ),
            "{image}"
        );
    }

    #[test]
    fn image_subtitles_keep_their_shape() {
        let scale = |picture: Picture| {
            let graph = draw_canvas("[0:3]", picture);
            let start = graph.strip_prefix("[0:3]scale=w=").expect("scaled first");
            start.split_once(",split").unwrap().0.to_owned()
        };
        // By width, whatever was cropped off the height; SD canvases by their frame's shape.
        let scope = Picture {
            height: 800,
            source_height: 800,
            ..HD
        };
        assert_eq!(scale(scope), "1920:h='if(gt(iw,720),1920*ih/iw,1920*9/16)'");
        let old_film = Picture {
            width: 960,
            height: 720,
            source_width: 1440,
            source_height: 1080,
        };
        assert_eq!(scale(old_film), "960:h='if(gt(iw,720),960*ih/iw,960*3/4)'");
        // An SD video has the pixels of its SD canvas.
        let dvd = Picture {
            width: 720,
            height: 432,
            source_width: 720,
            source_height: 432,
        };
        assert_eq!(scale(dvd), "720:h='720*ih/iw'");
        // A size that isn't known: drawn as it is.
        let unknown = Picture {
            width: 0,
            height: 0,
            source_width: 0,
            source_height: 0,
        };
        assert_eq!(
            draw_canvas("[0:3]", unknown),
            "[base][0:3]overlay=(W-w)/2:H-h:eof_action=pass:repeatlast=0"
        );
    }

    #[test]
    fn transcode_job() {
        let d = decision(
            VideoPlan::Encode {
                codec: "h264".into(),
                width: 1280,
                height: 720,
                bitrate: 4_000_000,
                tonemap: true,
            },
            AudioPlan::Encode {
                codec: "aac".into(),
                channels: 2,
                bitrate: 192_000,
            },
        );
        let enc = Software {
            preset: "veryfast".into(),
        };
        let spec = JobSpec {
            input: Path::new("/m/a.mkv"),
            decision: &d,
            encoder: &enc,
            job_id: 3,
            start_index: 2,
            segments: 5,
            long_end: false,
            start_ms: 12_000,
            preroll_ms: 0,
            segment_secs: 6.0,
            keyframes: Keyframes::Fixed,
            source_width: 1920,
            source_height: 1080,
            source_codec: "h264",
            source_bit_depth: 8,
            source_audio_codec: Some("ac3"),
            frame_rate: Some(23.976),
            out_dir: Path::new("/t/s/r"),
        };
        let s = joined(&spec);
        assert!(
            s.contains("-protocol_whitelist file,pipe -ss 12.000 -i /m/a.mkv -ss 0.000 "),
            "{s}"
        );
        assert!(!s.contains("noaccurate"));
        assert!(s.contains(&format!(
            "[0:0]{SOFTWARE_TONEMAP},format=yuv420p,scale=1280:720:flags=bicubic,format=yuv420p[vout]"
        )));
        assert!(s.contains("-maxrate 4000000 -bufsize 8000000"));
        assert!(s.contains("expr:gte(t,n_forced*6)*lt(n_forced,5)"));
        assert!(s.contains("-map 0:2 -c:a aac -ac 2 -b:a 192000"));
        assert!(s.contains("-output_ts_offset 22.000 -f hls -hls_time 6 "));
        assert!(s.contains("-hls_segment_options movflags=+frag_discont -hls"));
        // Output paths use the platform's separator (`\` on Windows).
        let out = |name: &str| Path::new("/t/s/r").join(name).display().to_string();
        assert!(s.contains(&format!(
            "-start_number 2 -hls_segment_filename {} {}",
            out("job3-%d.m4s"),
            out("job3.m3u8")
        )));
        assert!(s.contains("-hls_fmp4_init_filename job3-init.mp4"));
    }

    #[test]
    fn copy_job_and_burn_in() {
        let d = decision(VideoPlan::Copy, AudioPlan::Copy);
        let enc = Software {
            preset: "veryfast".into(),
        };
        let mut spec = JobSpec {
            input: Path::new("/m/a.mkv"),
            decision: &d,
            encoder: &enc,
            job_id: 1,
            start_index: 2,
            segments: 5,
            long_end: false,
            start_ms: 20_875,
            preroll_ms: 0,
            segment_secs: 6.0,
            keyframes: Keyframes::Source,
            source_width: 1920,
            source_height: 1080,
            source_codec: "h264",
            source_bit_depth: 8,
            source_audio_codec: Some("ac3"),
            frame_rate: Some(23.976),
            out_dir: Path::new("/t"),
        };
        let s = joined(&spec);
        assert!(
            s.contains("-protocol_whitelist file,pipe -ss 20.876 -noaccurate_seek -i"),
            "{s}"
        );
        assert!(!s.contains("-ss 0 "), "{s}");
        assert!(s.contains("-map 0:0 -c:v copy -map"), "{s}");
        assert!(s.contains("-c:a copy -fflags"), "{s}");
        assert!(s.contains("-hls_time 0.001 "), "{s}");
        assert!(s.contains("-output_ts_offset 30.875 "), "{s}");
        // Reading from before the start: that is part of the output, at its own time.
        let early = JobSpec {
            preroll_ms: 2_200,
            ..spec.clone()
        };
        let s = joined(&early);
        assert!(s.contains("-ss 18.676 -noaccurate_seek -i"), "{s}");
        assert!(s.contains("-output_ts_offset 28.675 "), "{s}");
        // A copy with a keyframe every few frames is cut on a grid.
        let grouped = JobSpec {
            segment_secs: 2.0,
            keyframes: Keyframes::Fixed,
            ..spec.clone()
        };
        let s = joined(&grouped);
        assert!(s.contains("-hls_time 2 "), "{s}");
        assert!(
            s.contains("movflags=+frag_discont:video_track_timescale=6000 "),
            "{s}"
        );

        let hevc = JobSpec {
            source_codec: "hevc",
            source_audio_codec: Some("aac"),
            ..spec.clone()
        };
        let s = joined(&hevc);
        assert!(s.contains("-map 0:0 -c:v copy -tag:v hvc1 -map"), "{s}");
        assert!(s.contains("-c:a copy -bsf:a aac_adtstoasc -fflags"), "{s}");

        let mut d2 = d.clone();
        d2.video = VideoPlan::Encode {
            codec: "h264".into(),
            width: 1920,
            height: 1080,
            bitrate: 8_000_000,
            tonemap: false,
        };
        d2.burn = Some(Burn::Image { index: 4 });
        spec.decision = &d2;
        spec.keyframes = Keyframes::Fixed;
        spec.start_ms = 0;
        let s = joined(&spec);
        assert!(!s.contains("-ss "));
        assert!(
            s.contains("-protocol_whitelist file,pipe -i /m/a.mkv"),
            "{s}"
        );
        assert!(s.contains(
            "[0:0]null[base];\
             [0:4]scale=w=1920:h='if(gt(iw,720),1920*ih/iw,1920*9/16)',split[sub0][sub1];\
             [sub0]crop=iw:'2*trunc(max(ih/3,ih-1080)/2)':0:0[upper];\
             [sub1]crop=iw:'ih-2*trunc(max(ih/3,ih-1080)/2)':0:'2*trunc(max(ih/3,ih-1080)/2)'[lower];\
             [base][upper]overlay=0:0:eof_action=pass:repeatlast=0[drawn];\
             [drawn][lower]overlay=0:H-h:eof_action=pass:repeatlast=0,format=yuv420p[vout]"
        ), "{s}");

        // Text subtitles: libass on the source timeline, whatever the job's start.
        let mut d3 = d2.clone();
        d3.burn = Some(Burn::TextStream { index: 3 });
        spec.decision = &d3;
        spec.start_ms = 12_000;
        let s = joined(&spec);
        assert!(s.contains(
            "[0:0]setpts=PTS+12.000/TB,subtitles=burn.ass:fontsdir=fonts,setpts=PTS-12.000/TB,format=yuv420p[vout]"
        ), "{s}");

        // Reading from before the start: dropped from the output, and the subtitles follow
        // the time reading starts at.
        spec.preroll_ms = 2_500;
        let s = joined(&spec);
        assert!(s.contains("-ss 9.500 -i /m/a.mkv -ss 2.500 "), "{s}");
        assert!(s.contains("setpts=PTS+9.500/TB,subtitles="), "{s}");
        assert!(s.contains("-output_ts_offset 22.000 "), "{s}");
        // From the very start of the file: nothing to seek to.
        spec.preroll_ms = 12_000;
        let s = joined(&spec);
        assert!(s.contains("file,pipe -i /m/a.mkv -ss 12.000 "), "{s}");
        assert!(s.contains("[0:0]subtitles=burn.ass"), "{s}");
    }
}
