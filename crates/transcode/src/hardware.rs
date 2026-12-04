//! What the transcoding hardware can do, as the GPU backends ([`crate::vaapi`],
//! [`crate::nvenc`]) find it at startup and the dashboard shows it.

use std::time::Duration;

use serde::Serialize;
use tokio::process::Command;
use utoipa::ToSchema;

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
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct HardwareInfo {
    /// Encoder re-encoding video: `software`, `vaapi` or `nvenc`.
    pub encoder: String,
    /// GPU device in use: a render node (VAAPI) or the card's model (NVENC).
    pub device: Option<String>,
    /// What that GPU can do.
    pub gpu: Option<GpuCaps>,
    /// GPU render nodes visible to the server.
    pub render_nodes: Vec<String>,
    /// Why the GPU isn't used, if one was wanted.
    pub problem: Option<String>,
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
