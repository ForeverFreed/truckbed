//! A sign-in step that is under way when the database fails: the failure isn't the caller's,
//! so what they were given to finish the step with still works.

use axum::http::{Method, StatusCode};
use serde_json::{Value, json};
use truckbed_auth::mfa;
use truckbed_db::accounts;

use crate::accounts::{HOST, ORIGIN, SoftAuthenticator, harness};
use crate::common::{Harness, PASSWORD, Resp, user};
use crate::turns::failing_at;

/// Sends the same request again until none of its turns at the database is left to fail: each
/// answer but the last is a 500. `body` makes the request's body for one attempt.
async fn survives(h: &Harness, uri: &str, body: impl Fn(usize) -> Value) -> Resp {
    for turn in 0.. {
        let (r, failed) = failing_at(h, turn, h.post(uri, None, body(turn))).await;
        if !failed {
            assert!(turn > 0, "{uri} never came to the database");
            return r;
        }
        let what = format!("{uri}, turn {turn} failed: {}", r.text());
        assert_eq!(r.status, StatusCode::INTERNAL_SERVER_ERROR, "{what}");
    }
    unreachable!("a request has an end")
}

#[tokio::test]
async fn a_challenge_outlives_a_database_error() {
    let h = harness().await;
    let admin = h.admin().await;
    let (sam, _) = user(&h, &admin, "sam", json!({})).await;
    let db = &h.state.db;
    assert!(accounts::begin_totp(db, sam, b"secret").await.unwrap());
    // One for each attempt: a code is used up as soon as it was right.
    let codes = mfa::new_recovery_codes();
    let hashes: Vec<_> = codes.iter().map(|c| mfa::hash_recovery_code(c)).collect();
    assert!(accounts::enable_totp(db, sam, &hashes).await.unwrap());

    let challenge = h.login("sam", PASSWORD).await;
    let challenge = challenge.json_at(StatusCode::ACCEPTED);
    let answer = |turn: usize| json!({"mfaToken": challenge["mfaToken"], "code": codes[turn]});
    // As often as wrong codes would end it: these don't count as any.
    for _ in 0..5 {
        let ask = h.post("/api/v1/auth/login/mfa", None, answer(0));
        let (r, failed) = failing_at(&h, 0, ask).await;
        assert!(failed, "it never came to the database");
        assert_eq!(r.status, StatusCode::INTERNAL_SERVER_ERROR, "{}", r.text());
    }
    let r = survives(&h, "/api/v1/auth/login/mfa", answer).await;
    assert_eq!(r.json_ok()["user"]["username"], "sam");
    // Used once it signed someone in.
    let again = h.post("/api/v1/auth/login/mfa", None, answer(codes.len() - 1));
    let again = again.await.json_at(StatusCode::UNAUTHORIZED);
    assert_eq!(again["code"], "mfa_expired");
}

/// The browser is asked for the passkey again, with options of their own for each attempt:
/// what has to survive is the challenge the password earned.
#[tokio::test]
async fn a_challenge_outlives_a_database_error_with_a_passkey() {
    let h = harness().await;
    let admin = h.admin().await;
    let (_, token) = user(&h, &admin, "sam", json!({})).await;
    let browser = [("origin", ORIGIN), ("host", HOST)];
    let send = |uri, token, body| h.send(Method::POST, uri, token, Some(body), &browser);
    let mut key = SoftAuthenticator::new();
    let body = json!({"password": PASSWORD});
    let start = send("/api/v1/me/passkeys/start", Some(&token), body).await;
    let start = start.json_ok();
    let body = json!({"ceremony": start["ceremony"], "credential": key.create(&start["options"])});
    let added = send("/api/v1/me/passkeys/finish", Some(&token), body).await;
    added.json_at(StatusCode::CREATED);

    let challenge = h.login("sam", PASSWORD).await;
    let challenge = challenge.json_at(StatusCode::ACCEPTED);
    for turn in 0.. {
        let body = json!({"mfaToken": challenge["mfaToken"]});
        let start = send("/api/v1/auth/passkey/start", None, body).await;
        assert_eq!(
            start.status,
            StatusCode::OK,
            "turn {turn}: {}",
            start.text()
        );
        let start = start.json();
        let body = json!({"ceremony": start["ceremony"], "credential": key.get(&start["options"])});
        let finish = send("/api/v1/auth/passkey/finish", None, body);
        let (r, failed) = failing_at(&h, turn, finish).await;
        if !failed {
            assert!(turn > 0, "it never came to the database");
            assert_eq!(r.json_ok()["user"]["username"], "sam");
            break;
        }
        assert_eq!(r.status, StatusCode::INTERNAL_SERVER_ERROR, "{}", r.text());
    }
    let body = json!({"mfaToken": challenge["mfaToken"]});
    let again = send("/api/v1/auth/passkey/start", None, body).await;
    let again = again.json_at(StatusCode::UNAUTHORIZED);
    assert_eq!(again["code"], "mfa_expired");
}

#[tokio::test]
async fn an_approved_code_outlives_a_database_error() {
    let h = harness().await;
    let admin = h.admin().await;
    let (_, token) = user(&h, &admin, "sam", json!({})).await;
    let started = h.post("/api/v1/auth/quick-connect", None, json!({})).await;
    let started = started.json_ok();
    let approve = json!({"code": started["code"]});
    let approved = h.post("/api/v1/me/quick-connect", Some(&token), approve);
    approved.await.json_ok();

    let poll = |_| json!({"secret": started["secret"]});
    let r = survives(&h, "/api/v1/auth/quick-connect/poll", poll).await;
    assert_eq!(r.json_ok()["user"]["username"], "sam");
    let again = h.post("/api/v1/auth/quick-connect/poll", None, poll(0));
    let again = again.await.json_at(StatusCode::NOT_FOUND);
    assert_eq!(again["code"], "quick_connect_expired");
}
