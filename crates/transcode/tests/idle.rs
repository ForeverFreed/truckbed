//! Session housekeeping on tokio's paused clock: sessions no player asks for are ended unless
//! a paused player holds them, and renditions no player fetches lose their encoder. A script that runs until it is killed
//! stands in for ffmpeg, so no media is needed and no test waits in real time.
#![cfg(unix)]

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use tokio::time::sleep;
use truckbed_transcode::decision::{AudioPlan, Decision, PlayMode, Reason, VideoPlan};
use truckbed_transcode::session::{Rendition, Session};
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

/// A file that is repackaged, a segment every 6 s, with converted qualities under it.
fn remux_spec() -> SessionSpec {
    let transcode = spec();
    SessionSpec {
        decision: Decision {
            mode: PlayMode::Remux,
            reasons: vec![Reason::ContainerNotSupported],
            video: VideoPlan::Copy,
            ..transcode.decision
        },
        keyframes_ms: Some((0..100).map(|i| i * 6_000).collect()),
        source_codec: "h264".into(),
        ..transcode
    }
}

/// A manager with `slots` slots whose ffmpeg is `noting-ffmpeg.sh`, or `ffmpeg`.
async fn noting_manager(work: &Path, slots: usize, ffmpeg: Option<&Path>) -> TranscodeManager {
    let noting = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/noting-ffmpeg.sh"
    );
    let config = TranscodeConfig {
        ffmpeg_path: ffmpeg.map_or(noting.into(), |path| path.to_string_lossy().into_owned()),
        work_dir: work.to_path_buf(),
        max_cpu_transcodes: slots,
        segment_wait: Duration::from_secs(1),
        ..Default::default()
    };
    let encoder = Arc::new(Software {
        preset: "ultrafast".into(),
    });
    TranscodeManager::start(config, encoder).await.unwrap()
}

/// What came of asking for a segment, or of starting a playback.
fn outcome<T>(result: &Result<T, SessionError>) -> &'static str {
    match result {
        Ok(_) => "answered",
        // Its encoder runs, and writes nothing here.
        Err(SessionError::Timeout) => "encoding",
        Err(SessionError::Busy(..) | SessionError::UserBusy(_)) => "refused",
        Err(SessionError::Spawn { .. }) => "no ffmpeg",
        Err(e) => panic!("{e}"),
    }
}

/// What a second viewer gets who starts a conversion; one that starts is ended again.
async fn another_start(m: &TranscodeManager) -> &'static str {
    let other = m.create(spec()).await;
    if let Ok(other) = &other {
        m.stop(&other.id).await;
    }
    outcome(&other)
}

/// What the encoder of a repackaged playback's lower quality is doing.
#[derive(Debug, Clone, Copy, PartialEq)]
enum LowEncoder {
    Running,
    /// Stopped, since the player is paused.
    Stopped,
    /// Through with the file.
    Finished,
}

/// A repackaged playback whose player has switched to the lower quality returned beside it,
/// on a server with one slot, and then paused where its encoder isn't `Running`.
async fn on_lower_quality(
    work: &Path,
    encoder: LowEncoder,
) -> (TranscodeManager, Arc<Session>, Arc<Rendition>) {
    let m = noting_manager(work, 1, None).await;
    let session = m.create(remux_spec()).await.unwrap();
    let low = session.renditions()[1].clone();
    assert_eq!(outcome(&session.top().segment(0).await), "encoding");
    assert_eq!(another_start(&m).await, "answered", "copying takes no slot");
    if encoder == LowEncoder::Finished {
        std::fs::write(work.join("finish"), "").unwrap();
    }
    assert_eq!(outcome(&low.segment(1).await), "encoding");
    let is_active = async || active(&m, &session.id).await.contains(&low.id);
    match encoder {
        LowEncoder::Running => assert!(is_active().await),
        LowEncoder::Stopped => {
            pause(&session, 20).await;
            assert!(!is_active().await);
        }
        LowEncoder::Finished => {
            until("the encoder to finish", async || !is_active().await).await;
            std::fs::remove_file(work.join("finish")).unwrap();
        }
    }
    (m, session, low)
}

/// The player is paused for `minutes`, and says so.
async fn pause(session: &Session, minutes: u32) {
    for _ in 0..minutes * 6 {
        session.hold(HOLD);
        sleep(Duration::from_secs(10)).await;
    }
}

#[tokio::test(start_paused = true)]
async fn a_lower_quality_goes_on_after_a_pause_on_a_full_server() {
    for encoder in [LowEncoder::Stopped, LowEncoder::Finished] {
        let work = tempfile::tempdir().unwrap();
        let (m, session, low) = on_lower_quality(work.path(), encoder).await;
        pause(&session, 20).await;
        // A second viewer who gets the slot keeps it, as a real one would.
        let other = m.create(spec()).await;
        let goes_on = low.segment(9).await;
        assert_eq!(
            (outcome(&other), outcome(&goes_on)),
            ("refused", "encoding"),
            "a new start, and the paused playback; its encoder was {encoder:?}"
        );
        assert_eq!(active(&m, &session.id).await, [low.id.as_str()]);
        assert_eq!(another_start(&m).await, "refused", "it still has the slot");
        m.stop_all().await;
    }
}

/// Which quality is played shows in the segments asked for: a player that reads the list of
/// qualities again, or the copied one's playlist, hasn't switched.
#[tokio::test(start_paused = true)]
async fn a_playlist_of_the_copied_quality_does_not_give_the_slot_back() {
    let work = tempfile::tempdir().unwrap();
    let (m, session, low) = on_lower_quality(work.path(), LowEncoder::Stopped).await;
    session.media_playlist();
    assert_eq!(outcome(&session.master_playlist().await), "encoding");
    pause(&session, 2).await;
    assert_eq!(another_start(&m).await, "refused");
    assert_eq!(outcome(&low.segment(9).await), "encoding");
    m.stop_all().await;
}

#[tokio::test(start_paused = true)]
async fn the_slot_comes_back_when_the_copied_quality_is_played_again() {
    for encoder in [
        LowEncoder::Running,
        LowEncoder::Stopped,
        LowEncoder::Finished,
    ] {
        let work = tempfile::tempdir().unwrap();
        let (m, session, low) = on_lower_quality(work.path(), encoder).await;
        if encoder == LowEncoder::Stopped {
            // The pause is over: one more segment of the lower quality.
            assert_eq!(outcome(&low.segment(2).await), "encoding");
        }
        // One segment of 6 s after the other, in the copied quality.
        let mut refused_for = 0;
        for i in 3..13 {
            assert_eq!(outcome(&session.top().segment(i).await), "encoding");
            match another_start(&m).await {
                "refused" => refused_for = (i - 2) * 6,
                started => {
                    assert_eq!(started, "answered");
                    break;
                }
            }
            sleep(Duration::from_secs(5)).await;
        }
        // Held for `rendition_idle` (30 s), then until housekeeping comes by (every 5 s).
        assert!(
            (24..=36).contains(&refused_for),
            "{encoder:?}: refused for {refused_for} s"
        );
        assert_eq!(another_start(&m).await, "answered", "{encoder:?}");

        // The lower quality takes a slot anew, like the first time.
        assert_eq!(outcome(&low.segment(20).await), "encoding", "{encoder:?}");
        assert_eq!(another_start(&m).await, "refused", "{encoder:?}");
        m.stop_all().await;
    }
}

#[tokio::test(start_paused = true)]
async fn a_remux_that_ends_gives_its_slot_back() {
    for encoder in [
        LowEncoder::Running,
        LowEncoder::Stopped,
        LowEncoder::Finished,
    ] {
        for by_its_user in [false, true] {
            let work = tempfile::tempdir().unwrap();
            let (m, session, low) = on_lower_quality(work.path(), encoder).await;
            assert_eq!(another_start(&m).await, "refused", "{encoder:?}");
            if by_its_user {
                assert!(m.end(&session.id, session.user_id));
            } else {
                assert!(m.stop(&session.id).await);
            }
            // A request that was on its way takes nothing.
            assert!(matches!(low.segment(30).await, Err(SessionError::NotFound)));
            let next = m.create(spec()).await;
            assert_eq!(outcome(&next), "answered", "{encoder:?}");
            assert_eq!(another_start(&m).await, "refused", "one slot, not two");
            m.stop_all().await;
        }
    }
}

/// A lower quality whose ffmpeg can't be started was never played.
#[tokio::test(start_paused = true)]
async fn a_lower_quality_that_cannot_start_holds_no_slot() {
    let work = tempfile::tempdir().unwrap();
    let ffmpeg = work.path().join("ffmpeg");
    let idle = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/idle-ffmpeg.sh");
    std::os::unix::fs::symlink(idle, &ffmpeg).unwrap();
    let m = noting_manager(&work.path().join("transcodes"), 1, Some(&ffmpeg)).await;
    let session = m.create(remux_spec()).await.unwrap();
    let low = session.renditions()[1].clone();
    std::fs::remove_file(&ffmpeg).unwrap();
    assert_eq!(outcome(&low.segment(1).await), "no ffmpeg");
    std::os::unix::fs::symlink(idle, &ffmpeg).unwrap();
    assert_eq!(another_start(&m).await, "answered");

    // Once it plays it keeps the slot, also when starting its encoder again fails.
    assert_eq!(outcome(&low.segment(1).await), "encoding");
    std::fs::remove_file(&ffmpeg).unwrap();
    assert_eq!(outcome(&low.segment(50).await), "no ffmpeg");
    std::os::unix::fs::symlink(idle, &ffmpeg).unwrap();
    assert_eq!(another_start(&m).await, "refused");
    assert_eq!(outcome(&low.segment(50).await), "encoding");

    // Refused, it takes nothing either: the next one that asks gets the slot.
    let second = m.create(remux_spec()).await.unwrap();
    assert_eq!(outcome(&second.renditions()[1].segment(1).await), "refused");
    assert!(m.stop(&session.id).await);
    assert_eq!(another_start(&m).await, "answered");
    m.stop_all().await;
}

/// Playbacks that go on after their encoder finished, and new ones, all at once on a full
/// server. On the real clock, for several threads.
#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn held_playbacks_all_go_on_while_new_ones_are_refused() {
    const SLOTS: usize = 4;
    let work = tempfile::tempdir().unwrap();
    let m = noting_manager(work.path(), SLOTS, None).await;
    std::fs::write(work.path().join("finish"), "").unwrap();
    let mut held = Vec::new();
    for _ in 0..SLOTS {
        let session = m.create(remux_spec()).await.unwrap();
        let low = session.renditions()[1].clone();
        assert_eq!(outcome(&low.segment(1).await), "encoding");
        held.push((session, low));
    }
    for (session, _) in &held {
        until("the encoders to finish", async || {
            active(&m, &session.id).await.is_empty()
        })
        .await;
    }
    std::fs::remove_file(work.path().join("finish")).unwrap();

    let at_once = Arc::new(tokio::sync::Barrier::new(SLOTS + 8));
    let mut going_on = Vec::new();
    for (_, low) in &held {
        let (low, at_once) = (low.clone(), at_once.clone());
        going_on.push(tokio::spawn(async move {
            at_once.wait().await;
            outcome(&low.segment(9).await)
        }));
    }
    let mut starts = Vec::new();
    for _ in 0..8 {
        let (m, at_once) = (m.clone(), at_once.clone());
        starts.push(tokio::spawn(async move {
            at_once.wait().await;
            outcome(&m.create(spec()).await)
        }));
    }
    let mut outcomes = (Vec::new(), Vec::new());
    for task in going_on {
        outcomes.0.push(task.await.unwrap());
    }
    for task in starts {
        outcomes.1.push(task.await.unwrap());
    }
    assert_eq!(outcomes, (vec!["encoding"; SLOTS], vec!["refused"; 8]));
    m.stop_all().await;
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
