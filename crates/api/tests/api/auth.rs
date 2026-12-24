//! Setup, the sign-in throttle and the signed-in account's own credentials: first-run
//! setup, attempts sent together, changing the password.

use crate::common::{ADMIN_PASSWORD, Harness, PASSWORD, Resp, SETUP_TOKEN, user};
use crate::notifications::drain;
use axum::http::{Method, StatusCode};
use serde_json::json;
use truckbed_core::events::Event;
use truckbed_db::sqlx;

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

/// How many of `answers` have each status, sorted.
fn count_statuses(answers: &[Resp]) -> Vec<(StatusCode, usize)> {
    let mut counts = std::collections::BTreeMap::new();
    for r in answers {
        *counts.entry(r.status).or_insert(0) += 1;
    }
    counts.into_iter().collect()
}

/// The sign-in lockouts published since the last call.
fn lockouts(rx: &mut truckbed_events::Receiver) -> Vec<Event> {
    drain(rx)
        .into_iter()
        .filter(|e| matches!(e, Event::SignInLockedOut { .. }))
        .collect()
}

/// Wrong passwords sent together: exactly as many as the limit are looked at. Each one waits
/// for the database and the password hash, so a check that counted only afterwards would let
/// them all through.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn simultaneous_sign_ins_get_exactly_the_limit() {
    let h = Harness::builder().login_attempts(5).build().await;
    let admin = h.admin().await;
    let (sam, _) = user(&h, &admin, "sam", json!({})).await;
    let mut rx = h.state.bus.subscribe();
    for (name, user_id) in [("sam", Some(sam)), ("nobody", None)] {
        let answers =
            futures::future::join_all((0..20).map(|_| h.login(name, "wrong password"))).await;
        assert_eq!(
            count_statuses(&answers),
            [
                (StatusCode::UNAUTHORIZED, 5),
                (StatusCode::TOO_MANY_REQUESTS, 15)
            ],
            "{name}"
        );
        for r in &answers {
            assert_eq!(
                r.headers.contains_key("retry-after"),
                r.status == StatusCode::TOO_MANY_REQUESTS
            );
        }
        assert_eq!(
            lockouts(&mut rx),
            [Event::SignInLockedOut {
                name: name.into(),
                address: None,
                user_id,
            }],
            "announced once"
        );
    }
}

/// The right password among wrong ones from the same address gets in, and its attempt is
/// given back: the address still has the failures it had left.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_right_password_among_wrong_ones_uses_up_no_attempt() {
    let h = Harness::builder().login_attempts(4).build().await;
    h.admin().await;
    let from_one_address = async |name: &str, password: &str| {
        h.send(
            Method::POST,
            "/api/v1/auth/login",
            None,
            Some(json!({"username": name, "password": password})),
            &[("x-forwarded-for", "203.0.113.7")],
        )
        .await
    };
    let (a, right, b) = tokio::join!(
        from_one_address("one", "wrong"),
        from_one_address("admin", ADMIN_PASSWORD),
        from_one_address("two", "wrong"),
    );
    assert_eq!(right.status, StatusCode::OK, "{}", right.text());
    for wrong in [a, b] {
        assert_eq!(wrong.status, StatusCode::UNAUTHORIZED, "{}", wrong.text());
    }
    // Two of the address's four failures are left.
    for name in ["three", "four"] {
        let r = from_one_address(name, "wrong").await;
        assert_eq!(r.status, StatusCode::UNAUTHORIZED, "{name}: {}", r.text());
    }
    let r = from_one_address("admin", ADMIN_PASSWORD).await;
    assert_eq!(r.status, StatusCode::TOO_MANY_REQUESTS, "{}", r.text());
}

/// Guesses sent together under an account's two names share its limit, and once it is
/// reached the right password gets the same 401 as a wrong one.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_account_locked_under_both_names_refuses_the_right_password() {
    let h = Harness::builder().login_attempts(4).build().await;
    let admin = h.admin().await;
    let (sam, _) = user(&h, &admin, "sam", json!({})).await;
    sqlx::query("UPDATE users SET email = 'sam@example.com', email_verified = 1 WHERE id = ?")
        .bind(sam)
        .execute(h.state.db.pool())
        .await
        .unwrap();
    let mut rx = h.state.bus.subscribe();
    let names = ["sam", "sam@example.com", "sam", "sam@example.com"];
    let answers = futures::future::join_all(names.map(|name| h.login(name, "wrong"))).await;
    assert_eq!(count_statuses(&answers), [(StatusCode::UNAUTHORIZED, 4)]);
    assert_eq!(lockouts(&mut rx).len(), 1, "the account's lock");
    let wrong = answers[0].text();
    for name in ["sam", "sam@example.com"] {
        let r = h.login(name, PASSWORD).await;
        assert_eq!(r.status, StatusCode::UNAUTHORIZED, "{name}");
        assert_eq!(r.text(), wrong, "{name}: answered like a wrong password");
    }
    assert_eq!(lockouts(&mut rx), []);
}

/// A typed name that looks like the throttle's own name for an account is only a name: wrong
/// passwords for it don't count against the account.
#[tokio::test]
async fn a_typed_name_cant_lock_an_account_by_its_id() {
    let h = Harness::new().await;
    let admin = h.admin().await;
    let (sam, _) = user(&h, &admin, "sam", json!({})).await;
    for name in [
        format!("#{sam}"),
        format!("account:{sam}"),
        format!("a:{sam}"),
    ] {
        for _ in 0..3 {
            let r = h.login(&name, "wrong").await;
            assert_eq!(r.status, StatusCode::UNAUTHORIZED, "{name}: {}", r.text());
        }
        let r = h.login(&name, "wrong").await;
        assert_eq!(r.status, StatusCode::TOO_MANY_REQUESTS, "{name}");
        let r = h.login("sam", PASSWORD).await;
        assert_eq!(r.status, StatusCode::OK, "after {name}: {}", r.text());
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn simultaneous_wrong_current_passwords_get_exactly_the_limit() {
    let h = Harness::new().await;
    let admin = h.admin().await;
    let answers = futures::future::join_all((0..20).map(|_| {
        h.put(
            "/api/v1/auth/password",
            Some(&admin),
            json!({"currentPassword": "not my password", "newPassword": "a brand new password"}),
        )
    }))
    .await;
    assert_eq!(
        count_statuses(&answers),
        [
            (StatusCode::FORBIDDEN, 5),
            (StatusCode::TOO_MANY_REQUESTS, 15)
        ]
    );
}
