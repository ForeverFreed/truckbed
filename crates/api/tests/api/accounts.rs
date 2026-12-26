//! Account flows end to end: invites and sign-up, email confirmation, password
//! reset, two-step sign-in (authenticator codes, recovery codes, enforcement), quick
//! connect, passkeys (with a software authenticator), and the test email.

use crate::common::{Harness, wait_for};
use axum::http::{Method, StatusCode, header};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::time::Duration;
use truckbed_api::accounts::{AccountPolicy, MfaRequirement};
use truckbed_auth::mail::{OutgoingEmail, SmtpConfig, SmtpSecurity};
use truckbed_db::users::{self, UserUpdate};

pub const ORIGIN: &str = "https://media.example.com";
pub const HOST: &str = "media.example.com";

pub fn smtp() -> SmtpConfig {
    SmtpConfig {
        host: "smtp.example.com".into(),
        port: 587,
        security: SmtpSecurity::StartTls,
        username: None,
        password: None,
        from: "TruckBed <truckbed@example.com>".into(),
    }
}

/// Email works and the server knows its address; everything else is the default.
pub fn mail_policy() -> AccountPolicy {
    AccountPolicy {
        smtp: Some(smtp()),
        public_url: Some(ORIGIN.into()),
        ..AccountPolicy::default()
    }
}

pub async fn harness() -> Harness {
    Harness::builder()
        .login_attempts(20)
        .account_policy(mail_policy())
        .build()
        .await
}

/// Creates a user and returns their id.
pub async fn user(h: &Harness, admin: &str, name: &str, email: Option<&str>) -> i64 {
    let r = h
        .post(
            "/api/v1/users",
            Some(admin),
            json!({"username": name, "password": "user-password", "email": email}),
        )
        .await;
    r.json_at(StatusCode::CREATED)["id"].as_i64().unwrap()
}

/// Gives the admin a confirmed address. In the database: through the API it is their own to
/// change, and to confirm with the link that is sent to it.
pub async fn confirmed_address(h: &Harness, id: i64, email: &str) {
    let update = UserUpdate {
        email: Some(Some(email.to_owned())),
        email_verified: Some(true),
        ..UserUpdate::default()
    };
    assert!(users::update(&h.state.db, id, &update).await.unwrap());
}

/// The query value (`?token=`, `?invite=`) of the first link in an email.
pub fn link_token(email: &OutgoingEmail) -> String {
    let query = email.body.find(&format!("{ORIGIN}/")).expect("a link");
    let start = query + email.body[query..].find('=').expect("a query") + 1;
    email.body[start..]
        .split(|c: char| c.is_whitespace())
        .next()
        .unwrap()
        .to_owned()
}

#[tokio::test]
async fn invites_open_signup_and_email_confirmation() {
    let h = harness().await;
    let admin = h.admin().await;

    let options = h.get("/api/v1/auth/options", None).await;
    assert_eq!(options.status, StatusCode::OK);
    assert_eq!(options.json()["openSignup"], false);
    assert_eq!(options.json()["quickConnect"], true);
    assert_eq!(options.json()["emailLinks"], true);

    let closed = h
        .post(
            "/api/v1/auth/signup",
            None,
            json!({"username": "sam", "password": "sam-password"}),
        )
        .await;
    assert_eq!(closed.status, StatusCode::FORBIDDEN);
    assert_eq!(closed.json()["code"], "signup_closed");

    // An emailed invite: the link in the email carries the same token.
    let lib = h
        .post(
            "/api/v1/libraries",
            Some(&admin),
            json!({"name": "Movies", "kind": "movies", "paths": [h.media.path()]}),
        )
        .await;
    let lib_id = lib.json_at(StatusCode::CREATED)["id"]
        .as_i64()
        .expect("library created");
    let created = h
        .post(
            "/api/v1/invites",
            Some(&admin),
            json!({"email": "sam@example.com", "note": "for Sam", "libraryAccess": "own", "libraryIds": [lib_id]}),
        )
        .await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.text());
    assert_eq!(created.json()["emailed"], true);
    let token = created.json()["token"].as_str().unwrap().to_owned();
    assert_eq!(
        created.json()["link"],
        format!("{ORIGIN}/signup?invite={token}")
    );
    let mail = h.take_mail();
    assert_eq!(mail.len(), 1);
    assert_eq!(mail[0].to, "sam@example.com");
    assert!(mail[0].body.contains("for Sam"), "{}", mail[0].body);
    assert_eq!(link_token(&mail[0]), token);

    let info = h.get(&format!("/api/v1/auth/invites/{token}"), None).await;
    assert_eq!(info.status, StatusCode::OK);
    assert_eq!(info.json()["email"], "sam@example.com");
    assert_eq!(
        h.get("/api/v1/auth/invites/bogus", None)
            .await
            .json_at(StatusCode::NOT_FOUND)["code"],
        "invite_invalid"
    );

    let signup = h
        .post(
            "/api/v1/auth/signup",
            None,
            json!({"username": "sam", "password": "sam-password", "email": "Sam@Example.com",
                   "inviteToken": token, "displayName": "Sam"}),
        )
        .await;
    assert_eq!(signup.status, StatusCode::CREATED, "{}", signup.text());
    assert_eq!(
        signup.json()["user"]["emailVerified"],
        true,
        "the invite proves it"
    );
    assert_eq!(signup.json()["user"]["libraryIds"], json!([lib_id]));
    assert_eq!(signup.json()["user"]["allLibraries"], false);
    assert!(signup.headers.get(header::SET_COOKIE).is_some());

    let again = h
        .post(
            "/api/v1/auth/signup",
            None,
            json!({"username": "sam2", "password": "sam-password", "inviteToken": token}),
        )
        .await;
    assert_eq!(
        again.json_at(StatusCode::NOT_FOUND)["code"],
        "invite_invalid",
        "used up"
    );
    let invites = h.get("/api/v1/invites", Some(&admin)).await;
    assert_eq!(invites.json_ok()[0]["uses"], 1);
    assert_eq!(invites.json()[0]["usable"], false);

    // Open sign-up with confirmation: no sign-in until the link is opened.
    h.set_policy(|p| {
        p.open_signup = true;
        p.verify_email = true;
    });
    let options = h.get("/api/v1/auth/options", None).await;
    assert_eq!(options.json_ok()["openSignup"], true);
    assert_eq!(options.json()["verifyEmail"], true);
    let no_email = h
        .post(
            "/api/v1/auth/signup",
            None,
            json!({"username": "riley", "password": "riley-password"}),
        )
        .await;
    assert_eq!(no_email.status, StatusCode::BAD_REQUEST);
    let taken = h
        .post(
            "/api/v1/auth/signup",
            None,
            json!({"username": "riley", "password": "riley-password", "email": "sam@example.com"}),
        )
        .await;
    assert_eq!(taken.status, StatusCode::CONFLICT, "address in use");
    let pending = h
        .post(
            "/api/v1/auth/signup",
            None,
            json!({"username": "riley", "password": "riley-password", "email": "riley@example.com"}),
        )
        .await;
    assert_eq!(pending.status, StatusCode::ACCEPTED, "{}", pending.text());
    assert_eq!(pending.json()["email"], "riley@example.com");
    let blocked = h.login("riley", "riley-password").await;
    assert_eq!(blocked.status, StatusCode::FORBIDDEN);
    assert_eq!(blocked.json()["code"], "email_not_verified");
    let wrong = h.login("riley", "nope-nope-nope").await;
    assert_eq!(
        wrong.status,
        StatusCode::UNAUTHORIZED,
        "no hint without the password"
    );
    let mail = h.take_mail();
    assert_eq!(mail.len(), 1, "the re-send waits a few minutes");
    assert!(mail[0].subject.contains("Confirm"));
    let link = link_token(&mail[0]);
    let users = h.get("/api/v1/users", Some(&admin)).await.json_ok();
    let riley = users
        .as_array()
        .unwrap()
        .iter()
        .find(|u| u["username"] == "riley")
        .unwrap();
    assert_eq!(riley["awaitingEmail"], true);
    assert_eq!(
        riley["allLibraries"], false,
        "sign-ups see no library by default"
    );

    let verified = h
        .post("/api/v1/auth/verify-email", None, json!({"token": link}))
        .await;
    assert_eq!(verified.status, StatusCode::OK, "{}", verified.text());
    assert_eq!(verified.json()["user"]["emailVerified"], true);
    assert_eq!(verified.json()["user"]["awaitingEmail"], false);
    assert_eq!(
        h.login("riley", "riley-password").await.status,
        StatusCode::OK
    );
    assert_eq!(
        h.login("riley@example.com", "riley-password").await.status,
        StatusCode::OK,
        "a confirmed address works as the username"
    );
    let reused = h
        .post("/api/v1/auth/verify-email", None, json!({"token": link}))
        .await;
    assert_eq!(
        reused.json_at(StatusCode::NOT_FOUND)["code"],
        "link_invalid"
    );

    // Changing your address sends a new link; the old confirmation doesn't carry over.
    let riley_token = h.login("riley", "riley-password").await.json_ok()["token"]
        .as_str()
        .unwrap()
        .to_owned();
    let changed = h
        .send(
            Method::PATCH,
            "/api/v1/me",
            Some(&riley_token),
            Some(json!({"email": "riley@new.example.com", "currentPassword": "riley-password"})),
            &[],
        )
        .await;
    assert_eq!(changed.status, StatusCode::OK, "{}", changed.text());
    assert_eq!(changed.json()["emailVerified"], false);
    let mut told: Vec<_> = next_mails(&h, 2).await.into_iter().map(|m| m.to).collect();
    told.sort();
    assert_eq!(told, ["riley@example.com", "riley@new.example.com"]);

    // Revoking an invite kills its link.
    let second = h
        .post("/api/v1/invites", Some(&admin), json!({"maxUses": 5}))
        .await;
    assert_eq!(second.json_at(StatusCode::CREATED)["emailed"], false);
    let id = second.json()["invite"]["id"].as_i64().unwrap();
    let gone = h
        .send(
            Method::DELETE,
            &format!("/api/v1/invites/{id}"),
            Some(&admin),
            None,
            &[],
        )
        .await;
    assert_eq!(gone.status, StatusCode::NO_CONTENT);
    let token = second.json()["token"].as_str().unwrap().to_owned();
    assert_eq!(
        h.get(&format!("/api/v1/auth/invites/{token}"), None)
            .await
            .status,
        StatusCode::NOT_FOUND
    );
    let bad = h
        .post("/api/v1/invites", Some(&admin), json!({"maxUses": 0}))
        .await;
    assert_eq!(bad.status, StatusCode::BAD_REQUEST);
    let not_admin = h
        .post("/api/v1/invites", Some(&riley_token), json!({}))
        .await;
    assert_eq!(not_admin.status, StatusCode::FORBIDDEN);
}

/// The emails sent since the last look, once there are `n`.
pub async fn next_mails(h: &Harness, n: usize) -> Vec<OutgoingEmail> {
    wait_for(
        &format!("{n} emails"),
        Duration::from_secs(10),
        async || {
            let sent = h.outbox.lock().unwrap().len();
            if sent >= n {
                Ok(h.take_mail())
            } else {
                Err(format!("{sent}"))
            }
        },
    )
    .await
}

#[tokio::test]
async fn password_reset_by_email() {
    let h = harness().await;
    let admin = h.admin().await;
    user(&h, &admin, "sam", Some("sam@example.com")).await;
    user(&h, &admin, "kim", Some("kim@example.com")).await;
    user(&h, &admin, "noemail", None).await;
    let old_session = h.login("sam", "user-password").await.json_ok()["token"]
        .as_str()
        .unwrap()
        .to_owned();

    let off = h
        .post("/api/v1/auth/password-reset", None, json!({"login": "sam"}))
        .await;
    assert_eq!(
        off.json_at(StatusCode::FORBIDDEN)["code"],
        "password_reset_unavailable"
    );

    h.set_policy(|p| p.password_reset = true);
    for login in ["nobody", "noemail", "nobody@example.com"] {
        let r = h
            .post("/api/v1/auth/password-reset", None, json!({"login": login}))
            .await;
        assert_eq!(r.status, StatusCode::ACCEPTED, "same answer for {login}");
    }
    let r = h
        .post(
            "/api/v1/auth/password-reset",
            None,
            json!({"login": "SAM@example.com"}),
        )
        .await;
    assert_eq!(r.status, StatusCode::ACCEPTED);
    // Sent after the answer; the ones asked for before it sent nothing.
    let mail = next_mails(&h, 1).await;
    assert_eq!(mail.len(), 1);
    assert_eq!(mail[0].to, "sam@example.com");
    assert!(
        mail[0]
            .body
            .contains(&format!("{ORIGIN}/reset-password?token="))
    );
    let token = link_token(&mail[0]);
    // Asking again right away doesn't send another (or spam the inbox): only the one asked
    // for after it arrives.
    for login in ["sam", "kim"] {
        h.post("/api/v1/auth/password-reset", None, json!({"login": login}))
            .await;
    }
    let mail = next_mails(&h, 1).await;
    assert_eq!(mail.len(), 1);
    assert_eq!(mail[0].to, "kim@example.com");

    let short = h
        .post(
            "/api/v1/auth/password-reset/confirm",
            None,
            json!({"token": token, "newPassword": "short"}),
        )
        .await;
    assert_eq!(short.status, StatusCode::BAD_REQUEST);
    let done = h
        .post(
            "/api/v1/auth/password-reset/confirm",
            None,
            json!({"token": token, "newPassword": "a-brand-new-password"}),
        )
        .await;
    assert_eq!(done.status, StatusCode::NO_CONTENT, "{}", done.text());
    assert_eq!(
        h.get("/api/v1/auth/me", Some(&old_session)).await.status,
        StatusCode::UNAUTHORIZED,
        "signed out everywhere"
    );
    assert_eq!(
        h.login("sam", "user-password").await.status,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        h.login("sam", "a-brand-new-password").await.status,
        StatusCode::OK
    );
    let reused = h
        .post(
            "/api/v1/auth/password-reset/confirm",
            None,
            json!({"token": token, "newPassword": "another-password"}),
        )
        .await;
    assert_eq!(
        reused.json_at(StatusCode::NOT_FOUND)["code"],
        "link_invalid"
    );

    // Without the server's public address, reset links can't be sent: the admin is told.
    h.set_policy(|p| p.public_url = None);
    assert_eq!(
        h.get("/api/v1/auth/options", None).await.json_ok()["passwordReset"],
        false
    );
    let problems = h
        .get("/api/v1/system/problems", Some(&admin))
        .await
        .json_ok();
    let problem = problems
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["code"] == "email_links_unavailable")
        .expect("problem reported");
    assert_eq!(problem["params"]["missing"], "publicUrl");
}

/// Someone with `manage_users` sends an account the reset email: under the rules for setting
/// its password, only where links can be sent, and only to a confirmed address. The sign-in
/// page's `auth.password_reset` switch doesn't matter.
#[tokio::test]
async fn an_admin_sends_the_reset_email() {
    let h = harness().await;
    let admin = h.admin().await;
    assert!(
        !h.state.accounts.policy().password_reset,
        "self-service resets are off"
    );
    let sam = user(&h, &admin, "sam", Some("sam@example.com")).await;
    let noemail = user(&h, &admin, "noemail", None).await;
    let send = async |id: i64, token: &str| {
        h.post(
            &format!("/api/v1/users/{id}/password-reset"),
            Some(token),
            json!({}),
        )
        .await
    };

    // Without `manage_users`: 403.
    user(&h, &admin, "viewer", None).await;
    let viewer = h.login("viewer", "user-password").await.json_ok()["token"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(send(sam, &viewer).await.status, StatusCode::FORBIDDEN);
    // Someone who manages users can't reach an account with more permissions.
    let helpers = crate::common::role(
        &h,
        &admin,
        json!({"name": "Helpers", "permissions": ["manage_users"]}),
    )
    .await;
    let r = h
        .post(
            "/api/v1/users",
            Some(&admin),
            json!({"username": "helper", "password": "user-password", "roleId": helpers}),
        )
        .await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text());
    let helper = h.login("helper", "user-password").await.json_ok()["token"]
        .as_str()
        .unwrap()
        .to_owned();
    let me = h.get("/api/v1/auth/me", Some(&admin)).await.json_ok();
    let admin_id = me["id"].as_i64().unwrap();
    confirmed_address(&h, admin_id, "admin@example.com").await;
    let beyond = send(admin_id, &helper).await;
    assert_eq!(beyond.status, StatusCode::FORBIDDEN, "{}", beyond.text());
    // The same refusal as setting that account's password.
    let set = h
        .patch(
            &format!("/api/v1/users/{admin_id}"),
            Some(&helper),
            json!({"password": "a-takeover-password"}),
        )
        .await;
    assert_eq!(set.status, StatusCode::FORBIDDEN);
    assert_eq!(send(9999, &admin).await.status, StatusCode::NOT_FOUND);
    assert!(h.take_mail().is_empty());

    // No address, or one nobody confirmed.
    let r = send(noemail, &admin).await;
    assert_eq!(r.json_at(StatusCode::CONFLICT)["code"], "no_email_address");
    let r = h
        .patch(
            &format!("/api/v1/users/{noemail}"),
            Some(&admin),
            json!({"email": "noemail@example.com", "emailVerified": false}),
        )
        .await;
    assert_eq!(r.json_ok()["emailVerified"], false);
    let r = send(noemail, &admin).await;
    assert_eq!(r.json_at(StatusCode::CONFLICT)["code"], "no_email_address");

    // A disabled account gets none, as on the sign-in page.
    let r = h
        .patch(
            &format!("/api/v1/users/{noemail}"),
            Some(&admin),
            json!({"emailVerified": true, "disabled": true}),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    let r = send(noemail, &admin).await;
    assert_eq!(r.json_at(StatusCode::CONFLICT)["code"], "account_disabled");

    // Links can't be sent: no public address, or no mail.
    h.set_policy(|p| p.public_url = None);
    let r = send(sam, &admin).await;
    assert_eq!(
        r.json_at(StatusCode::CONFLICT)["code"],
        "email_links_unavailable"
    );
    h.set_policy(|p| {
        p.public_url = Some(ORIGIN.into());
        p.smtp = None;
    });
    let r = send(sam, &admin).await;
    assert_eq!(
        r.json_at(StatusCode::CONFLICT)["code"],
        "email_links_unavailable"
    );
    assert!(h.take_mail().is_empty());

    // It works, with self-service resets still off.
    h.set_policy(|p| p.smtp = Some(smtp()));
    let r = send(sam, &helper).await;
    assert_eq!(r.status, StatusCode::ACCEPTED, "{}", r.text());
    let mail = h.take_mail();
    assert_eq!(mail.len(), 1, "{mail:?}");
    assert_eq!(mail[0].to, "sam@example.com");
    assert!(
        mail[0]
            .body
            .contains(&format!("{ORIGIN}/reset-password?token="))
    );
    // Again right away: refused, and nothing sent (one email per account every few minutes).
    let again = send(sam, &admin).await;
    assert_eq!(
        again.json_at(StatusCode::TOO_MANY_REQUESTS)["code"],
        "reset_email_recent"
    );
    assert!(h.take_mail().is_empty());
    // The link works like one the account asked for.
    let done = h
        .post(
            "/api/v1/auth/password-reset/confirm",
            None,
            json!({"token": link_token(&mail[0]), "newPassword": "a-brand-new-password"}),
        )
        .await;
    assert_eq!(done.status, StatusCode::NO_CONTENT, "{}", done.text());
    assert_eq!(
        h.login("sam", "a-brand-new-password").await.status,
        StatusCode::OK
    );
}

/// Accounts record when they were last active, and the list filters to the inactive ones.
#[tokio::test]
async fn the_users_list_filters_inactive_accounts() {
    let h = harness().await;
    let admin = h.admin().await;
    let fresh = user(&h, &admin, "fresh", None).await;
    let idle = user(&h, &admin, "idle", None).await;
    let users = h.get("/api/v1/users", Some(&admin)).await.json_ok();
    let field = |list: &Value, id: i64, key: &str| {
        list.as_array()
            .unwrap()
            .iter()
            .find(|u| u["id"] == id)
            .unwrap()[key]
            .clone()
    };
    assert_eq!(
        field(&users, fresh, "lastActiveAt"),
        Value::Null,
        "never used"
    );
    h.login("fresh", "user-password").await.json_ok();
    let users = h.get("/api/v1/users", Some(&admin)).await.json_ok();
    assert!(
        field(&users, fresh, "lastActiveAt").as_i64().is_some(),
        "signing in counts"
    );

    // Made, and last active, more than a year ago.
    let year = 366 * 86_400_000_i64;
    truckbed_db::sqlx::query("UPDATE users SET created_at = ?, last_active_at = ? WHERE id = ?")
        .bind(truckbed_db::now_ms() - 2 * year)
        .bind(truckbed_db::now_ms() - year)
        .bind(idle)
        .execute(h.state.db.pool())
        .await
        .unwrap();
    for months in [3, 6, 12] {
        let list = h
            .get(
                &format!("/api/v1/users?inactiveMonths={months}"),
                Some(&admin),
            )
            .await
            .json_ok();
        let names: Vec<_> = list
            .as_array()
            .unwrap()
            .iter()
            .map(|u| u["username"].as_str().unwrap().to_owned())
            .collect();
        assert_eq!(names, ["idle"], "{months} months");
    }
    for bad in ["1", "24", "0", "three", "-3"] {
        let r = h
            .get(&format!("/api/v1/users?inactiveMonths={bad}"), Some(&admin))
            .await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{bad}");
    }
    let r = h.get("/api/v1/users?inactiveMonths=5", Some(&admin)).await;
    assert_eq!(r.json_at(StatusCode::BAD_REQUEST)["code"], "bad_request");
}

/// Second-step codes sent together, each with a sign-in of its own: exactly the limit are
/// looked at. A refused one leaves its sign-in waiting for the retry.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn simultaneous_codes_get_exactly_the_limit_and_keep_their_challenge() {
    let h = harness().await;
    let admin = h.admin().await;
    let sam_id = user(&h, &admin, "sam", None).await;
    let secret = truckbed_auth::mfa::new_totp_secret();
    let db = &h.state.db;
    assert!(
        truckbed_db::accounts::begin_totp(db, sam_id, &secret)
            .await
            .unwrap()
    );
    assert!(
        truckbed_db::accounts::enable_totp(db, sam_id, &[])
            .await
            .unwrap()
    );
    let mut challenges = Vec::new();
    for _ in 0..12 {
        let r = h.login("sam", "user-password").await;
        let token = r.json_at(StatusCode::ACCEPTED)["mfaToken"].clone();
        challenges.push(token.as_str().unwrap().to_owned());
    }
    let send = |token: String| {
        h.post(
            "/api/v1/auth/login/mfa",
            None,
            json!({"mfaToken": token, "code": "zzzzz-zzzzz"}),
        )
    };
    let answers = futures::future::join_all(challenges.iter().cloned().map(send)).await;
    let with = |status: StatusCode| answers.iter().filter(|r| r.status == status).count();
    assert_eq!(
        (
            with(StatusCode::UNAUTHORIZED),
            with(StatusCode::TOO_MANY_REQUESTS)
        ),
        (5, 7)
    );
    let refused = answers
        .iter()
        .position(|r| r.status == StatusCode::TOO_MANY_REQUESTS)
        .unwrap();
    // Still the throttle's answer, not 401 `mfa_expired`: the challenge is there.
    let again = send(challenges[refused].clone()).await;
    assert_eq!(
        again.status,
        StatusCode::TOO_MANY_REQUESTS,
        "{}",
        again.text()
    );
}

async fn secret_of(h: &Harness, user_id: i64) -> Vec<u8> {
    truckbed_db::accounts::totp(&h.state.db, user_id)
        .await
        .unwrap()
        .unwrap()
        .secret
}

#[tokio::test]
async fn authenticator_codes_recovery_codes_and_enforcement() {
    let h = harness().await;
    let admin = h.admin().await;
    let sam_id = user(&h, &admin, "sam", None).await;
    let sam = h.login("sam", "user-password").await.json_ok()["token"]
        .as_str()
        .unwrap()
        .to_owned();

    let wrong = h
        .post("/api/v1/me/totp", Some(&sam), json!({"password": "nope"}))
        .await;
    assert_eq!(
        wrong.json_at(StatusCode::FORBIDDEN)["code"],
        "wrong_password"
    );
    let setup = h
        .post(
            "/api/v1/me/totp",
            Some(&sam),
            json!({"password": "user-password"}),
        )
        .await;
    assert_eq!(setup.status, StatusCode::OK, "{}", setup.text());
    assert!(
        setup.json()["uri"]
            .as_str()
            .unwrap()
            .starts_with("otpauth://totp/Test:sam?")
    );
    assert!(setup.json()["qrSvg"].as_str().unwrap().starts_with("<svg"));
    let secret = secret_of(&h, sam_id).await;
    assert_eq!(
        truckbed_auth::mfa::base32(&secret),
        setup.json()["secret"].as_str().unwrap()
    );
    let now = truckbed_auth::mfa::unix_secs();
    let bad = h
        .post(
            "/api/v1/me/totp/confirm",
            Some(&sam),
            json!({"code": "000000"}),
        )
        .await;
    // (A one-in-a-million chance that 000000 is the real code; the next line would then fail.)
    assert_eq!(bad.json_at(StatusCode::BAD_REQUEST)["code"], "invalid_code");
    let code = truckbed_auth::mfa::totp_code(&secret, now);
    let confirmed = h
        .post("/api/v1/me/totp/confirm", Some(&sam), json!({"code": code}))
        .await;
    assert_eq!(confirmed.status, StatusCode::OK, "{}", confirmed.text());
    let recovery: Vec<String> = serde_json::from_value(confirmed.json()["codes"].clone()).unwrap();
    assert_eq!(recovery.len(), 10);
    let status = h.get("/api/v1/me/totp", Some(&sam)).await;
    assert_eq!(
        status.json_ok(),
        json!({"enabled": true, "recoveryCodesLeft": 10})
    );

    // Password now leads to a challenge.
    let challenge = h.login("sam", "user-password").await;
    assert_eq!(
        challenge.status,
        StatusCode::ACCEPTED,
        "{}",
        challenge.text()
    );
    assert_eq!(challenge.json()["methods"], json!(["totp", "recoveryCode"]));
    assert!(challenge.headers.get(header::SET_COOKIE).is_none());
    let mfa = challenge.json()["mfaToken"].as_str().unwrap().to_owned();
    let replay = h
        .post(
            "/api/v1/auth/login/mfa",
            None,
            json!({"mfaToken": mfa, "code": code}),
        )
        .await;
    assert_eq!(
        replay.json_at(StatusCode::UNAUTHORIZED)["code"],
        "invalid_code",
        "a code works once"
    );
    let next = truckbed_auth::mfa::totp_code(&secret, now + 30);
    let signed_in = h
        .post(
            "/api/v1/auth/login/mfa",
            None,
            json!({"mfaToken": mfa, "code": next}),
        )
        .await;
    assert_eq!(signed_in.status, StatusCode::OK, "{}", signed_in.text());
    assert!(signed_in.headers.get(header::SET_COOKIE).is_some());
    assert_eq!(signed_in.json()["user"]["totpEnabled"], true);
    let used = h
        .post(
            "/api/v1/auth/login/mfa",
            None,
            json!({"mfaToken": mfa, "code": next}),
        )
        .await;
    assert_eq!(
        used.json_at(StatusCode::UNAUTHORIZED)["code"],
        "mfa_expired",
        "the challenge is used up"
    );

    // A recovery code, once.
    let mfa = h
        .login("sam", "user-password")
        .await
        .json_at(StatusCode::ACCEPTED)["mfaToken"]
        .as_str()
        .unwrap()
        .to_owned();
    let r = h
        .post(
            "/api/v1/auth/login/mfa",
            None,
            json!({"mfaToken": mfa, "code": recovery[0].to_uppercase()}),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    let mfa = h
        .login("sam", "user-password")
        .await
        .json_at(StatusCode::ACCEPTED)["mfaToken"]
        .as_str()
        .unwrap()
        .to_owned();
    let r = h
        .post(
            "/api/v1/auth/login/mfa",
            None,
            json!({"mfaToken": mfa, "code": recovery[0]}),
        )
        .await;
    assert_eq!(r.json_at(StatusCode::UNAUTHORIZED)["code"], "invalid_code");
    // Five wrong codes end the challenge (the first already counted).
    for _ in 0..4 {
        h.post(
            "/api/v1/auth/login/mfa",
            None,
            json!({"mfaToken": mfa, "code": "zzzzz-zzzzz"}),
        )
        .await;
    }
    let r = h
        .post(
            "/api/v1/auth/login/mfa",
            None,
            json!({"mfaToken": mfa, "code": recovery[1]}),
        )
        .await;
    assert_eq!(r.json_at(StatusCode::UNAUTHORIZED)["code"], "mfa_expired");

    // Required for everyone: someone without it is held at the setup.
    let riley_id = user(&h, &admin, "riley", None).await;
    h.set_policy(|p| p.require_mfa = MfaRequirement::Everyone);
    let riley = h.login("riley", "user-password").await;
    assert_eq!(riley.status, StatusCode::OK);
    assert_eq!(riley.json()["user"]["mfaSetupRequired"], true);
    let riley = riley.json()["token"].as_str().unwrap().to_owned();
    let held = h.get("/api/v1/libraries", Some(&riley)).await;
    assert_eq!(held.status, StatusCode::FORBIDDEN);
    assert_eq!(held.json()["code"], "mfa_setup_required");
    assert_eq!(
        h.get("/api/v1/auth/me", Some(&riley)).await.status,
        StatusCode::OK
    );
    assert_eq!(
        h.get("/api/v1/me/totp", Some(&riley)).await.status,
        StatusCode::OK
    );
    h.post(
        "/api/v1/me/totp",
        Some(&riley),
        json!({"password": "user-password"}),
    )
    .await;
    let code = truckbed_auth::mfa::totp_code(&secret_of(&h, riley_id).await, now);
    h.post(
        "/api/v1/me/totp/confirm",
        Some(&riley),
        json!({"code": code}),
    )
    .await;
    assert_eq!(
        h.get("/api/v1/libraries", Some(&riley)).await.status,
        StatusCode::OK,
        "set up: let through"
    );
    // The admin has no second step either, and is held too.
    assert_eq!(
        h.get("/api/v1/users", Some(&admin))
            .await
            .json_at(StatusCode::FORBIDDEN)["code"],
        "mfa_setup_required"
    );
    h.set_policy(|p| p.require_mfa = MfaRequirement::Off);

    // Lost phone: an admin resets it, and the password alone works again.
    let reset = h
        .send(
            Method::DELETE,
            &format!("/api/v1/users/{sam_id}/mfa"),
            Some(&admin),
            None,
            &[],
        )
        .await;
    assert_eq!(reset.status, StatusCode::NO_CONTENT);
    assert_eq!(h.login("sam", "user-password").await.status, StatusCode::OK);
    let off = h
        .post(
            "/api/v1/me/totp/disable",
            Some(&riley),
            json!({"password": "user-password"}),
        )
        .await;
    assert_eq!(off.status, StatusCode::NO_CONTENT);
    assert_eq!(
        h.login("riley", "user-password").await.status,
        StatusCode::OK
    );
}

#[tokio::test]
async fn quick_connect_signs_a_tv_in() {
    let h = harness().await;
    let admin = h.admin().await;
    user(&h, &admin, "sam", None).await;
    let sam = h.login("sam", "user-password").await.json_ok()["token"]
        .as_str()
        .unwrap()
        .to_owned();

    let start = h
        .post(
            "/api/v1/auth/quick-connect",
            None,
            json!({"deviceName": "Living room TV", "client": "truckbed-tv"}),
        )
        .await;
    assert_eq!(start.status, StatusCode::OK, "{}", start.text());
    let code = start.json()["code"].as_str().unwrap().to_owned();
    let secret = start.json()["secret"].as_str().unwrap().to_owned();
    assert_eq!(code.len(), 6);
    let poll = h
        .post(
            "/api/v1/auth/quick-connect/poll",
            None,
            json!({"secret": secret}),
        )
        .await;
    assert_eq!(poll.status, StatusCode::ACCEPTED);

    let wrong = h
        .post(
            "/api/v1/me/quick-connect",
            Some(&sam),
            json!({"code": "AAAAAA"}),
        )
        .await;
    assert_eq!(
        wrong.json_at(StatusCode::NOT_FOUND)["code"],
        "code_not_found"
    );
    let typed = format!("{}-{}", &code[..3], &code[3..]).to_lowercase();
    let approved = h
        .post(
            "/api/v1/me/quick-connect",
            Some(&sam),
            json!({"code": typed}),
        )
        .await;
    assert_eq!(approved.status, StatusCode::OK, "{}", approved.text());
    assert_eq!(approved.json()["deviceName"], "Living room TV");
    let again = h
        .post(
            "/api/v1/me/quick-connect",
            Some(&sam),
            json!({"code": code}),
        )
        .await;
    assert_eq!(again.status, StatusCode::NOT_FOUND, "approved once");

    let signed_in = h
        .post(
            "/api/v1/auth/quick-connect/poll",
            None,
            json!({"secret": secret}),
        )
        .await;
    assert_eq!(signed_in.status, StatusCode::OK, "{}", signed_in.text());
    assert_eq!(signed_in.json()["user"]["username"], "sam");
    let tv = signed_in.json()["token"].as_str().unwrap().to_owned();
    let devices = h.get("/api/v1/me/sessions", Some(&tv)).await.json_ok();
    assert!(
        devices
            .as_array()
            .unwrap()
            .iter()
            .any(|d| d["deviceName"] == "Living room TV" && d["client"] == "truckbed-tv"),
        "{devices}"
    );
    let gone = h
        .post(
            "/api/v1/auth/quick-connect/poll",
            None,
            json!({"secret": secret}),
        )
        .await;
    assert_eq!(
        gone.json_at(StatusCode::NOT_FOUND)["code"],
        "quick_connect_expired"
    );

    h.set_policy(|p| p.quick_connect = false);
    let off = h.post("/api/v1/auth/quick-connect", None, json!({})).await;
    assert_eq!(
        off.json_at(StatusCode::FORBIDDEN)["code"],
        "quick_connect_disabled"
    );
}

#[tokio::test]
async fn test_email_uses_the_saved_settings() {
    let h = harness().await;
    let admin = h.admin().await;
    let no_address = h
        .post("/api/v1/system/email/test", Some(&admin), json!({}))
        .await;
    assert_eq!(no_address.status, StatusCode::BAD_REQUEST);
    let sent = h
        .post(
            "/api/v1/system/email/test",
            Some(&admin),
            json!({"to": "owner@example.com"}),
        )
        .await;
    assert_eq!(sent.status, StatusCode::NO_CONTENT, "{}", sent.text());
    assert_eq!(h.take_mail()[0].to, "owner@example.com");
    h.set_policy(|p| p.smtp = None);
    let off = h
        .post(
            "/api/v1/system/email/test",
            Some(&admin),
            json!({"to": "owner@example.com"}),
        )
        .await;
    assert_eq!(
        off.json_at(StatusCode::CONFLICT)["code"],
        "email_not_configured"
    );
}

// ---------------------------------------------------------------------------------------
// Passkeys, with a software authenticator (ES256, "none" attestation).

pub struct SoftAuthenticator {
    key: p256::ecdsa::SigningKey,
    credential_id: Vec<u8>,
    user_handle: Vec<u8>,
    counter: u32,
}

fn cbor_bytes(b: &[u8]) -> serde_cbor_2::Value {
    serde_cbor_2::Value::Bytes(b.to_vec())
}

fn b64(data: &[u8]) -> String {
    B64.encode(data)
}

fn unb64(s: &str) -> Vec<u8> {
    B64.decode(s.trim_end_matches('=')).unwrap()
}

impl SoftAuthenticator {
    pub fn new() -> Self {
        Self {
            key: p256::ecdsa::SigningKey::from_slice(&[7u8; 32]).unwrap(),
            credential_id: b"soft-credential-1".to_vec(),
            user_handle: vec![],
            counter: 0,
        }
    }

    fn client_data(kind: &str, challenge: &str) -> Vec<u8> {
        json!({"type": kind, "challenge": challenge, "origin": ORIGIN, "crossOrigin": false})
            .to_string()
            .into_bytes()
    }

    fn auth_data(&self, flags: u8, attested: Option<Vec<u8>>) -> Vec<u8> {
        let mut data = Sha256::digest(HOST.as_bytes()).to_vec();
        data.push(flags);
        data.extend_from_slice(&self.counter.to_be_bytes());
        if let Some(attested) = attested {
            data.extend(attested);
        }
        data
    }

    /// `navigator.credentials.create()`.
    pub fn create(&mut self, options: &Value) -> Value {
        let public_key = &options["publicKey"];
        assert_eq!(public_key["rp"]["id"], HOST);
        self.user_handle = unb64(public_key["user"]["id"].as_str().unwrap());
        let point = self.key.verifying_key().to_sec1_point(false);
        let (x, y) = (point.x().unwrap(), point.y().unwrap());
        use serde_cbor_2::Value as C;
        let cose = C::Map(
            [
                (C::Integer(1), C::Integer(2)),
                (C::Integer(3), C::Integer(-7)),
                (C::Integer(-1), C::Integer(1)),
                (C::Integer(-2), cbor_bytes(x)),
                (C::Integer(-3), cbor_bytes(y)),
            ]
            .into_iter()
            .collect(),
        );
        let mut attested = vec![0u8; 16];
        attested.extend_from_slice(&(self.credential_id.len() as u16).to_be_bytes());
        attested.extend_from_slice(&self.credential_id);
        attested.extend(serde_cbor_2::to_vec(&cose).unwrap());
        // User present + verified + attested data.
        let auth_data = self.auth_data(0x45, Some(attested));
        let attestation = C::Map(
            [
                (C::Text("fmt".into()), C::Text("none".into())),
                (C::Text("attStmt".into()), C::Map(Default::default())),
                (C::Text("authData".into()), cbor_bytes(&auth_data)),
            ]
            .into_iter()
            .collect(),
        );
        let client_data =
            Self::client_data("webauthn.create", public_key["challenge"].as_str().unwrap());
        json!({
            "id": b64(&self.credential_id),
            "rawId": b64(&self.credential_id),
            "type": "public-key",
            "response": {
                "attestationObject": b64(&serde_cbor_2::to_vec(&attestation).unwrap()),
                "clientDataJSON": b64(&client_data),
            },
            "extensions": {}
        })
    }

    /// `navigator.credentials.get()`.
    pub fn get(&mut self, options: &Value) -> Value {
        use p256::ecdsa::signature::Signer;
        let public_key = &options["publicKey"];
        self.counter += 1;
        let auth_data = self.auth_data(0x05, None);
        let client_data =
            Self::client_data("webauthn.get", public_key["challenge"].as_str().unwrap());
        let mut signed = auth_data.clone();
        signed.extend(Sha256::digest(&client_data));
        let signature: p256::ecdsa::Signature = self.key.sign(&signed);
        json!({
            "id": b64(&self.credential_id),
            "rawId": b64(&self.credential_id),
            "type": "public-key",
            "response": {
                "authenticatorData": b64(&auth_data),
                "clientDataJSON": b64(&client_data),
                "signature": b64(signature.to_der().as_bytes()),
                "userHandle": b64(&self.user_handle),
            },
            "extensions": {}
        })
    }
}

#[tokio::test]
async fn passkeys_register_and_sign_in() {
    let h = harness().await;
    let admin = h.admin().await;
    user(&h, &admin, "sam", None).await;
    let sam = h.login("sam", "user-password").await.json_ok()["token"]
        .as_str()
        .unwrap()
        .to_owned();
    let browser = [("origin", ORIGIN), ("host", HOST)];

    let elsewhere = h
        .send(
            Method::POST,
            "/api/v1/me/passkeys/start",
            Some(&sam),
            Some(json!({"password": "user-password"})),
            &[("origin", "https://evil.example"), ("host", HOST)],
        )
        .await;
    assert_eq!(elsewhere.status, StatusCode::FORBIDDEN, "another site");

    let start = h
        .send(
            Method::POST,
            "/api/v1/me/passkeys/start",
            Some(&sam),
            Some(json!({"password": "user-password"})),
            &browser,
        )
        .await;
    assert_eq!(start.status, StatusCode::OK, "{}", start.text());
    assert_eq!(
        start.json()["options"]["publicKey"]["authenticatorSelection"]["residentKey"],
        "preferred",
        "discoverable where possible, for passwordless sign-in"
    );
    let mut authenticator = SoftAuthenticator::new();
    let credential = authenticator.create(&start.json()["options"]);
    let finish = h
        .send(
            Method::POST,
            "/api/v1/me/passkeys/finish",
            Some(&sam),
            Some(json!({"ceremony": start.json()["ceremony"], "name": "Phone", "credential": credential})),
            &browser,
        )
        .await;
    assert_eq!(finish.status, StatusCode::CREATED, "{}", finish.text());
    assert_eq!(finish.json()["name"], "Phone");
    assert_eq!(finish.json()["host"], HOST);
    let key_id = finish.json()["id"].as_i64().unwrap();

    // Passwordless: the browser picks the passkey; the user handle finds the account.
    let start = h
        .send(
            Method::POST,
            "/api/v1/auth/passkey/start",
            None,
            Some(json!({})),
            &browser,
        )
        .await;
    assert_eq!(start.status, StatusCode::OK, "{}", start.text());
    assert!(
        start.json()["options"]
            .get("mediation")
            .is_none_or(Value::is_null)
    );
    let assertion = authenticator.get(&start.json()["options"]);
    let signed_in = h
        .send(
            Method::POST,
            "/api/v1/auth/passkey/finish",
            None,
            Some(json!({"ceremony": start.json()["ceremony"], "credential": assertion.clone()})),
            &browser,
        )
        .await;
    assert_eq!(signed_in.status, StatusCode::OK, "{}", signed_in.text());
    assert_eq!(signed_in.json()["user"]["username"], "sam");
    assert_eq!(signed_in.json()["user"]["passkeys"], 1);
    let replayed = h
        .send(
            Method::POST,
            "/api/v1/auth/passkey/finish",
            None,
            Some(json!({"ceremony": start.json()["ceremony"], "credential": assertion})),
            &browser,
        )
        .await;
    assert_eq!(
        replayed.json_at(StatusCode::UNAUTHORIZED)["code"],
        "passkey_failed",
        "a ceremony works once"
    );

    // After the password, a passkey is the second step.
    let challenge = h.login("sam", "user-password").await;
    assert_eq!(challenge.status, StatusCode::ACCEPTED);
    assert_eq!(challenge.json()["methods"], json!(["passkey"]));
    let start = h
        .send(
            Method::POST,
            "/api/v1/auth/passkey/start",
            None,
            Some(json!({"mfaToken": challenge.json()["mfaToken"]})),
            &browser,
        )
        .await;
    assert_eq!(start.status, StatusCode::OK, "{}", start.text());
    let assertion = authenticator.get(&start.json()["options"]);
    let second = h
        .send(
            Method::POST,
            "/api/v1/auth/passkey/finish",
            None,
            Some(json!({"ceremony": start.json()["ceremony"], "credential": assertion})),
            &browser,
        )
        .await;
    assert_eq!(second.status, StatusCode::OK, "{}", second.text());

    let list = h.get("/api/v1/me/passkeys", Some(&sam)).await;
    assert!(list.json_ok()[0]["lastUsedAt"].is_i64());
    let renamed = h
        .send(
            Method::PATCH,
            &format!("/api/v1/me/passkeys/{key_id}"),
            Some(&sam),
            Some(json!({"name": "Pixel"})),
            &[],
        )
        .await;
    assert_eq!(renamed.status, StatusCode::NO_CONTENT);
    let removed = h
        .send(
            Method::POST,
            &format!("/api/v1/me/passkeys/{key_id}/remove"),
            Some(&sam),
            Some(json!({"password": "user-password"})),
            &[],
        )
        .await;
    assert_eq!(removed.status, StatusCode::NO_CONTENT);
    assert_eq!(h.login("sam", "user-password").await.status, StatusCode::OK);
}

/// The client's name is cut like the device's, wherever a request may bring one: nobody
/// stores a megabyte by signing in, signing up or asking for a code.
#[tokio::test]
async fn client_names_are_trimmed_and_cut() {
    let h = Harness::builder()
        .account_policy(AccountPolicy {
            open_signup: true,
            ..AccountPolicy::default()
        })
        .build()
        .await;
    let admin = h.admin().await;
    let (_, sam) = crate::common::user(&h, &admin, "sam", json!({})).await;
    let long = format!("  {}", "é".repeat(100_000));
    let cut = "é".repeat(80);
    let clients = async |token: &str| -> Vec<String> {
        h.get("/api/v1/me/sessions", Some(token))
            .await
            .json_ok()
            .as_array()
            .unwrap()
            .iter()
            .map(|d| d["client"].as_str().unwrap().to_owned())
            .collect()
    };

    let login = async |client: &str| {
        h.post(
            "/api/v1/auth/login",
            None,
            json!({"username": "sam", "password": crate::common::PASSWORD, "client": client}),
        )
        .await
        .json_ok()
    };
    login(&long).await;
    login("   ").await;
    let names = clients(&sam).await;
    assert!(names.contains(&cut), "sign-in: {} names", names.len());
    assert!(names.iter().all(|c| c.chars().count() <= 80));
    assert!(names.contains(&"unknown".to_owned()), "a blank one");

    let signup = h
        .post(
            "/api/v1/auth/signup",
            None,
            json!({"username": "riley", "password": "riley-password", "client": long}),
        )
        .await
        .json_at(StatusCode::CREATED);
    let riley = signup["token"].as_str().unwrap();
    assert_eq!(clients(riley).await, [cut.as_str()], "sign-up");

    let start = h
        .post(
            "/api/v1/auth/quick-connect",
            None,
            json!({"deviceName": "TV", "client": long}),
        )
        .await
        .json_ok();
    h.post(
        "/api/v1/me/quick-connect",
        Some(riley),
        json!({"code": start["code"]}),
    )
    .await
    .json_ok();
    let tv = h
        .post(
            "/api/v1/auth/quick-connect/poll",
            None,
            json!({"secret": start["secret"]}),
        )
        .await
        .json_ok();
    assert_eq!(
        clients(tv["token"].as_str().unwrap()).await,
        [cut.as_str(), cut.as_str()],
        "quick connect"
    );
}

/// An invite keeps working when the server changes after it was made: a library of its list
/// that is deleted leaves the list, and a role that got full library access gives it.
#[tokio::test]
async fn an_invite_outlives_changes_to_its_libraries_and_role() {
    let h = harness().await;
    let admin = h.admin().await;
    let mut libraries = Vec::new();
    for name in ["Films", "Shows"] {
        let (id, _) = crate::common::movie(&h, name).await;
        libraries.push(id);
    }
    let role = crate::common::role(&h, &admin, json!({"name": "Friends"})).await;
    let invite = async |access: &str| {
        h.post(
            "/api/v1/invites",
            Some(&admin),
            json!({"roleId": role, "libraryAccess": access, "libraryIds": libraries, "maxUses": 5}),
        )
        .await
        .json_at(StatusCode::CREATED)["token"]
            .clone()
    };
    let own = invite("own").await;
    let plus = invite("role_plus").await;
    let signup = async |name: &str, token: &Value| {
        let r = h
            .post(
                "/api/v1/auth/signup",
                None,
                json!({"username": name, "password": "user-password", "inviteToken": token}),
            )
            .await;
        r.json_at(StatusCode::CREATED)["user"].clone()
    };

    let r = h
        .delete(&format!("/api/v1/libraries/{}", libraries[0]), Some(&admin))
        .await;
    assert!(r.status.is_success(), "{}", r.text());
    let sam = signup("sam", &own).await;
    assert_eq!(sam["allLibraries"], false);
    assert_eq!(sam["libraryIds"], json!([libraries[1]]));
    let invites = h.get("/api/v1/invites", Some(&admin)).await.json_ok();
    assert_eq!(invites[1]["ownLibraryIds"], json!([libraries[1]]));

    let r = h
        .patch(
            &format!("/api/v1/roles/{role}"),
            Some(&admin),
            json!({"permissions": ["manage_libraries"]}),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    for (name, token) in [("riley", &own), ("kim", &plus)] {
        let user = signup(name, token).await;
        assert_eq!(user["allLibraries"], true, "{name}");
        assert_eq!(user["libraryAccess"], "role", "{name}");
    }
}

/// A refused username, password, email address or library folder has a code of its own, so a
/// form can show it at its field without reading the message.
#[tokio::test]
async fn each_refused_field_has_its_code() {
    let h = harness().await;
    let refused = async |method: Method, path: &str, token: Option<&str>, body: Value| {
        let r = h.send(method, path, token, Some(body.clone()), &[]).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{path} {body}");
        r.json()["code"].as_str().unwrap().to_owned()
    };
    let good = "a good password";
    let setup = async |username: &str, password: &str| {
        refused(
            Method::POST,
            "/api/v1/setup",
            None,
            json!({"setupToken": crate::common::SETUP_TOKEN, "username": username, "password": password}),
        )
        .await
    };
    assert_eq!(setup("Jane Smith", good).await, "invalid_username");
    assert_eq!(setup("jane", "short").await, "invalid_password");

    let token = h.admin().await;
    let admin = Some(token.as_str());
    h.set_policy(|p| {
        p.open_signup = true;
        p.verify_email = true;
    });
    let long = "x".repeat(1025);
    for (path, token) in [("/api/v1/users", admin), ("/api/v1/auth/signup", None)] {
        for (username, password, email, code) in [
            ("Jane Smith", good, "jane@example.com", "invalid_username"),
            ("jane", "short", "jane@example.com", "invalid_password"),
            (
                "jane",
                long.as_str(),
                "jane@example.com",
                "invalid_password",
            ),
            ("jane", good, "jane@", "invalid_email"),
        ] {
            let body = json!({"username": username, "password": password, "email": email});
            assert_eq!(
                refused(Method::POST, path, token, body).await,
                code,
                "{path}"
            );
        }
    }
    let sam = user(&h, &token, "sam", None).await;
    let sam = format!("/api/v1/users/{sam}");
    for (method, path, token, body, code) in [
        (
            Method::POST,
            "/api/v1/auth/signup",
            None,
            json!({"username": "jane", "password": good}),
            "invalid_email",
        ),
        (
            Method::PATCH,
            sam.as_str(),
            admin,
            json!({"password": "short"}),
            "invalid_password",
        ),
        (
            Method::PATCH,
            &sam,
            admin,
            json!({"email": "sam@"}),
            "invalid_email",
        ),
        (
            Method::PATCH,
            "/api/v1/me",
            admin,
            json!({"email": "me@"}),
            "invalid_email",
        ),
        (
            Method::PUT,
            "/api/v1/auth/password",
            admin,
            json!({"currentPassword": crate::common::ADMIN_PASSWORD, "newPassword": "short"}),
            "invalid_password",
        ),
        (
            Method::POST,
            "/api/v1/auth/password-reset/confirm",
            None,
            json!({"token": "any", "newPassword": "short"}),
            "invalid_password",
        ),
        (
            Method::POST,
            "/api/v1/invites",
            admin,
            json!({"email": "friend@"}),
            "invalid_email",
        ),
        // Something else about the same requests keeps the general code.
        (
            Method::POST,
            "/api/v1/users",
            admin,
            json!({"username": "jane", "password": good, "roleId": 9999}),
            "bad_request",
        ),
    ] {
        assert_eq!(
            refused(method, path, token, body.clone()).await,
            code,
            "{path} {body}"
        );
    }
    for folder in ["/no/such/folder", "relative"] {
        let body = json!({"name": "Films", "kind": "movies", "paths": [folder]});
        let code = refused(Method::POST, "/api/v1/libraries", admin, body).await;
        assert_eq!(code, "invalid_folder", "{folder}");
    }
}
