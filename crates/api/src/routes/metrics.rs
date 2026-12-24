//! System metrics: the server's CPU, memory, GPU and bandwidth use over a time range (the
//! `manage_settings` permission), for Server → Metrics.

use axum::extract::State;
use serde::{Deserialize, Serialize};
use truckbed_db::metrics::{Bucket, Metric};
use truckbed_metrics::MetricSources;
use utoipa::{IntoParams, ToSchema};

use crate::error::{ApiError, ApiResult};
use crate::extract::{Json, Query};
use crate::state::{AppState, ManageSettings};

/// A range has at most about this many points: buckets are made long enough.
pub const MAX_POINTS: i64 = 360;

/// How far back a metrics report reaches.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum MetricsRange {
    /// The last hour.
    #[default]
    Hour,
    /// The last 24 hours.
    Day,
    /// The last 7 days.
    Week,
    /// The last 30 days.
    Month,
}

impl MetricsRange {
    pub const fn seconds(self) -> i64 {
        match self {
            MetricsRange::Hour => 3600,
            MetricsRange::Day => 86_400,
            MetricsRange::Week => 7 * 86_400,
            MetricsRange::Month => 30 * 86_400,
        }
    }
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct MetricsParams {
    /// How far back: `hour` (the default), `day`, `week` or `month` (30 days).
    pub range: Option<MetricsRange>,
}

/// The server's use of its resources over a time range.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MetricsReport {
    pub range: MetricsRange,
    /// Unix ms the range starts and ends at.
    pub from: i64,
    pub to: i64,
    /// Seconds each point stands for: points are averages over that long. Points further
    /// apart than this have a gap between them (nothing was measured).
    pub step_seconds: i64,
    /// The running server takes samples (`metrics.enabled`).
    pub enabled: bool,
    /// Seconds between samples (`metrics.sample_seconds`): new figures arrive this often.
    pub sample_seconds: u32,
    /// Days samples are kept (`metrics.retention_days`).
    pub retention_days: u32,
    /// What this server measures.
    pub sources: MetricSources,
    /// Oldest first; times without a measurement have no point.
    pub points: Vec<MetricPoint>,
}

/// The averages over one step of a range. `null`: not measured then.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MetricPoint {
    /// Unix ms the step starts at.
    pub at: i64,
    /// Percent of the processor time the server's environment may use.
    pub cpu: Option<f64>,
    /// Bytes.
    pub memory_used: Option<i64>,
    pub memory_total: Option<i64>,
    /// Percent of the time the graphics card was busy.
    pub gpu_busy: Option<f64>,
    /// Bytes of the graphics card's own memory.
    pub gpu_memory_used: Option<i64>,
    pub gpu_memory_total: Option<i64>,
    /// Bytes per second the server received and sent over HTTP (request and response
    /// bodies).
    pub received: Option<f64>,
    pub sent: Option<f64>,
}

impl MetricPoint {
    fn of(bucket: &Bucket) -> Self {
        let tenth = |m: Metric| bucket.average(m).map(|v| (v * 10.0).round() / 10.0);
        let whole = |m: Metric| bucket.average(m).map(|v| v.round() as i64);
        let rate = |m: Metric| bucket.average(m).map(f64::round);
        Self {
            at: bucket.at,
            cpu: tenth(Metric::Cpu),
            memory_used: whole(Metric::MemoryUsed),
            memory_total: whole(Metric::MemoryTotal),
            gpu_busy: tenth(Metric::GpuBusy),
            gpu_memory_used: whole(Metric::GpuMemoryUsed),
            gpu_memory_total: whole(Metric::GpuMemoryTotal),
            received: rate(Metric::Received),
            sent: rate(Metric::Sent),
        }
    }
}

/// Seconds per point of `range`: at least one sample's worth, and few enough points.
pub fn step_seconds(range: MetricsRange, sample_seconds: u32) -> i64 {
    let fit = (range.seconds() + MAX_POINTS - 1) / MAX_POINTS;
    fit.max(i64::from(sample_seconds)).max(1)
}

/// CPU, memory, graphics card and bandwidth use over the last hour, day, week or 30 days, as
/// at most a few hundred averaged points, with what this server measures. Needs the
/// `manage_settings` permission.
#[utoipa::path(get, path = "/system/metrics", tag = "system", params(MetricsParams),
    responses(
        (status = 200, body = MetricsReport),
        (status = 400, body = truckbed_core::ApiErrorBody),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, body = truckbed_core::ApiErrorBody),
    ))]
pub async fn metrics(
    State(state): State<AppState>,
    _manager: ManageSettings,
    params: ApiResult<Query<MetricsParams>>,
) -> ApiResult<Json<MetricsReport>> {
    let Query(params) =
        params.map_err(|_| ApiError::bad_request("range must be hour, day, week or month"))?;
    let range = params.range.unwrap_or_default();
    let config = state.metrics.config();
    let step = step_seconds(range, config.sample_seconds());
    let to = truckbed_db::now_ms();
    let from = to - range.seconds() * 1000;
    // From the start of the bucket the range starts in, so the first point is a whole one.
    let since = from.div_euclid(step * 1000) * step * 1000;
    let buckets = state.metrics.buckets(&state.db, since, step * 1000).await?;
    Ok(Json(MetricsReport {
        range,
        from,
        to,
        step_seconds: step,
        enabled: config.enabled,
        sample_seconds: config.sample_seconds(),
        retention_days: config.retention_days,
        sources: state.metrics.sources(),
        points: buckets.iter().map(MetricPoint::of).collect(),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_range_fits_in_a_few_hundred_points() {
        for range in [
            MetricsRange::Hour,
            MetricsRange::Day,
            MetricsRange::Week,
            MetricsRange::Month,
        ] {
            for sample in [5, 10, 300] {
                let step = step_seconds(range, sample);
                assert!(step >= i64::from(sample), "{range:?} {sample}");
                // Plus one for the bucket the range starts in.
                assert!(range.seconds() / step <= MAX_POINTS, "{range:?} {sample}");
            }
        }
        assert_eq!(step_seconds(MetricsRange::Hour, 10), 10);
        assert_eq!(step_seconds(MetricsRange::Day, 10), 240);
        assert_eq!(step_seconds(MetricsRange::Month, 10), 7200);
    }
}
