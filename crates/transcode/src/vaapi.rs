//! VAAPI (AMD and Intel on Linux): GPU decoding, scaling, tone-mapping and H.264 encoding.
//!
//! What a device can do is read from `vainfo` and then confirmed by test-encoding a frame,
//! because drivers advertise profiles they can't always run (and Debian's stable Mesa doesn't
//! know recent GPUs at all).
//!
//! Frames stay on the GPU whenever possible. Work the GPU can't do here goes through the
//! CPU: subtitle burn-in, tone-mapping where the driver has no tone-mapping filter (Mesa), and
//! decoding of codecs the GPU can't decode.

use std::path::Path;
use std::time::Duration;

use serde::Serialize;
use tokio::process::Command;
use utoipa::ToSchema;

use crate::command::{EncodeTarget, Overlay, SOFTWARE_TONEMAP, VideoEncoder, burn_graph};

/// What a VAAPI device supports, as far as TruckBed cares.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct VaapiCaps {
    /// Driver description from `vainfo` (e.g. "Mesa Gallium driver 25.0.7 for AMD Radeon ...").
    pub driver: String,
    /// Codecs the GPU decodes, with the highest bit depth (`hevc` 10 = Main10).
    pub decode: Vec<CodecDepth>,
    /// Codecs it encodes.
    pub encode: Vec<String>,
    /// The driver has a tone-mapping filter (`tonemap_vaapi`, Intel). Otherwise HDR is
    /// tone-mapped on the CPU.
    pub tonemap: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CodecDepth {
    pub codec: String,
    pub bit_depth: u32,
}

impl VaapiCaps {
    pub fn decodes(&self, codec: &str, bit_depth: u32) -> bool {
        self.decode
            .iter()
            .any(|c| c.codec == codec && bit_depth <= c.bit_depth)
    }

    pub fn encodes(&self, codec: &str) -> bool {
        self.encode.iter().any(|c| c == codec)
    }
}

/// Maps a VA profile name to (ffprobe codec name, bit depth).
fn profile_codec(profile: &str) -> Option<(&'static str, u32)> {
    let p = profile.strip_prefix("VAProfile")?;
    Some(match p {
        _ if p.starts_with("H264") => ("h264", 8),
        "HEVCMain" => ("hevc", 8),
        "HEVCMain10" => ("hevc", 10),
        "HEVCMain12" => ("hevc", 12),
        "VP9Profile0" => ("vp9", 8),
        "VP9Profile2" => ("vp9", 10),
        "AV1Profile0" => ("av1", 10),
        _ if p.starts_with("MPEG2") => ("mpeg2video", 8),
        _ if p.starts_with("VC1") => ("vc1", 8),
        _ if p.starts_with("VP8") => ("vp8", 8),
        _ => return None,
    })
}

/// Parses `vainfo` output (decode = `VAEntrypointVLD`, encode = `VAEntrypointEncSlice*`).
pub fn parse_vainfo(text: &str) -> VaapiCaps {
    let mut caps = VaapiCaps::default();
    for line in text.lines() {
        let line = line.trim();
        if let Some(driver) = line.split_once("Driver version:").map(|(_, d)| d.trim()) {
            caps.driver = driver.to_owned();
            continue;
        }
        let Some((profile, entry)) = line.split_once(':') else {
            continue;
        };
        let Some((codec, depth)) = profile_codec(profile.trim()) else {
            continue;
        };
        let entry = entry.trim();
        if entry == "VAEntrypointVLD" {
            match caps.decode.iter_mut().find(|c| c.codec == codec) {
                Some(c) => c.bit_depth = c.bit_depth.max(depth),
                None => caps.decode.push(CodecDepth {
                    codec: codec.to_owned(),
                    bit_depth: depth,
                }),
            }
        } else if entry.starts_with("VAEntrypointEncSlice") && !caps.encodes(codec) {
            caps.encode.push(codec.to_owned());
        }
    }
    caps
}

#[derive(Debug, thiserror::Error)]
pub enum ProbeError {
    #[error("no such device: {0}")]
    NoDevice(String),
    #[error("cannot run vainfo: {0}")]
    Vainfo(String),
    #[error("the driver doesn't offer H.264 encoding")]
    NoH264,
    #[error("test encode failed: {0}")]
    Encode(String),
}

async fn run(cmd: &mut Command, timeout: Duration) -> Result<std::process::Output, String> {
    cmd.kill_on_drop(true).stdin(std::process::Stdio::null());
    match tokio::time::timeout(timeout, cmd.output()).await {
        Err(_) => Err("timed out".into()),
        Ok(Err(e)) => Err(e.to_string()),
        Ok(Ok(o)) => Ok(o),
    }
}

fn last_line(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes)
        .lines()
        .rev()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("no output")
        .trim()
        .to_owned()
}

/// Finds out what `device` can do: `vainfo`, then a one-frame H.264 encode and a tone-mapping
/// test through ffmpeg.
pub async fn probe(ffmpeg: &str, vainfo: &str, device: &str) -> Result<VaapiCaps, ProbeError> {
    if !Path::new(device).exists() {
        return Err(ProbeError::NoDevice(device.to_owned()));
    }
    let out = run(
        Command::new(vainfo).args(["--display", "drm", "--device", device]),
        Duration::from_secs(20),
    )
    .await
    .map_err(ProbeError::Vainfo)?;
    if !out.status.success() {
        return Err(ProbeError::Vainfo(last_line(&out.stderr)));
    }
    let mut caps = parse_vainfo(&String::from_utf8_lossy(&out.stdout));
    if !caps.encodes("h264") {
        return Err(ProbeError::NoH264);
    }
    let init = format!("vaapi=va:{device}");
    let test = |filters: &str| {
        let mut cmd = Command::new(ffmpeg);
        cmd.args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-init_hw_device",
            &init,
        ])
        .args(["-filter_hw_device", "va", "-f", "lavfi", "-i"])
        .arg("testsrc2=size=640x360:rate=25:duration=0.2")
        .args(["-vf", filters, "-c:v", "h264_vaapi", "-f", "null", "-"]);
        cmd
    };
    let out = run(&mut test("format=nv12,hwupload"), Duration::from_secs(30))
        .await
        .map_err(ProbeError::Encode)?;
    if !out.status.success() {
        return Err(ProbeError::Encode(last_line(&out.stderr)));
    }
    let tonemap = "format=p010le,setparams=color_primaries=bt2020:color_trc=smpte2084:colorspace=bt2020nc,\
                   hwupload,tonemap_vaapi=format=nv12:t=bt709:m=bt709:p=bt709";
    caps.tonemap = run(&mut test(tonemap), Duration::from_secs(30))
        .await
        .is_ok_and(|o| o.status.success());
    Ok(caps)
}

/// The transcoding hardware in use, for the dashboard.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct HardwareInfo {
    /// Encoder re-encoding video: `software` or `vaapi`.
    pub encoder: String,
    /// GPU device in use.
    pub device: Option<String>,
    /// What that GPU can do.
    pub vaapi: Option<VaapiCaps>,
    /// GPU render nodes visible to the server.
    pub render_nodes: Vec<String>,
    /// Why the GPU isn't used, if one was wanted.
    pub problem: Option<String>,
}

/// Lists the DRM render nodes (`/dev/dri/renderD*`) of this machine.
pub fn render_nodes() -> Vec<String> {
    let mut nodes: Vec<String> = std::fs::read_dir("/dev/dri")
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .is_some_and(|n| n.to_string_lossy().starts_with("renderD"))
        })
        .map(|p| p.to_string_lossy().into_owned())
        .collect();
    nodes.sort();
    nodes
}

/// H.264 on a VAAPI device.
#[derive(Debug, Clone)]
pub struct Vaapi {
    pub device: String,
    pub caps: VaapiCaps,
}

const HW_TONEMAP: &str = "tonemap_vaapi=format=nv12:t=bt709:m=bt709:p=bt709";

impl Vaapi {
    fn hw_decode(&self, t: &EncodeTarget) -> bool {
        self.caps.decodes(&t.source_codec, t.source_bit_depth)
    }
}

impl VideoEncoder for Vaapi {
    fn name(&self) -> &'static str {
        "vaapi"
    }

    fn input_args(&self, t: &EncodeTarget) -> Vec<String> {
        let mut a = vec![
            "-init_hw_device".to_owned(),
            format!("vaapi=va:{}", self.device),
            "-filter_hw_device".into(),
            "va".into(),
        ];
        if self.hw_decode(t) {
            a.extend(
                [
                    "-hwaccel",
                    "vaapi",
                    "-hwaccel_device",
                    "va",
                    "-hwaccel_output_format",
                    "vaapi",
                ]
                .map(String::from),
            );
        }
        a
    }

    fn filter_graph(&self, video: &str, overlay: Option<Overlay<'_>>, t: &EncodeTarget) -> String {
        let hw = self.hw_decode(t);
        let hw_tonemap = t.tonemap && hw && self.caps.tonemap;
        // Scaling (and conversion of 10-bit surfaces to 8-bit) always happens on the GPU.
        let scale = format!("scale_vaapi=w={}:h={}:format=nv12", t.width, t.height);
        let cpu_tonemap = t.tonemap && !hw_tonemap;
        if overlay.is_none() && !cpu_tonemap {
            let mut chain = Vec::new();
            if !hw {
                chain.push("format=nv12,hwupload".to_owned());
            }
            if hw_tonemap {
                chain.push(HW_TONEMAP.to_owned());
            }
            chain.push(scale);
            return format!("{video}{}[vout]", chain.join(","));
        }
        // A CPU stage for tone-mapping (Mesa has no GPU filter for it) or subtitles.
        if hw {
            // Scale on the GPU first, so the CPU handles the output size, not the source
            // (4K HDR: ~3x faster). Subtitles are then drawn at the output size.
            let pre = if hw_tonemap {
                format!("{HW_TONEMAP},{scale},hwdownload,format=nv12")
            } else if cpu_tonemap {
                format!(
                    "scale_vaapi=w={}:h={}:format=p010,hwdownload,format=p010le,{SOFTWARE_TONEMAP},format=nv12",
                    t.width, t.height
                )
            } else {
                format!("{scale},hwdownload,format=nv12")
            };
            burn_graph(video, &pre, overlay, "hwupload")
        } else {
            let pre = if cpu_tonemap {
                format!("{SOFTWARE_TONEMAP},format=nv12")
            } else {
                "format=nv12".to_owned()
            };
            burn_graph(video, &pre, overlay, &format!("hwupload,{scale}"))
        }
    }

    fn encoder_args(&self, t: &EncodeTarget) -> Vec<String> {
        let rate = t.bitrate.max(100_000);
        // Forced keyframes put IDRs on segment boundaries; the GOP length is a backstop.
        let gop = t.gop_frames();
        [
            "-c:v".to_owned(),
            "h264_vaapi".into(),
            "-profile:v".into(),
            "high".into(),
            "-rc_mode".into(),
            "VBR".into(),
            "-b:v".into(),
            (rate * 3 / 4).to_string(),
            "-maxrate".into(),
            rate.to_string(),
            "-bufsize".into(),
            (rate * 2).to_string(),
            "-g".into(),
            gop.to_string(),
            "-force_key_frames".into(),
            t.force_key_frames(),
        ]
        .into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::Keyframes;

    const VAINFO: &str = "\
vainfo: VA-API version: 1.17 (libva 2.12.0)
vainfo: Driver version: Mesa Gallium driver 25.0.7-2~bpo12+1 for AMD Radeon Graphics (radeonsi, gfx1152)
vainfo: Supported profile and entrypoints
      VAProfileMPEG2Simple            :\tVAEntrypointVLD
      VAProfileH264ConstrainedBaseline:\tVAEntrypointVLD
      VAProfileH264ConstrainedBaseline:\tVAEntrypointEncSlice
      VAProfileH264Main               :\tVAEntrypointVLD
      VAProfileH264High               :\tVAEntrypointEncSlice
      VAProfileHEVCMain               :\tVAEntrypointVLD
      VAProfileHEVCMain10             :\tVAEntrypointVLD
      VAProfileHEVCMain               :\tVAEntrypointEncSlice
      VAProfileJPEGBaseline           :\tVAEntrypointVLD
      VAProfileVP9Profile2            :\tVAEntrypointVLD
      VAProfileAV1Profile0            :\tVAEntrypointVLD
      VAProfileAV1Profile0            :\tVAEntrypointEncSlice
      VAProfileNone                   :\tVAEntrypointVideoProc
";

    fn target(codec: &str, depth: u32, tonemap: bool) -> EncodeTarget {
        EncodeTarget {
            width: 1280,
            height: 720,
            bitrate: 4_000_000,
            tonemap,
            segment_secs: 6.0,
            keyframes: Keyframes::Fixed,
            source_width: 3840,
            source_height: 2160,
            source_codec: codec.into(),
            source_bit_depth: depth,
            frame_rate: Some(23.976),
        }
    }

    fn amd() -> Vaapi {
        Vaapi {
            device: "/dev/dri/renderD128".into(),
            caps: parse_vainfo(VAINFO),
        }
    }

    #[test]
    fn parses_vainfo() {
        let caps = parse_vainfo(VAINFO);
        assert!(caps.driver.starts_with("Mesa Gallium driver 25.0.7"));
        assert!(caps.decodes("h264", 8) && caps.decodes("hevc", 10) && caps.decodes("av1", 10));
        assert!(caps.decodes("vp9", 10) && caps.decodes("mpeg2video", 8));
        assert!(!caps.decodes("hevc", 12) && !caps.decodes("mpeg4", 8));
        assert_eq!(caps.encode, ["h264", "hevc", "av1"]);
    }

    #[test]
    fn all_gpu_when_possible() {
        let v = amd();
        let t = target("hevc", 10, false);
        assert!(v.input_args(&t).join(" ").contains("-hwaccel vaapi"));
        assert_eq!(
            v.filter_graph("[0:0]", None, &t),
            "[0:0]scale_vaapi=w=1280:h=720:format=nv12[vout]"
        );
        let mut intel = v.clone();
        intel.caps.tonemap = true;
        assert_eq!(
            intel.filter_graph("[0:0]", None, &target("hevc", 10, true)),
            format!("[0:0]{HW_TONEMAP},scale_vaapi=w=1280:h=720:format=nv12[vout]")
        );
        let args = v.encoder_args(&t).join(" ");
        assert!(args.contains("-c:v h264_vaapi"), "{args}");
        assert!(
            args.contains("-g 144 -force_key_frames expr:gte(t,n_forced*6)"),
            "{args}"
        );
    }

    #[test]
    fn cpu_stage_for_tonemap_burn_in_and_software_decode() {
        let v = amd();
        // Mesa has no tone-mapping filter: scale on the GPU, tone-map on the CPU, upload.
        let g = v.filter_graph("[0:0]", None, &target("hevc", 10, true));
        assert_eq!(
            g,
            format!(
                "[0:0]scale_vaapi=w=1280:h=720:format=p010,hwdownload,format=p010le,{SOFTWARE_TONEMAP},format=nv12,hwupload[vout]"
            )
        );
        // MPEG-4 Part 2 isn't decoded on the GPU: frames are uploaded.
        let t = target("mpeg4", 8, false);
        assert!(!v.input_args(&t).join(" ").contains("-hwaccel"));
        assert_eq!(
            v.filter_graph("[0:0]", None, &t),
            "[0:0]format=nv12,hwupload,scale_vaapi=w=1280:h=720:format=nv12[vout]"
        );
        // Burn-in at the output size, between download and upload.
        let g = v.filter_graph(
            "[0:0]",
            Some(Overlay::Image {
                label: "[0:3]",
                offset_ms: 0,
            }),
            &target("h264", 8, false),
        );
        assert!(
            g.starts_with(
                "[0:0]scale_vaapi=w=1280:h=720:format=nv12,hwdownload,format=nv12[base0];[0:3][base0]scale2ref"
            ),
            "{g}"
        );
        assert!(
            g.ends_with("overlay=eof_action=pass:repeatlast=0,hwupload[vout]"),
            "{g}"
        );
    }
}
