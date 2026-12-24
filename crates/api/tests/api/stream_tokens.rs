//! Stream tokens: a native player's `?st=` reaches its playback's own URLs without a
//! sign-in session.

use crate::common::{Harness, direct};
use crate::direct_play::{CONTENT, film_on_disk};
use axum::http::StatusCode;

#[tokio::test]
async fn a_stream_token_plays_the_file_without_a_session() {
    let h = Harness::new().await;
    let admin = h.admin().await;
    let (item, _) = film_on_disk(&h, "Film").await;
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
    assert_eq!(file.body, CONTENT);

    // The token is no sign-in: other routes refuse it.
    let me = h.get(&format!("/api/v1/auth/me?st={token}"), None).await;
    assert_eq!(me.status, StatusCode::FORBIDDEN, "{}", me.text());
}
