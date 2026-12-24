//! Direct play: the file itself (`GET /items/{id}/stream`) is served to its live playback and
//! to nothing else, so the limits a playback starts under can't be left out.

use crate::common::{Harness, direct, movie, start, user};
use axum::http::StatusCode;
use serde_json::json;
use truckbed_api::playbacks::{NewPlayback, Playbacks};
use truckbed_core::model::PlayMode;
use truckbed_db::sqlx;

/// What [`film_on_disk`] writes.
pub const CONTENT: &[u8] = b"0123456789abcdef";

/// A movie that plays as it is, with a real file behind it. Returns its id and its file's.
pub async fn film_on_disk(h: &Harness, title: &str) -> (i64, i64) {
    let (_, item) = movie(h, title).await;
    let path = h.media.path().join(format!("{title}.mp4"));
    tokio::fs::write(&path, CONTENT).await.unwrap();
    let file = sqlx::query_scalar("UPDATE media_files SET path = ? WHERE item_id = ? RETURNING id")
        .bind(path.to_str().unwrap())
        .bind(item)
        .fetch_one(h.state.db.pool())
        .await
        .unwrap();
    (item, file)
}

#[tokio::test]
async fn the_file_needs_a_playback_session() {
    let h = Harness::new().await;
    let admin = h.admin().await;
    let (film, file) = film_on_disk(&h, "Film").await;
    for query in ["".to_owned(), format!("?fileId={file}")] {
        let r = h
            .get(&format!("/api/v1/items/{film}/stream{query}"), Some(&admin))
            .await;
        let body = r.json_at(StatusCode::BAD_REQUEST);
        assert_eq!(body["code"], "bad_request", "{body}");
        assert!(
            body["message"].as_str().unwrap().contains("session"),
            "{body}"
        );
    }

    // The URL a playback is given works for as long as the playback lives.
    let info = h
        .post(
            &format!("/api/v1/items/{film}/playback"),
            Some(&admin),
            direct(),
        )
        .await
        .json_ok();
    let url = info["url"].as_str().unwrap();
    let r = h.get(url, Some(&admin)).await;
    assert_eq!((r.status, &r.body[..]), (StatusCode::OK, CONTENT));
    let session = info["sessionId"].as_str().unwrap();
    h.delete(&format!("/api/v1/playback/{session}"), Some(&admin))
        .await;
    assert_eq!(h.get(url, Some(&admin)).await.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn only_the_playbacks_own_file_is_served() {
    let h = Harness::new().await;
    let admin = h.admin().await;
    let (film, file) = film_on_disk(&h, "Film").await;
    let (other, other_file) = film_on_disk(&h, "Other").await;
    let session = start(&h, &admin, film, None).await;
    let stream = |item: i64, query: String| format!("/api/v1/items/{item}/stream?{query}");

    // Without `fileId` it is the playback's file.
    let r = h
        .get(&stream(film, format!("session={session}")), Some(&admin))
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());

    let (_, viewer) = user(&h, &admin, "viewer", json!({"allLibraries": true})).await;
    for (what, url, token) in [
        (
            "an unknown session",
            stream(film, format!("fileId={file}&session=nope")),
            &admin,
        ),
        (
            "another title",
            stream(other, format!("fileId={other_file}&session={session}")),
            &admin,
        ),
        (
            "another file",
            stream(film, format!("fileId={other_file}&session={session}")),
            &admin,
        ),
        (
            "someone else's session",
            stream(film, format!("fileId={file}&session={session}")),
            &viewer,
        ),
    ] {
        let r = h.get(&url, Some(token)).await;
        assert_eq!(r.status, StatusCode::NOT_FOUND, "{what}: {}", r.text());
    }
}

/// A playback that is converted, to fit the remote bitrate limit for one, doesn't open the
/// original file.
#[tokio::test]
async fn a_converted_playback_does_not_open_the_original() {
    let h = Harness::new().await;
    let admin = h.admin().await;
    let (film, file) = film_on_disk(&h, "Film").await;
    let me = h.get("/api/v1/auth/me", Some(&admin)).await.json_ok()["id"]
        .as_i64()
        .unwrap();
    for (mode, expected) in [
        (PlayMode::Transcode, StatusCode::NOT_FOUND),
        (PlayMode::Remux, StatusCode::NOT_FOUND),
        (PlayMode::Direct, StatusCode::OK),
    ] {
        let session = Playbacks::new_id();
        h.state.playbacks.start(
            NewPlayback {
                id: session.clone(),
                user_id: me,
                item_id: film,
                file_id: file,
                mode,
                device: String::new(),
                client: String::new(),
                address: None,
                remote: true,
                position_ms: None,
                bitrate: None,
            },
            None,
        );
        let r = h
            .get(
                &format!("/api/v1/items/{film}/stream?fileId={file}&session={session}"),
                Some(&admin),
            )
            .await;
        assert_eq!(r.status, expected, "{mode:?}: {}", r.text());
    }
}
