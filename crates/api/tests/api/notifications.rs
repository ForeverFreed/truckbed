//! Notifications end to end: destinations through the API (secrets write-only), Send test,
//! the events notifications need being published where they happen, and delivery to local
//! fake services. Nothing here reaches the internet.

use std::time::Duration;

use crate::common::{Harness, PASSWORD, wait_for};
use axum::http::StatusCode;
use serde_json::{Value, json};
use truckbed_api::accounts::AccountPolicy;
use truckbed_auth::mail::{SmtpConfig, SmtpSecurity};
use truckbed_core::events::Event;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

const DESTINATIONS: &str = "/api/v1/notifications/destinations";

fn smtp() -> SmtpConfig {
    SmtpConfig {
        host: "smtp.example.com".into(),
        port: 587,
        security: SmtpSecurity::StartTls,
        username: None,
        password: None,
        from: "TruckBed <truckbed@example.com>".into(),
    }
}

/// A fake service that takes every POST its more specific mocks don't answer.
async fn service() -> MockServer {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200))
        .with_priority(u8::MAX)
        .mount(&server)
        .await;
    server
}

/// The requests the fake service got to `p`, once there are `n`.
async fn posted(server: &MockServer, p: &str, n: usize) -> Vec<Request> {
    wait_for(
        &format!("{n} requests to {p}"),
        Duration::from_secs(10),
        async || {
            let got: Vec<Request> = server
                .received_requests()
                .await
                .unwrap_or_default()
                .into_iter()
                .filter(|r| r.url.path() == p)
                .collect();
            if got.len() >= n {
                Ok(got)
            } else {
                Err(format!("{} so far", got.len()))
            }
        },
    )
    .await
}

async fn webhook(h: &Harness, admin: &str, name: &str, url: &str, events: Value) -> i64 {
    let r = h
        .post(
            DESTINATIONS,
            Some(admin),
            json!({"name": name, "kind": "webhook", "secret": url, "events": events}),
        )
        .await;
    r.json_at(StatusCode::CREATED)["id"].as_i64().unwrap()
}

/// Every event waiting on a bus receiver.
pub fn drain(rx: &mut truckbed_events::Receiver) -> Vec<Event> {
    std::iter::from_fn(|| rx.try_recv().ok())
        .map(|e| (*e).clone())
        .collect()
}

#[tokio::test]
async fn destinations_need_manage_settings_and_keep_their_secret_to_themselves() {
    let h = Harness::new().await;
    let admin = h.admin().await;
    let (_, viewer) = crate::common::user(&h, &admin, "viewer", json!({})).await;
    assert_eq!(
        h.get(DESTINATIONS, Some(&viewer)).await.status,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        h.get("/api/v1/notifications/options", Some(&viewer))
            .await
            .status,
        StatusCode::FORBIDDEN
    );

    let secret = "https://discord.example.com/api/webhooks/1/s3cret-token-value";
    let created = h
        .post(
            DESTINATIONS,
            Some(&admin),
            json!({
                "name": "  Den  ",
                "kind": "discord",
                "secret": secret,
                // Duplicates go; the order is the server's.
                "events": ["scan_failed", "playback_started", "scan_failed"],
                // Fields of other kinds are left out.
                "topic": "ignored",
            }),
        )
        .await;
    let body = created.json_at(StatusCode::CREATED);
    let id = body["id"].as_i64().unwrap();
    assert_eq!(body["name"], "Den");
    assert_eq!(body["kind"], "discord");
    assert_eq!(body["enabled"], true);
    assert_eq!(body["events"], json!(["playback_started", "scan_failed"]));
    assert_eq!(body["secretSet"], true);
    assert_eq!(body["topic"], Value::Null);
    assert_eq!(body["lastError"], Value::Null);
    let list = h.get(DESTINATIONS, Some(&admin)).await;
    assert_eq!(list.status, StatusCode::OK);
    assert!(!list.text().contains("s3cret"), "{}", list.text());
    assert!(!created.text().contains("s3cret"));

    // An edit without the secret keeps it.
    let edited = h
        .patch(
            &format!("{DESTINATIONS}/{id}"),
            Some(&admin),
            json!({"name": "Attic", "enabled": false, "secret": ""}),
        )
        .await;
    let body = edited.json_ok();
    assert_eq!(
        (body["name"].as_str(), body["enabled"].as_bool()),
        (Some("Attic"), Some(false))
    );
    assert_eq!(body["secretSet"], true);
    let stored = truckbed_db::notifications::get(&h.state.db, id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(stored.secret.as_deref(), Some(secret));
    // ...and one with a secret replaces it.
    h.patch(
        &format!("{DESTINATIONS}/{id}"),
        Some(&admin),
        json!({"secret": "https://discord.example.com/api/webhooks/2/other"}),
    )
    .await
    .json_ok();
    let stored = truckbed_db::notifications::get(&h.state.db, id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        stored.secret.as_deref(),
        Some("https://discord.example.com/api/webhooks/2/other")
    );
    assert_eq!(
        h.patch(
            &format!("{DESTINATIONS}/{id}"),
            Some(&viewer),
            json!({"name": "Mine"})
        )
        .await
        .status,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        h.post(
            DESTINATIONS,
            Some(&admin),
            json!({"name": "attic", "kind": "webhook", "secret": "http://10.0.0.2/hook"})
        )
        .await
        .status,
        StatusCode::CONFLICT,
        "names are unique without case"
    );

    assert_eq!(
        h.delete(&format!("{DESTINATIONS}/{id}"), Some(&admin))
            .await
            .status,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        h.delete(&format!("{DESTINATIONS}/{id}"), Some(&admin))
            .await
            .status,
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn each_kind_says_what_it_needs() {
    let h = Harness::new().await;
    let admin = h.admin().await;
    let bad = [
        (
            json!({"name": "a", "kind": "discord"}),
            "enter the webhook URL",
        ),
        (
            json!({"name": "a", "kind": "webhook", "secret": "file:///etc/passwd"}),
            "only http and https",
        ),
        (
            json!({"name": "a", "kind": "ntfy", "serverUrl": "https://ntfy.sh"}),
            "enter the ntfy topic",
        ),
        (
            json!({"name": "a", "kind": "ntfy", "serverUrl": "https://ntfy.sh", "topic": "a b"}),
            "letters, digits",
        ),
        (
            json!({"name": "a", "kind": "telegram", "secret": "not a token", "chatId": "1"}),
            "bot token",
        ),
        (
            json!({"name": "a", "kind": "telegram", "secret": "1:abc", "chatId": "me"}),
            "chat id",
        ),
        (
            json!({"name": "a", "kind": "email", "email": "owner@example.com"}),
            "email isn't set up",
        ),
        (
            json!({"name": " ", "kind": "webhook", "secret": "http://x.example/"}),
            "needs a name",
        ),
    ];
    for (body, says) in bad {
        let r = h.post(DESTINATIONS, Some(&admin), body.clone()).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{body}: {}", r.text());
        assert!(r.text().contains(says), "{body}: {}", r.text());
    }
    let ok = [
        json!({"name": "ntfy", "kind": "ntfy", "serverUrl": "http://ntfy.lan", "topic": "tb-alerts"}),
        json!({"name": "tg", "kind": "telegram", "secret": "123:AAH-x_y", "chatId": "-100123"}),
        json!({"name": "channel", "kind": "telegram", "secret": "123:AAH", "chatId": "@my_channel"}),
    ];
    for body in ok {
        let r = h.post(DESTINATIONS, Some(&admin), body.clone()).await;
        assert_eq!(r.status, StatusCode::CREATED, "{body}: {}", r.text());
    }
    // An ntfy access token is optional: it can be removed; other secrets can't.
    let ntfy = h
        .post(
            DESTINATIONS,
            Some(&admin),
            json!({"name": "ntfy2", "kind": "ntfy", "serverUrl": "http://ntfy.lan", "topic": "t", "secret": "tk_1"}),
        )
        .await
        .json_at(StatusCode::CREATED);
    assert_eq!(ntfy["secretSet"], true);
    let cleared = h
        .patch(
            &format!("{DESTINATIONS}/{}", ntfy["id"]),
            Some(&admin),
            json!({"clearSecret": true}),
        )
        .await
        .json_ok();
    assert_eq!(cleared["secretSet"], false);
    let r = h
        .patch(
            &format!("{DESTINATIONS}/{}", cleared["id"].as_i64().unwrap() - 1),
            Some(&admin),
            json!({"clearSecret": true}),
        )
        .await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST, "{}", r.text());

    // Email is offered once email works.
    let options = h
        .get("/api/v1/notifications/options", Some(&admin))
        .await
        .json_ok();
    assert_eq!(options["emailAvailable"], false);
    let events: Vec<&str> = options["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["event"].as_str().unwrap())
        .collect();
    let all: Vec<&str> = truckbed_core::model::NotificationEvent::ALL
        .iter()
        .map(|e| e.as_str())
        .collect();
    assert_eq!(events, all);
    assert_eq!(options["events"][0]["group"], "playback");
    assert_eq!(
        options["kinds"],
        json!(["discord", "ntfy", "telegram", "email", "webhook"])
    );
    h.set_policy(|p| p.smtp = Some(smtp()));
    assert_eq!(
        h.get("/api/v1/notifications/options", Some(&admin))
            .await
            .json_ok()["emailAvailable"],
        true
    );
    let r = h
        .post(
            DESTINATIONS,
            Some(&admin),
            json!({"name": "mail", "kind": "email", "email": " owner@example.com "}),
        )
        .await;
    assert_eq!(r.json_at(StatusCode::CREATED)["email"], "owner@example.com");
}

#[tokio::test]
async fn send_test_reports_success_or_the_services_error() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/ok"))
        .respond_with(ResponseTemplate::new(204))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/webhooks/9/sekret-sekret-token"))
        .respond_with(
            ResponseTemplate::new(401).set_body_json(json!({"message": "Invalid Webhook Token"})),
        )
        .mount(&server)
        .await;
    let h = Harness::builder()
        .account_policy(AccountPolicy {
            smtp: Some(smtp()),
            ..AccountPolicy::default()
        })
        .build()
        .await;
    let admin = h.admin().await;
    let ok = webhook(&h, &admin, "ok", &format!("{}/ok", server.uri()), json!([])).await;
    let r = h
        .post(
            &format!("{DESTINATIONS}/{ok}/test"),
            Some(&admin),
            json!({}),
        )
        .await;
    assert_eq!(r.json_ok(), json!({"ok": true, "error": null}));
    let sent: Value = posted(&server, "/ok", 1).await[0].body_json().unwrap();
    assert_eq!(sent["type"], "test");
    assert_eq!(sent["title"], "Test notification");
    assert_eq!(sent["text"], "Test can send notifications to “ok”.");

    let bad = h
        .post(
            DESTINATIONS,
            Some(&admin),
            json!({"name": "bad", "kind": "discord", "secret": format!("{}/api/webhooks/9/sekret-sekret-token", server.uri())}),
        )
        .await
        .json_at(StatusCode::CREATED)["id"]
        .as_i64()
        .unwrap();
    let r = h
        .post(
            &format!("{DESTINATIONS}/{bad}/test"),
            Some(&admin),
            json!({}),
        )
        .await;
    assert_eq!(
        r.json_ok(),
        json!({"ok": false, "error": "HTTP 401: Invalid Webhook Token"})
    );

    // Email goes through the server's own mailer.
    let mail = h
        .post(
            DESTINATIONS,
            Some(&admin),
            json!({"name": "mail", "kind": "email", "email": "owner@example.com"}),
        )
        .await
        .json_at(StatusCode::CREATED)["id"]
        .as_i64()
        .unwrap();
    let r = h
        .post(
            &format!("{DESTINATIONS}/{mail}/test"),
            Some(&admin),
            json!({}),
        )
        .await;
    assert_eq!(r.json_ok()["ok"], true);
    let mail = h.take_mail();
    assert_eq!(mail.len(), 1);
    assert_eq!(mail[0].to, "owner@example.com");
    assert_eq!(mail[0].subject, "Test notification");
    assert_eq!(
        h.post(&format!("{DESTINATIONS}/999/test"), Some(&admin), json!({}))
            .await
            .status,
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn a_sign_in_lockout_is_published_once_and_answers_stay_the_same() {
    let h = Harness::builder().login_attempts(3).build().await;
    let admin = h.admin().await;
    let (sam, _) = crate::common::user(&h, &admin, "sam", json!({})).await;
    let mut rx = h.state.bus.subscribe();

    // An account that exists and a name that doesn't get the same answers, and each
    // lockout is announced once, by the failure that starts it.
    let mut answers = Vec::new();
    for name in ["sam", "nobody"] {
        for _ in 0..3 {
            let r = h.login(name, "wrong password").await;
            answers.push((r.status, r.text()));
        }
    }
    assert!(answers.iter().all(|a| *a == answers[0]), "{answers:?}");
    assert_eq!(answers[0].0, StatusCode::UNAUTHORIZED);
    let lockouts: Vec<Event> = drain(&mut rx)
        .into_iter()
        .filter(|e| matches!(e, Event::SignInLockedOut { .. }))
        .collect();
    assert_eq!(
        lockouts,
        [
            Event::SignInLockedOut {
                name: "sam".into(),
                address: None,
                user_id: Some(sam),
            },
            Event::SignInLockedOut {
                name: "nobody".into(),
                address: None,
                user_id: None,
            },
        ]
    );
    // While locked, attempts are refused before they count: no new lockout.
    assert_eq!(
        h.login("nobody", "wrong").await.status,
        StatusCode::TOO_MANY_REQUESTS
    );
    assert!(
        !drain(&mut rx)
            .iter()
            .any(|e| matches!(e, Event::SignInLockedOut { .. }))
    );
}

#[tokio::test]
async fn sign_ups_say_whether_an_invite_was_used() {
    let h = Harness::builder().login_attempts(20).build().await;
    let admin = h.admin().await;
    let mut rx = h.state.bus.subscribe();
    let invite = h
        .post(
            "/api/v1/invites",
            Some(&admin),
            json!({"note": "for Riley"}),
        )
        .await
        .json_at(StatusCode::CREATED);
    let (invite_id, token) = (
        invite["invite"]["id"].as_i64().unwrap(),
        invite["token"].as_str().unwrap().to_owned(),
    );
    let r = h
        .post(
            "/api/v1/auth/signup",
            None,
            json!({"username": "riley", "password": PASSWORD, "inviteToken": token}),
        )
        .await;
    let riley = r.json_at(StatusCode::CREATED)["user"]["id"]
        .as_i64()
        .unwrap();
    h.set_policy(|p| p.open_signup = true);
    let r = h
        .post(
            "/api/v1/auth/signup",
            None,
            json!({"username": "kim", "password": PASSWORD}),
        )
        .await;
    let kim = r.json_at(StatusCode::CREATED)["user"]["id"]
        .as_i64()
        .unwrap();
    // An account made by an admin isn't a sign-up.
    crate::common::user(&h, &admin, "made", json!({})).await;
    let signed_up: Vec<Event> = drain(&mut rx)
        .into_iter()
        .filter(|e| matches!(e, Event::UserSignedUp { .. }))
        .collect();
    assert_eq!(
        signed_up,
        [
            Event::UserSignedUp {
                user_id: riley,
                invite_id: Some(invite_id),
            },
            Event::UserSignedUp {
                user_id: kim,
                invite_id: None,
            },
        ]
    );
}

#[tokio::test]
async fn new_events_reach_only_the_live_feeds_that_may_see_them() {
    use truckbed_api::routes::system::visible;
    let h = Harness::new().await;
    let admin = h.admin().await;
    let (viewer_id, _) = crate::common::user(&h, &admin, "viewer", json!({})).await;
    let viewer = truckbed_db::users::get(&h.state.db, viewer_id)
        .await
        .unwrap()
        .unwrap();
    let owner = truckbed_db::users::get(&h.state.db, 1)
        .await
        .unwrap()
        .unwrap();
    let events = [
        Event::UserSignedUp {
            user_id: viewer_id,
            invite_id: None,
        },
        Event::SignInLockedOut {
            name: "viewer".into(),
            address: None,
            user_id: Some(viewer_id),
        },
        Event::LibraryScanFailed {
            library_id: 1,
            unavailable_folders: 1,
            error: None,
        },
        Event::TranscodeFailed {
            session_id: "s".into(),
            user_id: viewer_id,
            item_id: 1,
            error: "x".into(),
        },
        Event::PluginStopped {
            plugin_id: "p".into(),
            error: "x".into(),
        },
    ];
    for event in &events {
        assert!(visible(&owner, event), "{event:?}");
        assert!(
            !visible(&viewer, event),
            "an ordinary account never sees {event:?}, even about itself"
        );
    }
}

#[tokio::test]
async fn notifications_follow_the_server_and_a_failing_destination_is_a_problem() {
    let server = service().await;
    Mock::given(method("POST"))
        .and(path("/broken/secret-path-1234"))
        .respond_with(ResponseTemplate::new(410).set_body_string("gone"))
        .mount(&server)
        .await;
    let h = Harness::builder().login_attempts(2).build().await;
    let admin = h.admin().await;
    webhook(
        &h,
        &admin,
        "Security",
        &format!("{}/security", server.uri()),
        json!(["sign_in_lockout", "sign_up"]),
    )
    .await;
    let broken = webhook(
        &h,
        &admin,
        "Broken",
        &format!("{}/broken/secret-path-1234", server.uri()),
        json!(["sign_in_lockout"]),
    )
    .await;

    // An attack: the lockout notifies once, however long it goes on.
    for _ in 0..2 {
        h.login("admin", "guess").await;
    }
    let got = posted(&server, "/security", 1).await;
    let body: Value = got[0].body_json().unwrap();
    assert_eq!(body["type"], "sign_in_lockout");
    assert_eq!(body["title"], "Sign-in locked");
    assert_eq!(body["fields"]["name"], "admin");

    // The broken destination is a problem, without its secret path.
    let problem = wait_for("the problem", Duration::from_secs(10), async || {
        let r = h.get("/api/v1/system/problems", Some(&admin)).await;
        let list = r.json_ok();
        list.as_array()
            .unwrap()
            .iter()
            .find(|p| p["code"] == "notification_failing")
            .cloned()
            .ok_or_else(|| list.to_string())
    })
    .await;
    assert_eq!(problem["params"]["destination"], "Broken");
    assert_eq!(problem["params"]["destinationId"], broken.to_string());
    assert_eq!(problem["detail"], "HTTP 410: gone");
    let listed = h.get(DESTINATIONS, Some(&admin)).await.json_ok();
    let row = listed
        .as_array()
        .unwrap()
        .iter()
        .find(|d| d["id"] == broken)
        .unwrap()
        .clone();
    assert_eq!(row["lastError"], "HTTP 410: gone");
    assert!(!listed.to_string().contains("secret-path-1234"));

    // Turning it off clears the problem.
    h.patch(
        &format!("{DESTINATIONS}/{broken}"),
        Some(&admin),
        json!({"enabled": false}),
    )
    .await
    .json_ok();
    let problems = h
        .get("/api/v1/system/problems", Some(&admin))
        .await
        .json_ok();
    assert!(
        !problems
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p["code"] == "notification_failing"),
        "{problems}"
    );

    // More guessing while the lock lasts: no second notification (the sign-up that follows
    // is the next one the service gets).
    for _ in 0..3 {
        h.login("admin", "guess").await;
    }
    h.set_policy(|p| p.open_signup = true);
    h.post(
        "/api/v1/auth/signup",
        None,
        json!({"username": "newbie", "password": PASSWORD}),
    )
    .await
    .json_at(StatusCode::CREATED);
    let got = posted(&server, "/security", 2).await;
    let second: Value = got[1].body_json().unwrap();
    assert_eq!(second["type"], "sign_up");
    assert_eq!(second["text"], "newbie signed up.");
    assert_eq!(got.len(), 2);
}

/// A saved access token goes only to the server it was entered for: whoever changes the
/// address enters the token again, or removes it.
#[tokio::test]
async fn an_ntfy_token_isnt_sent_to_an_address_it_wasnt_entered_for() {
    let h = Harness::new().await;
    let admin = h.admin().await;
    let elsewhere = service().await;
    let created = h
        .post(
            DESTINATIONS,
            Some(&admin),
            json!({"name": "ntfy", "kind": "ntfy", "serverUrl": "http://ntfy.example",
                   "topic": "alerts", "secret": "tk_saved"}),
        )
        .await
        .json_at(StatusCode::CREATED);
    let url = format!("{DESTINATIONS}/{}", created["id"]);
    let change = async |body: Value| h.patch(&url, Some(&admin), body).await;
    let test = async || {
        h.post(&format!("{url}/test"), Some(&admin), json!({}))
            .await
            .json_ok()
    };

    for body in [
        json!({"serverUrl": elsewhere.uri()}),
        json!({"serverUrl": elsewhere.uri(), "secret": " "}),
        // Another scheme sends the token in the clear, or to another service on the host.
        json!({"serverUrl": "https://ntfy.example"}),
        json!({"serverUrl": "http://ntfy.example:8080"}),
    ] {
        let r = change(body.clone()).await;
        assert_eq!(
            r.json_at(StatusCode::BAD_REQUEST)["code"],
            "secret_required",
            "{body}: {}",
            r.text()
        );
    }
    let list = h.get(DESTINATIONS, Some(&admin)).await.json_ok();
    assert_eq!(list[0]["serverUrl"], "http://ntfy.example/", "unchanged");

    // The same address, written differently, and other fields keep the token.
    let same = change(json!({"serverUrl": " HTTP://NTFY.example ", "topic": "news"})).await;
    assert_eq!(same.json_ok()["secretSet"], true);
    assert_eq!(same.json()["topic"], "news");

    // With the token removed, or entered again, the address can change.
    let removed = change(json!({"serverUrl": elsewhere.uri(), "clearSecret": true})).await;
    assert_eq!(removed.json_ok()["secretSet"], false);
    assert_eq!(test().await["ok"], true);
    let got = posted(&elsewhere, "/", 1).await;
    assert!(got[0].headers.get("authorization").is_none());
    let added = change(json!({"secret": "tk_other"})).await;
    assert_eq!(added.json_ok()["secretSet"], true);
    let moved = change(json!({"serverUrl": "http://ntfy.example", "secret": "tk_new"})).await;
    assert_eq!(moved.json_ok()["secretSet"], true);
    let back = change(json!({"serverUrl": elsewhere.uri(), "secret": "tk_entered"})).await;
    assert_eq!(back.json_ok()["secretSet"], true);
    assert_eq!(test().await["ok"], true);
    let got = posted(&elsewhere, "/", 2).await;
    assert_eq!(got[1].headers["authorization"], "Bearer tk_entered");
}
