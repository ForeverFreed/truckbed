//! The sampler: one sample per tick into memory, a batch into the database about once a
//! minute, and the old samples averaged and deleted after each batch.
//!
//! [`Sampler`] is the part that takes a moment as an argument, so tests drive it with any
//! clock. [`run`] is the task that drives it with the real one.

use tokio::sync::watch;
use tokio::time::{Instant, MissedTickBehavior};
use truckbed_db::Db;
use truckbed_db::metrics::{COMPACT_AFTER_MS, Metric, Sample};

use crate::{Metrics, Probe, Reading, locked};

/// Samples held in memory while the database refuses them: an hour's worth at most, the
/// oldest dropped first.
const MAX_HELD_SECS: usize = 3600;

const DAY_MS: i64 = 24 * 3600 * 1000;

/// Turns readings into samples for one [`Metrics`].
pub struct Sampler {
    metrics: Metrics,
    /// When the last sample was taken, and the byte counters then.
    last: (i64, u64, u64),
}

impl Sampler {
    /// A sampler whose first bandwidth figures count from `now` (unix ms).
    pub fn new(metrics: Metrics, now: i64) -> Self {
        let counters = metrics.counters();
        let last = (now, counters.received(), counters.sent());
        Self { metrics, last }
    }

    /// Adds the sample of `reading` taken at `now` (unix ms) to the ones held in memory, with
    /// the bandwidth used since the last one.
    pub fn record(&mut self, now: i64, reading: Reading) {
        let counters = self.metrics.counters();
        let (received, sent) = (counters.received(), counters.sent());
        let (then, received_then, sent_then) = self.last;
        let secs = (now - then) as f64 / 1000.0;
        let rate = |before: u64, after: u64| {
            (secs > 0.0).then(|| after.saturating_sub(before) as f64 / secs)
        };
        let span = self.metrics.config().sample_seconds();
        let mut sample = Sample {
            at: now,
            span: i64::from(span),
            ..Sample::default()
        };
        let bytes =
            |pair: Option<(u64, u64)>| pair.map(|(used, total)| (used as f64, total as f64));
        sample.set(Metric::Cpu, reading.cpu);
        sample.set(Metric::MemoryUsed, bytes(reading.memory).map(|m| m.0));
        sample.set(Metric::MemoryTotal, bytes(reading.memory).map(|m| m.1));
        sample.set(Metric::GpuBusy, reading.gpu.busy);
        sample.set(
            Metric::GpuMemoryUsed,
            bytes(reading.gpu.memory).map(|m| m.0),
        );
        sample.set(
            Metric::GpuMemoryTotal,
            bytes(reading.gpu.memory).map(|m| m.1),
        );
        sample.set(Metric::Received, rate(received_then, received));
        sample.set(Metric::Sent, rate(sent_then, sent));
        self.last = (now, received, sent);

        let mut held = locked(&self.metrics.0.pending);
        held.push_back(sample);
        let max = (MAX_HELD_SECS / span as usize).max(1);
        while held.len() > max {
            held.pop_front();
        }
    }

    /// Writes the samples held in memory, in one transaction. They stay held if it fails.
    pub async fn flush(&self, db: &Db) -> truckbed_db::Result<usize> {
        let batch: Vec<Sample> = locked(&self.metrics.0.pending).iter().copied().collect();
        truckbed_db::metrics::insert(db, &batch).await?;
        // Only this sampler adds samples, and not while it writes: the batch is still the
        // oldest part.
        let mut held = locked(&self.metrics.0.pending);
        let written = batch.len().min(held.len());
        held.drain(..written);
        Ok(batch.len())
    }

    /// Averages samples older than a day into 5-minute points, then deletes what is older
    /// than the retention. Each step is one transaction or statement.
    pub async fn maintain(&self, db: &Db, now: i64) -> truckbed_db::Result<()> {
        truckbed_db::metrics::compact(db, now - COMPACT_AFTER_MS).await?;
        let keep = i64::from(self.metrics.config().retention_days) * DAY_MS;
        truckbed_db::metrics::prune(db, now - keep).await?;
        Ok(())
    }
}

/// The sampler task: a sample every `sample_every`, a batch written every `flush_every`, and
/// whatever is held written when `stop` turns true. Only the probe's reading is raced
/// against `stop`; database work always runs to its end.
pub(crate) async fn run(
    metrics: Metrics,
    db: Db,
    probe: Box<dyn Probe>,
    mut stop: watch::Receiver<bool>,
) {
    let config = metrics.config();
    let period = config.sample_every.max(std::time::Duration::from_millis(1));
    let mut ticker = tokio::time::interval_at(Instant::now() + period, period);
    ticker.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let mut sampler = Sampler::new(metrics, truckbed_db::now_ms());
    let mut last_flush = Instant::now();
    if let Err(e) = sampler.maintain(&db, truckbed_db::now_ms()).await {
        tracing::warn!("cannot tidy the stored metrics: {e}");
    }
    let mut probe = Some(probe);
    while let Some(mut taken) = probe.take() {
        tokio::select! {
            _ = ticker.tick() => {}
            _ = stop.wait_for(|stopping| *stopping) => break,
        }
        let reading = tokio::task::spawn_blocking(move || {
            let reading = taken.read();
            (taken, reading)
        });
        let (returned, reading) = tokio::select! {
            joined = reading => match joined {
                Ok(done) => done,
                Err(e) => {
                    tracing::warn!("reading the system metrics failed, sampling stops: {e}");
                    break;
                }
            },
            _ = stop.wait_for(|stopping| *stopping) => break,
        };
        probe = Some(returned);
        sampler.record(truckbed_db::now_ms(), reading);
        if last_flush.elapsed() >= config.flush_every {
            last_flush = Instant::now();
            if let Err(e) = sampler.flush(&db).await {
                tracing::warn!("cannot write metrics: {e}");
                continue;
            }
            if let Err(e) = sampler.maintain(&db, truckbed_db::now_ms()).await {
                tracing::warn!("cannot tidy the stored metrics: {e}");
            }
        }
    }
    if let Err(e) = sampler.flush(&db).await {
        tracing::warn!("cannot write the last metrics: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::MetricsConfig;
    use crate::gpu::GpuReading;

    const MIN: i64 = 60_000;

    fn reading(cpu: f64) -> Reading {
        Reading {
            cpu: Some(cpu),
            memory: Some((1000, 4000)),
            gpu: GpuReading {
                busy: Some(cpu / 2.0),
                memory: None,
            },
        }
    }

    #[tokio::test]
    async fn samples_carry_rates_and_age_into_points() {
        let db = Db::in_memory().await.unwrap();
        let metrics = Metrics::new(MetricsConfig {
            retention_days: 2,
            ..MetricsConfig::default()
        });
        let day = DAY_MS;
        let t0 = 1_000_000 * MIN;
        let mut sampler = Sampler::new(metrics.clone(), t0);

        // 10 s later, with 50 kB received and 1 MB sent in between.
        let traffic = metrics.counters();
        let app = axum::Router::new()
            .route(
                "/",
                axum::routing::post(|_: axum::body::Bytes| async { vec![0u8; 1_000_000] }),
            )
            .layer(axum::middleware::from_fn_with_state(
                traffic,
                crate::bandwidth::count,
            ));
        let response = tower::ServiceExt::oneshot(
            app,
            axum::http::Request::post("/")
                .body(axum::body::Body::from(vec![1u8; 50_000]))
                .unwrap(),
        )
        .await
        .unwrap();
        http_body_util::BodyExt::collect(response.into_body())
            .await
            .unwrap();
        sampler.record(t0 + 10_000, reading(40.0));

        let held = metrics.pending();
        assert_eq!(held.len(), 1);
        let s = held[0];
        assert_eq!((s.at, s.span), (t0 + 10_000, 10));
        assert_eq!(s.get(Metric::Cpu), Some(40.0));
        assert_eq!(s.get(Metric::MemoryUsed), Some(1000.0));
        assert_eq!(s.get(Metric::MemoryTotal), Some(4000.0));
        assert_eq!(s.get(Metric::GpuBusy), Some(20.0));
        assert_eq!(s.get(Metric::GpuMemoryUsed), None);
        assert_eq!(s.get(Metric::Received), Some(5_000.0));
        assert_eq!(s.get(Metric::Sent), Some(100_000.0));

        // Nothing moved since: no traffic.
        sampler.record(t0 + 20_000, reading(60.0));
        assert_eq!(metrics.pending()[1].get(Metric::Sent), Some(0.0));

        // Held samples join their bucket before they are written...
        let got = metrics.buckets(&db, t0, MIN).await.unwrap();
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].average(Metric::Cpu), Some(50.0));
        // ...and after, without being counted twice.
        assert_eq!(sampler.flush(&db).await.unwrap(), 2);
        assert!(metrics.pending().is_empty());
        let got = metrics.buckets(&db, t0, MIN).await.unwrap();
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].weights[Metric::Cpu.index()], 20);
        assert_eq!(got[0].average(Metric::Cpu), Some(50.0));

        // A day and a half later the samples are one 5-minute point; after the retention
        // (two days) they are gone.
        sampler.maintain(&db, t0 + day + day / 2).await.unwrap();
        assert_eq!(truckbed_db::metrics::counts(&db).await.unwrap(), (1, 1));
        let got = metrics.buckets(&db, t0 - MIN, MIN).await.unwrap();
        assert_eq!(got[0].average(Metric::Cpu), Some(50.0));
        assert_eq!(got[0].average(Metric::MemoryTotal), Some(4000.0));
        sampler.maintain(&db, t0 + 2 * day + MIN).await.unwrap();
        assert_eq!(truckbed_db::metrics::counts(&db).await.unwrap(), (0, 0));
    }

    #[tokio::test]
    async fn samples_stay_held_while_the_database_refuses_them_up_to_an_hour() {
        let db = Db::in_memory().await.unwrap();
        let metrics = Metrics::new(MetricsConfig {
            sample_every: std::time::Duration::from_secs(60),
            ..MetricsConfig::default()
        });
        let mut sampler = Sampler::new(metrics.clone(), 0);
        truckbed_db::sqlx::query("DROP TABLE system_metrics")
            .execute(db.pool())
            .await
            .unwrap();
        for minute in 1..=70 {
            sampler.record(minute * MIN, reading(1.0));
        }
        assert!(sampler.flush(&db).await.is_err());
        let held = metrics.pending();
        assert_eq!(held.len(), 60, "an hour of one-minute samples");
        assert_eq!(held[0].at, 11 * MIN, "the oldest went first");
    }
}
