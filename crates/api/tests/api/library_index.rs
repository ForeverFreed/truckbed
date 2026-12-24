//! What Activity says about the library index when it can't go on.

use std::time::Duration;

use serde_json::{Value, json};
use truckbed_core::model::LibraryKind;
use truckbed_db::libraries;

use crate::common::{Harness, wait_for};

/// The index as Activity shows it, once it says `stopped`.
async fn stopped(h: &Harness, admin: &str, reason: Value) -> Value {
    wait_for("the index to stop", Duration::from_secs(10), async || {
        let activity = h.get("/api/v1/libraries/activity", Some(admin)).await;
        let index = activity.json_ok()["index"].clone();
        if index["stopped"] == reason {
            Ok(index)
        } else {
            Err(index.to_string())
        }
    })
    .await
}

/// Files wait, but nothing reads them until the next scan: Activity gives the reason.
#[tokio::test]
async fn activity_says_why_the_index_stopped() {
    let h = Harness::builder()
        .ffprobe("/nonexistent/ffprobe")
        .build()
        .await;
    let admin = h.admin().await;
    std::fs::write(h.media.path().join("Alien (1979).mkv"), b"x").unwrap();
    let folder = h.media.path().to_string_lossy().into_owned();
    let lib = libraries::create(&h.state.db, "Films", LibraryKind::Movies, &[folder])
        .await
        .unwrap();
    let index = h
        .get("/api/v1/libraries/activity", Some(&admin))
        .await
        .json_ok()["index"]
        .clone();
    assert_eq!(
        (&index["state"], &index["stopped"]),
        (&json!("done"), &Value::Null)
    );

    h.state.library.scan(lib, false).await.unwrap();
    let index = stopped(&h, &admin, json!("ffprobeMissing")).await;
    assert_eq!(index["phase"], Value::Null);
    assert_eq!(
        (&index["files"], &index["analyzed"]),
        (&json!(1), &json!(0))
    );

    // Paused, that is what it is.
    let paused = h
        .post("/api/v1/libraries/index/pause", Some(&admin), json!({}))
        .await
        .json_ok();
    assert_eq!(paused["index"]["state"], "paused");
    assert_eq!(paused["index"]["stopped"], Value::Null);
}

/// The same when ffprobe runs, but the files can't be read for now.
#[cfg(unix)]
#[tokio::test]
async fn activity_says_that_files_cannot_be_read_for_now() {
    // `kill` with this shell's own process id stands in for an ffprobe that is stopped.
    let bin = tempfile::tempdir().unwrap();
    let ffprobe = bin.path().join("ffprobe");
    let written = std::process::Command::new("sh")
        .args([
            "-c",
            "printf '#!/bin/sh\nkill -9 $$\n' > \"$0\" && chmod 755 \"$0\"",
        ])
        .arg(&ffprobe)
        .status()
        .unwrap();
    assert!(written.success());
    let h = Harness::builder()
        .ffprobe(ffprobe.to_str().unwrap())
        .build()
        .await;
    let admin = h.admin().await;
    std::fs::write(h.media.path().join("Alien (1979).mkv"), b"x").unwrap();
    let folder = h.media.path().to_string_lossy().into_owned();
    let lib = libraries::create(&h.state.db, "Films", LibraryKind::Movies, &[folder])
        .await
        .unwrap();
    h.state.library.scan(lib, false).await.unwrap();
    let index = stopped(&h, &admin, json!("filesUnreadable")).await;
    assert_eq!(index["phase"], Value::Null);
}
