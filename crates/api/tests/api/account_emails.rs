//! The links the server emails (address confirmation, password reset): how often one goes
//! out, what a failed one leaves behind, and what the answers give away.

use crate::accounts::{harness, link_token, smtp, user};
use crate::common::Harness;
use axum::http::StatusCode;
use serde_json::json;

const PASSWORD: &str = "user-password";

/// A sender address no email can be made with, so that sending one fails.
fn break_mail(h: &Harness) {
    h.set_policy(|p| p.smtp.as_mut().unwrap().from = "not an address".into());
}

fn repair_mail(h: &Harness) {
    h.set_policy(|p| p.smtp = Some(smtp()));
}

async fn sign_in(h: &Harness, name: &str) -> String {
    h.login(name, PASSWORD).await.json_ok()["token"]
        .as_str()
        .unwrap()
        .to_owned()
}

/// The addresses emails went to since the last call.
fn mailed(h: &Harness) -> Vec<String> {
    h.take_mail().into_iter().map(|m| m.to).collect()
}

/// Someone who corrects a mistyped address gets a link at the right one at once. The limit is
/// per address.
#[tokio::test]
async fn a_corrected_address_gets_its_link_at_once() {
    let h = harness().await;
    let admin = h.admin().await;
    user(&h, &admin, "sam", None).await;
    let sam = sign_in(&h, "sam").await;
    let save = async |email: &str| {
        let r = h
            .patch("/api/v1/me", Some(&sam), json!({"email": email}))
            .await;
        assert_eq!(r.json_ok()["emailVerified"], false, "{email}");
    };
    save("smm@example.com").await;
    let typo = link_token(&h.take_mail()[0]);
    save("sam@example.com").await;
    let mail = h.take_mail();
    assert_eq!(mail.len(), 1, "the right address gets a link");
    assert_eq!(mail[0].to, "sam@example.com");

    // The same addresses again: each has its link already.
    save("smm@example.com").await;
    save("Sam@Example.com").await;
    assert_eq!(mailed(&h), [""; 0]);

    let confirm = async |token: &str| {
        h.post("/api/v1/auth/verify-email", None, json!({"token": token}))
            .await
    };
    let r = confirm(&typo).await;
    assert_eq!(r.json_at(StatusCode::NOT_FOUND)["code"], "link_invalid");
    let r = confirm(&link_token(&mail[0])).await;
    assert_eq!(r.status, StatusCode::NO_CONTENT, "{}", r.text());
    let me = h.get("/api/v1/auth/me", Some(&sam)).await.json_ok();
    assert_eq!(me["emailVerified"], true);
}

/// New addresses are limited per account as well: each one gets an email, and may be
/// anyone's. Past the limit the address stays as it was.
#[tokio::test]
async fn new_addresses_are_limited_per_account() {
    let h = harness().await;
    let admin = h.admin().await;
    user(&h, &admin, "sam", None).await;
    let sam = sign_in(&h, "sam").await;
    let save = async |body: serde_json::Value| h.patch("/api/v1/me", Some(&sam), body).await;
    for n in 0..10 {
        let r = save(json!({"email": format!("a{n}@example.com")})).await;
        assert_eq!(r.status, StatusCode::OK, "{n}: {}", r.text());
    }
    let r = save(json!({"email": "a10@example.com"})).await;
    assert_eq!(r.status, StatusCode::TOO_MANY_REQUESTS, "{}", r.text());
    assert_eq!(h.take_mail().len(), 10);
    let r = save(json!({"displayName": "Sam"})).await;
    assert_eq!(r.json_ok()["email"], "a9@example.com");
}

/// An email that couldn't be sent isn't one that went out: trying again sends one.
#[tokio::test]
async fn a_failed_email_doesnt_count_as_sent() {
    let h = harness().await;
    let admin = h.admin().await;
    let sam = user(&h, &admin, "sam", Some("sam@example.com")).await;
    let reset = async || {
        h.post(
            &format!("/api/v1/users/{sam}/password-reset"),
            Some(&admin),
            json!({}),
        )
        .await
    };
    let before = reset().await;
    assert_eq!(before.status, StatusCode::ACCEPTED, "{}", before.text());
    let first = link_token(&h.take_mail()[0]);
    // Long enough ago for another one.
    truckbed_db::sqlx::query("UPDATE email_tokens SET created_at = created_at - 300000")
        .execute(h.state.db.pool())
        .await
        .unwrap();
    break_mail(&h);
    let failed = reset().await;
    assert_eq!(
        failed.json_at(StatusCode::BAD_GATEWAY)["code"],
        "email_failed"
    );
    repair_mail(&h);
    let again = reset().await;
    assert_eq!(again.status, StatusCode::ACCEPTED, "{}", again.text());
    let second = link_token(&h.take_mail()[0]);
    let use_link = async |token: &str| {
        h.post(
            "/api/v1/auth/password-reset/confirm",
            None,
            json!({"token": token, "newPassword": "a-brand-new-password"}),
        )
        .await
        .status
    };
    assert_eq!(use_link(&first).await, StatusCode::NOT_FOUND, "replaced");
    assert_eq!(use_link(&second).await, StatusCode::NO_CONTENT);

    // The same for the link an account waits for: signing in sends it once email works.
    h.set_policy(|p| {
        p.open_signup = true;
        p.verify_email = true;
    });
    break_mail(&h);
    h.post(
        "/api/v1/auth/signup",
        None,
        json!({"username": "riley", "password": PASSWORD, "email": "riley@example.com"}),
    )
    .await;
    let r = h.login("riley", PASSWORD).await;
    assert_eq!(
        r.json_at(StatusCode::BAD_GATEWAY)["code"],
        "email_failed",
        "it doesn't point at a link that was never sent"
    );
    repair_mail(&h);
    let r = h.login("riley", PASSWORD).await;
    assert_eq!(
        r.json_at(StatusCode::FORBIDDEN)["code"],
        "email_not_verified"
    );
    assert_eq!(mailed(&h), ["riley@example.com"]);
}

/// Reset emails asked for at the same moment: one goes out.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn simultaneous_reset_emails_send_one() {
    let h = harness().await;
    let admin = h.admin().await;
    let sam = user(&h, &admin, "sam", Some("sam@example.com")).await;
    let url = format!("/api/v1/users/{sam}/password-reset");
    let answers =
        futures::future::join_all((0..20).map(|_| h.post(&url, Some(&admin), json!({})))).await;
    let with = |status: StatusCode| answers.iter().filter(|r| r.status == status).count();
    assert_eq!(
        (
            with(StatusCode::ACCEPTED),
            with(StatusCode::TOO_MANY_REQUESTS)
        ),
        (1, 19)
    );
    assert_eq!(mailed(&h), ["sam@example.com"]);
}

/// Signing up works when the confirmation email doesn't: the account is there, the answer
/// says the link wasn't sent, and signing in sends one.
#[tokio::test]
async fn a_sign_up_whose_email_fails_says_so_and_keeps_the_account() {
    let h = harness().await;
    let admin = h.admin().await;
    h.set_policy(|p| p.verify_email = true);
    let invite = h
        .post("/api/v1/invites", Some(&admin), json!({"maxUses": 2}))
        .await
        .json_at(StatusCode::CREATED);
    let signup = async |name: &str| {
        h.post(
            "/api/v1/auth/signup",
            None,
            json!({"username": name, "password": PASSWORD, "email": format!("{name}@example.com"),
                   "inviteToken": invite["token"]}),
        )
        .await
    };
    break_mail(&h);
    let r = signup("sam").await;
    assert_eq!(
        r.json_at(StatusCode::ACCEPTED),
        json!({"email": "sam@example.com", "emailSent": false})
    );
    repair_mail(&h);
    let r = signup("riley").await;
    assert_eq!(
        r.json_at(StatusCode::ACCEPTED),
        json!({"email": "riley@example.com", "emailSent": true})
    );
    assert_eq!(mailed(&h), ["riley@example.com"]);

    let r = h.login("sam", PASSWORD).await;
    assert_eq!(
        r.json_at(StatusCode::FORBIDDEN)["code"],
        "email_not_verified"
    );
    let mail = h.take_mail();
    let r = h
        .post(
            "/api/v1/auth/verify-email",
            None,
            json!({"token": link_token(&mail[0])}),
        )
        .await;
    assert_eq!(r.json_ok()["user"]["username"], "sam");
}
