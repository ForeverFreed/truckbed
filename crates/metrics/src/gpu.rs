//! The graphics card's use: how busy it is and how much of its memory is in use.
//!
//! AMD cards are read from the kernel's sysfs files of the render node, NVIDIA cards through
//! NVML (the driver's management library, which the NVIDIA container runtime passes into a
//! container). NVML is loaded when the server starts, not linked, so the server runs without
//! it. Intel cards aren't measured yet *(planned)*.
//!
//! The card measured is the one transcoding uses when there is one ([`HardwareInfo`]), so
//! the cards are the ones the transcoder already found, not found again.

use std::path::{Path, PathBuf};

use truckbed_transcode::HardwareInfo;

use crate::probe::read;
use crate::{GpuSource, GpuUnavailable, GpuVendor};

/// One reading of the card. `None`: not measured.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct GpuReading {
    /// Percent of the time the card was busy.
    pub busy: Option<f64>,
    /// Bytes of its own memory `(used, total)`.
    pub memory: Option<(u64, u64)>,
}

/// Reads one card. Blocking: called on a blocking thread.
pub trait GpuReader: Send {
    fn read(&mut self) -> GpuReading;
}

/// The card to measure, or why there is none.
pub struct Detected {
    pub reader: Option<Box<dyn GpuReader>>,
    pub source: Option<GpuSource>,
    pub unavailable: Option<GpuUnavailable>,
}

/// PCI vendor ids, as sysfs writes them.
const AMD: &str = "0x1002";
const INTEL: &str = "0x8086";
const NVIDIA: &str = "0x10de";

/// A card that may be measured.
#[derive(Debug, Clone, PartialEq)]
enum Candidate {
    /// The first NVIDIA card (the one NVENC uses), through NVML.
    Nvidia,
    /// A render node (`renderD128`), through its sysfs files.
    Node(String),
}

/// The cards to try, the one transcoding uses first: NVIDIA when NVENC encodes, else the
/// VAAPI device, then the other render nodes, then an NVIDIA card whose driver is there.
fn candidates(hardware: &HardwareInfo, nvidia_driver: bool) -> Vec<Candidate> {
    let node = |path: &str| {
        path.strip_prefix("/dev/dri/")
            .map(|name| Candidate::Node(name.to_owned()))
    };
    let mut out = Vec::new();
    if hardware.encoder == "nvenc" {
        out.push(Candidate::Nvidia);
    }
    out.extend(hardware.device.as_deref().and_then(node));
    out.extend(hardware.render_nodes.iter().filter_map(|n| node(n)));
    if nvidia_driver {
        out.push(Candidate::Nvidia);
    }
    let mut seen = Vec::new();
    out.retain(|c| {
        let new = !seen.contains(c);
        seen.push(c.clone());
        new
    });
    out
}

/// Finds the card to measure. `root` is `/` outside tests; `nvidia_driver` says whether an
/// NVIDIA driver is loaded ([`truckbed_transcode::nvenc::present`]).
pub fn detect(root: &Path, hardware: &HardwareInfo, nvidia_driver: bool) -> Detected {
    if !cfg!(target_os = "linux") {
        return Detected {
            reader: None,
            source: None,
            unavailable: Some(GpuUnavailable::Unsupported),
        };
    }
    let mut intel = false;
    let mut unreadable = false;
    for candidate in candidates(hardware, nvidia_driver) {
        match candidate {
            Candidate::Nvidia => match open_nvidia() {
                Some((reader, name)) => {
                    return found(reader, GpuVendor::Nvidia, name);
                }
                None => unreadable = true,
            },
            Candidate::Node(name) => {
                let dir = root.join("sys/class/drm").join(&name).join("device");
                match read(&dir.join("vendor")).as_deref().map(str::trim) {
                    Some(AMD) => {
                        let reader = AmdSysfs { dir: dir.clone() };
                        if reader.busy().is_some() {
                            let product = read(&dir.join("product_name"))
                                .map(|n| n.trim().to_owned())
                                .filter(|n| !n.is_empty());
                            return found(Box::new(reader), GpuVendor::Amd, product);
                        }
                        unreadable = true;
                    }
                    Some(INTEL) => intel = true,
                    // NVIDIA cards are read through NVML, which is its own candidate.
                    Some(NVIDIA) => unreadable |= !nvidia_driver,
                    _ => {}
                }
            }
        }
    }
    let reason = if unreadable {
        GpuUnavailable::Unreadable
    } else if intel {
        GpuUnavailable::Intel
    } else {
        GpuUnavailable::NoCard
    };
    Detected {
        reader: None,
        source: None,
        unavailable: Some(reason),
    }
}

/// A card that answered: what it measures comes from a first reading.
fn found(mut reader: Box<dyn GpuReader>, vendor: GpuVendor, name: Option<String>) -> Detected {
    let first = reader.read();
    Detected {
        source: Some(GpuSource {
            vendor,
            name,
            memory: first.memory.is_some(),
        }),
        reader: Some(reader),
        unavailable: None,
    }
}

/// An AMD card, from the sysfs files of its render node (the amdgpu driver writes them).
struct AmdSysfs {
    /// `/sys/class/drm/renderD<n>/device`.
    dir: PathBuf,
}

impl AmdSysfs {
    fn number(&self, file: &str) -> Option<u64> {
        read(&self.dir.join(file))?.trim().parse().ok()
    }

    fn busy(&self) -> Option<f64> {
        self.number("gpu_busy_percent").map(|p| p.min(100) as f64)
    }
}

impl GpuReader for AmdSysfs {
    fn read(&mut self) -> GpuReading {
        let memory = match (
            self.number("mem_info_vram_used"),
            self.number("mem_info_vram_total"),
        ) {
            (Some(used), Some(total)) if total > 0 => Some((used, total)),
            _ => None,
        };
        GpuReading {
            busy: self.busy(),
            memory,
        }
    }
}

/// The reading NVML's figures make: the busy percent, and memory used and total in bytes.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn nvidia_reading(busy: Option<u32>, memory: Option<(u64, u64)>) -> GpuReading {
    GpuReading {
        busy: busy.map(|p| f64::from(p.min(100))),
        memory: memory.filter(|(used, total)| *total > 0 && used <= total),
    }
}

#[cfg(target_os = "linux")]
fn open_nvidia() -> Option<(Box<dyn GpuReader>, Option<String>)> {
    nvidia::open()
}

#[cfg(not(target_os = "linux"))]
fn open_nvidia() -> Option<(Box<dyn GpuReader>, Option<String>)> {
    None
}

#[cfg(target_os = "linux")]
mod nvidia {
    use nvml_wrapper::Nvml;

    use super::{GpuReader, GpuReading, nvidia_reading};

    /// The first NVIDIA card, through NVML.
    pub struct NvidiaNvml {
        nvml: Nvml,
    }

    /// Loads NVML (`libnvidia-ml.so.1`) and checks it can read the first card. `None` when
    /// the library isn't there or the card doesn't answer.
    pub fn open() -> Option<(Box<dyn GpuReader>, Option<String>)> {
        let nvml = match Nvml::init() {
            Ok(nvml) => nvml,
            Err(e) => {
                tracing::info!("NVIDIA card usage can't be read (NVML: {e})");
                return None;
            }
        };
        let name = match nvml.device_by_index(0) {
            Ok(device) => device.name().ok(),
            Err(e) => {
                tracing::info!("NVIDIA card usage can't be read (NVML: {e})");
                return None;
            }
        };
        let mut reader = NvidiaNvml { nvml };
        reader.read().busy?;
        Some((Box::new(reader), name))
    }

    impl GpuReader for NvidiaNvml {
        fn read(&mut self) -> GpuReading {
            let Ok(device) = self.nvml.device_by_index(0) else {
                return GpuReading::default();
            };
            nvidia_reading(
                device.utilization_rates().ok().map(|u| u.gpu),
                device.memory_info().ok().map(|m| (m.used, m.total)),
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "linux")]
    fn write(root: &Path, file: &str, text: &str) {
        let path = root.join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    #[cfg(target_os = "linux")]
    fn card(root: &Path, node: &str, vendor: &str) {
        write(
            root,
            &format!("sys/class/drm/{node}/device/vendor"),
            &format!("{vendor}\n"),
        );
    }

    #[cfg(target_os = "linux")]
    fn amd(root: &Path, node: &str, busy: &str) {
        card(root, node, AMD);
        let dir = format!("sys/class/drm/{node}/device");
        write(root, &format!("{dir}/gpu_busy_percent"), busy);
        write(root, &format!("{dir}/mem_info_vram_used"), "1073741824\n");
        write(root, &format!("{dir}/mem_info_vram_total"), "17179869184\n");
    }

    fn hardware(encoder: &str, device: Option<&str>, nodes: &[&str]) -> HardwareInfo {
        HardwareInfo {
            encoder: encoder.into(),
            device: device.map(Into::into),
            render_nodes: nodes.iter().map(|n| (*n).to_owned()).collect(),
            ..Default::default()
        }
    }

    #[test]
    fn the_card_transcoding_uses_comes_first() {
        let nodes = ["/dev/dri/renderD128", "/dev/dri/renderD129"];
        assert_eq!(
            candidates(
                &hardware("vaapi", Some("/dev/dri/renderD129"), &nodes),
                false
            ),
            [
                Candidate::Node("renderD129".into()),
                Candidate::Node("renderD128".into())
            ]
        );
        assert_eq!(
            candidates(&hardware("nvenc", Some("Some Card"), &nodes), true),
            [
                Candidate::Nvidia,
                Candidate::Node("renderD128".into()),
                Candidate::Node("renderD129".into())
            ]
        );
        assert_eq!(
            candidates(&hardware("software", None, &[]), true),
            [Candidate::Nvidia]
        );
        assert!(candidates(&HardwareInfo::default(), false).is_empty());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn an_amd_card_is_read_from_sysfs() {
        let root = tempfile::tempdir().unwrap();
        let r = root.path();
        card(r, "renderD128", INTEL);
        amd(r, "renderD129", "37\n");
        write(r, "sys/class/drm/renderD129/device/product_name", "\n");

        let hw = hardware(
            "vaapi",
            Some("/dev/dri/renderD129"),
            &["/dev/dri/renderD128", "/dev/dri/renderD129"],
        );
        let mut detected = detect(r, &hw, false);
        assert_eq!(
            detected.source,
            Some(GpuSource {
                vendor: GpuVendor::Amd,
                name: None,
                memory: true
            })
        );
        assert_eq!(detected.unavailable, None);
        let reader = detected.reader.as_mut().unwrap();
        assert_eq!(
            reader.read(),
            GpuReading {
                busy: Some(37.0),
                memory: Some((1 << 30, 16 << 30))
            }
        );
        write(
            r,
            "sys/class/drm/renderD129/device/gpu_busy_percent",
            "nonsense",
        );
        assert_eq!(reader.read().busy, None, "a bad read is no value, not zero");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn no_readable_card_says_why() {
        let root = tempfile::tempdir().unwrap();
        let r = root.path();
        let detected = detect(r, &hardware("software", None, &[]), false);
        assert!(detected.reader.is_none() && detected.source.is_none());
        assert_eq!(detected.unavailable, Some(GpuUnavailable::NoCard));

        // Intel cards aren't measured yet.
        card(r, "renderD128", INTEL);
        let hw = hardware(
            "vaapi",
            Some("/dev/dri/renderD128"),
            &["/dev/dri/renderD128"],
        );
        assert_eq!(
            detect(r, &hw, false).unavailable,
            Some(GpuUnavailable::Intel)
        );

        // An AMD card without its usage file (an old kernel) can't be read.
        card(r, "renderD129", AMD);
        let hw = hardware(
            "vaapi",
            Some("/dev/dri/renderD128"),
            &["/dev/dri/renderD128", "/dev/dri/renderD129"],
        );
        assert_eq!(
            detect(r, &hw, false).unavailable,
            Some(GpuUnavailable::Unreadable)
        );
        // An NVIDIA card whose driver isn't in reach.
        let root = tempfile::tempdir().unwrap();
        card(root.path(), "renderD128", NVIDIA);
        let hw = hardware("software", None, &["/dev/dri/renderD128"]);
        assert_eq!(
            detect(root.path(), &hw, false).unavailable,
            Some(GpuUnavailable::Unreadable)
        );
    }

    #[test]
    fn nvml_figures_become_a_reading() {
        assert_eq!(
            nvidia_reading(Some(42), Some((512, 1024))),
            GpuReading {
                busy: Some(42.0),
                memory: Some((512, 1024))
            }
        );
        assert_eq!(nvidia_reading(Some(250), None).busy, Some(100.0));
        assert_eq!(nvidia_reading(None, Some((1, 0))), GpuReading::default());
        assert_eq!(nvidia_reading(None, Some((2048, 1024))).memory, None);
    }
}
