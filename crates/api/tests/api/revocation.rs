//! What a stream token stops doing once its account may not sign in. A token is no sign-in
//! session, so ending an account's sessions leaves it alone: each request made with one has
//! to look at the account again.

use axum::http::StatusCode;
use serde_json::{Value, json};
use truckbed_db::users::{self, UserUpdate};

use crate::common::{Harness, direct, user};
use crate::direct_play::{CONTENT, film_on_disk};

/// A viewer playing a film as it is with a stream token. Returns the viewer's id and the file
/// URL that carries the token, checked to serve the file.
async fn token_url(h: &Harness, admin: &str) -> (i64, String) {
    let (item, _) = film_on_disk(h, "Film").await;
    let (viewer, session) = user(h, admin, "viewer", json!({"allLibraries": true})).await;
    let mut body = direct();
    body["streamToken"] = true.into();
    let info = h
        .post(
            &format!("/api/v1/items/{item}/playback"),
            Some(&session),
            body,
        )
        .await
        .json_ok();
    let text = |v: &Value| v.as_str().unwrap().to_owned();
    let url = format!("{}&st={}", text(&info["url"]), text(&info["streamToken"]));
    serves_the_file(h, &url, "before anything changes").await;
    (viewer, url)
}

async fn serves_the_file(h: &Harness, url: &str, when: &str) {
    let file = h.get(url, None).await;
    assert_eq!(file.status, StatusCode::OK, "{when}: {}", file.text());
    assert_eq!(file.body, CONTENT, "{when}");
}

async fn is_unauthorized(h: &Harness, url: &str, when: &str) {
    let r = h.get(url, None).await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED, "{when}: {}", r.text());
    assert_eq!(r.json()["code"], "unauthorized", "{when}");
}

#[tokio::test]
async fn a_stream_token_stops_with_a_disabled_and_with_a_deleted_account() {
    let h = Harness::new().await;
    let admin = h.admin().await;
    let (viewer, url) = token_url(&h, &admin).await;
    let account = format!("/api/v1/users/{viewer}");

    let set_disabled = async |disabled: bool| {
        h.patch(&account, Some(&admin), json!({"disabled": disabled}))
            .await
            .json_ok();
    };
    set_disabled(true).await;
    is_unauthorized(&h, &url, "the account is disabled").await;
    // The playback and its token are still there: the refusal above was the account's.
    set_disabled(false).await;
    serves_the_file(&h, &url, "the account is enabled again").await;

    let deleted = h.delete(&account, Some(&admin)).await;
    assert_eq!(deleted.status, StatusCode::NO_CONTENT, "{}", deleted.text());
    is_unauthorized(&h, &url, "the account is deleted").await;
}

#[tokio::test]
async fn a_stream_token_needs_an_account_that_has_confirmed_its_email() {
    let h = Harness::new().await;
    let admin = h.admin().await;
    let (viewer, url) = token_url(&h, &admin).await;

    // Only signing up leaves an account waiting, and such an account can't start a playback:
    // the database is where an account with a token gets into this state.
    let set_waiting = async |waiting: bool| {
        let update = UserUpdate {
            awaiting_email: Some(waiting),
            ..UserUpdate::default()
        };
        assert!(users::update(&h.state.db, viewer, &update).await.unwrap());
    };
    set_waiting(true).await;
    is_unauthorized(&h, &url, "the account waits for its email").await;
    set_waiting(false).await;
    serves_the_file(&h, &url, "the address is confirmed").await;
}
