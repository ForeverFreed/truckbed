//! Who changes an account's email address and password, by which route, and what ends when
//! they change: your own are changed in your profile, which asks for your password.

use axum::http::StatusCode;
use serde_json::{Value, json};

use crate::accounts::harness;
use crate::common::{ADMIN_PASSWORD, Harness, PASSWORD, Resp, role, user};

/// The account behind `token`, as it sees itself.
async fn me(h: &Harness, token: &str) -> Value {
    h.get("/api/v1/auth/me", Some(token)).await.json_ok()
}

#[track_caller]
fn no_content(r: &Resp) {
    assert_eq!(r.status, StatusCode::NO_CONTENT, "{}", r.text());
}

/// Managing users doesn't get anyone past the password their profile asks for: an open
/// session is not enough to take over the account it belongs to.
#[tokio::test]
async fn managing_users_doesnt_change_your_own_address_or_password() {
    let h = harness().await;
    let admin = h.admin().await;
    let helpers = json!({"name": "Helpers", "permissions": ["manage_users"]});
    let helpers = role(&h, &admin, helpers).await;
    let extra = json!({"roleId": helpers, "email": "helper@example.com"});
    let (_, helper) = user(&h, &admin, "helper", extra).await;

    for (name, token, password) in [
        ("admin", &admin, ADMIN_PASSWORD),
        ("helper", &helper, PASSWORD),
    ] {
        let before = me(&h, token).await;
        let uri = format!("/api/v1/users/{}", before["id"]);
        for change in [
            json!({"email": "eve@example.com"}),
            json!({"email": ""}),
            json!({"password": "another password 1"}),
        ] {
            // With something that is allowed: the refusal is for the whole request.
            let mut body = change.clone();
            body["displayName"] = json!("Eve");
            let r = h.patch(&uri, Some(token), body).await;
            let what = format!("{name}: {change}");
            assert_eq!(r.status, StatusCode::FORBIDDEN, "{what}: {}", r.text());
            assert_eq!(r.json()["code"], "forbidden", "{what}");
            assert_eq!(me(&h, token).await, before, "{what}");
        }
        assert_eq!(h.login(name, password).await.status, StatusCode::OK);
        // The rest of the account is theirs to change here.
        let r = h.patch(&uri, Some(token), json!({"displayName": "Sam"}));
        assert_eq!(r.await.json_ok()["displayName"], "Sam", "{name}");
    }

    // Someone else who manages users changes both: it's about whose account it is.
    let uri = format!("/api/v1/users/{}", me(&h, &helper).await["id"]);
    let body = json!({"email": "new@example.com", "password": "another password 1"});
    let changed = h.patch(&uri, Some(&admin), body).await.json_ok();
    assert_eq!(changed["email"], "new@example.com");
    let signed_in = h.login("helper", "another password 1").await;
    assert_eq!(signed_in.status, StatusCode::OK, "{}", signed_in.text());

    // And in the profile it takes the password.
    let own = json!({"currentPassword": ADMIN_PASSWORD, "email": "admin@example.com"});
    let r = h.patch("/api/v1/me", Some(&admin), own).await;
    assert_eq!(r.json_ok()["email"], "admin@example.com");
    let own = json!({"currentPassword": ADMIN_PASSWORD, "newPassword": "another password 2"});
    no_content(&h.put("/api/v1/auth/password", Some(&admin), own).await);
}
