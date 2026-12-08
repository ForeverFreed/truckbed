//! What one sample measures, and the machine's own probe: CPU and memory from the files
//! Linux keeps for the server's environment, and the GPU from [`crate::gpu`].
//!
//! "The server's environment" is what the kernel shows this process: inside a container,
//! its cgroup (the container's CPU time and memory limit); on a plain machine, the whole
//! machine. Other systems report CPU and memory as not measured.

use std::path::{Path, PathBuf};

use crate::MetricSources;
use crate::gpu::{Detected, GpuReader, GpuReading};

/// One reading of every source. `None`: not measured.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Reading {
    /// Percent of the CPU time the environment may use, since the last reading.
    pub cpu: Option<f64>,
    /// Bytes `(used, total)`.
    pub memory: Option<(u64, u64)>,
    pub gpu: GpuReading,
}

/// A source of readings. [`read`](Probe::read) does blocking file I/O (or a driver call), so
/// the sampler calls it on a blocking thread.
pub trait Probe: Send + 'static {
    /// What this probe measures.
    fn sources(&self) -> MetricSources;
    /// Reads every value. Values that are rates (CPU) compare against the previous call; the
    /// first call has none to compare with.
    fn read(&mut self) -> Reading;
}

/// The probe of the machine the server runs on.
pub struct SystemProbe {
    cpu: CpuSource,
    last_cpu: Option<CpuTimes>,
    memory: MemorySource,
    memory_limit: bool,
    gpu: Option<Box<dyn GpuReader>>,
    sources: MetricSources,
}

/// Where CPU time is read from.
#[derive(Debug, Clone, PartialEq)]
enum CpuSource {
    /// The cgroup v2 `cpu.stat` at the root of the environment's cgroup tree, and how many
    /// CPUs the environment may use (its `cpu.max` quota, or the CPUs it can run on).
    Cgroup {
        stat: PathBuf,
        cpus: f64,
    },
    /// `/proc/stat`: busy and total time of the whole machine.
    ProcStat(PathBuf),
    None,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum CpuTimes {
    /// Microseconds of CPU time used, and when they were read.
    Cgroup {
        usage_us: u64,
        at: std::time::Instant,
    },
    /// Busy and total ticks.
    ProcStat { busy: u64, total: u64 },
}

/// Where memory use is read from.
#[derive(Debug, Clone, PartialEq)]
enum MemorySource {
    /// The environment's cgroup (`memory.current`, `memory.stat`, `memory.max`), with
    /// `/proc/meminfo` for the total when there's no limit.
    Cgroup {
        dir: PathBuf,
        meminfo: PathBuf,
    },
    /// `/proc/meminfo`: the whole machine.
    MemInfo(PathBuf),
    None,
}

impl SystemProbe {
    /// Finds what this machine lets the server read, below `root` (`/` outside tests), and
    /// measures the GPU with `gpu` (see [`crate::gpu::detect`]).
    pub fn detect(root: &Path, gpu: Detected) -> Self {
        let (cpu, memory) = if cfg!(target_os = "linux") {
            (cpu_source(root), memory_source(root))
        } else {
            (CpuSource::None, MemorySource::None)
        };
        let memory_limit = match &memory {
            MemorySource::Cgroup { dir, .. } => read(&dir.join("memory.max"))
                .and_then(|t| parse_limit(&t))
                .is_some(),
            _ => false,
        };
        let mut probe = Self {
            sources: MetricSources {
                cpu: cpu != CpuSource::None,
                memory: memory != MemorySource::None,
                memory_limit,
                gpu: gpu.source,
                gpu_unavailable: gpu.unavailable,
            },
            cpu,
            last_cpu: None,
            memory,
            memory_limit,
            gpu: gpu.reader,
        };
        // A source that is there but can't be read isn't one.
        let first = probe.read();
        probe.sources.memory &= first.memory.is_some();
        probe.sources.memory_limit &= probe.sources.memory;
        if probe.last_cpu.is_none() {
            probe.sources.cpu = false;
            probe.cpu = CpuSource::None;
        }
        probe
    }

    fn read_cpu(&mut self) -> Option<f64> {
        let now = match &self.cpu {
            CpuSource::Cgroup { stat, .. } => CpuTimes::Cgroup {
                usage_us: parse_cpu_usage(&read(stat)?)?,
                at: std::time::Instant::now(),
            },
            CpuSource::ProcStat(file) => {
                let (busy, total) = parse_proc_stat(&read(file)?)?;
                CpuTimes::ProcStat { busy, total }
            }
            CpuSource::None => return None,
        };
        let last = self.last_cpu.replace(now)?;
        match (last, now, &self.cpu) {
            (
                CpuTimes::Cgroup {
                    usage_us: a,
                    at: t0,
                },
                CpuTimes::Cgroup {
                    usage_us: b,
                    at: t1,
                },
                CpuSource::Cgroup { cpus, .. },
            ) => cgroup_percent(a, b, t1.duration_since(t0).as_micros() as f64, *cpus),
            (
                CpuTimes::ProcStat {
                    busy: b0,
                    total: t0,
                },
                CpuTimes::ProcStat {
                    busy: b1,
                    total: t1,
                },
                _,
            ) => ticks_percent(b0, t0, b1, t1),
            _ => None,
        }
    }

    fn read_memory(&self) -> Option<(u64, u64)> {
        match &self.memory {
            MemorySource::Cgroup { dir, meminfo } => {
                let current = read(&dir.join("memory.current"))?
                    .trim()
                    .parse::<u64>()
                    .ok()?;
                // Page cache the kernel can drop at once isn't counted as used, as `free`
                // and container tools do.
                let inactive = read(&dir.join("memory.stat"))
                    .and_then(|t| stat_field(&t, "inactive_file"))
                    .unwrap_or(0);
                let used = current.saturating_sub(inactive);
                let limit = if self.memory_limit {
                    read(&dir.join("memory.max")).and_then(|t| parse_limit(&t))
                } else {
                    None
                };
                let total = match limit {
                    Some(limit) => limit,
                    None => parse_meminfo(&read(meminfo)?)?.1,
                };
                Some((used, total))
            }
            MemorySource::MemInfo(file) => parse_meminfo(&read(file)?),
            MemorySource::None => None,
        }
    }
}

impl Probe for SystemProbe {
    fn sources(&self) -> MetricSources {
        self.sources.clone()
    }

    fn read(&mut self) -> Reading {
        Reading {
            cpu: self.read_cpu(),
            memory: self.read_memory(),
            gpu: self.gpu.as_mut().map(|gpu| gpu.read()).unwrap_or_default(),
        }
    }
}

/// The file's text; `None` when it can't be read.
pub(crate) fn read(path: &Path) -> Option<String> {
    std::fs::read_to_string(path).ok()
}

fn cpu_source(root: &Path) -> CpuSource {
    let cgroup = root.join("sys/fs/cgroup");
    let stat = cgroup.join("cpu.stat");
    if read(&stat).as_deref().and_then(parse_cpu_usage).is_some() {
        let quota = read(&cgroup.join("cpu.max")).and_then(|t| parse_cpu_max(&t));
        let cpus = quota.unwrap_or_else(|| {
            std::thread::available_parallelism().map_or(1.0, |n| n.get() as f64)
        });
        return CpuSource::Cgroup { stat, cpus };
    }
    let proc_stat = root.join("proc/stat");
    if read(&proc_stat)
        .as_deref()
        .and_then(parse_proc_stat)
        .is_some()
    {
        return CpuSource::ProcStat(proc_stat);
    }
    CpuSource::None
}

fn memory_source(root: &Path) -> MemorySource {
    let dir = root.join("sys/fs/cgroup");
    let meminfo = root.join("proc/meminfo");
    // The root of a cgroup tree has no `memory.current`: then the machine's own figures are
    // the environment's.
    if read(&dir.join("memory.current")).is_some() {
        return MemorySource::Cgroup { dir, meminfo };
    }
    if read(&meminfo).as_deref().and_then(parse_meminfo).is_some() {
        return MemorySource::MemInfo(meminfo);
    }
    MemorySource::None
}

/// `usage_usec` from a cgroup v2 `cpu.stat`.
fn parse_cpu_usage(text: &str) -> Option<u64> {
    stat_field(text, "usage_usec")
}

/// A `name value` line's value, from a cgroup stat file.
fn stat_field(text: &str, name: &str) -> Option<u64> {
    text.lines().find_map(|line| {
        let (key, value) = line.split_once(' ')?;
        (key == name).then(|| value.trim().parse().ok())?
    })
}

/// CPUs a `cpu.max` quota allows ("150000 100000" is 1.5); `None` for no quota ("max").
fn parse_cpu_max(text: &str) -> Option<f64> {
    let mut parts = text.split_whitespace();
    let quota: f64 = parts.next()?.parse().ok()?;
    let period: f64 = parts.next()?.parse().ok()?;
    (quota > 0.0 && period > 0.0).then_some(quota / period)
}

/// A memory limit in bytes; `None` for no limit ("max").
fn parse_limit(text: &str) -> Option<u64> {
    text.trim().parse().ok()
}

/// Busy and total ticks of all CPUs, from the first line of `/proc/stat`. Idle and waiting
/// for I/O count as not busy.
fn parse_proc_stat(text: &str) -> Option<(u64, u64)> {
    let line = text.lines().next()?.strip_prefix("cpu ")?;
    let ticks: Vec<u64> = line
        .split_whitespace()
        .map(str::parse)
        .collect::<Result<_, _>>()
        .ok()?;
    if ticks.len() < 4 {
        return None;
    }
    // user nice system idle iowait irq softirq steal (guest time is already in user).
    let total: u64 = ticks.iter().take(8).sum();
    let idle = ticks[3] + ticks.get(4).copied().unwrap_or(0);
    Some((total - idle, total))
}

/// `(used, total)` bytes from `/proc/meminfo`: used is what isn't available.
fn parse_meminfo(text: &str) -> Option<(u64, u64)> {
    let field = |name: &str| {
        text.lines().find_map(|line| {
            let rest = line.strip_prefix(name)?.strip_prefix(':')?;
            let kb: u64 = rest.trim().trim_end_matches("kB").trim().parse().ok()?;
            Some(kb * 1024)
        })
    };
    let total = field("MemTotal")?;
    let available = field("MemAvailable")?;
    Some((total.saturating_sub(available), total))
}

/// CPU use in percent of `cpus` CPUs, from two readings of used microseconds `wall_us` apart.
fn cgroup_percent(before: u64, after: u64, wall_us: f64, cpus: f64) -> Option<f64> {
    if wall_us <= 0.0 || cpus <= 0.0 || after < before {
        return None;
    }
    Some(((after - before) as f64 / (wall_us * cpus) * 100.0).clamp(0.0, 100.0))
}

/// CPU use in percent from two readings of busy and total ticks.
fn ticks_percent(busy0: u64, total0: u64, busy1: u64, total1: u64) -> Option<f64> {
    let total = total1.checked_sub(total0).filter(|t| *t > 0)?;
    let busy = busy1.checked_sub(busy0)?;
    Some((busy as f64 / total as f64 * 100.0).clamp(0.0, 100.0))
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

    fn no_card() -> Detected {
        Detected {
            reader: None,
            source: None,
            unavailable: Some(crate::GpuUnavailable::NoCard),
        }
    }

    const MEMINFO: &str =
        "MemTotal:       16000000 kB\nMemFree:  1000 kB\nMemAvailable:   12000000 kB\n";

    #[test]
    fn parses_what_linux_writes() {
        assert_eq!(
            parse_cpu_usage("usage_usec 4369997462\nuser_usec 3635848055\n"),
            Some(4_369_997_462)
        );
        assert_eq!(parse_cpu_usage("user_usec 1\n"), None);
        assert_eq!(parse_cpu_max("150000 100000\n"), Some(1.5));
        assert_eq!(parse_cpu_max("max 100000\n"), None);
        assert_eq!(parse_limit("max\n"), None);
        assert_eq!(parse_limit("1073741824\n"), Some(1 << 30));
        assert_eq!(
            parse_proc_stat("cpu  100 0 50 800 50 0 0 0 0 0\ncpu0 1 2 3 4\n"),
            Some((150, 1000))
        );
        assert_eq!(parse_proc_stat("intr 1 2 3\n"), None);
        assert_eq!(
            parse_meminfo(MEMINFO),
            Some((4_000_000 * 1024, 16_000_000 * 1024))
        );
        assert_eq!(
            stat_field(
                "anon 5\ninactive_file 300\nactive_file 7\n",
                "inactive_file"
            ),
            Some(300)
        );
    }

    #[test]
    fn cpu_percent_is_bounded() {
        // 1.5 CPUs' worth of time over one second, on 2 CPUs.
        assert_eq!(cgroup_percent(0, 1_500_000, 1_000_000.0, 2.0), Some(75.0));
        assert_eq!(cgroup_percent(0, 9_000_000, 1_000_000.0, 2.0), Some(100.0));
        assert_eq!(
            cgroup_percent(10, 5, 1_000_000.0, 2.0),
            None,
            "counter went back"
        );
        assert_eq!(cgroup_percent(0, 5, 0.0, 2.0), None);
        assert_eq!(ticks_percent(100, 1000, 150, 1100), Some(50.0));
        assert_eq!(ticks_percent(100, 1000, 150, 1000), None);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_container_reports_its_own_cpu_and_memory_limit() {
        let root = tempfile::tempdir().unwrap();
        let r = root.path();
        write(r, "sys/fs/cgroup/cpu.stat", "usage_usec 1000\n");
        write(r, "sys/fs/cgroup/cpu.max", "200000 100000\n");
        write(r, "sys/fs/cgroup/memory.current", "3000\n");
        write(
            r,
            "sys/fs/cgroup/memory.stat",
            "anon 1000\ninactive_file 1000\n",
        );
        write(r, "sys/fs/cgroup/memory.max", "8000\n");
        write(r, "proc/meminfo", MEMINFO);
        write(r, "proc/stat", "cpu  1 0 1 8 0 0 0 0 0 0\n");

        let mut probe = SystemProbe::detect(r, no_card());
        assert_eq!(
            probe.cpu,
            CpuSource::Cgroup {
                stat: r.join("sys/fs/cgroup/cpu.stat"),
                cpus: 2.0
            }
        );
        let sources = probe.sources();
        assert!(
            sources.cpu && sources.memory && sources.memory_limit,
            "{sources:?}"
        );
        assert_eq!(sources.gpu, None);

        let reading = probe.read();
        assert_eq!(reading.memory, Some((2000, 8000)));
        assert_eq!(reading.gpu, GpuReading::default());
        assert!(
            reading.cpu.is_some_and(|c| (0.0..=100.0).contains(&c)),
            "{reading:?}"
        );

        // Without a limit the total is the machine's.
        write(r, "sys/fs/cgroup/memory.max", "max\n");
        let mut probe = SystemProbe::detect(r, no_card());
        assert!(!probe.sources().memory_limit);
        assert_eq!(probe.read().memory, Some((2000, 16_000_000 * 1024)));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_plain_machine_reports_the_whole_machine() {
        let root = tempfile::tempdir().unwrap();
        let r = root.path();
        // The root of the cgroup tree: CPU time, but no memory.current.
        write(r, "sys/fs/cgroup/cpu.stat", "usage_usec 1000\n");
        write(r, "proc/meminfo", MEMINFO);
        let mut probe = SystemProbe::detect(r, no_card());
        assert!(matches!(probe.cpu, CpuSource::Cgroup { .. }));
        assert!(!probe.sources().memory_limit);
        assert_eq!(
            probe.read().memory,
            Some((4_000_000 * 1024, 16_000_000 * 1024))
        );

        // No cgroup v2 CPU time: /proc/stat, by ticks.
        std::fs::remove_file(r.join("sys/fs/cgroup/cpu.stat")).unwrap();
        write(r, "proc/stat", "cpu  100 0 50 800 50 0 0 0 0 0\n");
        let mut probe = SystemProbe::detect(r, no_card());
        assert_eq!(probe.cpu, CpuSource::ProcStat(r.join("proc/stat")));
        write(r, "proc/stat", "cpu  150 0 100 850 50 0 0 0 0 0\n");
        let cpu = probe.read().cpu.unwrap();
        assert!((cpu - 100.0 / 1.5).abs() < 1e-9, "{cpu}");
    }

    #[test]
    fn nothing_readable_is_nothing_measured() {
        let root = tempfile::tempdir().unwrap();
        let mut probe = SystemProbe::detect(root.path(), no_card());
        let sources = probe.sources();
        assert!(!sources.cpu && !sources.memory && !sources.memory_limit);
        assert_eq!(probe.read(), Reading::default());
    }
}
