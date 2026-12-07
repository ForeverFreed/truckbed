//! What the transcoding hardware can do, as the GPU backends ([`crate::vaapi`],
//! [`crate::nvenc`]) find it at startup and the dashboard shows it.

use std::time::Duration;

use serde::Serialize;
use tokio::process::Command;
use utoipa::ToSchema;

/// A video codec a GPU backend can decode, by its ffprobe name. The backends' tables
/// ([`crate::vaapi`]'s VA profiles, [`crate::nvenc`]'s decoding tests) are written in these, so
/// this list is every codec a card can be found to decode, and the names the hardware
/// switches (`transcoding.hardware_decode_off`, `transcoding.hardware_encode_off`) accept.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum VideoCodec {
    H264,
    Hevc,
    Av1,
    Vp9,
    Vp8,
    Mpeg2,
    Mpeg4,
    Vc1,
}

impl VideoCodec {
    /// Every codec, in the order the hardware report lists them.
    pub const ALL: [Self; 8] = [
        Self::H264,
        Self::Hevc,
        Self::Av1,
        Self::Vp9,
        Self::Vp8,
        Self::Mpeg2,
        Self::Mpeg4,
        Self::Vc1,
    ];

    /// The ffprobe codec name.
    pub const fn name(self) -> &'static str {
        match self {
            Self::H264 => "h264",
            Self::Hevc => "hevc",
            Self::Av1 => "av1",
            Self::Vp9 => "vp9",
            Self::Vp8 => "vp8",
            Self::Mpeg2 => "mpeg2video",
            Self::Mpeg4 => "mpeg4",
            Self::Vc1 => "vc1",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|c| c.name() == name)
    }
}

/// The codecs the server encodes video to: H.264 on every backend.
pub const ENCODE_CODECS: [VideoCodec; 1] = [VideoCodec::H264];

/// What a GPU supports, as far as TruckBed cares.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct GpuCaps {
    /// Driver description (e.g. "Mesa Gallium driver 25.0.7 for AMD Radeon ...", or
    /// "NVIDIA 580.126.09, Quadro P1000").
    pub driver: String,
    /// Codecs the GPU decodes, with the highest bit depth (`hevc` 10 = Main10).
    pub decode: Vec<CodecDepth>,
    /// Codecs it encodes.
    pub encode: Vec<String>,
    /// HDR is tone-mapped on the GPU (`tonemap_vaapi` on Intel, `tonemap_opencl` on NVIDIA).
    /// Otherwise on the CPU.
    pub tonemap: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CodecDepth {
    pub codec: String,
    pub bit_depth: u32,
}

impl GpuCaps {
    pub fn decodes(&self, codec: &str, bit_depth: u32) -> bool {
        self.decode
            .iter()
            .any(|c| c.codec == codec && bit_depth <= c.bit_depth)
    }

    pub fn encodes(&self, codec: &str) -> bool {
        self.encode.iter().any(|c| c == codec)
    }
}

/// The transcoding hardware in use, for the dashboard.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct HardwareInfo {
    /// Encoder re-encoding video: `software`, `vaapi` or `nvenc`.
    pub encoder: String,
    /// The GPU device: a render node (VAAPI) or the card's model (NVENC). It is in use unless
    /// `encoder` is `software` (H.264 encoding on it turned off).
    pub device: Option<String>,
    /// What that GPU can do. `tonemap` is false while the GPU doesn't encode.
    pub gpu: Option<GpuCaps>,
    /// GPU render nodes visible to the server.
    pub render_nodes: Vec<String>,
    /// Why the GPU isn't used, if one was wanted.
    pub problem: Option<String>,
    /// A decoding switch for every codec a GPU can be found to decode, whether this one can
    /// or not.
    pub decode_codecs: Vec<CodecSwitch>,
    /// An encoding switch for every codec the server encodes to (H.264).
    pub encode_codecs: Vec<CodecSwitch>,
}

/// A codec's hardware switch: what the GPU can do with it and whether the settings turn it
/// off.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CodecSwitch {
    /// ffprobe codec name (`h264`, `hevc`, ...).
    pub codec: String,
    /// The highest bit depth the GPU decodes it at (decoding only).
    pub bit_depth: Option<u32>,
    /// The running server's settings turn the GPU off for it
    /// (`transcoding.hardware_decode_off` or `transcoding.hardware_encode_off`).
    pub off: bool,
    /// Why the GPU can't be used for it, whatever the settings say.
    pub unavailable: Option<CodecUnavailable>,
}

/// Why a codec's hardware switch can't be turned on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub enum CodecUnavailable {
    /// No GPU is in use (none found, none working, or hardware acceleration off).
    NoGpu,
    /// The GPU can't do it.
    Unsupported,
}

/// No GPU, nothing turned off.
impl Default for HardwareInfo {
    fn default() -> Self {
        let mut info = Self {
            encoder: "software".into(),
            device: None,
            gpu: None,
            render_nodes: Vec::new(),
            problem: None,
            decode_codecs: Vec::new(),
            encode_codecs: Vec::new(),
        };
        info.set_codec_switches(&[], &[]);
        info
    }
}

impl HardwareInfo {
    /// Fills [`Self::decode_codecs`] and [`Self::encode_codecs`] from [`Self::gpu`] and the
    /// codecs the settings turn off.
    pub fn set_codec_switches(&mut self, decode_off: &[String], encode_off: &[String]) {
        let is_off = |list: &[String], codec: VideoCodec| list.iter().any(|c| c == codec.name());
        let gpu = self.gpu.as_ref();
        self.decode_codecs = VideoCodec::ALL
            .into_iter()
            .map(|codec| {
                let bit_depth = gpu.and_then(|caps| {
                    caps.decode
                        .iter()
                        .filter(|c| c.codec == codec.name())
                        .map(|c| c.bit_depth)
                        .max()
                });
                CodecSwitch {
                    codec: codec.name().into(),
                    bit_depth,
                    off: is_off(decode_off, codec),
                    unavailable: match (gpu, bit_depth) {
                        (None, _) => Some(CodecUnavailable::NoGpu),
                        (Some(_), None) => Some(CodecUnavailable::Unsupported),
                        (Some(_), Some(_)) => None,
                    },
                }
            })
            .collect();
        self.encode_codecs = ENCODE_CODECS
            .into_iter()
            .map(|codec| CodecSwitch {
                codec: codec.name().into(),
                bit_depth: None,
                off: is_off(encode_off, codec),
                unavailable: match gpu {
                    None => Some(CodecUnavailable::NoGpu),
                    Some(caps) if !caps.encodes(codec.name()) => {
                        Some(CodecUnavailable::Unsupported)
                    }
                    Some(_) => None,
                },
            })
            .collect();
    }
}

/// Runs a probe command to its end, or kills it after `timeout`.
pub(crate) async fn run(
    cmd: &mut Command,
    timeout: Duration,
) -> Result<std::process::Output, String> {
    cmd.kill_on_drop(true).stdin(std::process::Stdio::null());
    match tokio::time::timeout(timeout, cmd.output()).await {
        Err(_) => Err("timed out".into()),
        Ok(Err(e)) => Err(e.to_string()),
        Ok(Ok(o)) => Ok(o),
    }
}

/// The last line a program printed that isn't blank: usually its error.
pub(crate) fn last_line(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes)
        .lines()
        .rev()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("no output")
        .trim()
        .to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codec_names_round_trip() {
        for codec in VideoCodec::ALL {
            assert_eq!(VideoCodec::from_name(codec.name()), Some(codec));
        }
        assert_eq!(VideoCodec::from_name("mpeg2"), None);
        assert_eq!(VideoCodec::from_name("H264"), None);
    }

    /// Every codec in the list is one some backend can find a card decoding, and every codec
    /// the server encodes to is one each backend encodes.
    #[test]
    fn codec_list_matches_the_backends() {
        let mut named: Vec<VideoCodec> = crate::vaapi::PROFILES
            .iter()
            .map(|p| p.1)
            .chain(crate::nvenc::DECODE_TESTS.iter().map(|t| t.0))
            .collect();
        named.sort_unstable();
        named.dedup();
        let mut all = VideoCodec::ALL.to_vec();
        all.sort_unstable();
        assert_eq!(
            named, all,
            "a codec no backend decodes, or one missing from the list"
        );
        for codec in ENCODE_CODECS {
            assert!(
                crate::nvenc::ENCODE_TESTS.iter().any(|t| t.0 == codec),
                "{codec:?}: NVENC doesn't test it"
            );
            assert!(
                crate::vaapi::PROFILES.iter().any(|p| p.1 == codec),
                "{codec:?}: no VA profile for it"
            );
        }
    }

    #[test]
    fn switches_say_why_a_codec_is_unavailable() {
        let info = HardwareInfo::default();
        assert_eq!(info.encoder, "software");
        assert_eq!(info.decode_codecs.len(), VideoCodec::ALL.len());
        assert!(
            info.decode_codecs
                .iter()
                .chain(&info.encode_codecs)
                .all(|c| {
                    c.unavailable == Some(CodecUnavailable::NoGpu)
                        && !c.off
                        && c.bit_depth.is_none()
                })
        );
        assert_eq!(info.encode_codecs.len(), 1);
        assert_eq!(info.encode_codecs[0].codec, "h264");

        let mut info = HardwareInfo {
            encoder: "vaapi".into(),
            gpu: Some(GpuCaps {
                decode: vec![
                    CodecDepth {
                        codec: "h264".into(),
                        bit_depth: 8,
                    },
                    CodecDepth {
                        codec: "hevc".into(),
                        bit_depth: 10,
                    },
                ],
                encode: vec!["h264".into()],
                ..Default::default()
            }),
            ..Default::default()
        };
        // `vc1` is off on another machine's card: kept, and reported off.
        info.set_codec_switches(&["hevc".into(), "vc1".into()], &["h264".into()]);
        let get = |codec: &str| {
            info.decode_codecs
                .iter()
                .find(|c| c.codec == codec)
                .unwrap()
                .clone()
        };
        assert_eq!(
            get("hevc"),
            CodecSwitch {
                codec: "hevc".into(),
                bit_depth: Some(10),
                off: true,
                unavailable: None,
            }
        );
        assert_eq!(get("h264").bit_depth, Some(8));
        assert!(!get("h264").off && get("h264").unavailable.is_none());
        assert_eq!(get("vc1").unavailable, Some(CodecUnavailable::Unsupported));
        assert!(get("vc1").off);
        assert!(info.encode_codecs[0].off && info.encode_codecs[0].unavailable.is_none());
    }
}
