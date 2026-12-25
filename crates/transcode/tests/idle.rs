//! Session housekeeping on tokio's paused clock: sessions no player asks for are ended unless
//! a paused player holds them, and renditions no player fetches lose their encoder. A script that runs until it is killed
//! stands in for ffmpeg, so no media is needed and no test waits in real time.
#![cfg(unix)]

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use tokio::time::sleep;
use truckbed_transcode::decision::{AudioPlan, Decision, PlayMode, Reason, VideoPlan};
use truckbed_transcode::session::Session;
use truckbed_transcode::{
    EncoderKind, GpuCaps, SessionError, SessionSpec, Software, TranscodeConfig, TranscodeManager,
    Vaapi, VideoEncoder,
};

async fn manager(work_dir: PathBuf, config: TranscodeConfig) -> TranscodeManager {
    manager_with(
        work_dir,
        config,
        Arc::new(Software {
            preset: "ultrafast".into(),
        }),
    )
    .await
}

async fn manager_with(
    work_dir: PathBuf,
    config: TranscodeConfig,
    encoder: Arc<dyn VideoEncoder>,
) -> TranscodeManager {
    TranscodeManager::start(
        TranscodeConfig {
            ffmpeg_path: concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/idle-ffmpeg.sh")
                .into(),
            work_dir,
            ..config
        },
        encoder,
    )
    .await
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
            max_cpu_transcodes: 1,
            ..Default::default()
        },
    )
    .await;
    let session = m.create(spec()).await.unwrap();
    let folder = session.dir().parent().unwrap().to_path_buf();
    assert!(folder.is_dir());
    assert!(
        matches!(
            m.create(spec()).await,
            Err(SessionError::Busy(1, EncoderKind::Cpu))
        ),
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
    )
    .await;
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

/// What the runs of `noting-ffmpeg.sh` noted in the folder `work`: each one's process and
/// first segment.
fn noted_runs(work: &Path) -> Vec<(i32, usize)> {
    let text = std::fs::read_to_string(work.join("runs")).unwrap_or_default();
    text.lines()
        .map(|line| {
            let (pid, segment) = line.split_once(' ').unwrap();
            (pid.parse().unwrap(), segment.parse().unwrap())
        })
        .collect()
}

fn is_running(pid: i32) -> bool {
    nix::sys::signal::kill(nix::unistd::Pid::from_raw(pid), None).is_ok()
}

/// A manager with two slots (one per user), one quality and `noting-ffmpeg.sh`, and user 1's
/// session at five minutes into the video, which a paused player has held for `minutes`.
async fn paused_session(work: &Path, minutes: u32) -> (TranscodeManager, Arc<Session>) {
    let config = TranscodeConfig {
        ffmpeg_path: concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/noting-ffmpeg.sh"
        )
        .into(),
        work_dir: work.to_path_buf(),
        max_cpu_transcodes: 2,
        max_transcodes_per_user: 1,
        abr_renditions: 1,
        segment_wait: Duration::from_secs(1),
        ..Default::default()
    };
    let encoder = Arc::new(Software {
        preset: "ultrafast".into(),
    });
    let m = TranscodeManager::start(config, encoder).await.unwrap();
    let session = m
        .create(SessionSpec {
            start_ms: 300_000,
            ..spec()
        })
        .await
        .unwrap();
    until("the first run", async || noted_runs(work).len() == 1).await;
    for _ in 0..minutes * 6 {
        session.hold(HOLD);
        sleep(Duration::from_secs(10)).await;
    }
    (m, session)
}

/// How long one report of a paused player holds its session in these tests.
const HOLD: Duration = Duration::from_secs(90);

#[tokio::test(start_paused = true)]
async fn a_paused_session_keeps_its_slot_and_starts_one_encoder_where_the_player_is() {
    let work = tempfile::tempdir().unwrap();
    // Four times the idle time.
    let (m, session) = paused_session(work.path(), 20).await;
    let runs = || noted_runs(work.path());
    assert!(m.get(&session.id).is_some(), "it is still there");
    assert!(active(&m, &session.id).await.is_empty(), "no encoder runs");
    let first = runs();
    assert_eq!(first.len(), 1);
    assert_eq!(first[0].1, 50, "five minutes in, in 6 s segments");
    until("the first encoder to exit", async || {
        !is_running(first[0].0)
    })
    .await;
    let by = |user_id| SessionSpec { user_id, ..spec() };
    let own = m.create(by(1)).await;
    assert!(
        matches!(own, Err(SessionError::UserBusy(1))),
        "its user has no other slot"
    );
    let other = m.create(by(2)).await.expect("the second slot is free");
    let full = async |when: &str| {
        let third = m.create(by(3)).await;
        assert!(
            matches!(third, Err(SessionError::Busy(2, EncoderKind::Cpu))),
            "{when}"
        );
    };
    full("while the encoder is stopped").await;
    until("the other session's run", async || runs().len() == 2).await;

    // The player goes on, with requests that arrive together. (Nothing is ever written, so
    // they time out.)
    let r = session.top();
    let answers = tokio::join!(r.segment(53), r.segment(53), r.segment(54));
    for answer in [answers.0, answers.1, answers.2] {
        assert!(
            matches!(answer, Err(SessionError::Timeout)),
            "{:?}",
            answer.map_err(|e| e.to_string())
        );
    }
    until("the run after the pause", async || runs().len() > 2).await;
    let segments: Vec<usize> = runs().iter().map(|(_, segment)| *segment).collect();
    assert_eq!(segments, [50, 0, 53], "one encoder, where the player is");
    assert!(is_running(runs()[2].0));
    assert_eq!(active(&m, &session.id).await, [r.id.as_str()]);
    full("while it runs again").await;
    m.stop(&other.id).await;
    let own = m.create(by(1)).await;
    assert!(matches!(own, Err(SessionError::UserBusy(1))), "still one");
    m.stop_all().await;
}

#[tokio::test(start_paused = true)]
async fn a_paused_session_ends_soon_after_its_player_stops_reporting() {
    let work = tempfile::tempdir().unwrap();
    let (m, session) = paused_session(work.path(), 20).await;
    // The last report was 10 s ago.
    sleep(HOLD - Duration::from_secs(20)).await;
    assert!(m.get(&session.id).is_some(), "not yet");
    sleep(Duration::from_secs(20)).await;
    assert!(m.get(&session.id).is_none());
    m.create(spec()).await.expect("its slot is free");
    m.stop_all().await;
}

/// A player gone soon after it paused is given the idle time, like one that was playing.
#[tokio::test(start_paused = true)]
async fn a_hold_never_ends_a_session_sooner() {
    let work = tempfile::tempdir().unwrap();
    let (m, session) = paused_session(work.path(), 1).await;
    sleep(Duration::from_secs(230)).await;
    assert!(m.get(&session.id).is_some(), "290 s without a request");
    sleep(Duration::from_secs(20)).await;
    assert!(m.get(&session.id).is_none());
}

#[tokio::test(start_paused = true)]
async fn after_a_pause_the_idle_time_starts_over() {
    let work = tempfile::tempdir().unwrap();
    let (m, session) = paused_session(work.path(), 20).await;
    session.resume();
    sleep(Duration::from_secs(290)).await;
    assert!(
        m.get(&session.id).is_some(),
        "it plays what it has buffered"
    );
    sleep(Duration::from_secs(20)).await;
    assert!(m.get(&session.id).is_none(), "it never asked for more");
}

/// On the real clock: the renditions are made at different instants there, as on a server.
#[tokio::test]
async fn a_session_is_listed_by_its_best_quality_until_a_player_fetches_one() {
    let work = tempfile::tempdir().unwrap();
    let m = manager(work.path().to_path_buf(), TranscodeConfig::default()).await;
    let session = m.create(spec()).await.unwrap();
    let top = session.top().clone();
    let lowest = session.renditions().last().unwrap().clone();
    assert_ne!(top.id, lowest.id, "the ladder has lower qualities");
    let listed = async || {
        let sessions = m.list().await;
        let info = sessions
            .iter()
            .find(|s| s.id == session.id)
            .expect("the session is listed");
        info.rendition.clone()
    };
    assert_eq!(listed().await, top.id, "nothing fetched yet");

    lowest.media_playlist();
    assert_eq!(listed().await, lowest.id);
    top.media_playlist();
    assert_eq!(listed().await, top.id);
    m.stop(&session.id).await;
}

#[tokio::test(start_paused = true)]
async fn a_graphics_card_transcode_takes_a_graphics_card_slot() {
    let work = tempfile::tempdir().unwrap();
    let m = manager_with(
        work.path().to_path_buf(),
        TranscodeConfig {
            max_cpu_transcodes: 4,
            max_gpu_transcodes: 1,
            ..Default::default()
        },
        Arc::new(Vaapi {
            device: "/dev/dri/renderD128".into(),
            caps: GpuCaps::default(),
            cpu_decode: false,
            decode_off: Vec::new(),
        }),
    )
    .await;
    let first = m.create(spec()).await.unwrap();
    assert!(
        matches!(
            m.create(spec()).await,
            Err(SessionError::Busy(1, EncoderKind::Gpu))
        ),
        "refused, though every processor slot is free"
    );
    m.stop(&first.id).await;
    m.create(spec()).await.unwrap();
}

/// A manager whose ffmpeg reports half of realtime.
async fn slow_manager(work_dir: PathBuf) -> TranscodeManager {
    TranscodeManager::start(
        TranscodeConfig {
            ffmpeg_path: concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/slow-ffmpeg.sh")
                .into(),
            work_dir,
            segment_wait: Duration::from_secs(1),
            rendition_idle: Duration::from_secs(600),
            ..Default::default()
        },
        Arc::new(Software {
            preset: "ultrafast".into(),
        }),
    )
    .await
    .unwrap()
}

/// Asks `what` until it says yes, for at most ten seconds of real time.
async fn until(what: &str, mut yes: impl AsyncFnMut() -> bool) {
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while !yes().await {
        assert!(std::time::Instant::now() < deadline, "never: {what}");
        // The script's lines arrive in real time, also where the test's clock is paused.
        tokio::task::spawn_blocking(|| std::thread::sleep(Duration::from_millis(5)))
            .await
            .unwrap();
    }
}

/// ffmpeg's first figures cover opening the file, not encoding it.
#[tokio::test]
async fn the_first_speeds_of_a_job_are_not_remembered() {
    let work = tempfile::tempdir().unwrap();
    let m = slow_manager(work.path().to_path_buf()).await;
    let first = m.create(spec()).await.unwrap();
    let top = first.top().clone();
    assert!(top.init_segment().await.is_err(), "it writes nothing");
    until("a speed", async || top.info().await.speed == Some(0.5)).await;
    m.stop(&first.id).await;

    let next = m.create(spec()).await.unwrap();
    let info = next.top().info().await;
    assert_eq!((info.active, info.speed, info.slow), (false, None, false));
    m.stop(&next.id).await;
}

#[tokio::test(start_paused = true)]
async fn a_speed_measured_for_long_enough_flags_the_quality_before_it_runs() {
    let work = tempfile::tempdir().unwrap();
    let m = slow_manager(work.path().to_path_buf()).await;
    let first = m.create(spec()).await.unwrap();
    let top = first.top().clone();
    assert!(top.init_segment().await.is_err(), "it writes nothing");
    sleep(Duration::from_secs(12)).await;
    let next = m.create(spec()).await.unwrap();
    until("flagged in another session", async || {
        let info = next.top().info().await;
        !info.active && info.slow && info.speed == Some(0.5)
    })
    .await;
    m.stop_all().await;
}

#[tokio::test]
async fn starting_clears_only_the_session_folders_a_previous_run_left() {
    let work = tempfile::tempdir().unwrap();
    let old = work.path().join("session-old");
    std::fs::create_dir_all(old.join("720p")).unwrap();
    std::fs::write(old.join("720p").join("seg-0.ts"), b"x").unwrap();
    std::fs::write(work.path().join("keep.txt"), b"x").unwrap();
    let nested = work.path().join("missing").join("work");

    let _m = manager(work.path().to_path_buf(), TranscodeConfig::default()).await;
    assert!(!old.exists(), "a previous run's session folder is removed");
    assert!(work.path().join("keep.txt").exists(), "other files stay");

    let _m = manager(nested.clone(), TranscodeConfig::default()).await;
    assert!(nested.is_dir(), "a missing work folder is created");
}
