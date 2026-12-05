//! Session housekeeping on tokio's paused clock: sessions no player asks for are ended, and
//! renditions no player fetches lose their encoder. A script that runs until it is killed
//! stands in for ffmpeg, so no media is needed and no test waits in real time.
#![cfg(unix)]

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use tokio::time::sleep;
use truckbed_transcode::decision::{AudioPlan, Decision, PlayMode, Reason, VideoPlan};
use truckbed_transcode::{SessionError, SessionSpec, Software, TranscodeConfig, TranscodeManager};

fn manager(work_dir: PathBuf, config: TranscodeConfig) -> TranscodeManager {
    TranscodeManager::start(
        TranscodeConfig {
            ffmpeg_path: concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/idle-ffmpeg.sh")
                .into(),
            work_dir,
            ..config
        },
        Arc::new(Software {
            preset: "ultrafast".into(),
        }),
    )
    .unwrap()
}

/// A 1080p transcode of a ten-minute file, with lower qualities under it.
fn spec() -> SessionSpec {
    SessionSpec {
        user_id: 1,
        item_id: 1,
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
        keyframes_ms: None,
        source_width: 1920,
        source_height: 1080,
        source_codec: "hevc".into(),
        source_bit_depth: 8,
        frame_rate: Some(24.0),
        source_bitrate: Some(12_000_000),
        source_hdr: false,
        codec_switch: true,
    }
}

/// Which renditions have an encoder running, by id.
async fn active(m: &TranscodeManager, session: &str) -> Vec<String> {
    let sessions = m.list().await;
    let info = sessions
        .iter()
        .find(|s| s.id == session)
        .expect("the session is listed");
    info.renditions
        .iter()
        .filter(|r| r.active)
        .map(|r| r.id.clone())
        .collect()
}

#[tokio::test(start_paused = true)]
async fn a_session_no_player_asks_for_is_ended() {
    let work = tempfile::tempdir().unwrap();
    let m = manager(
        work.path().to_path_buf(),
        TranscodeConfig {
            idle_timeout: Duration::from_secs(60),
            max_transcodes: 1,
            ..Default::default()
        },
    );
    let session = m.create(spec()).await.unwrap();
    let folder = session.dir().parent().unwrap().to_path_buf();
    assert!(folder.is_dir());
    assert!(
        matches!(m.create(spec()).await, Err(SessionError::Busy(1))),
        "it holds the only slot"
    );

    // A player that keeps asking keeps it alive well past the timeout.
    for _ in 0..4 {
        sleep(Duration::from_secs(50)).await;
        assert!(m.get(&session.id).is_some());
        session.media_playlist();
    }

    // Left alone, it goes: its encoder, its folder and its slot.
    sleep(Duration::from_secs(50)).await;
    assert!(m.get(&session.id).is_some(), "not yet");
    sleep(Duration::from_secs(20)).await;
    assert!(m.get(&session.id).is_none());
    assert!(m.list().await.is_empty());
    assert!(!folder.exists(), "{}", folder.display());
    let next = m.create(spec()).await.unwrap();
    m.stop(&next.id).await;
}

#[tokio::test(start_paused = true)]
async fn a_rendition_no_player_fetches_loses_its_encoder() {
    let work = tempfile::tempdir().unwrap();
    let m = manager(
        work.path().to_path_buf(),
        TranscodeConfig {
            rendition_idle: Duration::from_secs(20),
            segment_wait: Duration::from_secs(1),
            ..Default::default()
        },
    );
    let session = m.create(spec()).await.unwrap();
    let top = session.top().clone();
    let lowest = session.renditions().last().unwrap().clone();
    assert_ne!(top.id, lowest.id, "the ladder has lower qualities");
    assert_eq!(
        active(&m, &session.id).await,
        [lowest.id.as_str()],
        "a session starts on its cheapest quality"
    );

    // The player switches up: the top quality's encoder starts (and never delivers here).
    assert!(matches!(
        top.init_segment().await,
        Err(SessionError::Timeout)
    ));
    assert_eq!(
        active(&m, &session.id).await,
        [top.id.as_str(), lowest.id.as_str()]
    );

    // It keeps fetching the top quality only: the other encoder stops, this one stays.
    for _ in 0..3 {
        sleep(Duration::from_secs(5)).await;
        top.media_playlist();
    }
    assert_eq!(
        active(&m, &session.id).await,
        [top.id.as_str(), lowest.id.as_str()],
        "not idle for long enough yet"
    );
    for _ in 0..3 {
        sleep(Duration::from_secs(5)).await;
        top.media_playlist();
    }
    assert_eq!(active(&m, &session.id).await, [top.id.as_str()]);

    // The player pauses: the last encoder stops too, and the session stays for its return.
    sleep(Duration::from_secs(30)).await;
    assert!(active(&m, &session.id).await.is_empty());
    assert!(m.get(&session.id).is_some());
    m.stop(&session.id).await;
}
