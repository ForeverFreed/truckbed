//! Setup and the signed-in account's own credentials: first-run setup, changing the
//! password.

mod common;

use axum::http::StatusCode;
use common::{ADMIN_PASSWORD, Harness, SETUP_TOKEN};
use serde_json::json;

#[tokio::test]
async fn setups_at_once_create_one_admin() {
    let h = Harness::new().await;
    let setup = |name: &'static str| {
        h.post(
            "/api/v1/setup",
            None,
            json!({"setupToken": SETUP_TOKEN, "username": name, "password": ADMIN_PASSWORD}),
        )
    };
    let (a, b) = tokio::join!(setup("first"), setup("second"));
    let mut statuses = [a.status, b.status];
    statuses.sort();
    assert_eq!(
        statuses,
        [StatusCode::CREATED, StatusCode::CONFLICT],
        "{} / {}",
        a.text(),
        b.text()
    );
    assert_eq!(truckbed_db::users::count(&h.state.db).await.unwrap(), 1);
}

#[tokio::test]
async fn wrong_current_passwords_are_throttled() {
    let h = Harness::new().await;
    let admin = h.admin().await;
    let change = |current: &'static str| {
        h.put(
            "/api/v1/auth/password",
            Some(&admin),
            json!({"currentPassword": current, "newPassword": "a brand new password"}),
        )
    };
    for _ in 0..5 {
        let r = change("not my password").await;
        assert_eq!(r.status, StatusCode::FORBIDDEN, "{}", r.text());
    }
    let r = change("not my password").await;
    assert_eq!(r.status, StatusCode::TOO_MANY_REQUESTS, "{}", r.text());
    let r = change(ADMIN_PASSWORD).await;
    assert_eq!(
        r.status,
        StatusCode::TOO_MANY_REQUESTS,
        "even the right password waits once the limit is reached: {}",
        r.text()
    );
    assert!(r.headers.contains_key("retry-after"));
}
