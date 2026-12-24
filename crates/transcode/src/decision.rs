//! Deciding how a client plays a file: as-is, remuxed into HLS, or transcoded.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use truckbed_core::model::StreamKind;
use truckbed_db::items::{MediaFile, MediaStream};
use utoipa::ToSchema;

use crate::ladder::{MIN_VIDEO_BITRATE, RUNG_HEIGHTS};

/// What a client can decode, as reported by the client itself.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", default)]
pub struct ClientCapabilities {
    /// Containers it plays directly from a URL: `mp4`, `webm`, `mkv`, ...
    pub containers: Vec<String>,
    /// Video codecs: `h264`, `hevc`, `av1`, `vp9`.
    pub video_codecs: Vec<String>,
    /// Audio codecs: `aac`, `mp3`, `opus`, `flac`, `ac3`, `eac3`.
    pub audio_codecs: Vec<String>,
    /// Plays HLS with fMP4 segments (natively or through Media Source Extensions).
    pub hls: bool,
    /// Can show HDR10/HLG: HDR video may be sent as it is. Without it, HDR video is converted
    /// to SDR. A video converted for another reason is always SDR.
    pub hdr: bool,
    pub max_height: Option<u32>,
    /// Total bits per second the connection should carry.
    pub max_bitrate: Option<u64>,
    pub max_audio_channels: Option<u32>,
    /// Its HLS player can switch video codec mid-stream (with Media Source Extensions:
    /// `SourceBuffer.changeType`). Without it, a remuxed HEVC/AV1/VP9 video gets no
    /// lower H.264 renditions, since stepping down to one would stall the player.
    pub codec_switch: bool,
    /// Subtitle formats its player draws itself, besides WebVTT: `ass` (keeps ASS/SSA
    /// styling) and `pgs` (Blu-ray image subtitles). Tracks in these formats get a
    /// `nativeUrl` with the original, so they don't need burning in.
    pub subtitle_formats: Vec<String>,
}

impl Default for ClientCapabilities {
    fn default() -> Self {
        Self {
            containers: vec!["mp4".into()],
            video_codecs: vec!["h264".into()],
            audio_codecs: vec!["aac".into(), "mp3".into()],
            hls: true,
            hdr: false,
            max_height: None,
            max_bitrate: None,
            max_audio_channels: Some(2),
            codec_switch: true,
            subtitle_formats: Vec::new(),
        }
    }
}

impl ClientCapabilities {
    fn video(&self, codec: &str) -> bool {
        self.video_codecs
            .iter()
            .any(|c| c.eq_ignore_ascii_case(codec))
    }

    fn audio(&self, codec: &str) -> bool {
        self.audio_codecs
            .iter()
            .any(|c| c.eq_ignore_ascii_case(codec))
    }
}

pub use truckbed_core::model::PlayMode;

/// Why a file can't be played as-is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    ContainerNotSupported,
    VideoCodecNotSupported,
    VideoBitDepthNotSupported,
    HdrNotSupported,
    ResolutionTooHigh,
    /// Above the client's own bitrate limit (`maxBitrate`).
    BitrateTooHigh,
    /// Above the server's limit for streams outside the local networks
    /// ([`Request::remote_max_bitrate`]).
    RemoteBitrateLimit,
    AudioCodecNotSupported,
    TooManyAudioChannels,
    /// A non-default audio track was picked; files played as-is only give the default one.
    AudioTrackSelected,
    SubtitleBurnIn,
    /// Stream copy needs the file's keyframe index, which isn't built yet.
    NoKeyframeIndex,
    TranscodeRequested,
    /// The client asked for a stream that can switch quality ([`Request::adaptive`]): played
    /// as-is (or as a copy this client can't switch away from), it has nothing to switch to.
    AdaptiveRequested,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", tag = "action")]
pub enum VideoPlan {
    Copy,
    Encode {
        /// Output codec (`h264`).
        codec: String,
        width: u32,
        height: u32,
        /// Peak bits per second.
        bitrate: u64,
        /// HDR source, converted to SDR: a converted video is always SDR.
        tonemap: bool,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", tag = "action")]
pub enum AudioPlan {
    Copy,
    Encode {
        codec: String,
        channels: u32,
        bitrate: u64,
    },
}

/// The chosen way to play a file.
#[derive(Debug, Clone, PartialEq)]
pub struct Decision {
    pub mode: PlayMode,
    pub reasons: Vec<Reason>,
    /// Source stream index of the video.
    pub video_index: i32,
    pub video: VideoPlan,
    /// Source stream index of the audio, if the file has any.
    pub audio_index: Option<i32>,
    pub audio: Option<AudioPlan>,
    /// A subtitle drawn into the picture.
    pub burn: Option<Burn>,
    /// Subtitle timing adjustment in milliseconds; positive values delay captions.
    pub subtitle_offset_ms: i64,
}

/// A subtitle drawn into the picture (forces a transcode).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Burn {
    /// An image subtitle stream of the input, overlaid on the video.
    Image { index: i32 },
    /// A text subtitle stream of the input, rendered with libass.
    TextStream { index: i32 },
    /// An external text subtitle file, rendered with libass.
    TextFile { id: i64, path: PathBuf },
}

impl Burn {
    /// The `s<index>`/`x<id>` key of the burned track.
    pub fn key(&self) -> crate::subtitles::SubtitleKey {
        use crate::subtitles::SubtitleKey;
        match self {
            Self::Image { index } | Self::TextStream { index } => SubtitleKey::Stream(*index),
            Self::TextFile { id, .. } => SubtitleKey::External(*id),
        }
    }
}

/// A subtitle to burn in, as requested.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BurnSource {
    Stream(i32),
    /// An external text file (already looked up by the caller).
    File {
        id: i64,
        path: PathBuf,
    },
}

/// User and server choices that shape the decision.
#[derive(Debug, Clone, Default)]
pub struct Request {
    pub audio_index: Option<i32>,
    pub burn_subtitle: Option<BurnSource>,
    pub force_transcode: bool,
    /// Stream with lower renditions to switch to (ABR) instead of the file as it is: never
    /// direct play, and re-encode a copied video whose renditions this client couldn't switch
    /// between. The caller sets it only when the server offers more than one rendition.
    pub adaptive: bool,
    pub has_keyframes: bool,
    /// Server-wide cap on transcode height.
    pub max_transcode_height: Option<u32>,
    /// Bits per second a remote playback may be sent (`playback.remote_max_bitrate_mbps`),
    /// for a playback from outside the local networks. It caps what is sent like the
    /// client's own `max_bitrate` does.
    pub remote_max_bitrate: Option<u64>,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum DecisionError {
    #[error("the file has no video stream")]
    NoVideo,
    #[error("no such audio stream")]
    NoSuchAudio,
    #[error("no such subtitle stream")]
    NoSuchSubtitle,
    #[error("this subtitle format can't be shown")]
    UnsupportedSubtitle,
    #[error("this client can't play HLS, and the file can't be played as-is")]
    NeedsHls,
}

/// Maps an ffprobe format name to the short container name clients report.
pub fn container_name(format: &str, streams: &[MediaStream]) -> &'static str {
    let f = format.to_ascii_lowercase();
    if f.contains("mp4") || f.contains("mov") {
        "mp4"
    } else if f.contains("matroska") || f.contains("webm") {
        let webm_codecs = streams.iter().all(|s| match s.kind {
            Some(StreamKind::Video) => matches!(s.codec.as_deref(), Some("vp8" | "vp9" | "av1")),
            Some(StreamKind::Audio) => matches!(s.codec.as_deref(), Some("opus" | "vorbis")),
            Some(StreamKind::Subtitle) => s.codec.as_deref() == Some("webvtt"),
            _ => true,
        });
        if webm_codecs { "webm" } else { "mkv" }
    } else if f.contains("avi") {
        "avi"
    } else if f.contains("mpegts") {
        "ts"
    } else {
        "other"
    }
}

/// Whether a seek in this container (an ffprobe format name) finds a position in the file
/// rather than a keyframe: MPEG transport and program streams have no index. Video read from
/// there has no picture until the next keyframe.
pub fn seeks_by_position(format: Option<&str>) -> bool {
    format.is_some_and(|f| f.split(',').any(|name| matches!(name, "mpegts" | "mpeg")))
}

/// Codecs that can go into fMP4 HLS segments as they are.
fn copyable_video(codec: &str) -> bool {
    matches!(codec, "h264" | "hevc" | "av1")
}

fn copyable_audio(codec: &str) -> bool {
    matches!(codec, "aac" | "opus" | "flac" | "ac3" | "eac3")
}

/// Image-based subtitle codecs, which can't be converted to text.
pub fn is_image_subtitle(codec: &str) -> bool {
    matches!(
        codec,
        "hdmv_pgs_subtitle" | "dvd_subtitle" | "dvb_subtitle" | "xsub"
    )
}

/// Peak video bitrate for a transcode to `height` lines.
pub fn video_bitrate_for(height: u32) -> u64 {
    match height {
        h if h > 1440 => 20_000_000,
        h if h > 1080 => 12_000_000,
        h if h > 720 => 8_000_000,
        h if h > 480 => 4_000_000,
        h if h > 360 => 2_000_000,
        _ => 1_000_000,
    }
}

/// The height to convert to when the video may take `budget` bits per second: `height` if that
/// is at least half of what the size is usually given ([`video_bitrate_for`]), else the
/// largest smaller rung it is enough for, or the smallest there is.
fn height_for(height: u32, budget: u64) -> u32 {
    let carries = |h: u32| video_bitrate_for(h) / 2 <= budget;
    if carries(height) {
        return height;
    }
    let mut lower = RUNG_HEIGHTS.into_iter().filter(|h| *h < height);
    lower
        .clone()
        .find(|h| carries(*h))
        .or_else(|| lower.next_back())
        .unwrap_or(height)
}

fn even(x: u32) -> u32 {
    (x / 2 * 2).max(2)
}

pub fn decide(
    file: &MediaFile,
    streams: &[MediaStream],
    caps: &ClientCapabilities,
    req: &Request,
) -> Result<Decision, DecisionError> {
    let video = streams
        .iter()
        .find(|s| s.kind == Some(StreamKind::Video))
        .ok_or(DecisionError::NoVideo)?;
    let audios: Vec<&MediaStream> = streams
        .iter()
        .filter(|s| s.kind == Some(StreamKind::Audio))
        .collect();
    let default_audio = audios
        .iter()
        .find(|s| s.is_default)
        .or_else(|| audios.first())
        .copied();
    let audio = match req.audio_index {
        Some(i) => Some(
            *audios
                .iter()
                .find(|s| s.index == i)
                .ok_or(DecisionError::NoSuchAudio)?,
        ),
        None => default_audio,
    };
    let burn = match &req.burn_subtitle {
        None => None,
        Some(BurnSource::File { id, path }) => Some(Burn::TextFile {
            id: *id,
            path: path.clone(),
        }),
        Some(BurnSource::Stream(i)) => {
            let s = streams
                .iter()
                .find(|s| s.index == *i && s.kind == Some(StreamKind::Subtitle))
                .ok_or(DecisionError::NoSuchSubtitle)?;
            let codec = s.codec.as_deref().unwrap_or("");
            Some(if is_image_subtitle(codec) {
                Burn::Image { index: *i }
            } else if crate::subtitles::is_text_subtitle(codec) {
                Burn::TextStream { index: *i }
            } else {
                return Err(DecisionError::UnsupportedSubtitle);
            })
        }
    };

    let vcodec = video.codec.as_deref().unwrap_or("");
    let height = video.height.unwrap_or(0).max(0) as u32;
    let width = video.width.unwrap_or(0).max(0) as u32;
    let bit_depth = video.bit_depth.unwrap_or(8);

    // Reasons the video stream itself can't be sent as it is.
    let mut video_reasons = Vec::new();
    if !caps.video(vcodec) {
        video_reasons.push(Reason::VideoCodecNotSupported);
    }
    // Browsers decode 8-bit H.264 only; 10-bit is fine for HEVC/AV1 where supported.
    if vcodec == "h264" && bit_depth > 8 {
        video_reasons.push(Reason::VideoBitDepthNotSupported);
    }
    if video.hdr.is_some() && !caps.hdr {
        video_reasons.push(Reason::HdrNotSupported);
    }
    if caps.max_height.is_some_and(|m| height > m) {
        video_reasons.push(Reason::ResolutionTooHigh);
    }
    if let (Some(max), Some(br)) = (caps.max_bitrate, file.bitrate)
        && br as u64 > max
    {
        video_reasons.push(Reason::BitrateTooHigh);
    }
    if let (Some(max), Some(br)) = (req.remote_max_bitrate, file.bitrate)
        && br as u64 > max
    {
        video_reasons.push(Reason::RemoteBitrateLimit);
    }
    // What the connection may carry: the lower of the client's and the server's limits.
    let max_bitrate = match (caps.max_bitrate, req.remote_max_bitrate) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    };
    if burn.is_some() {
        video_reasons.push(Reason::SubtitleBurnIn);
    }
    if req.force_transcode {
        video_reasons.push(Reason::TranscodeRequested);
    }
    // Only an HLS session has renditions; a client without HLS gets what it can play.
    let adaptive = req.adaptive && caps.hls;
    // The lower renditions are H.264: below a copied video in another codec they'd change the
    // codec mid-stream, which this client can't (`ladder` would offer the copy alone).
    if adaptive && video_reasons.is_empty() && vcodec != "h264" && !caps.codec_switch {
        video_reasons.push(Reason::AdaptiveRequested);
    }

    let mut audio_reasons = Vec::new();
    let max_channels = caps.max_audio_channels.unwrap_or(2).max(1);
    if let Some(a) = audio {
        let codec = a.codec.as_deref().unwrap_or("");
        if !caps.audio(codec) {
            audio_reasons.push(Reason::AudioCodecNotSupported);
        }
        if a.channels.unwrap_or(2).max(1) as u32 > max_channels {
            audio_reasons.push(Reason::TooManyAudioChannels);
        }
    }
    let picked_other_audio = audio.map(|a| a.index) != default_audio.map(|a| a.index);

    let container = container_name(file.container.as_deref().unwrap_or(""), streams);
    let container_ok = caps.containers.iter().any(|c| c == container);

    // Into HLS segments only some codecs can be copied, whatever the client plays.
    let audio_copyable = audio.is_some_and(|a| copyable_audio(a.codec.as_deref().unwrap_or("")));
    let video_copyable = copyable_video(vcodec);
    let audio_plan = |reasons: &[Reason]| {
        audio.map(|a| {
            if reasons.is_empty() && audio_copyable {
                AudioPlan::Copy
            } else {
                let channels = (a.channels.unwrap_or(2).max(1) as u32).min(max_channels);
                let channels = if channels > 2 { 6 } else { channels };
                AudioPlan::Encode {
                    codec: "aac".into(),
                    channels,
                    bitrate: if channels > 2 { 384_000 } else { 192_000 },
                }
            }
        })
    };

    if video_reasons.is_empty()
        && audio_reasons.is_empty()
        && container_ok
        && !picked_other_audio
        && !adaptive
    {
        return Ok(Decision {
            mode: PlayMode::Direct,
            reasons: Vec::new(),
            video_index: video.index,
            video: VideoPlan::Copy,
            audio_index: audio.map(|a| a.index),
            audio: audio.map(|_| AudioPlan::Copy),
            burn: None,
            subtitle_offset_ms: 0,
        });
    }
    if !caps.hls {
        return Err(DecisionError::NeedsHls);
    }

    let mut reasons = Vec::new();
    if !container_ok {
        reasons.push(Reason::ContainerNotSupported);
    }
    if picked_other_audio {
        reasons.push(Reason::AudioTrackSelected);
    }
    reasons.extend(video_reasons.iter().copied());
    reasons.extend(audio_reasons.iter().copied());
    if adaptive && reasons.is_empty() {
        // Nothing else keeps it from playing as-is: it's repackaged only to switch quality.
        reasons.push(Reason::AdaptiveRequested);
    }

    if video_reasons.is_empty() && video_copyable && req.has_keyframes {
        return Ok(Decision {
            mode: PlayMode::Remux,
            reasons,
            video_index: video.index,
            video: VideoPlan::Copy,
            audio_index: audio.map(|a| a.index),
            audio: audio_plan(&audio_reasons),
            burn: None,
            subtitle_offset_ms: 0,
        });
    }
    if video_reasons.is_empty() && video_copyable {
        reasons.push(Reason::NoKeyframeIndex);
    } else if video_reasons.is_empty() {
        reasons.push(Reason::VideoCodecNotSupported);
    }

    let mut target_h = if height == 0 { 1080 } else { height };
    if let Some(m) = caps.max_height {
        target_h = target_h.min(m);
    }
    if let Some(m) = req.max_transcode_height {
        target_h = target_h.min(m);
    }
    let audio_bits = match audio_plan(&audio_reasons) {
        Some(AudioPlan::Encode { bitrate, .. }) => bitrate,
        Some(AudioPlan::Copy) => audio.and_then(|a| a.bitrate).unwrap_or(640_000) as u64,
        None => 0,
    };
    let budget = max_bitrate.map(|max| max.saturating_sub(audio_bits).max(MIN_VIDEO_BITRATE));
    if let Some(budget) = budget {
        target_h = height_for(target_h, budget);
    }
    let bitrate = video_bitrate_for(target_h).min(budget.unwrap_or(u64::MAX));
    let target_h = even(target_h);
    let target_w = if width > 0 && height > 0 {
        even((u64::from(width) * u64::from(target_h) / u64::from(height)) as u32)
    } else {
        even(target_h * 16 / 9)
    };

    Ok(Decision {
        mode: PlayMode::Transcode,
        reasons,
        video_index: video.index,
        video: VideoPlan::Encode {
            codec: "h264".into(),
            width: target_w,
            height: target_h,
            bitrate,
            // The output is 8-bit H.264, whatever the client could show.
            tonemap: video.hdr.is_some(),
        },
        audio_index: audio.map(|a| a.index),
        audio: audio_plan(&audio_reasons),
        burn,
        subtitle_offset_ms: 0,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(crate) fn stream(index: i32, kind: StreamKind, codec: &str) -> MediaStream {
        MediaStream {
            index,
            kind: Some(kind),
            codec: Some(codec.into()),
            profile: None,
            language: None,
            title: None,
            is_default: false,
            is_forced: false,
            is_hearing_impaired: false,
            is_commentary: false,
            width: (kind == StreamKind::Video).then_some(1920),
            height: (kind == StreamKind::Video).then_some(1080),
            frame_rate: (kind == StreamKind::Video).then_some(23.976),
            pix_fmt: None,
            bit_depth: (kind == StreamKind::Video).then_some(8),
            color_primaries: None,
            color_transfer: None,
            hdr: None,
            channels: (kind == StreamKind::Audio).then_some(2),
            channel_layout: None,
            sample_rate: None,
            bitrate: None,
        }
    }

    pub(crate) fn file(container: &str) -> MediaFile {
        MediaFile {
            id: 1,
            item_id: 1,
            path: "/m/a.mkv".into(),
            size: 1,
            mtime_ms: 0,
            container: Some(container.into()),
            duration_ms: Some(60_000),
            bitrate: Some(6_000_000),
            probed_at: Some(1),
            probe_error: None,
            keyframes_at: Some(1),
        }
    }

    fn browser() -> ClientCapabilities {
        ClientCapabilities {
            containers: vec!["mp4".into(), "webm".into()],
            video_codecs: vec!["h264".into(), "vp9".into(), "av1".into()],
            audio_codecs: vec!["aac".into(), "mp3".into(), "opus".into(), "flac".into()],
            ..Default::default()
        }
    }

    fn keyed() -> Request {
        Request {
            has_keyframes: true,
            ..Default::default()
        }
    }

    #[test]
    fn mp4_h264_aac_plays_directly() {
        let s = [
            stream(0, StreamKind::Video, "h264"),
            stream(1, StreamKind::Audio, "aac"),
        ];
        let d = decide(&file("mov,mp4,m4a,3gp,3g2,mj2"), &s, &browser(), &keyed()).unwrap();
        assert_eq!(d.mode, PlayMode::Direct);
    }

    #[test]
    fn adaptive_requests_get_a_stream_with_renditions() {
        let adaptive = Request {
            adaptive: true,
            ..keyed()
        };
        // A file it would play as-is is repackaged, so lower renditions can go under it.
        let h264 = [
            stream(0, StreamKind::Video, "h264"),
            stream(1, StreamKind::Audio, "aac"),
        ];
        let mp4 = file("mov,mp4,m4a,3gp,3g2,mj2");
        let d = decide(&mp4, &h264, &browser(), &adaptive).unwrap();
        assert_eq!(d.mode, PlayMode::Remux);
        assert_eq!(d.reasons, vec![Reason::AdaptiveRequested]);
        assert_eq!(d.audio, Some(AudioPlan::Copy));
        // A file remuxed anyway keeps its own reasons.
        let mkv = file("matroska,webm");
        let d = decide(&mkv, &h264, &browser(), &adaptive).unwrap();
        assert_eq!(
            (d.mode, d.reasons),
            (PlayMode::Remux, vec![Reason::ContainerNotSupported])
        );
        // HEVC for a client that can't switch codec mid-stream: re-encoded, since H.264
        // renditions under a copy would stall it.
        let hevc = [
            stream(0, StreamKind::Video, "hevc"),
            stream(1, StreamKind::Audio, "aac"),
        ];
        let stuck = ClientCapabilities {
            video_codecs: vec!["h264".into(), "hevc".into()],
            codec_switch: false,
            ..browser()
        };
        let d = decide(&mp4, &hevc, &stuck, &adaptive).unwrap();
        assert_eq!(d.mode, PlayMode::Transcode);
        assert_eq!(d.reasons, vec![Reason::AdaptiveRequested]);
        // One that can switch keeps the copy on top.
        let switches = ClientCapabilities {
            codec_switch: true,
            ..stuck.clone()
        };
        assert_eq!(
            decide(&mp4, &hevc, &switches, &adaptive).unwrap().mode,
            PlayMode::Remux
        );
        // Without HLS there's nothing adaptive to give: as before.
        let no_hls = ClientCapabilities {
            hls: false,
            ..browser()
        };
        assert_eq!(
            decide(&mp4, &h264, &no_hls, &adaptive).unwrap().mode,
            PlayMode::Direct
        );
    }

    #[test]
    fn mkv_is_remuxed_and_ac3_converted() {
        let mut ac3 = stream(1, StreamKind::Audio, "ac3");
        ac3.channels = Some(6);
        let s = [stream(0, StreamKind::Video, "h264"), ac3];
        let d = decide(&file("matroska,webm"), &s, &browser(), &keyed()).unwrap();
        assert_eq!(d.mode, PlayMode::Remux);
        assert_eq!(
            d.reasons,
            vec![
                Reason::ContainerNotSupported,
                Reason::AudioCodecNotSupported,
                Reason::TooManyAudioChannels
            ]
        );
        assert_eq!(
            d.audio,
            Some(AudioPlan::Encode {
                codec: "aac".into(),
                channels: 2,
                bitrate: 192_000
            })
        );
        // Without a keyframe index the video has to be re-encoded.
        let d = decide(&file("matroska,webm"), &s, &browser(), &Request::default()).unwrap();
        assert_eq!(d.mode, PlayMode::Transcode);
        assert!(d.reasons.contains(&Reason::NoKeyframeIndex));
    }

    #[test]
    fn picking_a_second_audio_track_needs_hls() {
        let mut a1 = stream(1, StreamKind::Audio, "aac");
        a1.is_default = true;
        let s = [
            stream(0, StreamKind::Video, "h264"),
            a1,
            stream(2, StreamKind::Audio, "aac"),
        ];
        let req = Request {
            audio_index: Some(2),
            ..keyed()
        };
        let d = decide(&file("mov,mp4"), &s, &browser(), &req).unwrap();
        assert_eq!(d.mode, PlayMode::Remux);
        assert_eq!(d.reasons, vec![Reason::AudioTrackSelected]);
        assert_eq!(d.audio_index, Some(2));
        let bad = Request {
            audio_index: Some(9),
            ..keyed()
        };
        assert_eq!(
            decide(&file("mov,mp4"), &s, &browser(), &bad),
            Err(DecisionError::NoSuchAudio)
        );
    }

    #[test]
    fn hdr_hevc_is_tonemapped_and_capped() {
        let mut v = stream(0, StreamKind::Video, "hevc");
        v.width = Some(3840);
        v.height = Some(2160);
        v.bit_depth = Some(10);
        v.hdr = Some("hdr10".into());
        let s = [v, stream(1, StreamKind::Audio, "eac3")];
        let caps = ClientCapabilities {
            max_height: Some(1080),
            max_bitrate: Some(5_000_000),
            ..browser()
        };
        let d = decide(&file("matroska,webm"), &s, &caps, &keyed()).unwrap();
        assert_eq!(d.mode, PlayMode::Transcode);
        assert_eq!(
            d.video,
            VideoPlan::Encode {
                codec: "h264".into(),
                width: 1920,
                height: 1080,
                bitrate: 4_808_000,
                tonemap: true
            }
        );
        assert!(d.reasons.contains(&Reason::HdrNotSupported));
        assert!(d.reasons.contains(&Reason::ResolutionTooHigh));
    }

    #[test]
    fn the_remote_limit_caps_like_the_clients_own() {
        let s = [
            stream(0, StreamKind::Video, "h264"),
            stream(1, StreamKind::Audio, "aac"),
        ];
        // The file is 6 Mbit/s.
        let remote = |mbps: u64| Request {
            remote_max_bitrate: Some(mbps * 1_000_000),
            ..keyed()
        };
        let d = decide(&file("mov,mp4"), &s, &browser(), &remote(8)).unwrap();
        assert_eq!(d.mode, PlayMode::Direct, "under the limit: played as it is");

        let d = decide(&file("mov,mp4"), &s, &browser(), &remote(3)).unwrap();
        assert_eq!(d.mode, PlayMode::Transcode);
        assert_eq!(d.reasons, [Reason::RemoteBitrateLimit]);
        let VideoPlan::Encode {
            bitrate, height, ..
        } = d.video
        else {
            panic!("converted: {:?}", d.video);
        };
        assert_eq!(
            bitrate,
            3_000_000 - 640_000,
            "the limit, less the copied audio (640 kbit/s when its bitrate isn't known)"
        );
        assert_eq!(height, 720, "a size this bitrate can carry");
        let ladder = crate::ladder::ladder(
            &d,
            &crate::ladder::LadderSource {
                width: 1920,
                height: 1080,
                hdr: false,
                bitrate: Some(6_000_000),
                h264: true,
                codec_switch: true,
            },
            4,
        );
        assert!(ladder.len() > 1);
        for rung in &ladder {
            let VideoPlan::Encode { bitrate, .. } = rung.video else {
                panic!("{:?}", rung.video);
            };
            assert!(bitrate <= 3_000_000, "{bitrate}");
        }

        // The lower limit wins, and each one over says so.
        let caps = ClientCapabilities {
            max_bitrate: Some(2_000_000),
            ..browser()
        };
        let d = decide(&file("mov,mp4"), &s, &caps, &remote(3)).unwrap();
        assert_eq!(
            d.reasons,
            [Reason::BitrateTooHigh, Reason::RemoteBitrateLimit]
        );
        assert!(matches!(d.video, VideoPlan::Encode { bitrate, .. } if bitrate == 1_360_000));
        let d = decide(&file("mov,mp4"), &s, &browser(), &remote(8)).unwrap();
        assert_eq!(d.mode, PlayMode::Direct);
    }

    #[test]
    fn converted_hdr_is_tone_mapped_for_every_client() {
        let mut v = stream(0, StreamKind::Video, "hevc");
        v.width = Some(3840);
        v.height = Some(2160);
        v.bit_depth = Some(10);
        v.hdr = Some("hdr10".into());
        let s = [v, stream(1, StreamKind::Audio, "aac")];
        let hdr = ClientCapabilities {
            video_codecs: vec!["h264".into(), "hevc".into()],
            hdr: true,
            ..browser()
        };
        let mkv = file("matroska,webm");
        // Shown as it is where it can be copied...
        let d = decide(&mkv, &s, &hdr, &keyed()).unwrap();
        assert_eq!((d.mode, &d.video), (PlayMode::Remux, &VideoPlan::Copy));
        // ... and SDR in every quality once it's converted: the output is 8-bit H.264.
        let req = Request {
            force_transcode: true,
            ..keyed()
        };
        let d = decide(&mkv, &s, &hdr, &req).unwrap();
        assert!(!d.reasons.contains(&Reason::HdrNotSupported));
        let source = crate::ladder::LadderSource {
            width: 3840,
            height: 2160,
            hdr: true,
            bitrate: Some(60_000_000),
            h264: false,
            codec_switch: true,
        };
        let ladder = crate::ladder::ladder(&d, &source, 4);
        assert_eq!(ladder.len(), 4);
        for rung in ladder {
            assert!(
                matches!(rung.video, VideoPlan::Encode { tonemap: true, .. }),
                "{:?}",
                rung.video
            );
        }
    }

    #[test]
    fn a_bitrate_limit_lowers_the_size_too() {
        let source = |width, height| {
            let mut v = stream(0, StreamKind::Video, "hevc");
            v.width = Some(width);
            v.height = Some(height);
            let mut a = stream(1, StreamKind::Audio, "aac");
            a.bitrate = Some(200_000);
            [v, a]
        };
        let sizes = |streams: &[MediaStream], limit: u64, caps: ClientCapabilities| {
            let req = Request {
                remote_max_bitrate: Some(limit),
                ..keyed()
            };
            let big = MediaFile {
                bitrate: Some(60_000_000),
                ..file("matroska,webm")
            };
            let d = decide(&big, streams, &caps, &req).unwrap();
            let source = crate::ladder::LadderSource {
                width: streams[0].width.unwrap() as u32,
                height: streams[0].height.unwrap() as u32,
                hdr: false,
                bitrate: Some(60_000_000),
                h264: false,
                codec_switch: true,
            };
            crate::ladder::ladder(&d, &source, 4)
                .into_iter()
                .map(|d| match d.video {
                    VideoPlan::Encode {
                        width,
                        height,
                        bitrate,
                        ..
                    } => (width, height, bitrate),
                    VideoPlan::Copy => panic!("{limit}: copied"),
                })
                .collect::<Vec<_>>()
        };
        let uhd = source(3840, 2160);
        // A 4K film at 4 Mbit/s: 720p, with lower qualities below it.
        assert_eq!(
            sizes(&uhd, 4_000_000, browser()),
            [
                (1280, 720, 3_800_000),
                (852, 480, 2_000_000),
                (640, 360, 1_000_000)
            ]
        );
        // Half of what a size is usually given is enough to keep it.
        assert_eq!(
            sizes(&uhd, 10_200_000, browser())[0],
            (3840, 2160, 10_000_000)
        );
        assert_eq!(
            sizes(&uhd, 10_100_000, browser())[0],
            (1920, 1080, 8_000_000)
        );
        // Never below the smallest size, nor above what the client takes.
        assert_eq!(sizes(&uhd, 500_000, browser()), [(640, 360, 300_000)]);
        let small = ClientCapabilities {
            max_height: Some(480),
            ..browser()
        };
        assert_eq!(sizes(&uhd, 4_000_000, small)[0], (852, 480, 2_000_000));
        // A video smaller than the smallest size keeps its own.
        assert_eq!(
            sizes(&source(426, 240), 500_000, browser()),
            [(426, 240, 300_000)]
        );
        // A wide film keeps its shape.
        assert_eq!(
            sizes(&source(1920, 800), 2_300_000, browser())[0],
            (1728, 720, 2_100_000)
        );
    }

    #[test]
    fn burn_in_and_containers() {
        let s = [
            stream(0, StreamKind::Video, "h264"),
            stream(1, StreamKind::Audio, "aac"),
            stream(2, StreamKind::Subtitle, "hdmv_pgs_subtitle"),
        ];
        let req = Request {
            burn_subtitle: Some(BurnSource::Stream(2)),
            ..keyed()
        };
        let d = decide(&file("mov,mp4"), &s, &browser(), &req).unwrap();
        assert_eq!(
            (d.mode, d.burn),
            (PlayMode::Transcode, Some(Burn::Image { index: 2 }))
        );
        assert_eq!(d.audio, Some(AudioPlan::Copy));
        let not_a_sub = Request {
            burn_subtitle: Some(BurnSource::Stream(1)),
            ..keyed()
        };
        assert_eq!(
            decide(&file("mov,mp4"), &s, &browser(), &not_a_sub),
            Err(DecisionError::NoSuchSubtitle)
        );

        let webm = [
            stream(0, StreamKind::Video, "vp9"),
            stream(1, StreamKind::Audio, "opus"),
        ];
        assert_eq!(container_name("matroska,webm", &webm), "webm");
        assert_eq!(container_name("matroska,webm", &s), "mkv");
        assert_eq!(
            decide(&file("matroska,webm"), &webm, &browser(), &keyed())
                .unwrap()
                .mode,
            PlayMode::Direct
        );
    }

    #[test]
    fn text_subtitles_burn_with_libass() {
        let s = [
            stream(0, StreamKind::Video, "h264"),
            stream(1, StreamKind::Audio, "aac"),
            stream(2, StreamKind::Subtitle, "ass"),
            stream(3, StreamKind::Subtitle, "eia_608"),
        ];
        let burn = |b| Request {
            burn_subtitle: Some(b),
            ..keyed()
        };
        let d = decide(
            &file("mov,mp4"),
            &s,
            &browser(),
            &burn(BurnSource::Stream(2)),
        )
        .unwrap();
        assert_eq!(d.burn, Some(Burn::TextStream { index: 2 }));
        assert!(d.reasons.contains(&Reason::SubtitleBurnIn));
        let file_burn = BurnSource::File {
            id: 5,
            path: "/m/a.fr.ass".into(),
        };
        let d = decide(&file("mov,mp4"), &s, &browser(), &burn(file_burn)).unwrap();
        assert_eq!(d.mode, PlayMode::Transcode);
        assert!(matches!(d.burn, Some(Burn::TextFile { id: 5, .. })));
        assert_eq!(
            decide(
                &file("mov,mp4"),
                &s,
                &browser(),
                &burn(BurnSource::Stream(3))
            ),
            Err(DecisionError::UnsupportedSubtitle)
        );
    }

    #[test]
    fn mpeg_streams_have_no_index() {
        assert!(seeks_by_position(Some("mpegts")) && seeks_by_position(Some("mpeg")));
        for other in ["matroska,webm", "mov,mp4,m4a,3gp,3g2,mj2", "avi"] {
            assert!(!seeks_by_position(Some(other)), "{other}");
        }
        assert!(!seeks_by_position(None));
    }

    #[test]
    fn legacy_codecs_transcode() {
        let s = [
            stream(0, StreamKind::Video, "mpeg4"),
            stream(1, StreamKind::Audio, "mp3"),
        ];
        let d = decide(&file("avi"), &s, &browser(), &keyed()).unwrap();
        assert_eq!(d.mode, PlayMode::Transcode);
        // MP3 plays in browsers, but isn't copied into HLS segments.
        assert!(matches!(d.audio, Some(AudioPlan::Encode { .. })));
        let no_hls = ClientCapabilities {
            hls: false,
            ..browser()
        };
        assert_eq!(
            decide(&file("avi"), &s, &no_hls, &keyed()),
            Err(DecisionError::NeedsHls)
        );
    }
}
