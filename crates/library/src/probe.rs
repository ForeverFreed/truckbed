//! Reading stream information and keyframe indexes with `ffprobe`.

use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use serde::Deserialize;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;
use truckbed_core::model::StreamKind;
use truckbed_db::media::{Chapter, MediaStream, ProbeResult};

/// Input option for every ffmpeg and ffprobe run that opens a library file: only local files
/// and pipes may be opened. A file that is really a playlist, or another format that names
/// further resources, then can't make ffmpeg fetch a URL. It goes before the input it
/// applies to (ffmpeg's `-i`, ffprobe's file argument).
pub const INPUT_PROTOCOLS: [&str; 2] = ["-protocol_whitelist", "file,pipe"];

#[derive(Debug, thiserror::Error)]
pub enum ProbeError {
    #[error("cannot run ffprobe `{path}`: {source}")]
    Spawn {
        path: String,
        source: std::io::Error,
    },
    #[error("ffprobe timed out after {0:?}")]
    Timeout(Duration),
    #[error("ffprobe was stopped before it finished ({0})")]
    Stopped(std::process::ExitStatus),
    #[error("ffprobe failed: {0}")]
    Failed(String),
    #[error("unreadable ffprobe output: {0}")]
    Parse(String),
}

impl ProbeError {
    /// Whether ffprobe ran and refused the file. The other failures say nothing about it.
    pub fn is_refusal(&self) -> bool {
        match self {
            Self::Failed(_) | Self::Parse(_) => true,
            Self::Spawn { .. } | Self::Timeout(_) | Self::Stopped(_) => false,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Prober {
    ffprobe: String,
    timeout: Duration,
}

impl Prober {
    pub fn new(ffprobe: impl Into<String>) -> Self {
        Self {
            ffprobe: ffprobe.into(),
            timeout: Duration::from_secs(120),
        }
    }

    /// `ffprobe -version`, to check the binary exists at startup.
    pub async fn version(&self) -> Result<String, ProbeError> {
        let output = Command::new(&self.ffprobe)
            .arg("-version")
            .kill_on_drop(true)
            .output()
            .await
            .map_err(|source| ProbeError::Spawn {
                path: self.ffprobe.clone(),
                source,
            })?;
        Ok(String::from_utf8_lossy(&output.stdout)
            .lines()
            .next()
            .unwrap_or_default()
            .to_owned())
    }

    pub async fn probe(&self, path: &Path) -> Result<ProbeResult, ProbeError> {
        let child = Command::new(&self.ffprobe)
            .args([
                "-v",
                "error",
                "-print_format",
                "json",
                "-show_format",
                "-show_streams",
                "-show_chapters",
            ])
            .args(INPUT_PROTOCOLS)
            .arg(path)
            .stdin(Stdio::null())
            .kill_on_drop(true)
            .output();
        let output = tokio::time::timeout(self.timeout, child)
            .await
            .map_err(|_| ProbeError::Timeout(self.timeout))?
            .map_err(|source| ProbeError::Spawn {
                path: self.ffprobe.clone(),
                source,
            })?;
        if output.status.code().is_none() {
            // Killed by a signal: a server shutting down, or out of memory.
            return Err(ProbeError::Stopped(output.status));
        }
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            return Err(ProbeError::Failed(
                stderr.trim().chars().take(500).collect(),
            ));
        }
        parse_probe(&output.stdout)
    }

    /// Presentation time (ms) of the first video stream's last frame, counted from the file's
    /// start time. Reads the last seconds of the file, or of what comes before a longer end
    /// without video; `None` if there's no video there either.
    pub async fn last_frame(
        &self,
        path: &Path,
        duration_ms: i64,
        timeout: Duration,
    ) -> Result<Option<i64>, ProbeError> {
        for back_ms in [5_000, 60_000] {
            // Relative to the start time, like the answer.
            let from = (duration_ms - back_ms).max(0);
            let child = Command::new(&self.ffprobe)
                .args(["-v", "error", "-select_streams", "v:0"])
                .args(["-read_intervals", &format!("+{}ms%", from)])
                .args([
                    "-show_entries",
                    "packet=pts_time,dts_time:format=start_time",
                ])
                .args(["-of", "csv"])
                .args(INPUT_PROTOCOLS)
                .arg(path)
                .stdin(Stdio::null())
                .kill_on_drop(true)
                .output();
            let output = tokio::time::timeout(timeout, child)
                .await
                .map_err(|_| ProbeError::Timeout(timeout))?
                .map_err(|source| ProbeError::Spawn {
                    path: self.ffprobe.clone(),
                    source,
                })?;
            if !output.status.success() {
                let stderr = String::from_utf8_lossy(&output.stderr);
                return Err(ProbeError::Failed(
                    stderr.trim().chars().take(500).collect(),
                ));
            }
            let last = parse_last_frame(&String::from_utf8_lossy(&output.stdout));
            if last.is_some() || from == 0 {
                return Ok(last);
            }
        }
        Ok(None)
    }

    /// Presentation times (ms) of every keyframe of the first video stream, counted from the
    /// file's start time: ffmpeg seeks and writes on that timeline too, and files from discs
    /// and broadcasts (MPEG-TS) rarely start at 0. Reads packet headers only (no decoding),
    /// but it does read the whole file once.
    pub async fn keyframes(&self, path: &Path, timeout: Duration) -> Result<Vec<i64>, ProbeError> {
        let mut child = Command::new(&self.ffprobe)
            .args([
                "-v",
                "error",
                "-select_streams",
                "v:0",
                "-show_entries",
                "packet=pts_time,flags:format=start_time",
                "-of",
                "csv",
            ])
            .args(INPUT_PROTOCOLS)
            .arg(path)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .map_err(|source| ProbeError::Spawn {
                path: self.ffprobe.clone(),
                source,
            })?;
        let stdout = child.stdout.take().expect("piped stdout");
        let read = async {
            let mut lines = BufReader::new(stdout).lines();
            let mut keyframes = Vec::new();
            let mut start = 0.0;
            while let Some(line) = lines
                .next_line()
                .await
                .map_err(|e| ProbeError::Parse(e.to_string()))?
            {
                let mut parts = line.split(',');
                match (parts.next(), parts.next(), parts.next()) {
                    (Some("packet"), Some(pts), Some(flags)) if flags.contains('K') => {
                        keyframes.extend(pts.parse::<f64>());
                    }
                    // After the packets; "N/A" when the file doesn't say.
                    (Some("format"), Some(at), _) => start = at.parse::<f64>().unwrap_or(0.0),
                    _ => {}
                }
            }
            let status = child
                .wait()
                .await
                .map_err(|e| ProbeError::Failed(e.to_string()))?;
            if !status.success() {
                return Err(ProbeError::Failed(format!("ffprobe exited with {status}")));
            }
            let mut keyframes: Vec<i64> = keyframes
                .into_iter()
                .map(|at| ((at - start) * 1000.0).round() as i64)
                .collect();
            keyframes.sort_unstable();
            keyframes.dedup();
            Ok(keyframes)
        };
        tokio::time::timeout(timeout, read)
            .await
            .map_err(|_| ProbeError::Timeout(timeout))?
    }
}

#[derive(Deserialize)]
struct FfprobeOutput {
    #[serde(default)]
    streams: Vec<FfStream>,
    #[serde(default)]
    chapters: Vec<FfChapter>,
    format: Option<FfFormat>,
}

#[derive(Deserialize)]
struct FfChapter {
    start_time: Option<String>,
    end_time: Option<String>,
    #[serde(default)]
    tags: Tags,
}

#[derive(Deserialize)]
struct FfFormat {
    format_name: Option<String>,
    duration: Option<String>,
    bit_rate: Option<String>,
}

#[derive(Deserialize, Default)]
struct FfStream {
    index: i32,
    codec_type: Option<String>,
    codec_name: Option<String>,
    profile: Option<String>,
    width: Option<i32>,
    height: Option<i32>,
    avg_frame_rate: Option<String>,
    r_frame_rate: Option<String>,
    pix_fmt: Option<String>,
    bits_per_raw_sample: Option<String>,
    color_primaries: Option<String>,
    color_transfer: Option<String>,
    channels: Option<i32>,
    channel_layout: Option<String>,
    sample_rate: Option<String>,
    bit_rate: Option<String>,
    #[serde(default)]
    disposition: Disposition,
    #[serde(default)]
    tags: Tags,
    #[serde(default)]
    side_data_list: Vec<serde_json::Value>,
}

#[derive(Deserialize, Default)]
struct Disposition {
    #[serde(default)]
    default: i32,
    #[serde(default)]
    forced: i32,
    #[serde(default)]
    hearing_impaired: i32,
    #[serde(default)]
    comment: i32,
}

#[derive(Deserialize, Default)]
struct Tags {
    language: Option<String>,
    title: Option<String>,
}

/// The latest time in ffprobe's list of packets (`packet,<pts>,<dts>`; not every container has
/// the first), less the start time in its last line (`format,<start>`).
fn parse_last_frame(csv: &str) -> Option<i64> {
    let (mut last, mut start) = (None, 0.0);
    for line in csv.lines() {
        let mut parts = line.split(',');
        let kind = parts.next();
        let mut time = || parts.next().and_then(|t| t.trim().parse::<f64>().ok());
        match kind {
            Some("packet") => {
                if let Some(at) = time().or_else(&mut time) {
                    last = Some(last.map_or(at, |last: f64| last.max(at)));
                }
            }
            Some("format") => start = time().unwrap_or(0.0),
            _ => {}
        }
    }
    last.map(|last| ((last - start) * 1000.0).floor() as i64)
}

fn parse_rate(rate: &str) -> Option<f64> {
    let (num, den) = rate.split_once('/')?;
    let (num, den): (f64, f64) = (num.parse().ok()?, den.parse().ok()?);
    (num > 0.0 && den > 0.0).then(|| (num / den * 1000.0).round() / 1000.0)
}

fn bit_depth(stream: &FfStream) -> Option<i32> {
    if let Some(bits) = stream
        .bits_per_raw_sample
        .as_deref()
        .and_then(|b| b.parse().ok())
    {
        return Some(bits);
    }
    let fmt = stream.pix_fmt.as_deref()?;
    Some(if fmt.contains("12") {
        12
    } else if fmt.contains("10") {
        10
    } else {
        8
    })
}

fn hdr_format(stream: &FfStream) -> Option<String> {
    let dovi = stream.side_data_list.iter().any(|s| {
        s.get("side_data_type")
            .and_then(|t| t.as_str())
            .is_some_and(|t| t.contains("DOVI"))
    });
    if dovi {
        return Some("dolby_vision".into());
    }
    match stream.color_transfer.as_deref() {
        Some("smpte2084") => Some("hdr10".into()),
        Some("arib-std-b67") => Some("hlg".into()),
        _ => None,
    }
}

fn parse_probe(json: &[u8]) -> Result<ProbeResult, ProbeError> {
    let out: FfprobeOutput =
        serde_json::from_slice(json).map_err(|e| ProbeError::Parse(e.to_string()))?;
    let streams = out
        .streams
        .iter()
        .map(|s| {
            let kind = match s.codec_type.as_deref() {
                Some("video") => StreamKind::Video,
                Some("audio") => StreamKind::Audio,
                Some("subtitle") => StreamKind::Subtitle,
                Some("attachment") => StreamKind::Attachment,
                _ => StreamKind::Data,
            };
            // Cover art is stored as a "video" stream with the attached_pic disposition;
            // ffprobe reports it with a tiny frame count. Treat mjpeg/png "video" as attachment.
            let kind = match (kind, s.codec_name.as_deref()) {
                (StreamKind::Video, Some("mjpeg" | "png" | "bmp")) => StreamKind::Attachment,
                (k, _) => k,
            };
            let is_video = kind == StreamKind::Video;
            MediaStream {
                index: s.index,
                kind: Some(kind),
                codec: s.codec_name.clone(),
                profile: s.profile.clone().filter(|p| p != "unknown"),
                language: s
                    .tags
                    .language
                    .clone()
                    .filter(|l| !l.is_empty() && l != "und"),
                title: s.tags.title.clone(),
                is_default: s.disposition.default == 1,
                is_forced: s.disposition.forced == 1,
                is_hearing_impaired: s.disposition.hearing_impaired == 1,
                is_commentary: s.disposition.comment == 1,
                width: s.width,
                height: s.height,
                frame_rate: is_video
                    .then(|| {
                        s.avg_frame_rate
                            .as_deref()
                            .and_then(parse_rate)
                            .or_else(|| s.r_frame_rate.as_deref().and_then(parse_rate))
                    })
                    .flatten(),
                pix_fmt: s.pix_fmt.clone(),
                bit_depth: is_video.then(|| bit_depth(s)).flatten(),
                color_primaries: s.color_primaries.clone(),
                color_transfer: s.color_transfer.clone(),
                hdr: is_video.then(|| hdr_format(s)).flatten(),
                channels: s.channels,
                channel_layout: s.channel_layout.clone(),
                sample_rate: s.sample_rate.as_deref().and_then(|r| r.parse().ok()),
                bitrate: s.bit_rate.as_deref().and_then(|b| b.parse().ok()),
            }
        })
        .collect();
    let mut chapters: Vec<_> = out
        .chapters
        .into_iter()
        .filter_map(|chapter| {
            let time = |s: Option<String>| {
                let seconds: f64 = s?.parse().ok()?;
                (seconds.is_finite() && seconds >= 0.0 && seconds < i64::MAX as f64 / 1000.0)
                    .then(|| (seconds * 1000.0).round() as i64)
            };
            let start_ms = time(chapter.start_time)?;
            let end_ms = time(chapter.end_time)?;
            (end_ms > start_ms).then(|| Chapter {
                start_ms,
                end_ms,
                title: chapter.tags.title.and_then(|s| {
                    let s = s.trim();
                    (!s.is_empty()).then(|| s.to_owned())
                }),
            })
        })
        .collect();
    chapters.sort_by_key(|c| c.start_ms);
    let format = out.format;
    Ok(ProbeResult {
        container: format.as_ref().and_then(|f| f.format_name.clone()),
        duration_ms: format
            .as_ref()
            .and_then(|f| f.duration.as_deref())
            .and_then(|d| d.parse::<f64>().ok())
            .map(|d| (d * 1000.0).round() as i64),
        bitrate: format
            .as_ref()
            .and_then(|f| f.bit_rate.as_deref())
            .and_then(|b| b.parse().ok()),
        streams,
        chapters,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"{
      "streams": [
        {"index": 0, "codec_name": "hevc", "profile": "Main 10", "codec_type": "video",
         "width": 3840, "height": 2160, "pix_fmt": "yuv420p10le", "color_transfer": "smpte2084",
         "color_primaries": "bt2020", "avg_frame_rate": "24000/1001", "r_frame_rate": "24000/1001",
         "disposition": {"default": 1, "forced": 0, "hearing_impaired": 0}},
        {"index": 1, "codec_name": "eac3", "codec_type": "audio", "channels": 6,
         "channel_layout": "5.1(side)", "sample_rate": "48000", "bit_rate": "640000",
         "disposition": {"default": 1}, "tags": {"language": "eng", "title": "Surround"}},
        {"index": 2, "codec_name": "subrip", "codec_type": "subtitle",
         "disposition": {"default": 0, "forced": 1}, "tags": {"language": "und"}},
        {"index": 3, "codec_name": "mjpeg", "codec_type": "video", "width": 600, "height": 900}
      ],
      "format": {"format_name": "matroska,webm", "duration": "20.020000", "bit_rate": "4000000"}
    }"#;

    #[test]
    fn parses_ffprobe_json() {
        let probe = parse_probe(SAMPLE.as_bytes()).unwrap();
        assert_eq!(probe.container.as_deref(), Some("matroska,webm"));
        assert_eq!(probe.duration_ms, Some(20_020));
        assert_eq!(probe.bitrate, Some(4_000_000));

        let video = &probe.streams[0];
        assert_eq!(video.kind, Some(StreamKind::Video));
        assert_eq!(video.frame_rate, Some(23.976));
        assert_eq!(video.bit_depth, Some(10));
        assert_eq!(video.hdr.as_deref(), Some("hdr10"));
        assert!(video.is_default);

        let audio = &probe.streams[1];
        assert_eq!((audio.channels, audio.sample_rate), (Some(6), Some(48_000)));
        assert_eq!(audio.language.as_deref(), Some("eng"));
        assert_eq!(audio.frame_rate, None);

        let sub = &probe.streams[2];
        assert!(sub.is_forced);
        assert_eq!(sub.language, None, "'und' means unknown");

        assert_eq!(
            probe.streams[3].kind,
            Some(StreamKind::Attachment),
            "cover art"
        );
    }

    #[test]
    fn probes_chapters_and_commentary_disposition() {
        let probe = parse_probe(br#"{
            "streams": [
                {"index": 1, "codec_type": "audio", "disposition": {"comment": 1}},
                {"index": 2, "codec_type": "subtitle", "disposition": {"comment": 1, "hearing_impaired": 1, "forced": 1}}
            ],
            "chapters": [
                {"start_time": "12.500", "end_time": "20.000", "tags": {"title": "  "}},
                {"start_time": "1.234", "end_time": "12.500", "tags": {"title": "Opening"}},
                {"start_time": "5.000", "end_time": "5.000", "tags": {"title": "Zero length"}},
                {"start_time": "-1.0", "end_time": "2.0", "tags": {"title": "Negative"}}
            ]
        }"#).unwrap();
        assert!(probe.streams[0].is_commentary);
        assert!(probe.streams[1].is_commentary);
        assert!(probe.streams[1].is_hearing_impaired);
        assert!(probe.streams[1].is_forced);
        assert_eq!(
            probe.chapters,
            vec![
                Chapter {
                    start_ms: 1234,
                    end_ms: 12500,
                    title: Some("Opening".into())
                },
                Chapter {
                    start_ms: 12500,
                    end_ms: 20000,
                    title: None
                },
            ]
        );
    }

    #[test]
    fn the_last_frame_is_the_latest_time_from_the_start() {
        // Frames are stored in decoding order.
        let ts = "packet,111.360000,111.280000\npacket,111.480000,111.320000\n\
                  packet,111.440000,111.360000\n\nformat,100.000000\n";
        assert_eq!(parse_last_frame(ts), Some(11_480));
        // AVI has decoding times only.
        let avi = "packet,N/A,19.953267\npacket,N/A,19.986633\nformat,0.000000\n";
        assert_eq!(parse_last_frame(avi), Some(19_986));
        assert_eq!(
            parse_last_frame("packet,2.5,2.5\nformat,N/A\n"),
            Some(2_500)
        );
        assert_eq!(parse_last_frame("format,0.000000\n"), None);
    }

    #[test]
    fn rejects_garbage() {
        assert!(parse_probe(b"not json").is_err());
    }

    /// A library file that is really a playlist naming a URL: ffprobe refuses to fetch it,
    /// by the whitelist TruckBed passes (ffmpeg's own default for local files is wider).
    #[tokio::test]
    #[ignore = "needs ffprobe (dev/truckbed check runs it)"]
    async fn real_ffprobe_opens_no_url_a_file_names() {
        let dir = tempfile::tempdir().unwrap();
        let playlist = dir.path().join("remote.m3u8");
        std::fs::write(
            &playlist,
            "#EXTM3U\n#EXT-X-TARGETDURATION:10\n#EXTINF:10,\nhttp://127.0.0.1:9/segment.ts\n#EXT-X-ENDLIST\n",
        )
        .unwrap();
        let result = Prober::new("ffprobe").probe(&playlist).await;
        let Err(ProbeError::Failed(message)) = &result else {
            panic!("ffprobe read the playlist: {result:?}");
        };
        assert!(
            message.contains("Protocol 'http' not on whitelist 'file,pipe'"),
            "{message}"
        );
    }

    /// Runs real ffmpeg and ffprobe on a file it generates. Ignored by default, like the other
    /// real-tool tests; `dev/truckbed check` runs it.
    #[tokio::test]
    #[ignore = "needs ffmpeg and ffprobe (dev/truckbed check runs it)"]
    async fn real_ffprobe_reads_chapters_and_commentary_flags() {
        let dir = tempfile::tempdir().unwrap();
        let meta = dir.path().join("meta.txt");
        std::fs::write(
            &meta,
            ";FFMETADATA1\n[CHAPTER]\nTIMEBASE=1/1000\nSTART=0\nEND=2000\ntitle=Intro\n[CHAPTER]\nTIMEBASE=1/1000\nSTART=2000\nEND=4000\ntitle=Main\n",
        )
        .unwrap();
        let out = dir.path().join("chapters.mkv");
        let status = Command::new("ffmpeg")
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-y",
                "-f",
                "lavfi",
                "-i",
                "color=c=black:s=64x64:d=4:r=10",
                "-f",
                "lavfi",
                "-i",
                "anullsrc=r=48000:cl=stereo:d=4",
                "-i",
            ])
            .arg(&meta)
            .args([
                "-map",
                "0:v",
                "-map",
                "1:a",
                "-map_metadata",
                "2",
                "-map_chapters",
                "2",
                "-c:v",
                "libx264",
                "-preset",
                "ultrafast",
                "-c:a",
                "aac",
                "-disposition:a:0",
                "+comment",
            ])
            .arg(&out)
            .status()
            .await
            .unwrap();
        assert!(status.success(), "ffmpeg failed: {status}");
        let probe = Prober::new("ffprobe").probe(&out).await.unwrap();
        assert!(
            probe
                .streams
                .iter()
                .any(|s| s.kind == Some(StreamKind::Audio) && s.is_commentary)
        );
        assert_eq!(
            probe.chapters,
            vec![
                Chapter {
                    start_ms: 0,
                    end_ms: 2000,
                    title: Some("Intro".into()),
                },
                Chapter {
                    start_ms: 2000,
                    end_ms: 4000,
                    title: Some("Main".into()),
                },
            ]
        );
    }

    /// Runs real ffprobe against `dev/truckbed gen-media` output, which `TRUCKBED_SAMPLE_MEDIA`
    /// points at. `dev/truckbed check` runs it; on its own:
    /// `dev/truckbed sh -c 'TRUCKBED_SAMPLE_MEDIA=/state/media cargo test -p truckbed-library -- --ignored'`.
    #[tokio::test]
    #[ignore = "needs TRUCKBED_SAMPLE_MEDIA (dev/truckbed check sets it)"]
    async fn real_ffprobe_on_sample_media() {
        let root = std::env::var("TRUCKBED_SAMPLE_MEDIA")
            .expect("TRUCKBED_SAMPLE_MEDIA points at the sample media (dev/truckbed gen-media)");
        let root = std::path::PathBuf::from(root);
        let prober = Prober::new("ffprobe");

        let one = root.join("movies/Test Pattern One (2024)/Test Pattern One (2024).mkv");
        let probe = prober.probe(&one).await.unwrap();
        let kinds: Vec<_> = probe.streams.iter().map(|s| s.kind.unwrap()).collect();
        assert_eq!(
            kinds,
            vec![
                StreamKind::Video,
                StreamKind::Audio,
                StreamKind::Audio,
                StreamKind::Subtitle
            ]
        );
        assert_eq!(probe.streams[0].frame_rate, Some(23.976));
        assert_eq!(probe.streams[2].language.as_deref(), Some("ger"));
        assert_eq!(probe.streams[2].channels, Some(6));
        let duration = probe.duration_ms.unwrap();
        assert!(duration > 1_000, "{duration}");

        let hdr = root.join("movies/HDR Test Pattern (2023)/HDR Test Pattern (2023).mkv");
        let probe = prober.probe(&hdr).await.unwrap();
        assert_eq!(probe.streams[0].hdr.as_deref(), Some("hdr10"));
        assert_eq!(probe.streams[0].bit_depth, Some(10));

        let keyframes = prober
            .keyframes(&one, Duration::from_secs(60))
            .await
            .unwrap();
        // x264 with B-frames in MKV starts at ~21 ms, after the sound.
        assert!(keyframes[0] < 100, "{keyframes:?}");
        assert!(keyframes.len() >= 2, "{keyframes:?}");
        assert!(keyframes.windows(2).all(|w| w[0] < w[1]));

        // Where the video ends, not the file: 12 s of video in 14 s of sound.
        for (clip, duration, last) in [
            ("long-sound.mkv", 14_021, 11_962),
            ("from-zero.mkv", 12_000, 11_981),
            ("late-start.ts", 12_021, 11_980),
            ("far-start.ts", 12_021, 11_980),
            // A length that goes far beyond the video, as with a late subtitle.
            ("long-sound.mkv", 40_000, 11_962),
        ] {
            let path = root.join("conversion").join(clip);
            let found = prober
                .last_frame(&path, duration, Duration::from_secs(10))
                .await
                .unwrap()
                .unwrap_or_else(|| panic!("{clip}: no video found"));
            assert!((found - last).abs() < 60, "{clip}: {found}, not {last}");
        }

        // One clip with its first timestamp at 0, 1.4 s and 100 s has the same keyframes.
        for clip in ["from-zero.mkv", "late-start.ts", "far-start.ts"] {
            let keyframes = prober
                .keyframes(&root.join("conversion").join(clip), Duration::from_secs(60))
                .await
                .unwrap();
            assert_eq!(keyframes.len(), 6, "{clip}: {keyframes:?}");
            for (i, at) in keyframes.iter().enumerate() {
                let expected = i as i64 * 2000;
                assert!((at - expected).abs() < 100, "{clip}: {keyframes:?}");
            }
        }
    }
}
