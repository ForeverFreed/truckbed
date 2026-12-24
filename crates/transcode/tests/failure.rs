//! Failed conversions are reported once per session, with ffmpeg's last line. A script that
//! fails at once stands in for ffmpeg, so no media is needed.
#![cfg(unix)]

use std::sync::{Arc, Mutex};
use std::time::Duration;

use truckbed_transcode::decision::{AudioPlan, Decision, PlayMode, Reason, VideoPlan};
use truckbed_transcode::{
    SessionError, SessionSpec, Software, TranscodeConfig, TranscodeFailure, TranscodeManager,
};

fn spec() -> SessionSpec {
    SessionSpec {
        user_id: 7,
        item_id: 42,
        file_id: 1,
        input: "/nonexistent/input.mkv".into(),
        decision: Decision {
            mode: PlayMode::Transcode,
            reasons: vec![Reason::TranscodeRequested],
            video_index: 0,
            video: VideoPlan::Encode {
                codec: "h264".into(),
                width: 1920,
                height: 1080,
                bitrate: 8_000_000,
                tonemap: false,
            },
            audio_index: Some(1),
            audio: Some(AudioPlan::Encode {
                codec: "aac".into(),
                channels: 2,
                bitrate: 192_000,
            }),
            burn: None,
            subtitle_offset_ms: 0,
        },
        start_ms: 0,
        duration_ms: 600_000,
        last_frame_ms: None,
        keyframes_ms: None,
        seeks_by_position: false,
        source_width: 1920,
        source_height: 1080,
        source_codec: "hevc".into(),
        source_bit_depth: 8,
        source_audio_codec: Some("aac".into()),
        frame_rate: Some(24.0),
        source_bitrate: Some(12_000_000),
        source_hdr: false,
        codec_switch: true,
    }
}

async fn manager(
    work: &std::path::Path,
    ffmpeg: &str,
) -> (TranscodeManager, Arc<Mutex<Vec<TranscodeFailure>>>) {
    let m = TranscodeManager::start(
        TranscodeConfig {
            ffmpeg_path: ffmpeg.into(),
            work_dir: work.to_path_buf(),
            segment_wait: Duration::from_secs(10),
            ..Default::default()
        },
        Arc::new(Software {
            preset: "ultrafast".into(),
        }),
    )
    .await
    .unwrap();
    let failures = Arc::new(Mutex::new(Vec::new()));
    let seen = failures.clone();
    m.on_failure(Arc::new(move |failure| seen.lock().unwrap().push(failure)));
    (m, failures)
}

#[tokio::test]
async fn a_failed_conversion_is_reported_once() {
    let work = tempfile::tempdir().unwrap();
    let (m, failures) = manager(
        work.path(),
        concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/failing-ffmpeg.sh"
        ),
    )
    .await;
    let session = m.create(spec()).await.unwrap();
    // The player waits for the first segment and is told it failed.
    let first = session.init_segment().await;
    assert!(matches!(first, Err(SessionError::Failed(_))), "{first:?}");
    // Asking again, or for another quality, fails the same way without another report.
    assert!(session.init_segment().await.is_err());
    let lower = session.renditions().last().unwrap().clone();
    assert!(lower.init_segment().await.is_err());
    assert_eq!(
        *failures.lock().unwrap(),
        [TranscodeFailure {
            session_id: session.id.clone(),
            user_id: 7,
            item_id: 42,
            error: "Error opening input file: Invalid data found when processing input".into(),
        }]
    );
    m.stop(&session.id).await;
}

#[tokio::test]
async fn an_encoder_that_cant_start_is_reported() {
    let work = tempfile::tempdir().unwrap();
    let (m, failures) = manager(work.path(), "/nonexistent/ffmpeg").await;
    let err = m
        .create(spec())
        .await
        .err()
        .expect("no session without ffmpeg");
    assert!(matches!(err, SessionError::Spawn { .. }), "{err}");
    let failures = failures.lock().unwrap();
    assert_eq!(failures.len(), 1, "{failures:?}");
    assert_eq!((failures[0].user_id, failures[0].item_id), (7, 42));
    assert!(
        failures[0].error.contains("/nonexistent/ffmpeg"),
        "{failures:?}"
    );
    // Nothing is left of the session that never started.
    let left: Vec<_> = std::fs::read_dir(work.path())
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert!(left.is_empty(), "{left:?}");
}

#[tokio::test]
async fn a_conversion_that_runs_is_not_reported() {
    let work = tempfile::tempdir().unwrap();
    let (m, failures) = manager(
        work.path(),
        concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/idle-ffmpeg.sh"),
    )
    .await;
    let session = m.create(spec()).await.unwrap();
    m.stop(&session.id).await;
    assert!(failures.lock().unwrap().is_empty());
}
