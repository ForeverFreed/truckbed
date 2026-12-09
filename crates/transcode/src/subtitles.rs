//! Subtitles: listing a file's tracks for clients, converting text subtitles to WebVTT, and
//! preparing subtitles for burn-in.
//!
//! Delivery rules:
//! * text subtitles (SRT, ASS/SSA, WebVTT, mov_text; embedded or external files) are served
//!   as WebVTT side files that the player shows itself. They're on the source timeline, so
//!   they line up with direct play and HLS alike;
//! * styled ASS/SSA can instead be burned in, keeping fonts, colours and positioning;
//! * image subtitles (PGS, VobSub, DVB) can only be burned in;
//! * except for players that draw a format themselves (`ClientCapabilities::subtitle_formats`):
//!   they get the original ASS/SSA (`.ass`) or PGS (`.sup`) track instead.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;

use serde::Serialize;
use tokio::process::Command;
use truckbed_core::model::StreamKind;
use truckbed_db::items::{ExternalSubtitle, MediaStream};
use truckbed_library::probe::INPUT_PROTOCOLS;
use utoipa::ToSchema;

use crate::decision::is_image_subtitle;

/// Text subtitle codecs ffmpeg can turn into WebVTT or ASS (ffprobe names and the
/// extensions used for external files).
pub fn is_text_subtitle(codec: &str) -> bool {
    matches!(
        codec,
        "subrip" | "srt" | "ass" | "ssa" | "webvtt" | "vtt" | "mov_text" | "text"
    )
}

/// Codecs with styling that's lost in WebVTT (burn-in keeps it).
pub fn is_styled_subtitle(codec: &str) -> bool {
    matches!(codec, "ass" | "ssa")
}

/// The format a player can draw a codec in natively (`ass`, `pgs`), and the extension the
/// original is served with.
pub fn native_format(codec: &str) -> Option<(&'static str, &'static str)> {
    match codec {
        "ass" | "ssa" => Some(("ass", "ass")),
        "hdmv_pgs_subtitle" | "pgssub" => Some(("pgs", "sup")),
        _ => None,
    }
}

/// Identifies a subtitle track: `s<stream index>` (embedded) or `x<id>` (external file).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubtitleKey {
    Stream(i32),
    External(i64),
}

impl SubtitleKey {
    pub fn parse(key: &str) -> Option<Self> {
        let (kind, n) = key.split_at_checked(1)?;
        match kind {
            "s" => n.parse().ok().map(Self::Stream),
            "x" => n.parse().ok().map(Self::External),
            _ => None,
        }
    }
}

impl std::fmt::Display for SubtitleKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Stream(i) => write!(f, "s{i}"),
            Self::External(id) => write!(f, "x{id}"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum SubtitleFormat {
    /// Shown by the player from the WebVTT `url`; can also be burned in.
    Text,
    /// Picture-based: only by burning in (`burnSubtitle`), which re-encodes the video.
    Image,
}

/// A subtitle track as offered to a client.
#[derive(Debug, Clone, PartialEq, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SubtitleTrack {
    /// `s<index>` or `x<id>`: pass as `burnSubtitle` to burn it in.
    pub key: String,
    pub format: SubtitleFormat,
    pub codec: String,
    /// ISO 639-2 language code, when known.
    pub language: Option<String>,
    pub title: Option<String>,
    pub is_default: bool,
    pub is_forced: bool,
    pub is_hearing_impaired: bool,
    pub is_commentary: bool,
    /// A separate file next to the video.
    pub external: bool,
    /// Has styling (fonts, positions) that only survives burn-in.
    pub styled: bool,
    /// WebVTT for text tracks (absolute path on this server).
    pub url: Option<String>,
    /// The original track (`.ass` or `.sup`), when the client said its player draws this
    /// format itself (`capabilities.subtitleFormats`). Such a track needs no burn-in.
    pub native_url: Option<String>,
}

/// Every subtitle track of a file, embedded first, in stream order. Tracks in formats that
/// can be neither converted nor burned in are left out. `native` lists the formats the
/// client's player draws itself (see [`native_format`]).
pub fn tracks(
    item_id: i64,
    file_id: i64,
    streams: &[MediaStream],
    externals: &[ExternalSubtitle],
    native: &[String],
) -> Vec<SubtitleTrack> {
    let base = format!(
        "{}/items/{item_id}/files/{file_id}/subtitles",
        truckbed_core::API_PREFIX
    );
    let url = |key: SubtitleKey| format!("{base}/{key}.vtt");
    let native_url = |key: SubtitleKey, codec: &str| {
        native_format(codec)
            .filter(|(format, _)| native.iter().any(|n| n == format))
            .map(|(_, ext)| format!("{base}/{key}.{ext}"))
    };
    let embedded = streams
        .iter()
        .filter(|s| s.kind == Some(StreamKind::Subtitle))
        .filter_map(|s| {
            let codec = s.codec.clone().unwrap_or_default();
            let key = SubtitleKey::Stream(s.index);
            let format = if is_text_subtitle(&codec) {
                SubtitleFormat::Text
            } else if is_image_subtitle(&codec) {
                SubtitleFormat::Image
            } else {
                return None;
            };
            Some(SubtitleTrack {
                key: key.to_string(),
                format,
                styled: is_styled_subtitle(&codec),
                url: (format == SubtitleFormat::Text).then(|| url(key)),
                native_url: native_url(key, &codec),
                codec,
                language: s.language.clone(),
                title: s.title.clone(),
                is_default: s.is_default,
                is_forced: s.is_forced,
                is_hearing_impaired: s.is_hearing_impaired,
                is_commentary: s.is_commentary,
                external: false,
            })
        });
    let external = externals
        .iter()
        .filter(|x| is_text_subtitle(&x.codec))
        .map(|x| {
            let key = SubtitleKey::External(x.id);
            SubtitleTrack {
                key: key.to_string(),
                format: SubtitleFormat::Text,
                codec: x.codec.clone(),
                language: x.language.clone(),
                title: None,
                is_default: false,
                is_forced: x.is_forced,
                is_hearing_impaired: x.is_hearing_impaired,
                is_commentary: false,
                external: true,
                styled: is_styled_subtitle(&x.codec),
                url: Some(url(key)),
                native_url: native_url(key, &x.codec),
            }
        });
    embedded.chain(external).collect()
}

#[derive(Debug, thiserror::Error)]
pub enum ConvertError {
    #[error("cannot start ffmpeg ({path}): {source}")]
    Spawn {
        path: String,
        source: std::io::Error,
    },
    #[error("subtitle conversion timed out")]
    Timeout,
    #[error("subtitle conversion failed: {0}")]
    Failed(String),
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

impl ConvertError {
    /// The same error again, for every request that waited on one conversion.
    fn again(&self) -> Self {
        match self {
            Self::Spawn { path, source } => Self::Spawn {
                path: path.clone(),
                source: std::io::Error::new(source.kind(), source.to_string()),
            },
            Self::Timeout => Self::Timeout,
            Self::Failed(message) => Self::Failed(message.clone()),
            Self::Io(e) => Self::Io(std::io::Error::new(e.kind(), e.to_string())),
        }
    }
}

static TMP_COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Subtitle conversions and font extractions (the short ffmpeg runs outside a session's
/// encoders) running at once on the whole server. More wait their turn.
pub const MAX_RUNS: usize = 4;
static RUNS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(MAX_RUNS);

type InFlight = Arc<tokio::sync::OnceCell<Result<(), ConvertError>>>;
/// Cached conversions being made, by output path.
static IN_FLIGHT: LazyLock<Mutex<HashMap<PathBuf, InFlight>>> = LazyLock::new(Mutex::default);

/// Forgets an in-flight entry once it has a result (so a failure can be tried again later)
/// or nobody is left waiting for one.
struct Waiter<'a> {
    out: &'a Path,
    cell: InFlight,
}

impl Drop for Waiter<'_> {
    fn drop(&mut self) {
        let mut in_flight = IN_FLIGHT.lock().expect("not poisoned");
        let ours = in_flight
            .get(self.out)
            .is_some_and(|cell| Arc::ptr_eq(cell, &self.cell));
        // Two references: the map's and this one.
        if ours && (self.cell.initialized() || Arc::strong_count(&self.cell) <= 2) {
            in_flight.remove(self.out);
        }
    }
}

/// Runs `make` to produce `out`, unless a run for the same `out` is already in flight: then
/// this waits for that one and returns its result.
async fn merged(
    out: &Path,
    make: impl Future<Output = Result<(), ConvertError>>,
) -> Result<(), ConvertError> {
    let cell = IN_FLIGHT
        .lock()
        .expect("not poisoned")
        .entry(out.to_path_buf())
        .or_default()
        .clone();
    let waiter = Waiter { out, cell };
    match waiter.cell.get_or_init(|| make).await {
        Ok(()) => Ok(()),
        Err(e) => Err(e.again()),
    }
}

/// [`convert`] into a cache: nothing runs when `out` exists, and requests for the same `out`
/// that arrive while it's being made share one ffmpeg run and its result.
pub async fn convert_cached(
    ffmpeg: &str,
    input: &Path,
    stream: Option<i32>,
    target: Target,
    out: &Path,
    timeout: Duration,
) -> Result<(), ConvertError> {
    let exists = async || tokio::fs::try_exists(out).await.unwrap_or(false);
    if exists().await {
        return Ok(());
    }
    merged(out, async {
        // A run that finished between the check above and this one starting.
        if exists().await {
            return Ok(());
        }
        convert(ffmpeg, input, stream, target, out, timeout).await
    })
    .await
}

/// Target of a [`convert`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    WebVtt,
    /// ASS for libass burn-in (SRT and friends get a default style), or for a player that
    /// draws ASS itself.
    Ass,
    /// An image track (PGS) copied as is into a `.sup` file, for a player that draws it.
    Sup,
}

/// Converts one subtitle track to `out`: stream `stream` of `input`, or all of `input` (an
/// external subtitle file) when `stream` is `None`. Writes to a temporary file first, so
/// `out` only ever appears complete. At most [`MAX_RUNS`] of these run at once; `timeout`
/// covers the run, not the wait for a turn.
///
/// Embedded tracks are read by demuxing the whole file, which takes a while for big files on
/// slow storage; results should be cached.
pub async fn convert(
    ffmpeg: &str,
    input: &Path,
    stream: Option<i32>,
    target: Target,
    out: &Path,
    timeout: Duration,
) -> Result<(), ConvertError> {
    if let Some(dir) = out.parent() {
        tokio::fs::create_dir_all(dir).await?;
    }
    let tmp = out.with_extension(format!(
        "tmp{}-{}",
        std::process::id(),
        TMP_COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    let (codec, format) = match target {
        Target::WebVtt => ("webvtt", "webvtt"),
        Target::Ass => ("ass", "ass"),
        Target::Sup => ("copy", "sup"),
    };
    let mut cmd = Command::new(ffmpeg);
    cmd.args(["-hide_banner", "-nostdin", "-loglevel", "error", "-y"]);
    if stream.is_none() && target != Target::Sup {
        // External files from the wild: not UTF-8 is most often Windows-1252.
        let bytes = tokio::fs::read(input).await?;
        let text = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&bytes);
        if std::str::from_utf8(text).is_err() {
            cmd.args(["-sub_charenc", "WINDOWS-1252"]);
        }
    }
    cmd.args(INPUT_PROTOCOLS).arg("-i").arg(input);
    cmd.args([
        "-map",
        &format!("0:{}", stream.map_or("s:0".to_owned(), |i| i.to_string())),
    ]);
    cmd.args(["-map_metadata", "-1", "-c:s", codec, "-f", format]);
    cmd.arg(&tmp);
    cmd.kill_on_drop(true).stdin(std::process::Stdio::null());
    let _turn = RUNS.acquire().await.expect("never closed");
    let output = cmd.output();
    let result = match tokio::time::timeout(timeout, output).await {
        Err(_) => Err(ConvertError::Timeout),
        Ok(Err(source)) => Err(ConvertError::Spawn {
            path: ffmpeg.to_owned(),
            source,
        }),
        Ok(Ok(o)) if !o.status.success() => Err(ConvertError::Failed(
            String::from_utf8_lossy(&o.stderr)
                .lines()
                .last()
                .unwrap_or("ffmpeg exited with an error")
                .to_owned(),
        )),
        Ok(Ok(_)) => Ok(()),
    };
    match result {
        Ok(()) => Ok(tokio::fs::rename(&tmp, out).await?),
        Err(e) => {
            let _ = tokio::fs::remove_file(&tmp).await;
            Err(e)
        }
    }
}

/// Fonts embedded in a Matroska file (as attachments), extracted into `dir` so libass can
/// render ASS subtitles with the fonts they were authored with. Best effort: failures leave
/// libass with the system fonts.
pub async fn extract_fonts(ffmpeg: &str, input: &Path, dir: &Path) -> std::io::Result<usize> {
    tokio::fs::create_dir_all(dir).await?;
    // ffmpeg dumps attachments while opening the input, into the working directory, and then
    // complains that there's no output. That error is expected.
    let input = std::path::absolute(input)?;
    let _turn = RUNS.acquire().await.expect("never closed");
    let _ = Command::new(ffmpeg)
        .args(["-hide_banner", "-nostdin", "-loglevel", "quiet", "-y"])
        .args(["-dump_attachment:t", ""])
        .args(INPUT_PROTOCOLS)
        .arg("-i")
        .arg(&input)
        .current_dir(dir)
        .kill_on_drop(true)
        .stdin(std::process::Stdio::null())
        .output()
        .await?;
    let mut fonts = 0;
    let mut entries = tokio::fs::read_dir(dir).await?;
    while let Some(e) = entries.next_entry().await? {
        let name = e.file_name().to_string_lossy().to_ascii_lowercase();
        if [".ttf", ".otf", ".ttc", ".woff", ".woff2"]
            .iter()
            .any(|ext| name.ends_with(ext))
        {
            fonts += 1;
        } else {
            // Attachments that aren't fonts (cover art, ...).
            let _ = tokio::fs::remove_file(e.path()).await;
        }
    }
    Ok(fonts)
}

/// Where a cached conversion (`ext`: `vtt`, `ass`, `sup`) lives. The key includes the
/// source's modification time, so replaced files are converted again.
pub fn cache_path(
    cache_dir: &Path,
    file_id: i64,
    key: SubtitleKey,
    source_mtime_ms: i64,
    ext: &str,
) -> PathBuf {
    cache_dir
        .join(file_id.to_string())
        .join(format!("{key}-{source_mtime_ms}.{ext}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sub(index: i32, codec: &str) -> MediaStream {
        MediaStream {
            index,
            kind: Some(StreamKind::Subtitle),
            codec: Some(codec.into()),
            profile: None,
            language: Some("eng".into()),
            title: None,
            is_default: index == 2,
            is_forced: false,
            is_hearing_impaired: false,
            is_commentary: false,
            width: None,
            height: None,
            frame_rate: None,
            pix_fmt: None,
            bit_depth: None,
            color_primaries: None,
            color_transfer: None,
            hdr: None,
            channels: None,
            channel_layout: None,
            sample_rate: None,
            bitrate: None,
        }
    }

    #[tokio::test]
    async fn identical_conversions_in_flight_share_one_run() {
        let out = Path::new("/merged-test/1/s2-0.vtt");
        let runs = std::sync::atomic::AtomicUsize::new(0);
        let (release, held) = tokio::sync::oneshot::channel::<()>();
        let leader = merged(out, async {
            runs.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let _ = held.await;
            Err(ConvertError::Failed("no such stream".into()))
        });
        let follower = || {
            merged(out, async {
                runs.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                Ok(())
            })
        };
        let all = async { tokio::join!(leader, follower(), follower()) };
        let release = async {
            // Let the three get as far as they can first: one runs, two wait for it.
            for _ in 0..10 {
                tokio::task::yield_now().await;
            }
            release.send(()).unwrap();
        };
        let ((a, b, c), ()) = tokio::join!(all, release);
        assert_eq!(runs.load(std::sync::atomic::Ordering::Relaxed), 1);
        for result in [a, b, c] {
            assert!(
                matches!(&result, Err(ConvertError::Failed(m)) if m == "no such stream"),
                "{result:?}"
            );
        }
        // The finished run is forgotten: the next request tries again.
        follower().await.unwrap();
        assert_eq!(runs.load(std::sync::atomic::Ordering::Relaxed), 2);
        assert!(!IN_FLIGHT.lock().unwrap().contains_key(out));
    }

    #[test]
    fn keys_round_trip() {
        for key in [SubtitleKey::Stream(3), SubtitleKey::External(17)] {
            assert_eq!(SubtitleKey::parse(&key.to_string()), Some(key));
        }
        for bad in ["", "s", "x-", "q1", "s1.vtt"] {
            assert_eq!(SubtitleKey::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn lists_text_image_and_external_tracks() {
        let streams = [
            sub(2, "subrip"),
            sub(3, "hdmv_pgs_subtitle"),
            sub(4, "ass"),
            sub(5, "eia_608"),
        ];
        let externals = [ExternalSubtitle {
            id: 9,
            file_id: 7,
            path: "/m/a.fr.srt".into(),
            codec: "srt".into(),
            language: Some("fre".into()),
            is_forced: true,
            is_hearing_impaired: false,
        }];
        let t = tracks(1, 7, &streams, &externals, &[]);
        let keys: Vec<_> = t.iter().map(|t| t.key.as_str()).collect();
        assert_eq!(keys, ["s2", "s3", "s4", "x9"]);
        assert!(t.iter().all(|t| t.native_url.is_none()));
        assert_eq!(
            t[0].url.as_deref(),
            Some("/api/v1/items/1/files/7/subtitles/s2.vtt")
        );
        assert!(t[0].is_default);
        assert_eq!(
            (t[1].format, t[1].url.as_deref()),
            (SubtitleFormat::Image, None)
        );
        assert!(t[2].styled && !t[0].styled);
        assert!(t[3].external && t[3].is_forced);
    }

    #[test]
    fn originals_for_formats_the_player_draws() {
        let streams = [
            sub(2, "subrip"),
            sub(3, "hdmv_pgs_subtitle"),
            sub(4, "ass"),
            sub(5, "dvd_subtitle"),
        ];
        let urls = |native: &[&str]| {
            let native: Vec<String> = native.iter().map(|s| s.to_string()).collect();
            tracks(1, 7, &streams, &[], &native)
                .into_iter()
                .map(|t| t.native_url)
                .collect::<Vec<_>>()
        };
        let base = "/api/v1/items/1/files/7/subtitles";
        assert_eq!(
            urls(&["ass", "pgs"]),
            [
                None,
                Some(format!("{base}/s3.sup")),
                Some(format!("{base}/s4.ass")),
                None
            ]
        );
        assert_eq!(
            urls(&["ass"]),
            [None, None, Some(format!("{base}/s4.ass")), None]
        );
    }
}
