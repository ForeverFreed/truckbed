//! Stream tokens: a native player's `?st=` reaches its playback's own URLs without a
//! sign-in session.

mod common;

use axum::http::StatusCode;
use common::{Harness, direct, movie};
use truckbed_db::sqlx;

#[tokio::test]
async fn a_stream_token_plays_the_file_without_a_session() {
    let h = Harness::new().await;
    let admin = h.admin().await;
    let (_, item) = movie(&h, "Film").await;
    let path = h.media.path().join("Film.mp4");
    tokio::fs::write(&path, b"not really a movie")
        .await
        .unwrap();
    sqlx::query("UPDATE media_files SET path = ? WHERE item_id = ?")
        .bind(path.to_str().unwrap())
        .bind(item)
        .execute(h.state.db.pool())
        .await
        .unwrap();
    let mut body = direct();
    body["streamToken"] = true.into();
    let info = h
        .post(
            &format!("/api/v1/items/{item}/playback"),
            Some(&admin),
            body,
        )
        .await
        .json_ok();
    let token = info["streamToken"].as_str().unwrap();
    let url = info["url"].as_str().unwrap();

    let file = h.get(&format!("{url}&st={token}"), None).await;
    assert_eq!(file.status, StatusCode::OK, "{}", file.text());
    assert_eq!(file.body, b"not really a movie");

    // The token is no sign-in: other routes refuse it.
    let me = h.get(&format!("/api/v1/auth/me?st={token}"), None).await;
    assert_eq!(me.status, StatusCode::FORBIDDEN, "{}", me.text());
}
