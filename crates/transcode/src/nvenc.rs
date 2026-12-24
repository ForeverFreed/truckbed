//! NVENC (NVIDIA): GPU decoding (NVDEC), scaling and H.264 encoding through ffmpeg's CUDA
//! support, and HDR tone-mapping through OpenCL on the same card.
//!
//! The driver has no list of what a card decodes that ffmpeg can read, and with
//! `-hwaccel cuda` ffmpeg quietly decodes on the CPU when the card can't, which then breaks a
//! filter graph that expects GPU frames. So what a card can do is found by trying: a short
//! clip of each codec is encoded in software and decoded on the card.
//!
//! ffmpeg's CUDA and OpenCL filters are compiled for the card by the driver when a job starts,
//! which takes seconds unless the driver can keep the result. It keeps it in the folder `CUDA_CACHE_PATH`
//! names, so every ffmpeg run gets one ([`Nvenc::compute_cache`]); the tests at startup fill it.
//!
//! Frames are scaled on the GPU first, so every later stage works at the output size. Subtitle
//! burn-in is drawn on the CPU. Tone-mapping runs on the GPU, but stock ffmpeg can't hand a
//! CUDA frame to OpenCL, so those frames pass through system memory on the way. What the card
//! can't decode is decoded on the CPU and uploaded.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use tokio::io::AsyncWriteExt;
use tokio::process::Command;
use tokio::sync::Semaphore;
use tokio::task::JoinSet;

use crate::command::{EncodeTarget, Overlay, SOFTWARE_TONEMAP, VideoEncoder, burn_graph};
use crate::hardware::{CodecDepth, GpuCaps, VideoCodec, last_line, run};

/// The device node every process using an NVIDIA card opens.
const CONTROL_DEVICE: &str = "/dev/nvidiactl";

/// Decoding on the card, into frames that stay on it.
const DECODE_ARGS: [&str; 8] = [
    "-init_hw_device",
    "cuda=nv",
    "-hwaccel",
    "cuda",
    "-hwaccel_device",
    "nv",
    "-hwaccel_output_format",
    "cuda",
];
/// An OpenCL device on the NVIDIA card (a machine can have other OpenCL devices), which the
/// graph's plain `hwupload` then uploads to.
const OPENCL_ARGS: [&str; 4] = [
    "-init_hw_device",
    "opencl=ocl:,device_vendor=NVIDIA",
    "-filter_hw_device",
    "ocl",
];
/// HDR (PQ/HLG) to SDR BT.709 on the GPU, from P010 frames in system memory to NV12 ones. The
/// filter follows each scene's own brightness, so the result doesn't depend on how bright the
/// file was mastered.
const OPENCL_TONEMAP: &str = "hwupload,tonemap_opencl=tonemap=hable:desat=0:t=bt709:m=bt709:p=bt709:r=tv:format=nv12,\
     hwdownload,format=nv12";

/// A decoding test: (codec, bit depth, software encoder, its pixel format). Codecs without a
/// software encoder in ffmpeg (VC-1) are decoded on the CPU.
pub(crate) const DECODE_TESTS: [(VideoCodec, u32, &str, &str); 11] = [
    (VideoCodec::H264, 8, "libx264", "yuv420p"),
    (VideoCodec::Hevc, 8, "libx265", "yuv420p"),
    (VideoCodec::Hevc, 10, "libx265", "yuv420p10le"),
    (VideoCodec::Hevc, 12, "libx265", "yuv420p12le"),
    (VideoCodec::Mpeg2, 8, "mpeg2video", "yuv420p"),
    (VideoCodec::Mpeg4, 8, "mpeg4", "yuv420p"),
    (VideoCodec::Vp8, 8, "libvpx", "yuv420p"),
    (VideoCodec::Vp9, 8, "libvpx-vp9", "yuv420p"),
    (VideoCodec::Vp9, 10, "libvpx-vp9", "yuv420p10le"),
    (VideoCodec::Av1, 8, "libsvtav1", "yuv420p"),
    (VideoCodec::Av1, 10, "libsvtav1", "yuv420p10le"),
];

/// Encoders tried at startup, as (codec, ffmpeg encoder). Only H.264 is used.
pub(crate) const ENCODE_TESTS: [(VideoCodec, &str); 3] = [
    (VideoCodec::H264, "h264_nvenc"),
    (VideoCodec::Hevc, "hevc_nvenc"),
    (VideoCodec::Av1, "av1_nvenc"),
];

const TEST_CLIP: &str = "testsrc2=size=640x360:rate=25:duration=0.4";
const TEST_TIMEOUT: Duration = Duration::from_secs(30);
/// Probe runs at once: a few, so startup is quick without loading the card.
const PROBE_RUNS: usize = 4;

#[derive(Debug, thiserror::Error)]
pub enum ProbeError {
    #[error("no NVIDIA driver found ({CONTROL_DEVICE})")]
    NoDriver,
    #[error("test encode failed: {0}")]
    Encode(String),
}

/// What [`probe`] found.
#[derive(Debug, Clone)]
pub struct Probed {
    /// The card's model (e.g. "Quadro P1000"), when the driver tells.
    pub model: Option<String>,
    pub caps: GpuCaps,
}

/// An NVIDIA driver is loaded and its devices are visible to this process.
pub async fn present() -> bool {
    tokio::fs::try_exists(CONTROL_DEVICE).await.unwrap_or(false)
}

/// Driver version from `/proc/driver/nvidia/version` ("NVRM version: NVIDIA UNIX x86_64 Kernel
/// Module  580.126.09  Wed ...").
fn parse_driver_version(text: &str) -> Option<&str> {
    let line = text.lines().find(|l| l.starts_with("NVRM version:"))?;
    line.split_whitespace()
        .find(|w| w.starts_with(|c: char| c.is_ascii_digit()) && w.contains('.'))
}

/// The model from a `/proc/driver/nvidia/gpus/<address>/information` file.
fn parse_model(text: &str) -> Option<&str> {
    let model = text.lines().find_map(|l| l.strip_prefix("Model:"))?.trim();
    (!model.is_empty()).then_some(model)
}

/// Model of the first card (by PCI address), which is the one ffmpeg's CUDA device uses.
async fn first_model() -> Option<String> {
    let mut dir = tokio::fs::read_dir("/proc/driver/nvidia/gpus").await.ok()?;
    let mut cards = Vec::new();
    while let Ok(Some(entry)) = dir.next_entry().await {
        cards.push(entry.path());
    }
    cards.sort();
    let text = tokio::fs::read_to_string(cards.first()?.join("information"))
        .await
        .ok()?;
    parse_model(&text).map(str::to_owned)
}

/// The variable naming the folder where the driver keeps compiled CUDA code.
const COMPUTE_CACHE_ENV: &str = "CUDA_CACHE_PATH";

fn compute_cache_env(cache: Option<&Path>) -> Vec<(String, String)> {
    cache
        .map(|dir| {
            (
                COMPUTE_CACHE_ENV.to_owned(),
                dir.to_string_lossy().into_owned(),
            )
        })
        .into_iter()
        .collect()
}

/// What every probe run shares: the program, and where the driver caches compiled code.
#[derive(Clone)]
struct Tool {
    ffmpeg: String,
    compute_cache: Option<PathBuf>,
}

impl Tool {
    fn ffmpeg(&self) -> Command {
        let mut cmd = Command::new(&self.ffmpeg);
        cmd.args(["-hide_banner", "-loglevel", "error", "-nostdin"])
            .envs(compute_cache_env(self.compute_cache.as_deref()));
        cmd
    }
}

/// Encodes a test frame sequence with `encoder` on the card.
async fn encode_test(tool: &Tool, encoder: &str) -> Result<(), String> {
    let mut cmd = tool.ffmpeg();
    cmd.args(["-f", "lavfi", "-i", TEST_CLIP])
        .args(["-vf", "format=nv12,hwupload_cuda", "-c:v", encoder])
        .args(["-f", "null", "-"]);
    let out = run(&mut cmd, TEST_TIMEOUT).await?;
    if out.status.success() {
        Ok(())
    } else {
        Err(last_line(&out.stderr))
    }
}

/// Whether tone-mapping through OpenCL works on the card, on a clip tagged as HDR10.
async fn tonemap_test(tool: &Tool) -> bool {
    let graph = format!(
        "format=p010le,setparams=color_primaries=bt2020:color_trc=smpte2084:colorspace=bt2020nc,{OPENCL_TONEMAP}"
    );
    let mut cmd = tool.ffmpeg();
    cmd.args(OPENCL_ARGS)
        .args(["-f", "lavfi", "-i", TEST_CLIP])
        .args(["-vf", &graph, "-c:v", "h264_nvenc", "-f", "null", "-"]);
    run(&mut cmd, TEST_TIMEOUT)
        .await
        .is_ok_and(|out| out.status.success())
}

/// Whether the card decodes a clip made with the software `encoder` in `pix_fmt`. The decoded
/// frames go through `scale_cuda`, which only takes GPU frames, so a CPU fallback fails.
async fn decode_test(tool: &Tool, encoder: &str, pix_fmt: &str) -> bool {
    let mut make = tool.ffmpeg();
    make.args(["-f", "lavfi", "-i", TEST_CLIP])
        .args(["-pix_fmt", pix_fmt, "-c:v", encoder])
        .args(["-f", "matroska", "-"]);
    let clip = match run(&mut make, TEST_TIMEOUT).await {
        Ok(out) if out.status.success() && !out.stdout.is_empty() => out.stdout,
        _ => return false,
    };
    let mut decode = tool.ffmpeg();
    decode
        .args(DECODE_ARGS)
        .args(["-f", "matroska", "-i", "pipe:0"])
        .args(["-vf", "scale_cuda=w=320:h=180:format=nv12"])
        .args(["-c:v", "h264_nvenc", "-f", "null", "-"])
        .kill_on_drop(true)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let Ok(mut child) = decode.spawn() else {
        return false;
    };
    let Some(mut stdin) = child.stdin.take() else {
        return false;
    };
    let fed = async move {
        // A decoder that gives up early closes its end: the exit status tells, not this.
        let _ = stdin.write_all(&clip).await;
        drop(stdin);
        child.wait().await
    };
    matches!(
        tokio::time::timeout(TEST_TIMEOUT, fed).await,
        Ok(Ok(status)) if status.success()
    )
}

/// Finds out what the NVIDIA card can do, with test encodes and decodes through `ffmpeg`.
/// H.264 encoding must work; everything else is optional. `compute_cache` is the folder for
/// the driver's compiled code (see [`Nvenc::compute_cache`]).
pub async fn probe(ffmpeg: &str, compute_cache: Option<&Path>) -> Result<Probed, ProbeError> {
    if !present().await {
        return Err(ProbeError::NoDriver);
    }
    if let Some(dir) = compute_cache
        && let Err(e) = tokio::fs::create_dir_all(dir).await
    {
        tracing::warn!(dir = %dir.display(), "cannot create the CUDA cache folder: {e}");
    }
    let tool = Tool {
        ffmpeg: ffmpeg.to_owned(),
        compute_cache: compute_cache.map(Path::to_path_buf),
    };
    encode_test(&tool, "h264_nvenc")
        .await
        .map_err(ProbeError::Encode)?;

    let permits = Arc::new(Semaphore::new(PROBE_RUNS));
    let mut tests = JoinSet::new();
    for (index, (codec, encoder)) in ENCODE_TESTS.into_iter().enumerate().skip(1) {
        let (tool, permits) = (tool.clone(), permits.clone());
        tests.spawn(async move {
            let _permit = permits.acquire().await.expect("semaphore open");
            let ok = encode_test(&tool, encoder).await.is_ok();
            (false, index, codec.name(), 0, ok)
        });
    }
    for (index, (codec, depth, encoder, pix_fmt)) in DECODE_TESTS.into_iter().enumerate() {
        let (tool, permits) = (tool.clone(), permits.clone());
        tests.spawn(async move {
            let _permit = permits.acquire().await.expect("semaphore open");
            let ok = decode_test(&tool, encoder, pix_fmt).await;
            (true, index, codec.name(), depth, ok)
        });
    }
    // With the others, so it waits for a permit like them.
    let tonemap = {
        let (tool, permits) = (tool.clone(), permits.clone());
        tokio::spawn(async move {
            let _permit = permits.acquire().await.expect("semaphore open");
            tonemap_test(&tool).await
        })
    };
    let mut passed = Vec::new();
    while let Some(result) = tests.join_next().await {
        if let Ok((decode, index, codec, depth, true)) = result {
            passed.push((decode, index, codec, depth));
        }
    }
    passed.sort_unstable();

    let mut caps = GpuCaps {
        encode: vec!["h264".to_owned()],
        tonemap: tonemap.await.unwrap_or(false),
        ..Default::default()
    };
    for (decode, _, codec, depth) in passed {
        if !decode {
            caps.encode.push(codec.to_owned());
        } else if let Some(c) = caps.decode.iter_mut().find(|c| c.codec == codec) {
            c.bit_depth = c.bit_depth.max(depth);
        } else {
            caps.decode.push(CodecDepth {
                codec: codec.to_owned(),
                bit_depth: depth,
            });
        }
    }

    let version = tokio::fs::read_to_string("/proc/driver/nvidia/version")
        .await
        .ok();
    let version = version.as_deref().and_then(parse_driver_version);
    let model = first_model().await;
    caps.driver = "NVIDIA".to_owned();
    if let Some(version) = version {
        caps.driver.push(' ');
        caps.driver.push_str(version);
    }
    if let Some(model) = &model {
        caps.driver.push_str(", ");
        caps.driver.push_str(model);
    }
    Ok(Probed { model, caps })
}

/// H.264 on an NVIDIA card (the first one, when there are several).
#[derive(Debug, Clone)]
pub struct Nvenc {
    pub caps: GpuCaps,
    /// A writable folder where the driver keeps the CUDA code it compiles for the card.
    /// Without one, every job that scales on the GPU starts seconds late.
    pub compute_cache: Option<PathBuf>,
    /// Decode everything on the CPU (see [`VideoEncoder::cpu_decode_fallback`]).
    pub cpu_decode: bool,
    /// Codecs (ffprobe names) decoded on the CPU even though the card can decode them
    /// (`transcoding.hardware_decode_off`).
    pub decode_off: Vec<String>,
}

impl Nvenc {
    fn hw_decode(&self, t: &EncodeTarget) -> bool {
        self.decodes(&t.source_codec, t.source_bit_depth)
    }

    /// Whether this decodes `codec` on the card.
    fn decodes(&self, codec: &str, bit_depth: u32) -> bool {
        !self.cpu_decode
            && !self.decode_off.iter().any(|c| c == codec)
            && self.caps.decodes(codec, bit_depth)
    }
}

impl VideoEncoder for Nvenc {
    fn name(&self) -> &'static str {
        "nvenc"
    }

    fn kind(&self) -> crate::command::EncoderKind {
        crate::command::EncoderKind::Gpu
    }

    fn input_args(&self, t: &EncodeTarget) -> Vec<String> {
        let mut a = Vec::new();
        if t.tonemap && self.caps.tonemap {
            a.extend(OPENCL_ARGS.map(String::from));
        }
        if self.hw_decode(t) {
            a.extend(DECODE_ARGS.map(String::from));
        }
        a
    }

    fn filter_graph(&self, video: &str, overlay: Option<Overlay<'_>>, t: &EncodeTarget) -> String {
        // Frames the CPU decoded go to the card first: scaling (and conversion of 10-bit
        // frames to 8-bit) always happens there.
        let on_gpu = |format: &str| {
            let upload = if self.hw_decode(t) {
                String::new()
            } else {
                format!("format={format},hwupload_cuda,")
            };
            format!(
                "{upload}scale_cuda=w={}:h={}:format={format}",
                t.width, t.height
            )
        };
        if overlay.is_none() && !t.tonemap {
            return format!("{video}{}[vout]", on_gpu("nv12"));
        }
        // Stages in system memory, at the output size: tone-mapping (through OpenCL, or on
        // the CPU where that doesn't work) and subtitles. The encoder takes the frames from
        // there.
        let pre = if !t.tonemap {
            format!("{},hwdownload,format=nv12", on_gpu("nv12"))
        } else if self.caps.tonemap {
            format!(
                "{},hwdownload,format=p010le,{OPENCL_TONEMAP}",
                on_gpu("p010le")
            )
        } else {
            format!(
                "{},hwdownload,format=p010le,{SOFTWARE_TONEMAP},format=nv12",
                on_gpu("p010le")
            )
        };
        // What the overlay hands back isn't always NV12.
        let post = if overlay.is_some() { "format=nv12" } else { "" };
        burn_graph(video, &pre, overlay, post, t.picture(true))
    }

    fn cpu_decode_fallback(
        &self,
        source_codec: &str,
        source_bit_depth: u32,
    ) -> Option<Arc<dyn VideoEncoder>> {
        self.decodes(source_codec, source_bit_depth).then(|| {
            Arc::new(Self {
                cpu_decode: true,
                ..self.clone()
            }) as Arc<dyn VideoEncoder>
        })
    }

    fn env(&self) -> Vec<(String, String)> {
        compute_cache_env(self.compute_cache.as_deref())
    }

    fn encoder_args(&self, t: &EncodeTarget) -> Vec<String> {
        let rate = t.bitrate.max(100_000);
        [
            "-c:v".to_owned(),
            "h264_nvenc".into(),
            "-preset".into(),
            "p4".into(),
            "-profile:v".into(),
            "high".into(),
            "-rc".into(),
            "vbr".into(),
            "-b:v".into(),
            (rate * 3 / 4).to_string(),
            "-maxrate".into(),
            rate.to_string(),
            "-bufsize".into(),
            (rate * 2).to_string(),
            // Forced keyframes put IDRs on segment boundaries (NVENC makes them plain I-frames
            // unless told); the GOP length is a backstop, and nothing else may add one.
            "-g".into(),
            t.gop_frames().to_string(),
            "-no-scenecut".into(),
            "1".into(),
            "-forced-idr".into(),
            "1".into(),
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

    fn target(codec: &str, depth: u32, tonemap: bool) -> EncodeTarget {
        EncodeTarget {
            width: 1280,
            height: 720,
            bitrate: 4_000_000,
            tonemap,
            segment_secs: 6.0,
            keyframes: Keyframes::Fixed,
            segments: 5,
            long_end: false,
            source_width: 3840,
            source_height: 2160,
            source_codec: codec.into(),
            source_bit_depth: depth,
            frame_rate: Some(23.976),
        }
    }

    /// A Pascal card: no AV1, H.264 in 8-bit only.
    fn pascal() -> Nvenc {
        let depth = |codec: &str, bit_depth| CodecDepth {
            codec: codec.into(),
            bit_depth,
        };
        Nvenc {
            caps: GpuCaps {
                driver: "NVIDIA 580.126.09, Quadro P1000".into(),
                decode: vec![depth("h264", 8), depth("hevc", 12), depth("mpeg4", 8)],
                encode: vec!["h264".into(), "hevc".into()],
                tonemap: true,
            },
            compute_cache: Some("/cache/cuda".into()),
            cpu_decode: false,
            decode_off: Vec::new(),
        }
    }

    #[test]
    fn parses_driver_files() {
        let version = "NVRM version: NVIDIA UNIX x86_64 Kernel Module  580.126.09  Wed Oct  7 19:57:28 UTC 2026\n\
                       GCC version:  gcc version 15.2.0 (Ubuntu 15.2.0-16ubuntu1)\n";
        assert_eq!(parse_driver_version(version), Some("580.126.09"));
        assert_eq!(parse_driver_version("GCC version: 15.2.0"), None);
        let info = "Model: \t\t Quadro P1000\nIRQ:   \t\t 69\n";
        assert_eq!(parse_model(info), Some("Quadro P1000"));
        assert_eq!(parse_model("IRQ: 69\n"), None);
    }

    #[test]
    fn all_gpu_when_possible() {
        let n = pascal();
        let t = target("hevc", 10, false);
        assert_eq!(
            n.input_args(&t).join(" "),
            "-init_hw_device cuda=nv -hwaccel cuda -hwaccel_device nv -hwaccel_output_format cuda"
        );
        assert_eq!(
            n.filter_graph("[0:0]", None, &t),
            "[0:0]scale_cuda=w=1280:h=720:format=nv12[vout]"
        );
        assert_eq!(
            n.env(),
            [("CUDA_CACHE_PATH".to_owned(), "/cache/cuda".to_owned())]
        );
        let args = n.encoder_args(&t).join(" ");
        assert!(args.contains("-c:v h264_nvenc"), "{args}");
        assert!(args.contains("-b:v 3000000 -maxrate 4000000"), "{args}");
        assert!(
            args.contains(
                "-g 144 -no-scenecut 1 -forced-idr 1 -force_key_frames expr:gte(t,n_forced*6)*lt(n_forced,5)"
            ),
            "{args}"
        );
        // A last segment longer than the others isn't cut by the GOP length.
        let long = EncodeTarget {
            long_end: true,
            ..t
        };
        let args = n.encoder_args(&long).join(" ");
        assert!(args.contains("-g 288 "), "{args}");
    }

    #[test]
    fn tone_mapping_on_the_gpu_or_the_cpu() {
        let n = pascal();
        let t = target("hevc", 10, true);
        // Scaled on the card, tone-mapped through OpenCL at the output size.
        assert!(
            n.input_args(&t)
                .join(" ")
                .starts_with("-init_hw_device opencl=ocl:,device_vendor=NVIDIA -filter_hw_device ocl -init_hw_device cuda=nv")
        );
        assert_eq!(
            n.filter_graph("[0:0]", None, &t),
            format!(
                "[0:0]scale_cuda=w=1280:h=720:format=p010le,hwdownload,format=p010le,{OPENCL_TONEMAP}[vout]"
            )
        );
        // Without OpenCL: the same, tone-mapped on the CPU.
        let mut cpu = n.clone();
        cpu.caps.tonemap = false;
        assert!(!cpu.input_args(&t).join(" ").contains("opencl"));
        assert_eq!(
            cpu.filter_graph("[0:0]", None, &t),
            format!(
                "[0:0]scale_cuda=w=1280:h=720:format=p010le,hwdownload,format=p010le,{SOFTWARE_TONEMAP},format=nv12[vout]"
            )
        );
        // HDR the card can't decode (AV1 on Pascal) is uploaded, then takes the same path.
        let av1 = target("av1", 10, true);
        assert_eq!(n.input_args(&av1).join(" "), OPENCL_ARGS.join(" "));
        assert_eq!(
            n.filter_graph("[0:0]", None, &av1),
            format!(
                "[0:0]format=p010le,hwupload_cuda,scale_cuda=w=1280:h=720:format=p010le,hwdownload,format=p010le,{OPENCL_TONEMAP}[vout]"
            )
        );
    }

    #[test]
    fn cpu_decode_and_burn_in() {
        let n = pascal();
        // The card can't decode these: frames are uploaded, and nothing asks it to decode.
        for t in [target("av1", 8, false), target("h264", 10, false)] {
            assert!(n.input_args(&t).is_empty());
            assert_eq!(
                n.filter_graph("[0:0]", None, &t),
                "[0:0]format=nv12,hwupload_cuda,scale_cuda=w=1280:h=720:format=nv12[vout]"
            );
            assert!(
                n.cpu_decode_fallback(&t.source_codec, t.source_bit_depth)
                    .is_none()
            );
        }
        // The same for a file the card refused, once: there's no second CPU-decoding variant.
        let h264 = target("h264", 8, false);
        let retry = n
            .cpu_decode_fallback("h264", 8)
            .expect("h264 is GPU-decoded");
        assert_eq!(retry.name(), "nvenc");
        assert!(retry.input_args(&h264).is_empty());
        assert_eq!(
            retry.filter_graph("[0:0]", None, &h264),
            "[0:0]format=nv12,hwupload_cuda,scale_cuda=w=1280:h=720:format=nv12[vout]"
        );
        assert!(retry.cpu_decode_fallback("h264", 8).is_none());
        // Burn-in at the output size, on frames downloaded from the card.
        let g = n.filter_graph(
            "[0:0]",
            Some(Overlay::Image {
                label: "[0:3]",
                offset_ms: 0,
            }),
            &h264,
        );
        assert!(
            g.starts_with(
                "[0:0]scale_cuda=w=1280:h=720:format=nv12,hwdownload,format=nv12[base];[0:3]scale=w=1280:h='if(gt(iw,720),1280*ih/iw,1280*9/16)',split"
            ),
            "{g}"
        );
        assert!(
            g.ends_with("[lower]overlay=0:H-h:eof_action=pass:repeatlast=0,format=nv12[vout]"),
            "{g}"
        );
    }

    #[test]
    fn decoding_turned_off_for_a_codec() {
        let mut n = pascal();
        n.decode_off = vec!["hevc".into()];
        // HEVC: decoded on the CPU, uploaded, scaled and encoded on the card.
        let hevc = target("hevc", 10, false);
        assert!(n.input_args(&hevc).is_empty());
        assert_eq!(
            n.filter_graph("[0:0]", None, &hevc),
            "[0:0]format=nv12,hwupload_cuda,scale_cuda=w=1280:h=720:format=nv12[vout]"
        );
        assert!(n.encoder_args(&hevc).join(" ").contains("-c:v h264_nvenc"));
        // The retry after a failure doesn't turn it back on: there's nothing to retry.
        assert!(n.cpu_decode_fallback("hevc", 10).is_none());
        // HDR is still tone-mapped through OpenCL.
        let hdr = target("hevc", 10, true);
        assert_eq!(n.input_args(&hdr).join(" "), OPENCL_ARGS.join(" "));
        assert_eq!(
            n.filter_graph("[0:0]", None, &hdr),
            format!(
                "[0:0]format=p010le,hwupload_cuda,scale_cuda=w=1280:h=720:format=p010le,hwdownload,format=p010le,{OPENCL_TONEMAP}[vout]"
            )
        );
        // Other codecs still decode on the card, and still get the retry.
        let h264 = target("h264", 8, false);
        assert!(n.input_args(&h264).join(" ").contains("-hwaccel cuda"));
        let retry = n
            .cpu_decode_fallback("h264", 8)
            .expect("h264 is GPU-decoded");
        assert!(retry.input_args(&h264).is_empty());
        assert!(retry.cpu_decode_fallback("hevc", 10).is_none());
    }
}
