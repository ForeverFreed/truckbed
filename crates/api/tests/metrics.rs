//! System metrics: who may read them, how a range is checked, and how stored samples and the
//! ones still in memory come back as points.

mod common;

use axum::http::StatusCode;
use common::{Harness, user};
use serde_json::{Value, json};
use truckbed_db::metrics::{Metric, Sample};
use truckbed_metrics::{GpuSource, GpuUnavailable, GpuVendor, MetricSources, Reading, Sampler};

fn sample(at: i64, span: i64, cpu: f64) -> Sample {
    let mut s = Sample {
        at,
        span,
        ..Sample::default()
    };
    s.set(Metric::Cpu, Some(cpu));
    s.set(Metric::MemoryUsed, Some(1_000_000.0));
    s.set(Metric::MemoryTotal, Some(4_000_000.0));
    s.set(Metric::Sent, Some(2_500.0));
    s
}

fn points(report: &Value) -> &Vec<Value> {
    report["points"].as_array().unwrap()
}

#[tokio::test]
async fn only_server_managers_read_metrics_and_the_range_is_checked() {
    let h = Harness::new().await;
    let admin = h.admin().await;
    let (_, viewer) = user(&h, &admin, "viewer", json!({})).await;

    let r = h.get("/api/v1/system/metrics", Some(&viewer)).await;
    assert_eq!(r.json_at(StatusCode::FORBIDDEN)["code"], "forbidden");
    let r = h.get("/api/v1/system/metrics", None).await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED, "{}", r.text());

    let r = h
        .get("/api/v1/system/metrics?range=year", Some(&admin))
        .await;
    let body = r.json_at(StatusCode::BAD_REQUEST);
    assert_eq!(body["code"], "bad_request", "{body}");

    // Nothing measured yet: no points, and the default range is the last hour.
    let report = h
        .get("/api/v1/system/metrics", Some(&admin))
        .await
        .json_ok();
    assert_eq!(report["range"], "hour");
    assert_eq!(report["stepSeconds"], 10);
    assert_eq!(report["sampleSeconds"], 10);
    assert_eq!(report["retentionDays"], 30);
    assert_eq!(report["enabled"], true);
    assert_eq!(
        report["to"].as_i64().unwrap() - report["from"].as_i64().unwrap(),
        3_600_000
    );
    assert!(points(&report).is_empty(), "{report}");
}

#[tokio::test]
async fn stored_and_held_samples_come_back_as_bounded_points() {
    let h = Harness::new().await;
    let admin = h.admin().await;
    let metrics = &h.state.metrics;
    metrics.set_sources(MetricSources {
        cpu: true,
        memory: true,
        memory_limit: true,
        gpu: Some(GpuSource {
            vendor: GpuVendor::Amd,
            name: None,
            memory: true,
        }),
        gpu_unavailable: None,
    });

    let now = truckbed_db::now_ms();
    let minute = 60_000;
    // An hour of 10-second samples (the newest 20 s old, so it can't share the held
    // sample's point), a 5-minute point from two weeks ago, and one past the longest range.
    let mut stored: Vec<Sample> = (2..=361)
        .map(|i| sample(now - i * 10_000, 10, (i % 100) as f64))
        .collect();
    stored.push(sample(now - 14 * 1440 * minute, 300, 80.0));
    stored.push(sample(now - 31 * 1440 * minute, 300, 99.0));
    truckbed_db::metrics::insert(&h.state.db, &stored)
        .await
        .unwrap();
    // A sample still in memory: shown before it is written.
    let mut sampler = Sampler::new(metrics.clone(), now - 10_000);
    sampler.record(
        now - 1,
        Reading {
            cpu: Some(12.5),
            ..Reading::default()
        },
    );

    let report = h
        .get("/api/v1/system/metrics?range=hour", Some(&admin))
        .await
        .json_ok();
    assert_eq!(report["sources"]["memoryLimit"], true);
    assert_eq!(report["sources"]["gpu"]["vendor"], "amd");
    assert_eq!(report["sources"]["gpuUnavailable"], Value::Null);
    let hour = points(&report);
    assert!(
        (300..=362).contains(&hour.len()),
        "{} points in the last hour",
        hour.len()
    );
    let last = hour.last().unwrap();
    assert_eq!(last["cpu"], 12.5, "{last}");
    assert_eq!(
        last["memoryUsed"],
        Value::Null,
        "the held sample didn't measure it"
    );
    let full = &hour[hour.len() - 2];
    assert_eq!(full["memoryUsed"], 1_000_000);
    assert_eq!(full["memoryTotal"], 4_000_000);
    assert_eq!(full["sent"], 2500.0);
    assert_eq!(full["gpuBusy"], Value::Null);
    let at: Vec<i64> = hour.iter().map(|p| p["at"].as_i64().unwrap()).collect();
    assert!(at.windows(2).all(|w| w[0] < w[1]), "oldest first");

    // Longer ranges average more samples per point and stay a few hundred points long.
    let month = h
        .get("/api/v1/system/metrics?range=month", Some(&admin))
        .await
        .json_ok();
    assert_eq!(month["stepSeconds"], 7200);
    let points = points(&month);
    assert!(points.len() <= 362, "{}", points.len());
    let cpus: Vec<f64> = points.iter().filter_map(|p| p["cpu"].as_f64()).collect();
    assert!(cpus.contains(&80.0), "the two-week-old point: {cpus:?}");
    assert!(
        !cpus.contains(&99.0),
        "nothing older than 30 days: {cpus:?}"
    );
    let day = h
        .get("/api/v1/system/metrics?range=day", Some(&admin))
        .await
        .json_ok();
    assert_eq!(day["stepSeconds"], 240);
    assert!(points_len(&day) <= 362);
    let week = h
        .get("/api/v1/system/metrics?range=week", Some(&admin))
        .await
        .json_ok();
    assert!(points_len(&week) <= 362);
    assert_eq!(
        week["sources"]["gpuUnavailable"],
        Value::Null,
        "{}",
        week["sources"]
    );

    // Without a card, the report says why.
    metrics.set_sources(MetricSources {
        gpu_unavailable: Some(GpuUnavailable::Intel),
        ..MetricSources::default()
    });
    let report = h
        .get("/api/v1/system/metrics", Some(&admin))
        .await
        .json_ok();
    assert_eq!(report["sources"]["gpu"], Value::Null);
    assert_eq!(report["sources"]["gpuUnavailable"], "intel");
}

fn points_len(report: &Value) -> usize {
    points(report).len()
}
