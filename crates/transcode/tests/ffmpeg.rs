//! Runs real ffmpeg against `dev/mf gen-media` output. Skipped unless `NITRATE_SAMPLE_MEDIA`
//! points at it (`dev/mf check` sets it).

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use nitrate_core::model::StreamKind;
use nitrate_db::items::{MediaFile, MediaStream};
use nitrate_library::Prober;
use nitrate_transcode::decision::{self, ClientCapabilities, PlayMode, Request};
use nitrate_transcode::mp4;
use nitrate_transcode::{SessionSpec, Software, TranscodeConfig, TranscodeManager};

fn sample(rel: &str) -> Option<PathBuf> {
    let root = std::env::var("NITRATE_SAMPLE_MEDIA").ok()?;
    Some(Path::new(&root).join(rel))
}

async fn probe(path: &Path) -> (MediaFile, Vec<MediaStream>, Vec<i64>) {
    let prober = Prober::new("ffprobe");
    let probe = prober.probe(path).await.unwrap();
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

fn manager(dir: &Path) -> TranscodeManager {
    TranscodeManager::start(
        TranscodeConfig {
            work_dir: dir.to_path_buf(),
            segment_wait: Duration::from_secs(60),
            ..Default::default()
        },
        Arc::new(Software {
            preset: "ultrafast".into(),
        }),
    )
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
    SessionSpec {
        user_id: 1,
        item_id: 1,
        file_id: 1,
        input: PathBuf::from(&file.path),
        decision: d,
        start_ms: 0,
        duration_ms: file.duration_ms.unwrap(),
        keyframes_ms: Some(keyframes),
        source_width: video.width.unwrap() as u32,
        source_height: video.height.unwrap() as u32,
        frame_rate: video.frame_rate,
        source_bitrate: file.bitrate.map(|b| b as u64),
    }
}

/// Start time (ms) of a served segment, read back from the file.
fn start_of(init: &Path, segment: &Path) -> i64 {
    let tracks = mp4::parse_init(&std::fs::read(init).unwrap());
    mp4::segment_start_ms(&tracks, &std::fs::read(segment).unwrap()).unwrap()
}

#[tokio::test]
async fn transcode_seek_and_restart() {
    let Some(path) = sample("movies/Test Pattern One (2024)/Test Pattern One (2024).mkv") else {
        eprintln!("NITRATE_SAMPLE_MEDIA not set; skipping");
        return;
    };
    let (file, streams, keyframes) = probe(&path).await;
    let caps = ClientCapabilities {
        max_height: Some(480),
        ..Default::default()
    };
    let d = decision::decide(&file, &streams, &caps, &Request::default()).unwrap();
    assert_eq!(d.mode, PlayMode::Transcode);

    let work = tempfile::tempdir().unwrap();
    let m = manager(work.path());
    let s = m.create(spec(&file, &streams, keyframes, d)).await.unwrap();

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

    let info = m.list().await;
    assert_eq!(info.len(), 1);
    assert_eq!(info[0].encoder, "software");
    assert!(info[0].segments_ready >= 4);

    let dir = s.dir().parent().unwrap().to_path_buf();
    assert!(m.stop(&s.id).await);
    assert!(!dir.exists(), "session folder removed");
}

#[tokio::test]
async fn remux_files_segments_by_keyframe() {
    let Some(path) = sample("movies/Test Pattern One (2024)/Test Pattern One (2024).mkv") else {
        eprintln!("NITRATE_SAMPLE_MEDIA not set; skipping");
        return;
    };
    let (file, streams, keyframes) = probe(&path).await;
    let req = Request {
        has_keyframes: true,
        ..Default::default()
    };
    let d = decision::decide(&file, &streams, &ClientCapabilities::default(), &req).unwrap();
    assert_eq!(d.mode, PlayMode::Remux);

    let work = tempfile::tempdir().unwrap();
    let m = manager(work.path());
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
    for i in 1..3 {
        let p = s.segment(i).await.unwrap();
        assert!(
            (start_of(&init, &p) - s.plan.start_ms(i)).abs() < 200,
            "segment {i}"
        );
    }
    m.stop_all().await;
}
