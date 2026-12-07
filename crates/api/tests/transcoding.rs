//! The transcoding hardware report (`GET /system/transcoding`).

mod common;

use axum::http::StatusCode;
use common::Harness;
use serde_json::json;

/// Without a graphics card, every codec switch is listed and says why it can't be on.
#[tokio::test]
async fn hardware_report_without_a_gpu() {
    let h = Harness::new().await;
    let admin = h.admin().await;
    let r = h.get("/api/v1/system/transcoding", Some(&admin)).await;
    let report = r.json_at(StatusCode::OK);
    assert_eq!(report["encoder"], "software");
    assert!(report["gpu"].is_null(), "{report}");
    let switch = |codec: &str| json!({"codec": codec, "bitDepth": null, "off": false, "unavailable": "noGpu"});
    let decode: Vec<_> = [
        "h264",
        "hevc",
        "av1",
        "vp9",
        "vp8",
        "mpeg2video",
        "mpeg4",
        "vc1",
    ]
    .into_iter()
    .map(switch)
    .collect();
    assert_eq!(report["decodeCodecs"], json!(decode));
    assert_eq!(report["encodeCodecs"], json!([switch("h264")]));
}
