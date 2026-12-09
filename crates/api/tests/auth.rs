//! The signed-in account's own credentials: changing the password.

mod common;

use axum::http::StatusCode;
use common::{ADMIN_PASSWORD, Harness};
use serde_json::json;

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
