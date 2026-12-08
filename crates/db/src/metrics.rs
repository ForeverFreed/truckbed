//! `system_metrics`: the server's CPU, memory, GPU and bandwidth use over time.
//!
//! Samples arrive in batches ([`insert`]). Samples older than a day are averaged into
//! 5-minute points ([`compact`]), and rows past the retention are deleted ([`prune`]). A
//! time range is read back already grouped into buckets ([`buckets`]) as sums, so the caller
//! can add the samples it hasn't written yet before dividing.

use sqlx::{AssertSqlSafe, Row};

use crate::{Db, Result};

/// One measured value. The order is the order of [`Sample::values`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Metric {
    /// Percent of the processor time the server's environment may use.
    Cpu,
    /// Bytes.
    MemoryUsed,
    MemoryTotal,
    /// Percent.
    GpuBusy,
    /// Bytes.
    GpuMemoryUsed,
    GpuMemoryTotal,
    /// Bytes per second received over HTTP.
    Received,
    /// Bytes per second sent over HTTP.
    Sent,
}

/// How many values a sample has.
pub const METRICS: usize = 8;

impl Metric {
    pub const ALL: [Metric; METRICS] = [
        Metric::Cpu,
        Metric::MemoryUsed,
        Metric::MemoryTotal,
        Metric::GpuBusy,
        Metric::GpuMemoryUsed,
        Metric::GpuMemoryTotal,
        Metric::Received,
        Metric::Sent,
    ];

    /// The column it is stored in.
    pub const fn column(self) -> &'static str {
        match self {
            Metric::Cpu => "cpu",
            Metric::MemoryUsed => "memory_used",
            Metric::MemoryTotal => "memory_total",
            Metric::GpuBusy => "gpu_busy",
            Metric::GpuMemoryUsed => "gpu_memory_used",
            Metric::GpuMemoryTotal => "gpu_memory_total",
            Metric::Received => "received",
            Metric::Sent => "sent",
        }
    }

    /// Whether it is a whole number of bytes (an `INTEGER` column).
    pub const fn whole(self) -> bool {
        matches!(
            self,
            Metric::MemoryUsed
                | Metric::MemoryTotal
                | Metric::GpuMemoryUsed
                | Metric::GpuMemoryTotal
        )
    }

    /// Its place in [`Sample::values`].
    pub const fn index(self) -> usize {
        self as usize
    }
}

/// Seconds a compacted point stands for.
pub const COMPACT_SPAN_SECS: i64 = 300;

/// Samples older than this are averaged into 5-minute points.
pub const COMPACT_AFTER_MS: i64 = 24 * 3600 * 1000;

/// One sample, or one 5-minute point.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Sample {
    /// Unix ms.
    pub at: i64,
    /// Seconds it stands for.
    pub span: i64,
    /// Indexed by [`Metric::index`]; `None`: not measured.
    pub values: [Option<f64>; METRICS],
}

impl Sample {
    pub fn get(&self, metric: Metric) -> Option<f64> {
        self.values[metric.index()]
    }

    pub fn set(&mut self, metric: Metric, value: Option<f64>) {
        self.values[metric.index()] = value.filter(|v| v.is_finite());
    }
}

/// The samples of one bucket of a time range, summed: each value's sum weighted by the
/// seconds its rows stand for, and those seconds.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Bucket {
    /// Unix ms the bucket starts at.
    pub at: i64,
    pub sums: [f64; METRICS],
    pub weights: [i64; METRICS],
}

impl Bucket {
    /// Adds a sample that isn't in the database yet.
    pub fn add(&mut self, sample: &Sample) {
        for metric in Metric::ALL {
            if let Some(v) = sample.get(metric) {
                self.sums[metric.index()] += v * sample.span as f64;
                self.weights[metric.index()] += sample.span;
            }
        }
    }

    /// The weighted average of `metric` over the bucket; `None` when nothing measured it.
    pub fn average(&self, metric: Metric) -> Option<f64> {
        let weight = self.weights[metric.index()];
        (weight > 0).then(|| self.sums[metric.index()] / weight as f64)
    }
}

fn columns() -> String {
    Metric::ALL.map(Metric::column).join(", ")
}

/// Writes a batch of samples in one transaction.
pub async fn insert(db: &Db, samples: &[Sample]) -> Result<()> {
    if samples.is_empty() {
        return Ok(());
    }
    let sql = format!(
        "INSERT INTO system_metrics (at, span, {}) VALUES (?, ?{})",
        columns(),
        ", ?".repeat(METRICS)
    );
    let mut tx = db.pool().begin().await?;
    for sample in samples {
        let mut query = sqlx::query(AssertSqlSafe(sql.clone()))
            .bind(sample.at)
            .bind(sample.span);
        for metric in Metric::ALL {
            let value = sample.get(metric);
            query = if metric.whole() {
                query.bind(value.map(|v| v.round() as i64))
            } else {
                query.bind(value)
            };
        }
        query.execute(&mut *tx).await?;
    }
    tx.commit().await?;
    Ok(())
}

/// `SUM(value * span)` and the seconds that measured it, for every metric.
fn weighted_sums() -> String {
    Metric::ALL
        .map(|m| {
            let c = m.column();
            format!("SUM({c} * span * 1.0), SUM(CASE WHEN {c} IS NULL THEN 0 ELSE span END)")
        })
        .join(", ")
}

/// Averages the samples taken before `before` (unix ms, rounded down to a 5-minute
/// boundary) into one row per 5 minutes, in one transaction. Rows that already stand for 5
/// minutes or more are left alone. Returns how many samples were replaced.
pub async fn compact(db: &Db, before: i64) -> Result<u64> {
    let step = COMPACT_SPAN_SECS * 1000;
    let before = before.div_euclid(step) * step;
    let averages = Metric::ALL
        .map(|m| {
            let c = m.column();
            let avg = format!(
                "SUM({c} * span * 1.0) / SUM(CASE WHEN {c} IS NULL THEN NULL ELSE span END)"
            );
            if m.whole() {
                format!("CAST(ROUND({avg}) AS INTEGER)")
            } else {
                avg
            }
        })
        .join(", ");
    let insert = format!(
        "INSERT INTO system_metrics (at, span, {cols})
         SELECT (at / {step}) * {step}, {COMPACT_SPAN_SECS}, {averages}
         FROM system_metrics WHERE span < {COMPACT_SPAN_SECS} AND at < ?
         GROUP BY at / {step}",
        cols = columns(),
    );
    let mut tx = db.pool().begin_with("BEGIN IMMEDIATE").await?;
    sqlx::query(AssertSqlSafe(insert))
        .bind(before)
        .execute(&mut *tx)
        .await?;
    let removed = sqlx::query(AssertSqlSafe(format!(
        "DELETE FROM system_metrics WHERE span < {COMPACT_SPAN_SECS} AND at < ?"
    )))
    .bind(before)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    tx.commit().await?;
    Ok(removed)
}

/// Deletes every row from before `before` (unix ms). Returns how many.
pub async fn prune(db: &Db, before: i64) -> Result<u64> {
    Ok(sqlx::query("DELETE FROM system_metrics WHERE at < ?")
        .bind(before)
        .execute(db.pool())
        .await?
        .rows_affected())
}

/// The rows from `since` (unix ms) on, grouped into buckets of `bucket_ms` that start at
/// multiples of it, oldest first. Buckets without rows are left out.
pub async fn buckets(db: &Db, since: i64, bucket_ms: i64) -> Result<Vec<Bucket>> {
    let bucket_ms = bucket_ms.max(1);
    let sql = format!(
        "SELECT (at / {bucket_ms}) * {bucket_ms} AS bucket, {sums}
         FROM system_metrics WHERE at >= ?
         GROUP BY at / {bucket_ms} ORDER BY bucket",
        sums = weighted_sums(),
    );
    let rows = sqlx::query(AssertSqlSafe(sql))
        .bind(since)
        .fetch_all(db.pool())
        .await?;
    rows.iter()
        .map(|row| {
            let mut bucket = Bucket {
                at: row.try_get(0)?,
                ..Bucket::default()
            };
            for metric in Metric::ALL {
                let i = metric.index();
                bucket.sums[i] = row.try_get::<Option<f64>, _>(1 + 2 * i)?.unwrap_or(0.0);
                bucket.weights[i] = row.try_get::<Option<i64>, _>(2 + 2 * i)?.unwrap_or(0);
            }
            Ok(bucket)
        })
        .collect()
}

/// How many rows there are, and how many of them are 5-minute points.
pub async fn counts(db: &Db) -> Result<(i64, i64)> {
    let row = sqlx::query(AssertSqlSafe(format!(
        "SELECT COUNT(*), COALESCE(SUM(span >= {COMPACT_SPAN_SECS}), 0) FROM system_metrics"
    )))
    .fetch_one(db.pool())
    .await?;
    Ok((row.try_get(0)?, row.try_get(1)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIN: i64 = 60_000;

    fn sample(at: i64, cpu: f64, memory: Option<f64>) -> Sample {
        let mut s = Sample {
            at,
            span: 10,
            ..Sample::default()
        };
        s.set(Metric::Cpu, Some(cpu));
        s.set(Metric::MemoryUsed, memory);
        s.set(Metric::Sent, Some(cpu * 1000.0));
        s
    }

    #[test]
    fn every_metric_has_its_own_place_and_column() {
        for (i, metric) in Metric::ALL.iter().enumerate() {
            assert_eq!(metric.index(), i, "{metric:?}");
        }
        let columns: std::collections::BTreeSet<_> =
            Metric::ALL.iter().map(|m| m.column()).collect();
        assert_eq!(columns.len(), METRICS);
        let mut s = Sample::default();
        s.set(Metric::Cpu, Some(f64::NAN));
        assert_eq!(s.get(Metric::Cpu), None, "NaN isn't a measurement");
    }

    #[tokio::test]
    async fn samples_come_back_averaged_per_bucket() {
        let db = Db::in_memory().await.unwrap();
        let t0 = 1_000 * MIN;
        insert(
            &db,
            &[
                sample(t0, 10.0, Some(100.0)),
                sample(t0 + 10_000, 30.0, None),
                sample(t0 + MIN, 50.0, Some(300.0)),
            ],
        )
        .await
        .unwrap();
        insert(&db, &[]).await.unwrap();

        let got = buckets(&db, t0, MIN).await.unwrap();
        assert_eq!(got.len(), 2, "{got:?}");
        assert_eq!(got[0].at, t0);
        assert_eq!(got[0].average(Metric::Cpu), Some(20.0));
        // Only the sample that measured memory counts for it.
        assert_eq!(got[0].average(Metric::MemoryUsed), Some(100.0));
        assert_eq!(got[0].average(Metric::GpuBusy), None);
        assert_eq!(got[1].average(Metric::Cpu), Some(50.0));
        assert_eq!(got[1].average(Metric::Sent), Some(50_000.0));

        // A sample not written yet joins its bucket.
        let mut first = got[0];
        first.add(&sample(t0 + 20_000, 80.0, None));
        assert_eq!(first.average(Metric::Cpu), Some(40.0));

        // `since` leaves older rows out.
        assert_eq!(buckets(&db, t0 + 10_001, MIN).await.unwrap().len(), 1);
    }

    #[tokio::test]
    async fn old_samples_become_five_minute_points_and_expire() {
        let db = Db::in_memory().await.unwrap();
        let step = COMPACT_SPAN_SECS * 1000;
        // A multiple of three periods, so the last check's one bucket holds all of them.
        let t0 = 9_999 * step;
        // Two 5-minute periods of samples, and one in a third, later period.
        let mut samples = Vec::new();
        for i in 0..30 {
            samples.push(sample(t0 + i * 10_000, i as f64, Some(1000.0)));
        }
        for i in 0..30 {
            samples.push(sample(t0 + step + i * 10_000, 50.0, None));
        }
        samples.push(sample(t0 + 2 * step + 5_000, 99.0, Some(5.0)));
        insert(&db, &samples).await.unwrap();

        // The boundary is rounded down: the third period stays as samples.
        let replaced = compact(&db, t0 + 2 * step + 60_000).await.unwrap();
        assert_eq!(replaced, 60);
        assert_eq!(counts(&db).await.unwrap(), (3, 2));
        let got = buckets(&db, 0, step).await.unwrap();
        assert_eq!(got.len(), 3, "{got:?}");
        assert_eq!(got[0].average(Metric::Cpu), Some(14.5));
        assert_eq!(got[0].average(Metric::MemoryUsed), Some(1000.0));
        assert_eq!(got[1].average(Metric::Cpu), Some(50.0));
        assert_eq!(
            got[1].average(Metric::MemoryUsed),
            None,
            "nothing measured it"
        );
        assert_eq!(got[2].average(Metric::Cpu), Some(99.0));
        // A point keeps its weight: 300 s against the 10 s sample.
        let all = buckets(&db, 0, 3 * step).await.unwrap();
        assert_eq!(all.len(), 1);
        let expected = (14.5 * 300.0 + 50.0 * 300.0 + 99.0 * 10.0) / 610.0;
        assert!((all[0].average(Metric::Cpu).unwrap() - expected).abs() < 1e-9);

        // Compacting again changes nothing.
        assert_eq!(compact(&db, t0 + 2 * step).await.unwrap(), 0);
        assert_eq!(counts(&db).await.unwrap(), (3, 2));

        assert_eq!(prune(&db, t0 + step).await.unwrap(), 1);
        assert_eq!(counts(&db).await.unwrap(), (2, 1));
    }
}
