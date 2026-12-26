//! Who changes an account's email address and password, by which route, and what ends when
//! they change: your own are changed in your profile, which asks for your password.

use std::fmt::Write as _;

use axum::http::{Method, StatusCode};
use serde_json::{Value, json};
use truckbed_core::model::Permissions;
use truckbed_db::sqlx::sqlite::SqliteConnection;
use truckbed_db::{accounts, now_ms, sqlx, users};

use crate::accounts::{harness, link_token};
use crate::common::{ADMIN_PASSWORD, Harness, PASSWORD, Resp, role, user};
use crate::turns::after_turns;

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

/// Another account has the username or the address: the code says which, on every route that
/// sets one, so a form can say it at the field.
#[tokio::test]
async fn a_taken_username_or_address_has_a_code_of_its_own() {
    let h = harness().await;
    let admin = h.admin().await;
    h.set_policy(|p| p.open_signup = true);
    user(&h, &admin, "ann", json!({"email": "ann@example.com"})).await;
    let (sam, token) = user(&h, &admin, "sam", json!({})).await;
    let invite = h.post("/api/v1/invites", Some(&admin), json!({})).await;
    let invite = invite.json_at(StatusCode::CREATED)["token"].clone();
    let account =
        |name: &str, email: &str| json!({"username": name, "password": PASSWORD, "email": email});
    let invited = |name: &str, email: &str| {
        let mut body = account(name, email);
        body["inviteToken"] = invite.clone();
        body
    };

    const USERNAME: &str = "username_taken";
    const EMAIL: &str = "email_taken";
    let accounts = "/api/v1/users";
    let sign_up = "/api/v1/auth/signup";
    let sams = format!("{accounts}/{sam}");
    let own = json!({"currentPassword": PASSWORD, "email": "ann@example.com"});
    let mut failures = String::new();
    for (method, uri, who, body, code) in [
        (
            Method::POST,
            accounts,
            Some(&admin),
            account("ANN", "new@example.com"),
            USERNAME,
        ),
        (
            Method::POST,
            accounts,
            Some(&admin),
            account("new", "ANN@example.com"),
            EMAIL,
        ),
        // A username with the other word in it.
        (
            Method::POST,
            accounts,
            Some(&admin),
            account("email", "ann@example.com"),
            EMAIL,
        ),
        (
            Method::PATCH,
            &sams,
            Some(&admin),
            json!({"email": "ann@example.com"}),
            EMAIL,
        ),
        (Method::PATCH, "/api/v1/me", Some(&token), own, EMAIL),
        (
            Method::POST,
            sign_up,
            None,
            account("ann", "new@example.com"),
            USERNAME,
        ),
        (
            Method::POST,
            sign_up,
            None,
            account("new", "ann@example.com"),
            EMAIL,
        ),
        (
            Method::POST,
            sign_up,
            None,
            invited("ann", "new@example.com"),
            USERNAME,
        ),
        (
            Method::POST,
            sign_up,
            None,
            invited("new", "ann@example.com"),
            EMAIL,
        ),
    ] {
        let who = who.map(String::as_str);
        let r = h
            .send(method.clone(), uri, who, Some(body.clone()), &[])
            .await;
        let what = format!("{method} {uri} {body}");
        assert_eq!(r.status, StatusCode::CONFLICT, "{what}: {}", r.text());
        if r.json()["code"] != code {
            writeln!(failures, "{what}: {}, not {code}", r.text()).unwrap();
        }
    }
    assert!(failures.is_empty(), "\n{failures}");
}

/// Emails the account a reset link and returns the link's token.
async fn reset_link(h: &Harness, admin: &str, id: i64) -> String {
    h.take_mail();
    let uri = format!("/api/v1/users/{id}/password-reset");
    let r = h.post(&uri, Some(admin), json!({})).await;
    assert_eq!(r.status, StatusCode::ACCEPTED, "{}", r.text());
    link_token(&h.take_mail()[0])
}

/// Follows a reset link.
async fn confirm(h: &Harness, token: &str) -> Resp {
    let body = json!({"token": token, "newPassword": "set with the link"});
    h.post("/api/v1/auth/password-reset/confirm", None, body)
        .await
}

/// Whoever changes an account's password or address, and by whichever route: the reset links
/// that are out end with it. Any other change leaves them, and so does one that is refused.
#[tokio::test]
async fn a_new_password_or_address_ends_the_reset_links_that_are_out() {
    let h = harness().await;
    let admin = h.admin().await;
    let (other, _) = user(&h, &admin, "other", json!({"email": "other@example.com"})).await;
    let others = reset_link(&h, &admin, other).await;

    const PROFILE: &str = "/api/v1/me";
    const OWN_PASSWORD: &str = "/api/v1/auth/password";
    const ACCOUNT: &str = "/api/v1/users/{id}";
    let own_password = json!({"currentPassword": PASSWORD, "newPassword": "a newer password"});
    let own = |email: &str| json!({"currentPassword": PASSWORD, "email": email});
    let mut failures = String::new();
    for (n, (uri, body, status, ends)) in [
        (OWN_PASSWORD, own_password, 204, true),
        (PROFILE, own("new0@example.com"), 200, true),
        (PROFILE, own(""), 200, true),
        (ACCOUNT, json!({"password": "a newer password"}), 200, true),
        (ACCOUNT, json!({"email": "new1@example.com"}), 200, true),
        (ACCOUNT, json!({"email": ""}), 200, true),
        // The address stays the one the link went to.
        (PROFILE, own("SAM6@example.com"), 200, false),
        (ACCOUNT, json!({"email": "SAM7@example.com"}), 200, false),
        (ACCOUNT, json!({"displayName": "Sam"}), 200, false),
        // Taken: nothing changes.
        (PROFILE, own("other@example.com"), 409, false),
        (ACCOUNT, json!({"email": "other@example.com"}), 409, false),
    ]
    .into_iter()
    .enumerate()
    {
        let address = json!({"email": format!("sam{n}@example.com")});
        let (sam, token) = user(&h, &admin, &format!("sam{n}"), address).await;
        let link = reset_link(&h, &admin, sam).await;
        let (method, who) = match uri {
            OWN_PASSWORD => (Method::PUT, &token),
            PROFILE => (Method::PATCH, &token),
            _ => (Method::PATCH, &admin),
        };
        let uri = uri.replace("{id}", &sam.to_string());
        let what = format!("{method} {uri} {body}");
        let r = h.send(method, &uri, Some(who), Some(body), &[]).await;
        assert_eq!(r.status.as_u16(), status, "{what}: {}", r.text());
        let used = confirm(&h, &link).await;
        let right = if ends {
            used.status == StatusCode::NOT_FOUND && used.json()["code"] == "link_invalid"
        } else {
            used.status == StatusCode::NO_CONTENT
        };
        if !right {
            writeln!(failures, "{what}: the link answers {}", used.status).unwrap();
        }
    }
    assert!(failures.is_empty(), "\n{failures}");
    no_content(&confirm(&h, &others).await);
}

/// The account a test changes behind a request's back, with a reset link of its own.
struct Sam {
    id: i64,
    hash: String,
}

impl Sam {
    const LINK: &str = "a reset link";

    async fn new(h: &Harness, admin: &str) -> Self {
        let (id, _) = user(h, admin, "sam", json!({"email": "sam@example.com"})).await;
        let hash = users::password_hash(&h.state.db, id)
            .await
            .unwrap()
            .unwrap();
        Self { id, hash }
    }

    /// As it was made, with no link out.
    async fn restore(&self, h: &Harness) {
        for sql in [
            "UPDATE users SET email = 'sam@example.com', email_verified = 1 WHERE id = ?",
            "DELETE FROM email_tokens WHERE user_id = ?",
        ] {
            let query = sqlx::query(sql).bind(self.id);
            query.execute(h.state.db.pool()).await.unwrap();
        }
        let update = users::UserUpdate {
            password_hash: Some(self.hash.clone()),
            ..Default::default()
        };
        assert!(users::update(&h.state.db, self.id, &update).await.unwrap());
    }

    /// Puts [`Self::LINK`] in the account's mailbox.
    async fn send_link(&self, h: &Harness, purpose: accounts::EmailPurpose) {
        let link = accounts::NewEmailToken {
            user_id: self.id,
            purpose,
            token_hash: &truckbed_auth::hash_token(Self::LINK),
            email: "sam@example.com",
            expires_at: now_ms() + 60_000,
        };
        let cap = Permissions::ALL;
        let sent = accounts::claim_email_token(&h.state.db, &link, 0, cap).await;
        assert!(sent.unwrap().is_some());
    }

    /// What a new password or address does to the account, on a connection of its own:
    /// `change` is what it sets. Returns the password there was.
    async fn change(&self, connection: &mut SqliteConnection, change: &'static str) -> String {
        let hash = sqlx::query_scalar("SELECT password_hash FROM users WHERE id = ?")
            .bind(self.id)
            .fetch_one(&mut *connection)
            .await
            .unwrap();
        for sql in [
            change,
            "DELETE FROM email_tokens WHERE user_id = ? AND purpose = 'reset_password'",
        ] {
            let query = sqlx::query(sql).bind(self.id);
            query.execute(&mut *connection).await.unwrap();
        }
        hash
    }

    /// The password hash, and whether the address is confirmed.
    async fn stored(&self, h: &Harness) -> (String, bool) {
        sqlx::query_as("SELECT password_hash, email_verified FROM users WHERE id = ?")
            .bind(self.id)
            .fetch_one(h.state.db.pool())
            .await
            .unwrap()
    }
}

const NEW_ADDRESS: &str =
    "UPDATE users SET email = 'new@example.com', email_verified = 0 WHERE id = ?";
const NEW_PASSWORD: &str = "UPDATE users SET password_hash = 'newer' WHERE id = ?";

/// A reset that is on its way when the password or the address changes: it is through before
/// the change, or it is refused. It never undoes the change or confirms the new address.
#[tokio::test]
async fn a_reset_on_its_way_ends_with_a_new_password_or_address() {
    let h = harness().await;
    let admin = h.admin().await;
    let sam = Sam::new(&h, &admin).await;
    for change in [NEW_PASSWORD, NEW_ADDRESS] {
        for turns in 0.. {
            sam.restore(&h).await;
            sam.send_link(&h, accounts::EmailPurpose::ResetPassword)
                .await;
            let mut found = None;
            let meanwhile = async |connection: &mut SqliteConnection| {
                found = Some(sam.change(connection, change).await);
            };
            let (r, changed) = after_turns(&h, turns, confirm(&h, Sam::LINK), meanwhile).await;
            if !changed {
                assert_eq!(r.status, StatusCode::NO_CONTENT, "{}", r.text());
                break;
            }
            let what = format!("{change} after {turns} turns: {} {}", r.status, r.text());
            let through = found.unwrap() != sam.hash;
            assert_eq!(r.status == StatusCode::NO_CONTENT, through, "{what}");
            let (hash, verified) = sam.stored(&h).await;
            if change == NEW_PASSWORD {
                assert_eq!(hash, "newer", "{what}");
            } else {
                assert!(!verified, "{what}: nobody confirmed the new address");
                assert_eq!(hash != sam.hash, through, "{what}");
            }
        }
    }
}

/// A confirmation that is on its way when the address changes: it confirms the address its
/// link went to, or it is refused. It never confirms the new one.
#[tokio::test]
async fn a_confirmation_on_its_way_doesnt_confirm_a_newer_address() {
    let h = harness().await;
    let admin = h.admin().await;
    let sam = Sam::new(&h, &admin).await;
    for turns in 0.. {
        sam.restore(&h).await;
        let waiting = users::UserUpdate {
            email_verified: Some(false),
            awaiting_email: Some(true),
            ..Default::default()
        };
        assert!(users::update(&h.state.db, sam.id, &waiting).await.unwrap());
        sam.send_link(&h, accounts::EmailPurpose::VerifyEmail).await;
        let body = json!({"token": Sam::LINK});
        let follow = h.post("/api/v1/auth/verify-email", None, body);
        let meanwhile = async |connection: &mut SqliteConnection| {
            sam.change(connection, NEW_ADDRESS).await;
        };
        let (r, changed) = after_turns(&h, turns, follow, meanwhile).await;
        let (_, verified) = sam.stored(&h).await;
        let what = format!("changed after {turns} turns: {} {}", r.status, r.text());
        assert_eq!(verified, !changed, "{what}");
        if !changed {
            assert_eq!(r.status, StatusCode::OK, "{what}");
            break;
        }
        let right = r.status == StatusCode::OK || r.json()["code"] == "link_invalid";
        assert!(right, "{what}");
    }
}

/// A link that goes out while the address changes, to the one the account had: it is refused.
#[tokio::test]
async fn a_reset_link_to_an_address_the_account_no_longer_has_is_refused() {
    let h = harness().await;
    let admin = h.admin().await;
    let sam = Sam::new(&h, &admin).await;
    let uri = format!("/api/v1/users/{}/password-reset", sam.id);
    let mut late = 0;
    for turns in 0.. {
        sam.restore(&h).await;
        h.take_mail();
        let ask = h.post(&uri, Some(&admin), json!({}));
        let meanwhile = async |connection: &mut SqliteConnection| {
            sam.change(connection, NEW_ADDRESS).await;
        };
        if !after_turns(&h, turns, ask, meanwhile).await.1 {
            break;
        }
        for mail in h.take_mail() {
            late += 1;
            let r = confirm(&h, &link_token(&mail)).await;
            assert_eq!(r.json_at(StatusCode::NOT_FOUND)["code"], "link_invalid");
            assert_eq!(sam.stored(&h).await, (sam.hash.clone(), false));
        }
    }
    assert!(late > 0, "no link went out after the address changed");
}
