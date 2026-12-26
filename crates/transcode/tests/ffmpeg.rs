//! Runs real ffmpeg against `dev/truckbed gen-media` output, which `TRUCKBED_SAMPLE_MEDIA` points
//! at. The tests are ignored by default; `dev/truckbed check` runs them.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use truckbed_core::model::StreamKind;
use truckbed_db::media::{MediaFile, MediaStream};
use truckbed_library::Prober;
use truckbed_transcode::command::MEDIA_TIME_OFFSET_MS;
use truckbed_transcode::decision::{self, BurnSource, ClientCapabilities, PlayMode, Request};
use truckbed_transcode::mp4;
use truckbed_transcode::session::{Rendition, Session};
use truckbed_transcode::vaapi::{self, Vaapi};
use truckbed_transcode::{
    Nvenc, SessionSpec, Software, TranscodeConfig, TranscodeManager, VideoEncoder, nvenc, tail,
};

fn sample(rel: &str) -> PathBuf {
    let root = std::env::var("TRUCKBED_SAMPLE_MEDIA")
        .expect("TRUCKBED_SAMPLE_MEDIA points at the sample media (dev/truckbed gen-media)");
    Path::new(&root).join(rel)
}

/// The shortest sample clip these tests work with: they seek to 12 s and read the segment
/// from there to 18 s, where captions run up to 17 s.
const SAMPLE_MIN_MS: i64 = 18_000;

async fn probe(path: &Path) -> (MediaFile, Vec<MediaStream>, Vec<i64>) {
    let prober = Prober::new("ffprobe");
    let probe = prober.probe(path).await.unwrap();
    // The clips of `conversion/` have a length of their own.
    if path.starts_with(sample("")) && !path.starts_with(sample("conversion")) {
        let duration = probe.duration_ms.unwrap_or(0);
        assert!(
            duration >= SAMPLE_MIN_MS,
            "{} is {duration} ms long; these tests need sample clips of at least \
             {SAMPLE_MIN_MS} ms. Regenerate them with dev/scripts/gen-media.sh, without a \
             shorter TRUCKBED_DEV_MEDIA_SECONDS.",
            path.display()
        );
    }
    let keyframes = prober
        .keyframes(path, Duration::from_secs(60))
        .await
        .unwrap();
    let file = MediaFile {
        id: 1,
        item_id: 1,
        path: path.to_string_lossy().into_owned(),
        size: 0,
        mtime_ms: 0,
        container: probe.container.clone(),
        duration_ms: probe.duration_ms,
        bitrate: probe.bitrate,
        probed_at: Some(1),
        probe_error: None,
        keyframes_at: Some(1),
    };
    (file, probe.streams, keyframes)
}

fn software() -> Arc<dyn VideoEncoder> {
    Arc::new(Software {
        preset: "ultrafast".into(),
    })
}

async fn manager(dir: &Path) -> TranscodeManager {
    manager_with(dir, software(), None).await
}

async fn manager_with(
    dir: &Path,
    encoder: Arc<dyn VideoEncoder>,
    fallback: Option<Arc<dyn VideoEncoder>>,
) -> TranscodeManager {
    TranscodeManager::start_with_fallback(
        TranscodeConfig {
            work_dir: dir.to_path_buf(),
            segment_wait: Duration::from_secs(60),
            ..Default::default()
        },
        encoder,
        fallback,
    )
    .await
    .unwrap()
}

fn spec(
    file: &MediaFile,
    streams: &[MediaStream],
    keyframes: Vec<i64>,
    d: decision::Decision,
) -> SessionSpec {
    let video = streams
        .iter()
        .find(|s| s.kind == Some(StreamKind::Video))
        .unwrap();
    let audio = streams
        .iter()
        .find(|s| Some(s.index) == d.audio_index)
        .and_then(|s| s.codec.clone());
    SessionSpec {
        user_id: 1,
        item_id: 1,
        file_id: 1,
        input: PathBuf::from(&file.path),
        decision: d,
        start_ms: 0,
        duration_ms: file.duration_ms.unwrap(),
        last_frame_ms: None,
        keyframes_ms: Some(keyframes),
        seeks_by_position: decision::seeks_by_position(file.container.as_deref()),
        source_width: video.width.unwrap() as u32,
        source_height: video.height.unwrap() as u32,
        source_codec: video.codec.clone().unwrap(),
        source_bit_depth: video.bit_depth.unwrap_or(8) as u32,
        source_audio_codec: audio,
        frame_rate: video.frame_rate,
        source_bitrate: file.bitrate.map(|b| b as u64),
        source_hdr: video.hdr.is_some(),
        codec_switch: true,
    }
}

/// A browser that plays every codec that can be repackaged, but no Matroska.
fn every_codec_browser() -> ClientCapabilities {
    ClientCapabilities {
        video_codecs: vec!["h264".into(), "hevc".into(), "av1".into()],
        ..Default::default()
    }
}

/// When the video of `file` ends, as the playback route finds out.
async fn last_frame(file: &MediaFile) -> Option<i64> {
    let duration_ms = file.duration_ms.unwrap();
    tail::last_frame_ms(&Prober::new("ffprobe"), Path::new(&file.path), duration_ms).await
}

/// Decides and starts the playback of `path` on a client with `caps`, as `req` asks.
async fn start(
    m: &TranscodeManager,
    path: &Path,
    caps: &ClientCapabilities,
    req: Request,
) -> Arc<Session> {
    start_at(m, path, caps, req, 0).await
}

/// [`start`], from `start_ms` on. A copy started at 0 is through a short file before the first
/// seek; for segments made by seeks, start at the end and ask for them backwards.
async fn start_at(
    m: &TranscodeManager,
    path: &Path,
    caps: &ClientCapabilities,
    req: Request,
    start_ms: i64,
) -> Arc<Session> {
    let (file, streams, keyframes) = probe(path).await;
    let req = Request {
        has_keyframes: true,
        ..req
    };
    let d = decision::decide(&file, &streams, caps, &req).unwrap();
    let mut spec = spec(&file, &streams, keyframes, d);
    spec.last_frame_ms = last_frame(&file).await;
    spec.start_ms = start_ms;
    m.create(spec).await.unwrap()
}

/// One stream field of a media file, by ffprobe.
fn stream_field(path: &Path, stream: &str, field: &str) -> String {
    let out = std::process::Command::new("ffprobe")
        .args(["-v", "error", "-select_streams", stream, "-show_entries"])
        .args([&format!("stream={field}"), "-of", "csv=p=0"])
        .arg(path)
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    text.trim().trim_end_matches(',').to_owned()
}

/// Start time (ms) of a served segment, read back from the file.
fn start_of(init: &Path, segment: &Path) -> i64 {
    let tracks = mp4::parse_init(&std::fs::read(init).unwrap());
    mp4::segment_start_ms(&tracks, &std::fs::read(segment).unwrap()).unwrap()
}

/// Earliest video presentation time (s) in a served segment.
fn first_video_pts(init: &Path, segment: &Path) -> f64 {
    video_pts(init, segment)
        .into_iter()
        .fold(f64::INFINITY, f64::min)
}

/// Presentation time (s) of the last sound in a served segment.
fn last_audio_pts(init: &Path, segment: &Path) -> f64 {
    packet_pts("a:0", init, segment)
        .into_iter()
        .fold(0.0, f64::max)
}

/// Presentation times (s) of the video in a served segment.
fn video_pts(init: &Path, segment: &Path) -> Vec<f64> {
    packet_pts("v:0", init, segment)
}

/// Presentation times (s) of one stream in a served segment, by ffprobe.
fn packet_pts(stream: &str, init: &Path, segment: &Path) -> Vec<f64> {
    let dir = tempfile::tempdir().unwrap();
    let joined = dir.path().join("s.mp4");
    let mut bytes = std::fs::read(init).unwrap();
    bytes.extend(std::fs::read(segment).unwrap());
    std::fs::write(&joined, bytes).unwrap();
    let out = std::process::Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-select_streams",
            stream,
            "-show_entries",
            "packet=pts_time",
        ])
        .args(["-of", "csv=p=0"])
        .arg(&joined)
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|l| l.trim().trim_end_matches(',').parse::<f64>().ok())
        .collect()
}

/// How many video frames a served segment holds.
#[cfg(unix)]
fn frames(init: &Path, segment: &Path) -> usize {
    video_pts(init, segment).len()
}

/// Every track of `segment` starts within 200 ms of `expect_ms`.
fn assert_tracks_aligned(init: &Path, segment: &Path, expect_ms: i64) {
    let tracks = mp4::parse_init(&std::fs::read(init).unwrap());
    let times = mp4::decode_times(&std::fs::read(segment).unwrap());
    for track in &tracks {
        // A segment can hold several fragments: the track's first one is its start.
        let (_, time) = times
            .iter()
            .find(|(id, _)| *id == track.id)
            .unwrap_or_else(|| panic!("no fragment of track {} in {times:?}", track.id));
        let ms = (time * 1000 / u64::from(track.timescale)) as i64 - MEDIA_TIME_OFFSET_MS;
        let id = track.id;
        assert!(
            (ms - expect_ms).abs() < 200,
            "track {id} starts at {ms} ms, expected {expect_ms}"
        );
    }
}

#[tokio::test]
#[ignore = "needs TRUCKBED_SAMPLE_MEDIA (dev/truckbed check sets it)"]
async fn transcode_seek_and_restart() {
    let path = sample("movies/Test Pattern One (2024)/Test Pattern One (2024).mkv");
    let (file, streams, keyframes) = probe(&path).await;
    let caps = ClientCapabilities {
        max_height: Some(480),
        ..Default::default()
    };
    let d = decision::decide(&file, &streams, &caps, &Request::default()).unwrap();
    assert_eq!(d.mode, PlayMode::Transcode);

    let work = tempfile::tempdir().unwrap();
    let m = manager(work.path()).await;
    let mut sp = spec(&file, &streams, keyframes, d);
    sp.last_frame_ms = last_frame(&file).await;
    let s = m.create(sp).await.unwrap();

    let master = s.master_playlist().await.unwrap();
    assert!(master.contains("RESOLUTION=852x480"), "{master}");
    assert!(master.contains("CODECS=\"avc1."), "{master}");
    assert!(master.contains(",mp4a.40.2\""), "{master}");
    let media = s.media_playlist();
    assert_eq!(media.matches(".m4s").count(), s.plan.len());

    let init = s.init_segment().await.unwrap();
    let first = s.segment(0).await.unwrap();
    assert!(start_of(&init, &first) < 200);
    let one = s.segment(1).await.unwrap();
    assert!((start_of(&init, &one) - 6_000).abs() < 200);

    // Jump far ahead: a new job starts there, and its segments sit at the right times.
    let last = s.plan.len() - 1;
    let far = s.segment(last - 1).await.unwrap();
    let expect = s.plan.start_ms(last - 1);
    assert!(
        (start_of(&init, &far) - expect).abs() < 200,
        "{} vs {expect}",
        start_of(&init, &far)
    );
    let end = s.segment(last).await.unwrap();
    assert!((start_of(&init, &end) - s.plan.start_ms(last)).abs() < 200);
    // Every track of a segment from a job started mid-file starts at that point: copied
    // audio must not carry the packets between the keyframe before and the start.
    assert_tracks_aligned(&init, &far, expect);

    let info = m.list().await;
    assert_eq!(info.len(), 1);
    assert_eq!(info[0].encoder, "software");
    assert!(info[0].segments_ready >= 4);

    let dir = s.dir().parent().unwrap().to_path_buf();
    assert!(m.stop(&s.id).await);
    assert!(!dir.exists(), "session folder removed");
}

#[tokio::test]
#[ignore = "needs TRUCKBED_SAMPLE_MEDIA (dev/truckbed check sets it)"]
async fn remux_files_segments_by_keyframe() {
    let path = sample("movies/Test Pattern One (2024)/Test Pattern One (2024).mkv");
    let (file, streams, keyframes) = probe(&path).await;
    let req = Request {
        has_keyframes: true,
        ..Default::default()
    };
    let d = decision::decide(&file, &streams, &ClientCapabilities::default(), &req).unwrap();
    assert_eq!(d.mode, PlayMode::Remux);

    let work = tempfile::tempdir().unwrap();
    let m = manager(work.path()).await;
    let s = m
        .create(spec(&file, &streams, keyframes.clone(), d))
        .await
        .unwrap();
    assert_eq!(s.plan.len(), keyframes.len());
    let init = s.init_segment().await.unwrap();

    // Seek into the middle first; Matroska seeks land a GOP early, and that segment must
    // still be filed under its own index.
    let mid = s.plan.len() / 2;
    let seg = s.segment(mid).await.unwrap();
    assert!((start_of(&init, &seg) - s.plan.start_ms(mid)).abs() < 200);
    let zero = s.segment(0).await.unwrap();
    assert!(start_of(&init, &zero) < 200);
    for i in 1..s.plan.len().min(3) {
        let p = s.segment(i).await.unwrap();
        assert!(
            (start_of(&init, &p) - s.plan.start_ms(i)).abs() < 200,
            "segment {i}"
        );
    }
    m.stop_all().await;
}

/// Copied video is announced as what the init segment holds, in the form browsers take.
#[tokio::test]
#[ignore = "needs TRUCKBED_SAMPLE_MEDIA (dev/truckbed check sets it)"]
async fn copied_video_is_announced_in_full() {
    let work = tempfile::tempdir().unwrap();
    let m = manager(work.path()).await;
    for (clip, tag, level, codecs) in [
        ("av1.mkv", "av01", "1", "av01.0.01M.10,mp4a.40.2"),
        ("hevc.mkv", "hvc1", "63", "hvc1.1.6.L63.90,mp4a.40.2"),
    ] {
        let path = sample("conversion").join(clip);
        let s = start(&m, &path, &every_codec_browser(), Request::default()).await;
        assert_eq!(s.decision().mode, PlayMode::Remux, "{clip}");
        let master = s.master_playlist().await.unwrap();
        let init = s.init_segment().await.unwrap();
        assert_eq!(
            stream_field(&init, "v:0", "codec_tag_string"),
            tag,
            "{clip}"
        );
        assert_eq!(stream_field(&init, "v:0", "level"), level, "{clip}");
        let top = master.lines().find(|l| l.contains("CODECS=")).unwrap();
        assert!(
            top.contains(&format!("CODECS=\"{codecs}\"")),
            "{clip}: {top}"
        );
        // The tag goes with a readable stream: every segment decodes on its own.
        let seg = s.segment(1).await.unwrap();
        assert_tracks_aligned(&init, &seg, s.plan.start_ms(1));
        assert!((40.0..220.0).contains(&mean_luma(&init, &seg)), "{clip}");
        m.stop(&s.id).await;
    }
}

/// AAC in MPEG-TS carries its headers in every packet, which MP4 segments don't take: it goes
/// into them all the same, under copied and under converted video.
#[tokio::test]
#[ignore = "needs TRUCKBED_SAMPLE_MEDIA (dev/truckbed check sets it)"]
async fn aac_is_copied_out_of_mpeg_ts() {
    let path = sample("conversion/late-start.ts");
    let work = tempfile::tempdir().unwrap();
    let m = manager(work.path()).await;
    for force_transcode in [false, true] {
        let req = Request {
            force_transcode,
            ..Default::default()
        };
        let s = start(&m, &path, &ClientCapabilities::default(), req).await;
        assert_eq!(s.decision().audio, Some(decision::AudioPlan::Copy));
        let init = s.init_segment().await.unwrap();
        for i in 0..2 {
            let segment = s
                .segment(i)
                .await
                .unwrap_or_else(|e| panic!("converted: {force_transcode}, segment {i}: {e}"));
            let tracks = mp4::parse_init(&std::fs::read(&init).unwrap());
            let sound = tracks
                .iter()
                .find(|t| !t.is_video())
                .expect("an audio track");
            let parts = mp4::decode_times(&std::fs::read(&segment).unwrap());
            assert!(
                parts.iter().any(|(id, _)| *id == sound.id),
                "converted: {force_transcode}: segment {i} is silent"
            );
        }
        m.stop(&s.id).await;
    }
}

/// The picture of the `conversion/*-start.ts` clips at `at_ms` on the playlist's timeline,
/// small and gray. It's read from the clip they were copied from, which can be sought in.
fn source_picture(at_ms: i64) -> Vec<u8> {
    let path = sample("conversion/from-zero.mkv");
    let out = std::process::Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-ss",
            &format!("{:.3}", at_ms as f64 / 1000.0),
        ])
        .arg("-i")
        .arg(path)
        .args(["-frames:v", "1", "-vf", "scale=96:54"])
        .args(["-f", "rawvideo", "-pix_fmt", "gray", "-"])
        .output()
        .unwrap();
    assert_eq!(out.stdout.len(), 96 * 54, "no picture at {at_ms} ms");
    out.stdout
}

/// Asserts that a served segment's sound starts with its picture, at `at` ms. Players take the
/// earlier of the two for the segment's time in the playlist. Segments are cut in decoding
/// order, so the sound can be ahead by the frames the video is reordered by.
fn assert_sound_starts_with_picture(what: &str, init: &Path, segment: &Path, at: i64) {
    let tracks = mp4::parse_init(&std::fs::read(init).unwrap());
    let times = mp4::decode_times(&std::fs::read(segment).unwrap());
    let sound = tracks.iter().find(|t| !t.is_video()).unwrap();
    let (_, time) = times
        .iter()
        .find(|(id, _)| *id == sound.id)
        .unwrap_or_else(|| panic!("{what} is silent"));
    let heard = (time * 1000 / u64::from(sound.timescale)) as i64 - MEDIA_TIME_OFFSET_MS;
    assert!(
        (at - 100..at + 100).contains(&heard),
        "{what}: sound from {heard}, picture from {at}"
    );
}

/// A served segment is what the plan says: it starts at its time, sound and picture together,
/// and shows the source's picture of that time rather than one from a segment before or after.
fn assert_is_segment(what: &str, r: &Rendition, init: &Path, segment: &Path, i: usize) {
    let at = r.plan.start_ms(i);
    let what = format!("{what}: segment {i} of {}", r.id);
    let got = start_of(init, segment);
    assert!((got - at).abs() < 200, "{what} starts at {got}, not {at}");
    assert_sound_starts_with_picture(&what, init, segment, at);
    let shown = gray_frame(init, segment, 0.2, "scale=96:54");
    assert!(!shown.is_empty(), "{what} has no picture 0.2 s in");
    let difference = |at_ms: i64| {
        let source = source_picture(at_ms);
        let sum: u64 = source
            .iter()
            .zip(&shown)
            .map(|(a, b)| u64::from(a.abs_diff(*b)))
            .sum();
        sum as f64 / shown.len() as f64
    };
    let right = difference(at + 200);
    for other in [at - 1800, at + 2200] {
        if other >= 0 && other < r.plan.start_ms(r.plan.len() - 1) + 1000 {
            let wrong = difference(other);
            assert!(
                right * 2.0 < wrong,
                "{what} shows {other} ms ({wrong:.1}) as much as its own time ({right:.1})"
            );
        }
    }
}

/// Files that start at 0 and files that don't: after a start, a seek, a quality switch and a
/// segment made again, every segment is the part of the film the playlist says it is.
#[tokio::test]
#[ignore = "needs TRUCKBED_SAMPLE_MEDIA (dev/truckbed check sets it)"]
async fn the_timeline_holds_wherever_a_file_starts() {
    let work = tempfile::tempdir().unwrap();
    for clip in ["from-zero.mkv", "late-start.ts", "far-start.ts"] {
        let path = sample("conversion").join(clip);
        let (file, streams, keyframes) = probe(&path).await;
        // Copied (a segment per keyframe, every 2 s), and converted in segments that start
        // between keyframes, with and without knowing where those are.
        for (mode, indexed, segments) in [
            (PlayMode::Remux, true, 6),
            (PlayMode::Transcode, true, 4),
            (PlayMode::Transcode, false, 4),
        ] {
            let what = format!("{clip}, {mode:?}, indexed: {indexed}");
            let m = deleting_manager_with(work.path(), Duration::from_secs(60), 3).await;
            let req = Request {
                has_keyframes: indexed,
                force_transcode: mode == PlayMode::Transcode,
                ..Default::default()
            };
            let caps = ClientCapabilities::default();
            let d = decision::decide(&file, &streams, &caps, &req).unwrap();
            assert_eq!(d.mode, mode, "{what}");
            let mut sp = spec(&file, &streams, keyframes.clone(), d);
            if !indexed {
                sp.keyframes_ms = None;
            }
            // Started in the middle, then back to the start and through the whole clip, each
            // segment in the other quality than the one before.
            sp.start_ms = 9_100;
            // The sound of the .ts files goes on for 21 ms after 12 s, the video doesn't.
            sp.last_frame_ms = last_frame(&file).await;
            let s = m.create(sp).await.unwrap();
            let rs = [s.top().clone(), s.renditions()[1].clone()];
            assert_eq!(s.plan.len(), segments, "{what}: {:?}", s.plan);
            for i in [s.plan.index_at(9_100)].into_iter().chain(0..segments) {
                let r = &rs[i % 2];
                let init = r.init_segment().await.unwrap();
                let segment = r
                    .segment(i)
                    .await
                    .unwrap_or_else(|e| panic!("{what}: {i}: {e}"));
                assert_is_segment(&what, r, &init, &segment, i);
            }
            // Long deleted by now, and made again.
            let (r, last) = (&rs[0], segments - 1);
            r.segment(last).await.unwrap();
            wait_for_old_segments_to_go(r, last, Duration::from_secs(20)).await;
            let init = r.init_segment().await.unwrap();
            for i in [1, 0] {
                let again = r.segment(i).await.unwrap();
                assert_is_segment(&what, r, &init, &again, i);
            }
            m.stop_all().await;
        }
    }
}

/// A copied broadcast, whose AC-3 sound is converted: each segment made by a seek starts with
/// sound and picture together and holds the frames up to the next keyframe, also where two
/// keyframes are close.
#[tokio::test]
#[ignore = "needs TRUCKBED_SAMPLE_MEDIA (dev/truckbed check sets it)"]
async fn a_seek_in_a_broadcast_starts_sound_and_picture_together() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("broadcast.ts");
    let made = std::process::Command::new("ffmpeg")
        .args(["-v", "error", "-f", "lavfi", "-i"])
        .arg("testsrc2=size=640x360:rate=25:duration=12")
        .args(["-f", "lavfi", "-i"])
        .arg("sine=sample_rate=48000:duration=11.9")
        .args(["-c:v", "libx264", "-preset", "veryfast", "-b:v", "1M"])
        .args(["-pix_fmt", "yuv420p", "-g", "999", "-sc_threshold", "0"])
        .args(["-force_key_frames", "0,2,4,5.92,6,8,10"])
        .args(["-c:a", "ac3", "-ac", "2", "-b:a", "192k"])
        .arg(&path)
        .status()
        .unwrap();
    assert!(made.success());
    let m = manager(dir.path()).await;
    let caps = ClientCapabilities::default();
    let s = start_at(&m, &path, &caps, Request::default(), 12_000).await;
    assert_eq!(s.decision().mode, PlayMode::Remux);
    assert!(matches!(
        s.decision().audio,
        Some(decision::AudioPlan::Encode { .. })
    ));
    let frames_planned = [50, 50, 48, 2, 50, 50, 50];
    assert_eq!(s.plan.len(), frames_planned.len(), "{:?}", s.plan);
    for (i, planned) in frames_planned.into_iter().enumerate().rev() {
        let segment = s.segment(i).await.unwrap();
        let init = s.init_segment().await.unwrap();
        let what = format!("segment {i}");
        assert_sound_starts_with_picture(&what, &init, &segment, s.plan.start_ms(i));
        assert_eq!(video_pts(&init, &segment).len(), planned, "{what}");
    }
    m.stop_all().await;
}

/// Sound that outlasts the video, across a segment boundary: the playlist lists no segment
/// without video, which nothing would write, and the sound plays to its end.
#[tokio::test]
#[ignore = "needs TRUCKBED_SAMPLE_MEDIA (dev/truckbed check sets it)"]
async fn the_last_segment_listed_is_the_last_one_made() {
    let path = sample("conversion/long-sound.mkv");
    let work = tempfile::tempdir().unwrap();
    let m = manager(work.path()).await;
    for has_keyframes in [false, true] {
        let req = Request {
            force_transcode: !has_keyframes,
            ..Default::default()
        };
        let s = start(&m, &path, &ClientCapabilities::default(), req).await;
        // The best quality, and one that is encoded under a copy.
        for r in [s.top().clone(), s.renditions()[1].clone()] {
            let last = r.plan.len() - 1;
            let began = std::time::Instant::now();
            // Asked for first, as after a seek to the end, and after a run from the start.
            for i in [last, 0, last] {
                let segment = r.segment(i).await.unwrap_or_else(|e| {
                    panic!(
                        "{}, segment {i} of {:?}: {e} after {:?}",
                        r.id,
                        r.plan,
                        began.elapsed()
                    )
                });
                let init = r.init_segment().await.unwrap();
                assert_tracks_aligned(&init, &segment, r.plan.start_ms(i));
                if i == last {
                    let end =
                        last_audio_pts(&init, &segment) - MEDIA_TIME_OFFSET_MS as f64 / 1000.0;
                    assert!((13.8..14.1).contains(&end), "{}: sound to {end} s", r.id);
                }
            }
        }
        m.stop(&s.id).await;
    }
}

/// The same file when reading where its video ends takes too long, as on a disk that has to
/// spin up: the playlist still lists only what is made.
#[cfg(unix)]
#[tokio::test]
#[ignore = "needs TRUCKBED_SAMPLE_MEDIA (dev/truckbed check sets it)"]
async fn the_last_segment_exists_when_the_videos_end_is_unknown() {
    let path = sample("conversion/long-sound.mkv");
    let (file, streams, keyframes) = probe(&path).await;
    // An ffprobe that doesn't answer; the clock goes on to when the reader gives up.
    let stuck = Prober::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/idle-ffmpeg.sh"
    ));
    tokio::time::pause();
    let last = tail::last_frame_ms(&stuck, &path, file.duration_ms.unwrap()).await;
    tokio::time::resume();
    assert_eq!(last, None);

    let req = Request {
        force_transcode: true,
        ..Default::default()
    };
    let d = decision::decide(&file, &streams, &ClientCapabilities::default(), &req).unwrap();
    let mut sp = spec(&file, &streams, keyframes, d);
    sp.last_frame_ms = last;
    let work = tempfile::tempdir().unwrap();
    let m = deleting_manager_with(work.path(), Duration::from_secs(60), 6).await;
    let s = m.create(sp).await.unwrap();
    for r in [s.top().clone(), s.renditions()[1].clone()] {
        let last = r.plan.len() - 1;
        // Asked for first, as after a seek to the end, and after a run from the start.
        for i in [last, 0, last] {
            let segment = r
                .segment(i)
                .await
                .unwrap_or_else(|e| panic!("{}, segment {i} of {:?}: {e}", r.id, r.plan));
            let init = r.init_segment().await.unwrap();
            assert_tracks_aligned(&init, &segment, r.plan.start_ms(i));
            if i == last {
                let end = last_audio_pts(&init, &segment) - MEDIA_TIME_OFFSET_MS as f64 / 1000.0;
                assert!((13.8..14.1).contains(&end), "{}: sound to {end} s", r.id);
            }
        }
    }
    m.stop_all().await;
}

/// ABR on top of a remux: lower renditions are re-encoded with keyframes on the source's,
/// so every rendition's segment N covers the same time and players can switch anywhere.
#[tokio::test]
#[ignore = "needs TRUCKBED_SAMPLE_MEDIA (dev/truckbed check sets it)"]
async fn abr_renditions_align_with_the_remux() {
    let path = sample("movies/Test Pattern One (2024)/Test Pattern One (2024).mkv");
    let (file, streams, keyframes) = probe(&path).await;
    let req = Request {
        has_keyframes: true,
        ..Default::default()
    };
    let d = decision::decide(&file, &streams, &ClientCapabilities::default(), &req).unwrap();
    assert_eq!(d.mode, PlayMode::Remux);
    let work = tempfile::tempdir().unwrap();
    let m = manager(work.path()).await;
    let s = m
        .create(spec(&file, &streams, keyframes.clone(), d))
        .await
        .unwrap();
    assert!(s.renditions().len() >= 2, "a ladder below the remux");

    let master = s.master_playlist().await.unwrap();
    assert_eq!(
        master.matches("#EXT-X-STREAM-INF").count(),
        s.renditions().len(),
        "{master}"
    );
    for r in s.renditions() {
        assert!(master.contains(&format!("{}/index.m3u8", r.id)), "{master}");
        // One timeline for all.
        assert_eq!(r.media_playlist(), s.media_playlist());
    }

    // Switch down mid-file: the lower rendition starts where the player is, on the same
    // segment boundaries (md5 differs, times match).
    let mid = s.plan.len() / 2;
    let top_seg = s.segment(mid).await.unwrap();
    let low = s.renditions()[1].clone();
    let low_init = low.init_segment().await.unwrap();
    for i in (mid..s.plan.len()).take(2) {
        let seg = low.segment(i).await.unwrap();
        assert_tracks_aligned(&low_init, &seg, s.plan.start_ms(i));
    }
    assert_ne!(
        std::fs::read(&top_seg).unwrap(),
        std::fs::read(low.segment(mid).await.unwrap()).unwrap()
    );
    // From a job that starts at 0 as well: the same media timestamps as the stream copy (to
    // within the half frame the encoder's frame-rate time base rounds), not shifted by each
    // encoder's reordering delay (2 frames here): hls.js would place the re-encoded first
    // keyframe before zero, and WebKit drops that whole GOP.
    let top_init = s.init_segment().await.unwrap();
    let top0 = first_video_pts(&top_init, &s.segment(0).await.unwrap());
    let low0 = first_video_pts(&low_init, &low.segment(0).await.unwrap());
    assert!(
        (top0 - low0).abs() < 0.025,
        "segment 0 starts at {top0} s in the remux, {low0} s re-encoded"
    );
    let info = m.list().await;
    // Its job may have finished already (short sample); it produced segments.
    assert!(info[0].renditions[1].segments_ready >= 1);
    assert_eq!(info[0].renditions[1].encoder, "software");
    m.stop_all().await;
}

/// Switching stress: walk the whole file taking every segment from a different rendition
/// (as an ABR player might on a flapping link). Every segment, from every encoder job, must
/// start on the shared timeline, have all tracks aligned, and decode as a continuation of
/// the previous one. Runs on VAAPI too when `TRUCKBED_VAAPI_DEVICE` is set, and on NVENC when
/// `TRUCKBED_NVENC` is.
#[tokio::test]
#[ignore = "needs TRUCKBED_SAMPLE_MEDIA (dev/truckbed check sets it)"]
async fn abr_switching_every_segment_stays_on_the_timeline() {
    let path = sample("movies/Test Pattern One (2024)/Test Pattern One (2024).mkv");
    let (file, streams, keyframes) = probe(&path).await;
    let mut encoders: Vec<Arc<dyn VideoEncoder>> = vec![software()];
    if let Ok(device) = std::env::var("TRUCKBED_VAAPI_DEVICE") {
        let caps = vaapi::probe("ffmpeg", "vainfo", &device).await.unwrap();
        encoders.push(Arc::new(Vaapi {
            device,
            caps,
            cpu_decode: false,
            decode_off: Vec::new(),
        }));
    }
    let compute_cache = tempfile::tempdir().unwrap();
    if std::env::var_os("TRUCKBED_NVENC").is_some() {
        let cache = compute_cache.path();
        let caps = nvenc::probe("ffmpeg", Some(cache)).await.unwrap().caps;
        encoders.push(Arc::new(Nvenc {
            caps,
            compute_cache: Some(cache.to_path_buf()),
            cpu_decode: false,
            decode_off: Vec::new(),
        }));
    }
    for encoder in encoders {
        let name = encoder.name();
        // A transcoded top (fixed 6 s grid) and a remuxed top (source GOP grid).
        for (what, caps, has_keyframes) in [
            (
                "transcode",
                ClientCapabilities {
                    max_height: Some(1080),
                    video_codecs: vec![],
                    ..Default::default()
                },
                false,
            ),
            ("remux", ClientCapabilities::default(), true),
        ] {
            let req = Request {
                has_keyframes,
                force_transcode: what == "transcode",
                ..Default::default()
            };
            let d = decision::decide(&file, &streams, &caps, &req).unwrap();
            let work = tempfile::tempdir().unwrap();
            let m = manager_with(work.path(), encoder.clone(), None).await;
            let s = m
                .create(spec(&file, &streams, keyframes.clone(), d))
                .await
                .unwrap();
            let rs = s.renditions().to_vec();
            assert!(rs.len() >= 2, "{name}/{what}: a ladder");
            for i in 0..s.plan.len() {
                let r = &rs[i % rs.len()];
                let init = r.init_segment().await.unwrap();
                let seg = r.segment(i).await.unwrap();
                assert_tracks_aligned(&init, &seg, s.plan.start_ms(i));
                let got = start_of(&init, &seg);
                assert!(
                    (got - s.plan.start_ms(i)).abs() < 200,
                    "{name}/{what}: segment {i} from {} starts at {got}, plan {}",
                    r.id,
                    s.plan.start_ms(i)
                );
            }
            m.stop_all().await;
        }
    }
}

/// Share of bright pixels (luma > 200) in the lower-middle band of a segment's frame 1.5 s in.
/// The subtitle test clip is a dark plain color, so only burned-in subtitles are bright.
fn bright_share(init: &Path, segment: &Path) -> f64 {
    bright_share_at(init, segment, 1.5)
}

fn bright_share_at(init: &Path, segment: &Path, at_secs: f64) -> f64 {
    let band = "scale=1280:720,crop=640:100:320:570";
    let pixels = gray_frame(init, segment, at_secs, band);
    assert_eq!(pixels.len(), 640 * 100);
    pixels.iter().filter(|&&p| p > 200).count() as f64 / pixels.len() as f64
}

/// The luma of a segment's frame `at_secs` in, after the video filter `filter`.
fn gray_frame(init: &Path, segment: &Path, at_secs: f64, filter: &str) -> Vec<u8> {
    let dir = tempfile::tempdir().unwrap();
    let joined = dir.path().join("seg.mp4");
    let mut bytes = std::fs::read(init).unwrap();
    bytes.extend(std::fs::read(segment).unwrap());
    std::fs::write(&joined, bytes).unwrap();
    let out = std::process::Command::new("ffmpeg")
        .args(["-v", "error", "-i"])
        .arg(&joined)
        .args(["-ss", &format!("{at_secs:.3}"), "-vf", filter])
        .args(["-frames:v", "1", "-f", "rawvideo", "-pix_fmt", "gray", "-"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    out.stdout
}

/// The box of bright pixels (luma > 200) in a segment's frame 1.5 s in, which is `width`
/// wide: left, top, right and bottom, the last ones included.
fn bright_box(init: &Path, segment: &Path, width: usize) -> Option<[usize; 4]> {
    let frame = gray_frame(init, segment, 1.5, "null");
    let bright = (0..frame.len()).filter(|&i| frame[i] > 200);
    let (mut found, mut b) = (false, [usize::MAX, usize::MAX, 0, 0]);
    for (x, y) in bright.map(|i| (i % width, i / width)) {
        found = true;
        b = [b[0].min(x), b[1].min(y), b[2].max(x), b[3].max(y)];
    }
    found.then_some(b)
}

/// Mean luma (0–255) of a segment's frame 1.5 s in.
fn mean_luma(init: &Path, segment: &Path) -> f64 {
    let pixels = gray_frame(init, segment, 1.5, "scale=96:54");
    assert_eq!(pixels.len(), 96 * 54);
    pixels.iter().map(|&p| f64::from(p)).sum::<f64>() / pixels.len() as f64
}

/// Burns in PGS, embedded ASS and an external ASS file; captions must also show in jobs
/// started mid-file (ASS times are on the source timeline, frames after a seek aren't).
#[tokio::test]
#[ignore = "needs TRUCKBED_SAMPLE_MEDIA (dev/truckbed check sets it)"]
async fn burn_in_image_and_text_subtitles() {
    let path = sample("movies/Subtitle Test (2022)/Subtitle Test (2022).mkv");
    let external = path.with_file_name("Subtitle Test (2022).fr.ass");
    let (file, streams, keyframes) = probe(&path).await;
    let work = tempfile::tempdir().unwrap();
    let m = manager(work.path()).await;

    let cases = [
        ("none", None),
        ("pgs", Some(BurnSource::Stream(3))),
        ("ass", Some(BurnSource::Stream(2))),
        (
            "external",
            Some(BurnSource::File {
                id: 1,
                path: external,
            }),
        ),
    ];
    for (name, burn) in cases {
        let req = Request {
            has_keyframes: true,
            force_transcode: true,
            burn_subtitle: burn.clone(),
            ..Default::default()
        };
        let d = decision::decide(&file, &streams, &ClientCapabilities::default(), &req).unwrap();
        // Captions run for 1.8 s every 2 s from t=1: 7.5 s (segment 1, job started at 0)
        // and 13.5 s (segment 2, job started at 12 s with an input seek) both show one.
        // (An image caption already on screen where a job starts isn't drawn: its packet
        // is before the seek point.)
        for (start_ms, index) in [(0, 1), (12_000, 2)] {
            let mut sp = spec(&file, &streams, keyframes.clone(), d.clone());
            sp.start_ms = start_ms;
            let s = m.create(sp).await.unwrap();
            let init = s.init_segment().await.unwrap();
            let seg = s.segment(index).await.unwrap();
            assert_tracks_aligned(&init, &seg, s.plan.start_ms(index));
            let share = bright_share(&init, &seg);
            if burn.is_some() {
                assert!(share > 0.02, "{name}, segment {index}: {share}");
            } else {
                assert!(share < 0.001, "{name}, segment {index}: {share}");
            }
            m.stop(&s.id).await;
        }
    }
}

/// Image captions keep their shape and stay inside a picture whose black bars were cropped.
#[tokio::test]
#[ignore = "needs TRUCKBED_SAMPLE_MEDIA (dev/truckbed check sets it)"]
async fn image_subtitles_keep_their_shape_on_a_cropped_picture() {
    let path = sample("conversion/image-subs.mkv");
    let work = tempfile::tempdir().unwrap();
    let m = manager(work.path()).await;
    // The white box inside the captions: 472x46 on the 960x540 canvas, 352x49 on the 720x576
    // one, which covers the same 16:9 frame.
    for (index, what, expect) in [
        (1, "at the bottom", [244, 305, 715, 350]),
        (2, "at the top", [244, 34, 715, 79]),
        (3, "SD canvas", [246, 306, 713, 350]),
    ] {
        let req = Request {
            burn_subtitle: Some(BurnSource::Stream(index)),
            ..Default::default()
        };
        let s = start(&m, &path, &ClientCapabilities::default(), req).await;
        let init = s.init_segment().await.unwrap();
        let seg = s.segment(0).await.unwrap();
        let found = bright_box(&init, &seg, 960).unwrap_or_else(|| panic!("{what}: no caption"));
        assert!(
            found.iter().zip(expect).all(|(f, e)| f.abs_diff(e) <= 2),
            "{what}: {found:?}, expected {expect:?}"
        );
        m.stop(&s.id).await;
    }
}

#[tokio::test]
#[ignore = "needs TRUCKBED_SAMPLE_MEDIA (dev/truckbed check sets it)"]
async fn burn_in_subtitle_offset_delays_image_and_text_captions() {
    let path = sample("movies/Subtitle Test (2022)/Subtitle Test (2022).mkv");
    let (file, streams, keyframes) = probe(&path).await;
    let work = tempfile::tempdir().unwrap();
    let m = manager(work.path()).await;

    // Without an offset captions start at t=1.0 s (bright at 1.5 s); a +3000 ms offset moves the
    // first caption to t=4.0 s, leaving 1.5 s dark and 4.5 s bright.
    for (name, burn) in [
        ("pgs", BurnSource::Stream(3)),
        ("ass", BurnSource::Stream(2)),
    ] {
        let req = Request {
            has_keyframes: true,
            force_transcode: true,
            burn_subtitle: Some(burn),
            ..Default::default()
        };
        let mut d =
            decision::decide(&file, &streams, &ClientCapabilities::default(), &req).unwrap();
        d.subtitle_offset_ms = 3_000;
        let s = m
            .create(spec(&file, &streams, keyframes.clone(), d))
            .await
            .unwrap();
        let init = s.init_segment().await.unwrap();
        let seg = s.segment(0).await.unwrap();
        assert!(
            bright_share_at(&init, &seg, 1.5) < 0.001,
            "{name}: caption should not show yet at 1.5 s"
        );
        assert!(
            bright_share_at(&init, &seg, 4.5) > 0.02,
            "{name}: delayed caption should show at 4.5 s"
        );
        m.stop(&s.id).await;
    }
}

#[tokio::test]
#[ignore = "needs TRUCKBED_SAMPLE_MEDIA (dev/truckbed check sets it)"]
async fn subtitles_convert_to_webvtt() {
    let dir = sample("movies");
    use truckbed_transcode::subtitles::{Target, convert};
    let out = tempfile::tempdir().unwrap();
    let vtt = |name: &str| out.path().join(format!("{name}.vtt"));
    let t = Duration::from_secs(60);
    let one = dir.join("Test Pattern One (2024)/Test Pattern One (2024).mkv");
    let subs = dir.join("Subtitle Test (2022)/Subtitle Test (2022).mkv");
    let cases: [(&str, PathBuf, Option<i32>, &str); 4] = [
        ("srt", one.clone(), Some(3), "[English] Subtitle line one."),
        (
            "srt-file",
            one.with_file_name("Test Pattern One (2024).es.srt"),
            None,
            "[Spanish]",
        ),
        ("ass", subs.clone(), Some(2), "STYLED ASS SUBTITLE"),
        (
            "ass-file",
            subs.with_file_name("Subtitle Test (2022).fr.ass"),
            None,
            "SOUS-TITRE EXTERNE",
        ),
    ];
    for (name, input, stream, expect) in cases {
        convert("ffmpeg", &input, stream, Target::WebVtt, &vtt(name), t)
            .await
            .unwrap();
        let text = std::fs::read_to_string(vtt(name)).unwrap();
        assert!(text.starts_with("WEBVTT"), "{name}: {text}");
        assert!(text.contains(expect), "{name}: {text}");
        assert!(text.contains("00:01.0"), "{name}: source timeline: {text}");
    }

    // A Windows-1252 file from the wild.
    let latin = out.path().join("latin.srt");
    std::fs::write(
        &latin,
        b"1\r\n00:00:01,000 --> 00:00:02,000\r\nCaf\xe9 cr\xe8me\r\n",
    )
    .unwrap();
    convert("ffmpeg", &latin, None, Target::WebVtt, &vtt("latin"), t)
        .await
        .unwrap();
    assert!(
        std::fs::read_to_string(vtt("latin"))
            .unwrap()
            .contains("Café crème")
    );

    // UTF-16, which ffmpeg turns into UTF-8 by itself.
    for (name, expect) in [("utf16le", "Привет, 你好"), ("utf16be", "Καλημέρα")] {
        let input = sample("conversion").join(format!("{name}.srt"));
        convert("ffmpeg", &input, None, Target::WebVtt, &vtt(name), t)
            .await
            .unwrap();
        let text = std::fs::read_to_string(vtt(name)).unwrap();
        assert!(text.contains(expect), "{name}: {text}");
    }

    // Failures don't leave partial files behind.
    let err = convert("ffmpeg", &one, Some(0), Target::WebVtt, &vtt("video"), t).await;
    assert!(err.is_err());
    assert!(!vtt("video").exists());
    let leftovers = std::fs::read_dir(out.path())
        .unwrap()
        .filter(|e| {
            e.as_ref()
                .unwrap()
                .file_name()
                .to_string_lossy()
                .contains(".tmp")
        })
        .count();
    assert_eq!(leftovers, 0);
}

/// A GPU encoder that fails at once (no such device): sessions continue in software.
#[tokio::test]
#[ignore = "needs TRUCKBED_SAMPLE_MEDIA (dev/truckbed check sets it)"]
async fn failing_gpu_falls_back_to_software() {
    let path = sample("movies/Test Pattern One (2024)/Test Pattern One (2024).mkv");
    let (file, streams, keyframes) = probe(&path).await;
    let broken = Arc::new(Vaapi {
        device: "/dev/dri/renderD999".into(),
        caps: vaapi::parse_vainfo(
            "VAProfileH264Main : VAEntrypointVLD\nVAProfileH264Main : VAEntrypointEncSlice",
        ),
        cpu_decode: false,
        decode_off: Vec::new(),
    });
    let work = tempfile::tempdir().unwrap();
    let m = manager_with(work.path(), broken, Some(software())).await;
    let req = Request {
        force_transcode: true,
        ..Default::default()
    };
    let d = decision::decide(&file, &streams, &ClientCapabilities::default(), &req).unwrap();
    let s = m.create(spec(&file, &streams, keyframes, d)).await.unwrap();
    let init = s.init_segment().await.unwrap();
    let seg = s.segment(1).await.unwrap();
    assert!((start_of(&init, &seg) - 6_000).abs() < 200);
    assert_eq!(s.encoder_name(), "software");
    m.stop_all().await;
}

/// The VAAPI backend on a real GPU. Needs `TRUCKBED_VAAPI_DEVICE` (see `dev/hwtest`).
#[tokio::test]
#[ignore = "needs TRUCKBED_VAAPI_DEVICE and TRUCKBED_SAMPLE_MEDIA (dev/hwtest sets them)"]
async fn vaapi_transcodes_on_the_gpu() {
    let device =
        std::env::var("TRUCKBED_VAAPI_DEVICE").expect("TRUCKBED_VAAPI_DEVICE names the GPU");
    let caps = vaapi::probe("ffmpeg", "vainfo", &device).await.unwrap();
    eprintln!("{caps:#?}");
    gpu_transcodes(Arc::new(Vaapi {
        device: device.clone(),
        caps: caps.clone(),
        cpu_decode: false,
        decode_off: Vec::new(),
    }))
    .await;
    // Every codec's decoding turned off (`transcoding.hardware_decode_off`): the CPU decodes,
    // the GPU still encodes, tone-maps and takes burned-in subtitles.
    gpu_transcodes(Arc::new(Vaapi {
        device,
        caps,
        cpu_decode: false,
        decode_off: every_codec(),
    }))
    .await;
}

fn every_codec() -> Vec<String> {
    truckbed_transcode::VideoCodec::ALL
        .iter()
        .map(|c| c.name().to_owned())
        .collect()
}

/// The NVENC backend on a real NVIDIA card. Needs `TRUCKBED_NVENC` (see `dev/hwtest`).
#[tokio::test]
#[ignore = "needs TRUCKBED_NVENC and TRUCKBED_SAMPLE_MEDIA (dev/hwtest sets them)"]
async fn nvenc_transcodes_on_the_gpu() {
    std::env::var("TRUCKBED_NVENC").expect("TRUCKBED_NVENC says there's an NVIDIA card");
    let compute_cache = tempfile::tempdir().unwrap();
    let cache = compute_cache.path();
    let found = nvenc::probe("ffmpeg", Some(cache)).await.unwrap();
    eprintln!("{found:#?}");
    let caps = found.caps;
    // The oldest generation supported (Pascal) decodes these on the GPU.
    assert!(
        caps.decodes("h264", 8) && caps.decodes("hevc", 10),
        "{caps:?}"
    );
    assert!(!caps.decodes("h264", 10), "10-bit H.264 has no GPU decoder");
    assert!(caps.driver.starts_with("NVIDIA "), "{}", caps.driver);
    assert!(caps.tonemap, "tone-mapping through OpenCL doesn't work");
    // The probe left the driver's compiled filters behind, so jobs don't compile them again.
    assert!(
        std::fs::read_dir(cache).unwrap().next().is_some(),
        "the driver wrote nothing to its cache folder"
    );
    gpu_transcodes(Arc::new(Nvenc {
        caps: caps.clone(),
        compute_cache: Some(cache.to_path_buf()),
        cpu_decode: false,
        decode_off: Vec::new(),
    }))
    .await;
    // Every codec's decoding turned off: the CPU decodes, the card still encodes.
    gpu_transcodes(Arc::new(Nvenc {
        caps,
        compute_cache: Some(cache.to_path_buf()),
        cpu_decode: false,
        decode_off: every_codec(),
    }))
    .await;
}

/// Transcodes every kind of sample on `gpu`, from the start and after a seek. There's no
/// fallback: a GPU failure fails the test.
async fn gpu_transcodes(gpu: Arc<dyn VideoEncoder>) {
    let movies = sample("movies");
    let work = tempfile::tempdir().unwrap();
    let m = manager_with(work.path(), gpu.clone(), None).await;

    let cases = [
        (
            "Test Pattern One (2024)/Test Pattern One (2024).mkv",
            None,
            "h264 decoded on the GPU",
        ),
        (
            "HDR Test Pattern (2023)/HDR Test Pattern (2023).mkv",
            None,
            "HEVC 10-bit HDR, tone-mapped",
        ),
        (
            "Legacy Codec Test (2001)/Legacy Codec Test (2001).avi",
            None,
            "MPEG-4, which not every GPU decodes",
        ),
        (
            "Subtitle Test (2022)/Subtitle Test (2022).mkv",
            Some(BurnSource::Stream(3)),
            "PGS burn-in",
        ),
        (
            "Subtitle Test (2022)/Subtitle Test (2022).mkv",
            Some(BurnSource::Stream(2)),
            "ASS burn-in",
        ),
    ];
    for (rel, burn, what) in cases {
        let path = movies.join(rel);
        let (file, streams, keyframes) = probe(&path).await;
        let req = Request {
            force_transcode: true,
            burn_subtitle: burn.clone(),
            max_transcode_height: Some(1080),
            ..Default::default()
        };
        let d = decision::decide(&file, &streams, &ClientCapabilities::default(), &req).unwrap();
        let mut first_init: Option<Vec<u8>> = None;
        for start_ms in [0, 12_000] {
            let mut sp = spec(&file, &streams, keyframes.clone(), d.clone());
            sp.start_ms = start_ms;
            let started = std::time::Instant::now();
            let s = m.create(sp).await.unwrap();
            // Segment 1 (7.5 s) from the start, segment 2 (13.5 s) after a seek: captions run
            // 1.8 s of every 2 s up to 17 s.
            let index = if start_ms == 0 {
                1
            } else {
                s.plan.index_at(start_ms)
            };
            let init = s
                .init_segment()
                .await
                .unwrap_or_else(|e| panic!("{what}: {e}"));
            let seg = s
                .segment(index)
                .await
                .unwrap_or_else(|e| panic!("{what}: {e}"));
            assert_eq!(s.encoder_name(), gpu.name(), "{what}");
            // The segment starts on its boundary.
            let at = start_of(&init, &seg);
            assert!(
                (at - s.plan.start_ms(index)).abs() < 200,
                "{what}: segment {index} at {at}"
            );
            // The init segment describes the tracks.
            let init_bytes = std::fs::read(&init).unwrap();
            assert!(!truckbed_transcode::mp4::parse_init(&init_bytes).is_empty());
            // Jobs started anywhere write the same init segment, so they splice.
            match &first_init {
                None => first_init = Some(init_bytes),
                Some(first) => assert!(*first == init_bytes, "{what}: init differs after a seek"),
            }
            if burn.is_some() {
                let share = bright_share(&init, &seg);
                assert!(share > 0.02, "{what}: {share}");
            }
            if what.contains("HDR") {
                // The sample is a test pattern with white at 203 nits: tone-mapped, it's a
                // mid-bright picture again, neither crushed nor blown out.
                let luma = mean_luma(&init, &seg);
                assert!((70.0..190.0).contains(&luma), "{what}: mean luma {luma}");
            }
            eprintln!(
                "{what} from {start_ms} ms: segment {index} in {:?}",
                started.elapsed()
            );
            m.stop(&s.id).await;
        }
    }

    // 4:2:2 H.264: a codec these GPUs decode, in a form they refuse. The CPU decodes it
    // and the GPU still encodes.
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("422.mkv");
    let made = std::process::Command::new("ffmpeg")
        .args(["-v", "error", "-f", "lavfi", "-i"])
        .arg("testsrc2=size=1280x720:rate=25:duration=8")
        .args([
            "-pix_fmt",
            "yuv422p",
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
        ])
        .args(["-g", "50"])
        .arg(&path)
        .output()
        .unwrap();
    assert!(
        made.status.success(),
        "{}",
        String::from_utf8_lossy(&made.stderr)
    );
    let (file, streams, keyframes) = probe(&path).await;
    let req = Request {
        force_transcode: true,
        ..Default::default()
    };
    let d = decision::decide(&file, &streams, &ClientCapabilities::default(), &req).unwrap();
    let s = m.create(spec(&file, &streams, keyframes, d)).await.unwrap();
    let init = s.init_segment().await.unwrap();
    let seg = s.segment(0).await.unwrap();
    assert_eq!(s.encoder_name(), gpu.name(), "4:2:2 H.264 left the GPU");
    assert!((start_of(&init, &seg) - s.plan.start_ms(0)).abs() < 200);
    m.stop(&s.id).await;
}

/// The cap on conversions counts encoders wherever they run: a remux takes a slot once a lower
/// quality of it is encoded, simultaneous starts can't both get the last one, and one
/// session never runs more than two encoders.
#[tokio::test]
#[ignore = "needs TRUCKBED_SAMPLE_MEDIA (dev/truckbed check sets it)"]
async fn transcode_slots_are_counted_and_taken_atomically() {
    let path = sample("movies/Test Pattern One (2024)/Test Pattern One (2024).mkv");
    let (file, streams, keyframes) = probe(&path).await;
    let remux = decision::decide(
        &file,
        &streams,
        &ClientCapabilities::default(),
        &Request {
            has_keyframes: true,
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(remux.mode, PlayMode::Remux);
    let transcode = decision::decide(
        &file,
        &streams,
        &ClientCapabilities::default(),
        &Request {
            force_transcode: true,
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(transcode.mode, PlayMode::Transcode);

    let work = tempfile::tempdir().unwrap();
    let m = TranscodeManager::start(
        TranscodeConfig {
            work_dir: work.path().to_path_buf(),
            segment_wait: Duration::from_secs(60),
            max_cpu_transcodes: 1,
            ..Default::default()
        },
        software(),
    )
    .await
    .unwrap();
    fn busy<T>(r: &Result<T, truckbed_transcode::SessionError>) -> bool {
        matches!(
            r,
            Err(truckbed_transcode::SessionError::Busy(
                1,
                truckbed_transcode::EncoderKind::Cpu
            ))
        )
    }

    // A remux is free until one of its lower qualities is encoded.
    let copy = m
        .create(spec(&file, &streams, keyframes.clone(), remux))
        .await
        .unwrap();
    let other = m
        .create(spec(&file, &streams, keyframes.clone(), transcode.clone()))
        .await
        .unwrap();
    assert!(m.stop(&other.id).await);
    copy.renditions()[1].init_segment().await.unwrap();
    assert!(busy(
        &m.create(spec(&file, &streams, keyframes.clone(), transcode.clone()))
            .await
    ));
    assert!(m.stop(&copy.id).await);

    // The one slot goes to exactly one of several simultaneous starts.
    let start = || m.create(spec(&file, &streams, keyframes.clone(), transcode.clone()));
    let (a, b, c, d) = tokio::join!(start(), start(), start(), start());
    let mut started = Vec::new();
    for result in [a, b, c, d] {
        assert!(
            result.is_ok() || busy(&result),
            "started, or refused as busy"
        );
        started.extend(result.ok());
    }
    assert_eq!(started.len(), 1);
    let session = started.remove(0);

    // A session that replaces another takes over its slot; only its owner can do that.
    assert!(!m.end(&session.id, 2), "someone else's session");
    assert!(m.end(&session.id, 1));
    assert!(m.get(&session.id).is_none());
    let session = start().await.unwrap();

    // Asking for every quality at once runs two encoders, not one per quality.
    assert!(session.renditions().len() >= 3, "a ladder to ask for");
    for r in session.renditions() {
        r.init_segment().await.unwrap();
    }
    let mut running = usize::MAX;
    for _ in 0..100 {
        running = session
            .info()
            .await
            .renditions
            .iter()
            .filter(|r| r.active)
            .count();
        if running <= 2 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(running <= 2, "{running} encoders in one session");
    m.stop_all().await;
}

/// HDR that is converted comes out as SDR, also for a client that shows HDR.
#[tokio::test]
#[ignore = "needs TRUCKBED_SAMPLE_MEDIA (dev/truckbed check sets it)"]
async fn converted_hdr_is_sdr_for_a_client_that_shows_hdr() {
    let path = sample("movies/HDR Test Pattern (2023)/HDR Test Pattern (2023).mkv");
    let work = tempfile::tempdir().unwrap();
    // Short segments: tone-mapping 4K on the processor is slow.
    let config = TranscodeConfig {
        work_dir: work.path().to_path_buf(),
        segment_secs: 2,
        segment_wait: Duration::from_secs(60),
        ..Default::default()
    };
    let m = TranscodeManager::start(config, software()).await.unwrap();
    let caps = ClientCapabilities {
        hdr: true,
        max_height: Some(480),
        ..every_codec_browser()
    };
    let s = start(&m, &path, &caps, Request::default()).await;
    assert_eq!(s.decision().mode, PlayMode::Transcode);
    let init = s.init_segment().await.unwrap();
    let seg = s.segment(0).await.unwrap();
    assert_eq!(stream_field(&init, "v:0", "color_transfer"), "bt709");
    // White at 203 nits, tone-mapped: a mid-bright picture, neither crushed nor blown out.
    let luma = mean_luma(&init, &seg);
    assert!((70.0..190.0).contains(&luma), "mean luma {luma}");
    m.stop_all().await;
}

/// How far behind the position the deletion tests keep segments.
const KEEP_BEHIND: Duration = Duration::from_secs(4);
/// How far ahead of the position their encoders run.
const THROTTLE_AHEAD: Duration = Duration::from_secs(6);

/// How long their requests wait for a segment.
const SEGMENT_WAIT: Duration = Duration::from_secs(20);

/// A two-minute 720p clip with a keyframe every 2 s (its sound ends a little earlier, so the
/// encoder's padding doesn't add a 61st segment): long enough that an encoder held at
/// [`THROTTLE_AHEAD`] is still running halfway through it.
fn long_clip(dir: &Path) -> PathBuf {
    let path = dir.join("long.mkv");
    let made = std::process::Command::new("ffmpeg")
        .args(["-v", "error", "-f", "lavfi", "-i"])
        .arg("testsrc2=size=1280x720:rate=25:duration=120")
        .args(["-f", "lavfi", "-i"])
        .arg("sine=frequency=440:sample_rate=48000:duration=119")
        .args(["-c:v", "libx264", "-preset", "ultrafast"])
        .args(["-pix_fmt", "yuv420p", "-g", "50", "-sc_threshold", "0"])
        .args(["-c:a", "aac", "-b:a", "128k"])
        .arg(&path)
        .output()
        .unwrap();
    assert!(
        made.status.success(),
        "{}",
        String::from_utf8_lossy(&made.stderr)
    );
    path
}

async fn deleting_manager(dir: &Path, rendition_idle: Duration) -> TranscodeManager {
    deleting_manager_with(dir, rendition_idle, 2).await
}

async fn deleting_manager_with(
    dir: &Path,
    rendition_idle: Duration,
    segment_secs: u32,
) -> TranscodeManager {
    TranscodeManager::start(
        TranscodeConfig {
            work_dir: dir.to_path_buf(),
            segment_secs,
            keep_behind: KEEP_BEHIND,
            throttle_ahead: THROTTLE_AHEAD,
            rendition_idle,
            segment_wait: SEGMENT_WAIT,
            ..Default::default()
        },
        software(),
    )
    .await
    .unwrap()
}

/// An ffmpeg that notes each of its runs, and the answer to how many there were.
#[cfg(unix)]
fn counting_ffmpeg(dir: &Path) -> (String, impl Fn() -> usize) {
    let runs = dir.join("runs");
    let script = format!(
        "#!/bin/sh\necho run >> {}\nexec ffmpeg \"$@\"\n",
        runs.display()
    );
    let bin = executable(dir.join("counting-ffmpeg"), &script);
    let count = move || std::fs::read_to_string(&runs).map_or(0, |text| text.lines().count());
    (bin.display().to_string(), count)
}

/// Writes a script that can be run.
#[cfg(unix)]
fn executable(path: PathBuf, script: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    std::fs::write(&path, script).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path
}

/// An ffmpeg that dies after 5 s of video each of its first `times` runs, written to `dir`:
/// in the middle of the third 2 s segment, which it still closes and lists.
#[cfg(unix)]
fn dying_ffmpeg(dir: &Path, times: u32) -> PathBuf {
    let runs = dir.join("runs");
    let script = format!(
        "#!/bin/bash\n\
         echo run >> {runs}\n\
         [ $(wc -l < {runs}) -gt {times} ] && exec ffmpeg \"$@\"\n\
         ffmpeg \"${{@:1:$#-1}}\" -t 5 \"${{@: -1}}\"\n\
         echo 'Error while decoding: Input/output error' >&2\n\
         exit 1\n",
        runs = runs.display()
    );
    executable(dir.join("dying-ffmpeg"), &script)
}

/// An ffmpeg that fails in the middle of a video is started again where the player is, with
/// the segments on the same timeline; one that keeps failing ends the conversion.
#[cfg(unix)]
#[tokio::test]
#[ignore = "needs TRUCKBED_SAMPLE_MEDIA (dev/truckbed check sets it)"]
async fn a_failure_after_the_first_segment_is_retried() {
    let dir = tempfile::tempdir().unwrap();
    let (file, streams, keyframes) = probe(&long_clip(dir.path())).await;
    for (mode, force_transcode) in [(PlayMode::Transcode, true), (PlayMode::Remux, false)] {
        for (times, survives) in [(2, true), (100, false)] {
            let what = format!("{mode:?}, {times} failures");
            let bin = tempfile::tempdir().unwrap();
            let m = TranscodeManager::start(
                TranscodeConfig {
                    ffmpeg_path: dying_ffmpeg(bin.path(), times).display().to_string(),
                    work_dir: dir.path().join("transcodes"),
                    segment_secs: 2,
                    segment_wait: SEGMENT_WAIT,
                    ..Default::default()
                },
                software(),
            )
            .await
            .unwrap();
            let failures = Arc::new(std::sync::Mutex::new(Vec::new()));
            let seen = failures.clone();
            m.on_failure(Arc::new(move |f| seen.lock().unwrap().push(f.error)));
            let req = Request {
                has_keyframes: true,
                force_transcode,
                ..Default::default()
            };
            let caps = ClientCapabilities::default();
            let d = decision::decide(&file, &streams, &caps, &req).unwrap();
            assert_eq!(d.mode, mode);
            let s = m
                .create(spec(&file, &streams, keyframes.clone(), d))
                .await
                .unwrap();
            let r = s.top().clone();
            let init = r.init_segment().await.unwrap();
            // Each run that dies leaves two whole segments, and a third that isn't served.
            let mut end = None;
            for i in 0..14 {
                match r.segment(i).await {
                    Ok(segment) => {
                        assert_tracks_aligned(&init, &segment, r.plan.start_ms(i));
                        assert_eq!(frames(&init, &segment), 50, "{what}: segment {i}");
                    }
                    Err(e) => {
                        end = Some((i, e.to_string()));
                        break;
                    }
                }
            }
            let failures = failures.lock().unwrap().clone();
            if survives {
                assert_eq!((end, failures.len()), (None, 0), "{what}");
            } else {
                let (at, error) = end.unwrap_or_else(|| panic!("{what}: never fails"));
                assert_eq!(at, 6, "{what}: three runs of two segments");
                assert!(error.contains("Input/output error"), "{what}: {error}");
                assert_eq!(failures.len(), 1, "{what}: told once: {failures:?}");
            }
            m.stop_all().await;
        }
    }
}

/// A manager whose ffmpeg counts its runs.
#[cfg(unix)]
async fn counting_manager(dir: &Path) -> (TranscodeManager, impl Fn() -> usize) {
    let (ffmpeg_path, runs) = counting_ffmpeg(dir);
    let config = TranscodeConfig {
        ffmpeg_path,
        work_dir: dir.join("transcodes"),
        segment_wait: SEGMENT_WAIT,
        ..Default::default()
    };
    let m = TranscodeManager::start(config, software()).await.unwrap();
    (m, runs)
}

/// A file in which every frame is a keyframe is copied by one ffmpeg from start to end, in
/// segments worth a request each, and they fit those of a job started by a seek.
#[cfg(unix)]
#[tokio::test]
#[ignore = "needs TRUCKBED_SAMPLE_MEDIA (dev/truckbed check sets it)"]
async fn close_keyframes_are_played_by_one_job() {
    let dir = tempfile::tempdir().unwrap();
    let (m, runs) = counting_manager(dir.path()).await;
    let caps = ClientCapabilities::default();
    let path = sample("conversion/all-intra.mkv");
    let s = start(&m, &path, &caps, Request::default()).await;
    for (r, expected_runs) in [(s.top().clone(), 1), (s.renditions()[1].clone(), 2)] {
        let mut held = Vec::new();
        for i in 0..r.plan.len() {
            let segment = r.segment(i).await.unwrap();
            let init = r.init_segment().await.unwrap();
            assert_tracks_aligned(&init, &segment, r.plan.start_ms(i));
            held.push(frames(&init, &segment));
        }
        assert_eq!(held.iter().sum::<usize>(), 288, "{}: {held:?}", r.id);
        assert_eq!(runs(), expected_runs, "{}: {:?}", r.id, r.plan);
        assert_eq!(r.plan.len(), 6, "{}: {:?}", r.id, r.plan);
    }
    m.stop(&s.id).await;

    // From the end to the start, so a seek makes each segment: the same cuts.
    let s = start_at(&m, &path, &caps, Request::default(), 12_000).await;
    let r = s.top().clone();
    let segments = r.plan.len();
    for i in (0..segments).rev() {
        let segment = r.segment(i).await.unwrap();
        let init = r.init_segment().await.unwrap();
        let at = start_of(&init, &segment);
        // The first frame of the file is 21 ms after its start.
        assert!((at - r.plan.start_ms(i)).abs() <= 25, "segment {i} at {at}");
        assert_eq!(frames(&init, &segment), 48, "segment {i}");
    }
    m.stop_all().await;
}

/// Makes a file as cameras record them, every frame a keyframe.
fn camera_file(path: &Path, rate: &str, audio: &str, secs: u32) {
    let made = std::process::Command::new("ffmpeg")
        .args(["-v", "error", "-f", "lavfi", "-i"])
        .arg(format!("testsrc2=size=854x480:rate={rate}:duration={secs}"))
        .args(["-f", "lavfi", "-i"])
        .arg(format!("sine=sample_rate=48000:duration={secs}"))
        .args(["-c:v", "libx264", "-preset", "ultrafast", "-crf", "40"])
        .args(["-pix_fmt", "yuv420p", "-g", "1", "-c:a", audio])
        .arg(path)
        .status()
        .unwrap();
    assert!(made.success());
}

/// How many of the file's `keyframes` belong into segment `i`.
fn keyframes_in(r: &Rendition, keyframes: &[i64], i: usize) -> usize {
    let (starts, ends) = (r.plan.start_ms(i), r.plan.end_ms(i));
    keyframes
        .iter()
        .filter(|k| (starts..ends).contains(k))
        .count()
}

/// The first segment of each job on a camera file is as long as the others, also where the
/// video counts time in finer steps than the sound (MPEG-TS, MP4 at 59.94 frames a second).
#[tokio::test]
#[ignore = "needs TRUCKBED_SAMPLE_MEDIA (dev/truckbed check sets it)"]
async fn the_first_segment_of_a_camera_file_is_whole() {
    let dir = tempfile::tempdir().unwrap();
    let m = manager(&dir.path().join("transcodes")).await;
    let mut short = Vec::new();
    for (name, rate, audio) in [
        ("camera.mov", "60000/1001", "pcm_s16le"),
        ("camera.ts", "25", "ac3"),
    ] {
        let path = dir.path().join(name);
        camera_file(&path, rate, audio, 20);
        let (_, _, keyframes) = probe(&path).await;
        // The job a playback starts with, and one started by a seek.
        for from in [0, 5] {
            let caps = ClientCapabilities::default();
            let start_ms = from as i64 * 2_010;
            let s = start_at(&m, &path, &caps, Request::default(), start_ms).await;
            assert_eq!(s.decision().mode, PlayMode::Remux);
            assert_eq!(s.plan.index_at(start_ms), from);
            for i in from..from + 2 {
                let segment = s.segment(i).await.unwrap();
                let init = s.init_segment().await.unwrap();
                let held = video_pts(&init, &segment).len();
                let planned = keyframes_in(s.top(), &keyframes, i);
                if held != planned {
                    short.push(format!(
                        "{name}, job from {from}: segment {i} holds {held} of {planned} frames"
                    ));
                }
            }
            m.stop(&s.id).await;
        }
    }
    assert!(short.is_empty(), "{short:#?}");
}

/// Whichever job makes a segment of a camera file, copied or converted, it holds the frames
/// from its start to the next one's, so segments of different jobs join without a frame lost
/// or shown twice.
#[tokio::test]
#[ignore = "needs TRUCKBED_SAMPLE_MEDIA (dev/truckbed check sets it)"]
async fn close_keyframes_are_cut_alike_by_every_job() {
    let dir = tempfile::tempdir().unwrap();
    let m = manager(&dir.path().join("transcodes")).await;
    let mut wrong = Vec::new();
    // Sound that is copied and sound that is converted, in containers with their own clocks.
    for (name, rate, audio) in [
        ("film.mkv", "24000/1001", "aac"),
        ("camera.mov", "60000/1001", "pcm_s16le"),
        ("camera.mkv", "60000/1001", "aac"),
        ("camera.ts", "25", "ac3"),
    ] {
        let path = dir.path().join(name);
        camera_file(&path, rate, audio, 50);
        let (_, _, keyframes) = probe(&path).await;
        // By a job from the start, and by one whose first segment is the 20th.
        for from in [0, 19] {
            let caps = ClientCapabilities::default();
            let start_ms = from as i64 * 2_010;
            let s = start_at(&m, &path, &caps, Request::default(), start_ms).await;
            assert_eq!(s.decision().mode, PlayMode::Remux);
            assert_eq!(s.plan.index_at(start_ms), from);
            for r in [s.top().clone(), s.renditions()[1].clone()] {
                for i in from..from + 4 {
                    let segment = r.segment(i).await.unwrap();
                    let init = r.init_segment().await.unwrap();
                    let held = video_pts(&init, &segment).len();
                    let planned = keyframes_in(&r, &keyframes, i);
                    let (at, starts) = (start_of(&init, &segment), r.plan.start_ms(i));
                    // The first frame of a file can be some milliseconds after its start.
                    if held != planned || (at - starts).abs() >= 25 {
                        wrong.push(format!(
                            "{name}, {}, job from {from}: segment {i} holds {held} of {planned} \
                             frames, from {at} for {starts}",
                            r.id
                        ));
                    }
                }
            }
            m.stop(&s.id).await;
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// Two keyframes a frame apart where a job starts: each starts a segment, as listed.
#[cfg(unix)]
#[tokio::test]
#[ignore = "needs TRUCKBED_SAMPLE_MEDIA (dev/truckbed check sets it)"]
async fn a_pair_of_close_keyframes_starts_two_segments() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("pair.mkv");
    let made = std::process::Command::new("ffmpeg")
        .args(["-v", "error", "-f", "lavfi", "-i"])
        .arg("testsrc2=size=640x360:rate=25:duration=6")
        .args(["-c:v", "libx264", "-preset", "ultrafast"])
        .args(["-pix_fmt", "yuv420p", "-g", "999", "-sc_threshold", "0"])
        .args(["-force_key_frames", "0,0.04,2,4"])
        .arg(&path)
        .status()
        .unwrap();
    assert!(made.success());
    let (m, runs) = counting_manager(dir.path()).await;
    let caps = ClientCapabilities::default();
    let s = start(&m, &path, &caps, Request::default()).await;
    let r = s.top().clone();
    let mut held = Vec::new();
    for i in 0..r.plan.len() {
        let segment = r.segment(i).await.unwrap();
        held.push(frames(&r.init_segment().await.unwrap(), &segment));
    }
    assert_eq!((held, runs()), (vec![1, 49, 50, 50], 1));
    m.stop_all().await;
}

/// Two requests far apart in one quality at the same moment are both answered.
#[cfg(unix)]
#[tokio::test]
#[ignore = "needs TRUCKBED_SAMPLE_MEDIA (dev/truckbed check sets it)"]
async fn requests_far_apart_are_both_answered() {
    let dir = tempfile::tempdir().unwrap();
    let (m, runs) = counting_manager(dir.path()).await;
    let req = Request {
        force_transcode: true,
        ..Default::default()
    };
    let s = start(
        &m,
        &long_clip(dir.path()),
        &ClientCapabilities::default(),
        req,
    )
    .await;
    let r = s.top().clone();
    r.init_segment().await.unwrap();
    let last = r.plan.len() - 1;
    let before = runs();
    let began = std::time::Instant::now();
    let (a, b, c) = tokio::join!(r.segment(last), r.segment(1), r.segment(last / 2 + 1));
    let took = began.elapsed();
    let runs = runs() - before;
    assert!(
        a.is_ok() && b.is_ok() && c.is_ok(),
        "after {took:?}, {runs} runs: {a:?} {b:?} {c:?}"
    );
    m.stop_all().await;
}

/// The segments in a rendition's folder, by index.
fn segments_on_disk(dir: &Path) -> Vec<usize> {
    let mut found: Vec<usize> = std::fs::read_dir(dir)
        .unwrap()
        .filter_map(|e| {
            let name = e.unwrap().file_name().into_string().unwrap();
            name.strip_suffix(".m4s")?.parse().ok()
        })
        .collect();
    found.sort_unstable();
    found
}

/// Waits until nothing older than the kept range of `position` is left in `r`'s folder, and
/// returns what is there. Fails after `patience`.
async fn wait_for_old_segments_to_go(
    r: &Rendition,
    position: usize,
    patience: Duration,
) -> Vec<usize> {
    let from = r.plan.start_ms(position) - KEEP_BEHIND.as_millis() as i64;
    let deadline = std::time::Instant::now() + patience;
    loop {
        let left = segments_on_disk(r.dir());
        let old = left.iter().filter(|&&i| r.plan.end_ms(i) <= from).count();
        if old == 0 {
            return left;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "at segment {position} of {}, {old} segments before {from} ms are left: {left:?}",
            r.id
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

/// Plays segments `range` of `r` in order; after each, nothing older than the kept range is
/// left on disk.
async fn play(r: &Arc<Rendition>, init: &Path, range: std::ops::Range<usize>) {
    // The segments from `KEEP_BEHIND` before the position up to it, all 2 s long.
    let most_behind = KEEP_BEHIND.as_secs() as usize / 2 + 2;
    for i in range {
        let segment = r.segment(i).await.unwrap();
        assert_tracks_aligned(init, &segment, r.plan.start_ms(i));
        let left = wait_for_old_segments_to_go(r, i, Duration::from_secs(5)).await;
        assert!(left.contains(&i), "segment {i} itself stays: {left:?}");
        let behind = left.iter().filter(|&&l| l <= i).count();
        assert!(behind <= most_behind, "at segment {i}: {left:?}");
    }
}

/// Segment 0, deleted a while ago, is made again: in time, whole and at its old place.
async fn assert_start_is_made_again(r: &Arc<Rendition>, init: &Path) {
    assert!(!segments_on_disk(r.dir()).contains(&0), "0 is deleted");
    let zero = r
        .segment(0)
        .await
        .unwrap_or_else(|e| panic!("segment 0 of {} again: {e}", r.id));
    assert_tracks_aligned(init, &zero, 0);
    let first = first_video_pts(init, &zero);
    let offset = MEDIA_TIME_OFFSET_MS as f64 / 1000.0;
    assert!(
        (first - offset).abs() < 0.2,
        "its first frame is at {first} s"
    );
}

/// A playback keeps the segments near its position, whether encoded or copied, and makes a
/// deleted one again when it is asked for.
#[tokio::test]
#[ignore = "needs TRUCKBED_SAMPLE_MEDIA (dev/truckbed check sets it)"]
async fn old_segments_are_deleted_and_made_again() {
    let work = tempfile::tempdir().unwrap();
    let (file, streams, keyframes) = probe(&long_clip(work.path())).await;
    for (mode, force_transcode) in [(PlayMode::Transcode, true), (PlayMode::Remux, false)] {
        let req = Request {
            has_keyframes: true,
            force_transcode,
            ..Default::default()
        };
        let d = decision::decide(&file, &streams, &ClientCapabilities::default(), &req).unwrap();
        assert_eq!(d.mode, mode);
        // Idle qualities keep their encoder for longer than a request waits: housekeeping
        // can't be what gets a stuck request going again.
        let m = deleting_manager(&work.path().join("transcodes"), 2 * SEGMENT_WAIT).await;
        let s = m
            .create(spec(&file, &streams, keyframes.clone(), d))
            .await
            .unwrap();
        let r = s.top().clone();
        assert_eq!(r.plan.len(), 60, "{mode:?}");
        let init = r.init_segment().await.unwrap();

        play(&r, &init, 0..30).await;
        if mode == PlayMode::Transcode {
            // The encoder that wrote segment 0 is still running, far past it. (A copy is
            // through the whole clip before anything can pause it.)
            assert!(r.info().await.active, "the clip is too short to test this");
        }
        assert_start_is_made_again(&r, &init).await;

        play(&r, &init, 1..60).await;
        // At the last segment nothing is ahead: this is all a playback leaves behind.
        let left = wait_for_old_segments_to_go(&r, 59, Duration::from_secs(5)).await;
        assert_eq!(left, [57, 58, 59], "{mode:?}");
        assert_eq!(r.info().await.segments_ready, left.len(), "{mode:?}");
        assert_start_is_made_again(&r, &init).await;
        m.stop_all().await;
    }
}

/// After a quality switch nobody asks for the old quality, but its segments go too as the
/// playback moves on.
#[tokio::test]
#[ignore = "needs TRUCKBED_SAMPLE_MEDIA (dev/truckbed check sets it)"]
async fn a_quality_switched_away_from_is_deleted_as_well() {
    let work = tempfile::tempdir().unwrap();
    let (file, streams, keyframes) = probe(&long_clip(work.path())).await;
    let req = Request {
        has_keyframes: true,
        ..Default::default()
    };
    let d = decision::decide(&file, &streams, &ClientCapabilities::default(), &req).unwrap();
    assert_eq!(d.mode, PlayMode::Remux);
    let m = deleting_manager(&work.path().join("transcodes"), Duration::from_secs(1)).await;
    let s = m.create(spec(&file, &streams, keyframes, d)).await.unwrap();
    let (copied, encoded) = (s.top().clone(), s.renditions()[1].clone());
    play(&copied, &copied.init_segment().await.unwrap(), 0..3).await;
    assert!(!segments_on_disk(copied.dir()).is_empty());

    play(&encoded, &encoded.init_segment().await.unwrap(), 3..20).await;
    // The housekeeping runs every 5 s, for qualities idle for a second here.
    let left = wait_for_old_segments_to_go(&copied, 19, Duration::from_secs(20)).await;
    assert!(left.len() <= 6, "only what is near the position: {left:?}");
    m.stop_all().await;
}

/// On a full server a repackaged playback goes on in the lower quality it was playing, after
/// a pause that stopped the encoder and after the encoder was through with the file. Its slot
/// is free again soon after the player went back to the copied quality.
#[tokio::test]
#[ignore = "needs TRUCKBED_SAMPLE_MEDIA (dev/truckbed check sets it)"]
async fn a_lower_quality_keeps_its_slot_while_it_is_played() {
    let work = tempfile::tempdir().unwrap();
    let (file, streams, keyframes) = probe(&long_clip(work.path())).await;
    let config = TranscodeConfig {
        work_dir: work.path().join("transcodes"),
        segment_secs: 2,
        keep_behind: KEEP_BEHIND,
        throttle_ahead: THROTTLE_AHEAD,
        rendition_idle: Duration::from_secs(1),
        segment_wait: SEGMENT_WAIT,
        max_cpu_transcodes: 1,
        ..Default::default()
    };
    let m = TranscodeManager::start(config, software()).await.unwrap();
    let playback = async |force_transcode| {
        let req = Request {
            has_keyframes: true,
            force_transcode,
            ..Default::default()
        };
        let d = decision::decide(&file, &streams, &ClientCapabilities::default(), &req).unwrap();
        m.create(spec(&file, &streams, keyframes.clone(), d)).await
    };
    // Whether a second viewer can start a conversion; one that starts is ended again.
    let another_starts = async || match playback(true).await {
        Ok(other) => m.stop(&other.id).await,
        Err(truckbed_transcode::SessionError::Busy(1, _)) => false,
        Err(e) => panic!("{e}"),
    };
    let s = playback(false).await.unwrap();
    assert_eq!(s.decision().mode, PlayMode::Remux);
    let (copied, low) = (s.top().clone(), s.renditions()[1].clone());
    let init = low.init_segment().await.unwrap();
    let wait_for_its_encoder_to_go = async || {
        let deadline = std::time::Instant::now() + Duration::from_secs(20);
        while low.info().await.active {
            assert!(std::time::Instant::now() < deadline, "it still runs");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    };

    play(&low, &init, 0..5).await;
    wait_for_its_encoder_to_go().await;
    assert!(!another_starts().await, "the player is paused");
    play(&low, &init, 5..60).await;
    wait_for_its_encoder_to_go().await;
    assert!(!another_starts().await, "the encoder is through");
    assert_start_is_made_again(&low, &init).await;

    let deadline = std::time::Instant::now() + Duration::from_secs(20);
    for i in (1..60).cycle() {
        copied.segment(i).await.unwrap();
        if another_starts().await {
            break;
        }
        assert!(std::time::Instant::now() < deadline, "it keeps the slot");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    m.stop_all().await;
}

/// A session a paused player holds outlives the idle time without an encoder. When the player
/// goes on, one encoder makes the rest, on the same timeline, however its requests arrive.
#[cfg(unix)]
#[tokio::test]
#[ignore = "needs TRUCKBED_SAMPLE_MEDIA (dev/truckbed check sets it)"]
async fn a_paused_session_goes_on_with_one_encoder() {
    let dir = tempfile::tempdir().unwrap();
    let clip = long_clip(dir.path());
    let (ffmpeg_path, runs) = counting_ffmpeg(dir.path());
    let config = TranscodeConfig {
        ffmpeg_path,
        work_dir: dir.path().join("transcodes"),
        segment_secs: 2,
        throttle_ahead: THROTTLE_AHEAD,
        segment_wait: SEGMENT_WAIT,
        rendition_idle: Duration::from_secs(1),
        idle_timeout: Duration::from_secs(2),
        abr_renditions: 1,
        ..Default::default()
    };
    let m = TranscodeManager::start(config, software()).await.unwrap();
    let caps = ClientCapabilities::default();
    let request = || Request {
        force_transcode: true,
        ..Default::default()
    };
    let paused = start(&m, &clip, &caps, request()).await;
    paused.hold(Duration::from_secs(600));
    let r = paused.top().clone();
    let init = r.init_segment().await.unwrap();
    for i in 0..3 {
        r.segment(i).await.unwrap();
    }

    // Housekeeping ends the session nobody holds, so it has looked at the paused one too.
    let gone = start(&m, &clip, &caps, request()).await;
    let deadline = std::time::Instant::now() + Duration::from_secs(30);
    while m.get(&gone.id).is_some() || r.info().await.active {
        assert!(
            std::time::Instant::now() < deadline,
            "the session nobody holds, or the paused one's encoder, is still there"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(m.get(&paused.id).is_some());

    let before = runs();
    for i in 3..20 {
        let (one, two) = tokio::join!(r.segment(i), r.segment(i));
        let segment = one.unwrap();
        assert_eq!(segment, two.unwrap());
        assert_tracks_aligned(&init, &segment, r.plan.start_ms(i));
        assert_eq!(frames(&init, &segment), 50, "segment {i}");
        paused.hold(Duration::from_secs(600));
    }
    assert_eq!(runs() - before, 1);
    m.stop_all().await;
}
