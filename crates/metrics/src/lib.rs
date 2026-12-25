//! System metrics for Server → Metrics: the server's CPU, memory, GPU and bandwidth use over
//! time (docs/decisions.md, "System metrics").
//!
//! A [`Probe`] reads CPU, memory and GPU use ([`SystemProbe`] on a real machine), and
//! [`ByteCounters`] count the HTTP bodies the server receives and sends. The sampler task
//! ([`Metrics::start`]) takes a sample every 10 seconds, keeps the newest ones in
//! memory and writes them to the database about once a minute and when the server stops. It
//! also averages samples older than a day into 5-minute points and deletes what is older
//! than the retention, so the database stays small.

use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use serde::Serialize;
use tokio::sync::watch;
use tokio::task::JoinHandle;
use truckbed_db::Db;
use truckbed_db::metrics::{Bucket, Sample};
use utoipa::ToSchema;

pub mod bandwidth;
pub mod gpu;
pub mod probe;
mod sampler;

pub use bandwidth::ByteCounters;
pub use probe::{Probe, Reading, SystemProbe};
pub use sampler::Sampler;

/// Time between samples: short enough for the graph of the last hour to follow what the server
/// does. Samples of one day are kept as they are, so a shorter one makes the database bigger.
const SAMPLE_EVERY: Duration = Duration::from_secs(10);

/// What the sampler runs with: the `[metrics]` settings and its own times.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MetricsConfig {
    /// Take samples. Off: nothing new is recorded, and what is stored still ages out.
    pub enabled: bool,
    /// Time between samples.
    pub sample_every: Duration,
    /// Days samples are kept.
    pub retention_days: u32,
    /// How long samples wait in memory before they are written.
    pub flush_every: Duration,
}

impl MetricsConfig {
    /// Seconds one sample stands for (at least 1).
    pub fn sample_seconds(&self) -> u32 {
        u32::try_from(self.sample_every.as_secs())
            .unwrap_or(u32::MAX)
            .max(1)
    }
}

impl Default for MetricsConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            sample_every: SAMPLE_EVERY,
            retention_days: 30,
            flush_every: Duration::from_secs(60),
        }
    }
}

/// What this server measures.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MetricSources {
    /// CPU use is measured.
    pub cpu: bool,
    /// Memory use is measured.
    pub memory: bool,
    /// The memory total is a limit set on the server's container (its cgroup), not all of
    /// the machine's memory.
    pub memory_limit: bool,
    /// The graphics card that is measured; `null` when none is.
    pub gpu: Option<GpuSource>,
    /// Why no graphics card is measured, when none is.
    pub gpu_unavailable: Option<GpuUnavailable>,
}

/// A graphics card that is measured.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct GpuSource {
    pub vendor: GpuVendor,
    /// The card's model, when its driver tells.
    pub name: Option<String>,
    /// Its memory use is measured too.
    pub memory: bool,
}

/// Who made a measured graphics card.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub enum GpuVendor {
    /// Read from the kernel's sysfs files.
    Amd,
    /// Read through NVML.
    Nvidia,
}

/// Why no graphics card is measured.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub enum GpuUnavailable {
    /// The server sees no graphics card.
    NoCard,
    /// The card is an Intel one, which isn't measured yet.
    Intel,
    /// There is a card, but its usage can't be read (no usage files, or no NVML for an
    /// NVIDIA card).
    Unreadable,
    /// Graphics cards are only measured on Linux.
    Unsupported,
}

/// The sampler's shared state: settings, byte counters, what is measured, and the samples
/// not written yet. Cheap to clone. Created stopped; [`start`](Self::start) runs it.
#[derive(Clone, Default)]
pub struct Metrics(Arc<Inner>);

#[derive(Default)]
struct Inner {
    config: MetricsConfig,
    counters: ByteCounters,
    sources: Mutex<MetricSources>,
    /// The newest samples, oldest first, until they are written.
    pending: Mutex<VecDeque<Sample>>,
    stop: watch::Sender<bool>,
    task: Mutex<Option<JoinHandle<()>>>,
}

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Metrics {
    pub fn new(config: MetricsConfig) -> Self {
        Self(Arc::new(Inner {
            config,
            ..Inner::default()
        }))
    }

    pub fn config(&self) -> MetricsConfig {
        self.0.config
    }

    /// The counters [`bandwidth::count`] adds to.
    pub fn counters(&self) -> ByteCounters {
        self.0.counters.clone()
    }

    /// What is measured.
    pub fn sources(&self) -> MetricSources {
        locked(&self.0.sources).clone()
    }

    pub fn set_sources(&self, sources: MetricSources) {
        *locked(&self.0.sources) = sources;
    }

    /// The samples not written to the database yet, oldest first.
    pub fn pending(&self) -> Vec<Sample> {
        locked(&self.0.pending).iter().copied().collect()
    }

    /// Starts the sampler task with `probe`: sampling when the settings turn it on, or only
    /// one pass of averaging and deleting old samples when they turn it off. Call once.
    pub fn start(&self, db: Db, probe: Box<dyn Probe>) {
        self.set_sources(probe.sources());
        let stop = self.0.stop.subscribe();
        let task = if self.config().enabled {
            tokio::spawn(sampler::run(self.clone(), db, probe, stop))
        } else {
            let sampler = Sampler::new(self.clone(), truckbed_db::now_ms());
            tokio::spawn(async move {
                if let Err(e) = sampler.maintain(&db, truckbed_db::now_ms()).await {
                    tracing::warn!("cannot tidy the stored metrics: {e}");
                }
            })
        };
        *locked(&self.0.task) = Some(task);
    }

    /// Stops the sampler task and waits for it to write the samples it still holds.
    pub async fn stop(&self) {
        self.0.stop.send_replace(true);
        let task = locked(&self.0.task).take();
        if let Some(task) = task
            && let Err(e) = task.await
        {
            tracing::warn!("the metrics sampler stopped abnormally: {e}");
        }
    }

    /// The samples from `since` (unix ms) on, stored and not yet written, in buckets of
    /// `step_ms` that start at multiples of it, oldest first. Empty buckets are left out.
    pub async fn buckets(
        &self,
        db: &Db,
        since: i64,
        step_ms: i64,
    ) -> truckbed_db::Result<Vec<Bucket>> {
        let step_ms = step_ms.max(1);
        let stored = truckbed_db::metrics::buckets(db, since, step_ms).await?;
        let mut merged: BTreeMap<i64, Bucket> = stored.into_iter().map(|b| (b.at, b)).collect();
        for sample in self.pending().iter().filter(|s| s.at >= since) {
            let at = sample.at.div_euclid(step_ms) * step_ms;
            merged
                .entry(at)
                .or_insert_with(|| Bucket {
                    at,
                    ..Bucket::default()
                })
                .add(sample);
        }
        Ok(merged.into_values().collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A probe whose CPU reading counts up from 1.
    struct Counting(f64);

    impl Probe for Counting {
        fn sources(&self) -> MetricSources {
            MetricSources {
                cpu: true,
                gpu_unavailable: Some(GpuUnavailable::NoCard),
                ..MetricSources::default()
            }
        }

        fn read(&mut self) -> Reading {
            self.0 += 1.0;
            Reading {
                cpu: Some(self.0),
                ..Reading::default()
            }
        }
    }

    /// A probe that counts its readings: its CPU reading is the count.
    struct Shared(Arc<std::sync::atomic::AtomicU32>);

    impl Probe for Shared {
        fn sources(&self) -> MetricSources {
            MetricSources::default()
        }

        fn read(&mut self) -> Reading {
            let n = self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
            Reading {
                cpu: Some(f64::from(n)),
                ..Reading::default()
            }
        }
    }

    async fn stored(db: &Db) -> i64 {
        truckbed_db::metrics::counts(db).await.unwrap().0
    }

    #[tokio::test]
    async fn the_task_writes_samples_in_batches_and_what_it_holds_when_stopped() {
        let db = Db::in_memory().await.unwrap();
        let metrics = Metrics::new(MetricsConfig {
            sample_every: Duration::from_millis(10),
            flush_every: Duration::from_millis(200),
            ..MetricsConfig::default()
        });
        let reads = Arc::new(std::sync::atomic::AtomicU32::new(0));
        metrics.start(db.clone(), Box::new(Shared(reads.clone())));

        // Samples wait in memory, then go to the database together.
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        let mut held = 0;
        while stored(&db).await == 0 {
            held = held.max(metrics.pending().len());
            assert!(std::time::Instant::now() < deadline, "no batch was written");
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        assert!(
            held >= 2,
            "samples were written one by one ({held} held at most)"
        );

        metrics.stop().await;
        // A reading still in progress when the task stopped isn't a sample.
        let taken = i64::from(reads.load(std::sync::atomic::Ordering::SeqCst));
        let kept = stored(&db).await;
        assert!(
            kept == taken || kept + 1 == taken,
            "{kept} of {taken} samples written"
        );
        assert!(metrics.pending().is_empty());
        // Every sample is in order, each standing for one second (the shortest span).
        let rows: Vec<(f64, i64)> =
            truckbed_db::sqlx::query_as("SELECT cpu, span FROM system_metrics ORDER BY rowid")
                .fetch_all(db.pool())
                .await
                .unwrap();
        let expected: Vec<(f64, i64)> = (1..=kept).map(|n| (n as f64, 1)).collect();
        assert_eq!(rows, expected);
    }

    #[tokio::test]
    async fn turned_off_it_takes_no_samples_but_old_ones_still_expire() {
        let db = Db::in_memory().await.unwrap();
        let old = Sample {
            at: truckbed_db::now_ms() - 40 * 86_400_000,
            span: 300,
            ..Sample::default()
        };
        truckbed_db::metrics::insert(&db, &[old]).await.unwrap();
        let metrics = Metrics::new(MetricsConfig {
            enabled: false,
            ..MetricsConfig::default()
        });
        metrics.start(db.clone(), Box::new(Counting(0.0)));
        metrics.stop().await;
        assert_eq!(truckbed_db::metrics::counts(&db).await.unwrap().0, 0);
        assert!(
            metrics.sources().cpu,
            "what could be measured is still reported"
        );
        assert!(metrics.pending().is_empty());
    }
}
