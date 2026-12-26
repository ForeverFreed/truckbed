//! Messages to players: who may send them, how they reach the viewer (once, in the next
//! progress answer, with an event to the viewer only), stopping with a message, the paused
//! timeout, and the last event every live feed gets when the server stops.

use std::time::Duration;

use crate::common::{Harness, movie, next_frame, open_events, read_until, role, start, user};
use axum::http::StatusCode;
use serde_json::{Value, json};
use truckbed_api::playbacks::PlaybackPolicy;

/// A progress report on `session` with `state`; the answer's body.
pub async fn report(h: &Harness, token: &str, item: i64, session: &str, state: &str) -> Value {
    report_at(h, token, item, session, state, 4_000).await
}

/// [`report`] with the player at `position_ms`.
pub async fn report_at(
    h: &Harness,
    token: &str,
    item: i64,
    session: &str,
    state: &str,
    position_ms: i64,
) -> Value {
    h.post(
        &format!("/api/v1/items/{item}/progress"),
        Some(token),
        json!({"positionMs": position_ms, "sessionId": session, "state": state}),
    )
    .await
    .json_ok()
}

async fn message(h: &Harness, token: &str, session: &str, text: &str) -> StatusCode {
    h.post(
        &format!("/api/v1/playback/{session}/message"),
        Some(token),
        json!({ "text": text }),
    )
    .await
    .status
}

fn texts(answer: &Value) -> Vec<&str> {
    answer["messages"]
        .as_array()
        .unwrap_or_else(|| panic!("no messages list: {answer}"))
        .iter()
        .map(|m| m["text"].as_str().unwrap())
        .collect()
}

/// An account whose role holds only `manage_users`, and a viewer with no permission.
async fn supervisor_and_viewer(h: &Harness, admin: &str) -> (String, i64, String) {
    let supervisors = role(
        h,
        admin,
        json!({"name": "Supervisors", "permissions": ["manage_users"]}),
    )
    .await;
    let (_, supervisor) = user(
        h,
        admin,
        "supervisor",
        json!({"roleId": supervisors, "displayName": "Sam"}),
    )
    .await;
    let (viewer_id, viewer) = user(h, admin, "viewer", json!({})).await;
    (supervisor, viewer_id, viewer)
}

#[tokio::test]
async fn a_message_reaches_the_viewer_once_in_the_next_progress_answer() {
    let h = Harness::new().await;
    let admin = h.admin().await;
    let (_, film) = movie(&h, "Film").await;
    let (supervisor, viewer_id, viewer) = supervisor_and_viewer(&h, &admin).await;
    let session = start(&h, &viewer, film, None).await;
    report(&h, &viewer, film, &session, "playing").await;

    let mut viewer_feed = open_events(&h, &viewer, "").await;
    let mut admin_feed = open_events(&h, &admin, "").await;
    // Spaces at either end are trimmed.
    assert_eq!(
        message(&h, &supervisor, &session, "  Dinner is ready  ").await,
        StatusCode::NO_CONTENT
    );

    // The viewer's feed says a message is waiting, without its text.
    let seen = read_until(&mut viewer_feed, |seen| {
        seen.iter()
            .any(|(name, data)| name == "server" && data["type"] == "playback_message")
    })
    .await;
    let event = &seen.last().unwrap().1;
    assert_eq!(
        event,
        &json!({"type": "playback_message", "sessionId": session, "userId": viewer_id})
    );

    // The next report brings it, once.
    let answer = report(&h, &viewer, film, &session, "playing").await;
    assert_eq!(answer["sessionEnded"], false, "{answer}");
    let got = &answer["messages"][0];
    assert_eq!(texts(&answer), ["Dinner is ready"]);
    assert_eq!(got["senderName"], "Sam");
    assert!(
        got["id"].is_i64() && got["sentAt"].as_i64().unwrap() > 0,
        "{got}"
    );
    assert_eq!(answer["stopReason"], Value::Null);
    assert!(
        texts(&report(&h, &viewer, film, &session, "playing").await).is_empty(),
        "sent once"
    );

    // Someone else who manages users sees the pause that came after, but not the message.
    report(&h, &viewer, film, &session, "paused").await;
    let seen = read_until(&mut admin_feed, |seen| {
        seen.iter()
            .any(|(name, data)| name == "server" && data["type"] == "playback_paused")
    })
    .await;
    assert!(
        !seen
            .iter()
            .any(|(_, data)| data["type"] == "playback_message"),
        "{seen:?}"
    );
}

#[tokio::test]
async fn who_may_send_messages_and_stop_with_one() {
    let h = Harness::new().await;
    let admin = h.admin().await;
    let (_, film) = movie(&h, "Film").await;
    let (supervisor, _, viewer) = supervisor_and_viewer(&h, &admin).await;
    let own = start(&h, &viewer, film, None).await;
    let admins = start(&h, &admin, film, None).await;

    // Without `manage_users`, not even to one's own playback.
    assert_eq!(
        message(&h, &viewer, &own, "hi").await,
        StatusCode::FORBIDDEN
    );
    for (uri, body) in [
        (
            "/api/v1/playback/messages".to_owned(),
            json!({"text": "hi"}),
        ),
        (format!("/api/v1/playback/{own}/stop"), json!({})),
    ] {
        let r = h.post(&uri, Some(&viewer), body).await;
        assert_eq!(r.status, StatusCode::FORBIDDEN, "{uri}: {}", r.text());
    }

    // With it, to anyone's, an Admin's too.
    assert_eq!(
        message(&h, &supervisor, &admins, "from Sam").await,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        message(&h, &supervisor, "no-such-session", "hi").await,
        StatusCode::NOT_FOUND
    );
    let r = h
        .post(
            &format!("/api/v1/playback/{admins}/stop"),
            Some(&supervisor),
            json!({"message": "Time for bed"}),
        )
        .await;
    assert_eq!(r.status, StatusCode::NO_CONTENT, "{}", r.text());
    let r = h
        .post(
            &format!("/api/v1/playback/{admins}/stop"),
            Some(&supervisor),
            json!({}),
        )
        .await;
    assert_eq!(r.status, StatusCode::NOT_FOUND, "stopped already");
}

#[tokio::test]
async fn messages_are_one_to_500_characters_after_trimming() {
    let h = Harness::new().await;
    let admin = h.admin().await;
    let (_, film) = movie(&h, "Film").await;
    let (_, viewer) = user(&h, &admin, "viewer", json!({})).await;
    let session = start(&h, &viewer, film, None).await;
    let longest = "é".repeat(500);
    for (text, status) in [
        ("", StatusCode::BAD_REQUEST),
        ("   \n ", StatusCode::BAD_REQUEST),
        (&*"x".repeat(501), StatusCode::BAD_REQUEST),
        (&*format!("  {longest}  "), StatusCode::NO_CONTENT),
    ] {
        assert_eq!(
            message(&h, &admin, &session, text).await,
            status,
            "{} chars",
            text.chars().count()
        );
        let r = h
            .post(
                "/api/v1/playback/messages",
                Some(&admin),
                json!({"text": text}),
            )
            .await;
        let expected = if status == StatusCode::NO_CONTENT {
            StatusCode::OK
        } else {
            status
        };
        assert_eq!(r.status, expected, "{}", r.text());
    }
    // A stop's message has the same bounds; a refused stop leaves the playback playing.
    let r = h
        .post(
            &format!("/api/v1/playback/{session}/stop"),
            Some(&admin),
            json!({"message": "x".repeat(501)}),
        )
        .await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST, "{}", r.text());
    let answer = report(&h, &viewer, film, &session, "playing").await;
    assert_eq!(answer["sessionEnded"], false);
    assert_eq!(texts(&answer), [longest.as_str(), longest.as_str()]);
}

#[tokio::test]
async fn a_message_to_everyone_watching_says_how_many_got_it() {
    let h = Harness::new().await;
    let admin = h.admin().await;
    let (_, film) = movie(&h, "Film").await;
    let (_, one) = user(&h, &admin, "one", json!({})).await;
    let (_, two) = user(&h, &admin, "two", json!({})).await;
    let everyone = async |text: &str| {
        h.post(
            "/api/v1/playback/messages",
            Some(&admin),
            json!({ "text": text }),
        )
        .await
        .json_ok()
    };
    assert_eq!(everyone("nobody's watching").await, json!({"sent": 0}));

    let first = start(&h, &one, film, None).await;
    let second = start(&h, &two, film, None).await;
    assert_eq!(everyone("Server update tonight").await, json!({"sent": 2}));
    // A change of stream before the next report keeps it.
    let replaced = start(&h, &two, film, Some(&second)).await;
    assert_eq!(
        texts(&report(&h, &one, film, &first, "playing").await),
        ["Server update tonight"]
    );
    assert!(texts(&report(&h, &two, film, &second, "playing").await).is_empty());
    assert_eq!(
        texts(&report(&h, &two, film, &replaced, "playing").await),
        ["Server update tonight"]
    );
}

#[tokio::test]
async fn a_stop_with_a_message_tells_the_viewer_why() {
    let h = Harness::new().await;
    let admin = h.admin().await;
    let (_, film) = movie(&h, "Film").await;
    let (_, viewer) = user(&h, &admin, "viewer", json!({})).await;
    let mut bus = h.state.bus.subscribe();

    // An unread message and the stop's own both reach the player.
    let session = start(&h, &viewer, film, None).await;
    assert_eq!(
        message(&h, &admin, &session, "Heads up").await,
        StatusCode::NO_CONTENT
    );
    let r = h
        .post(
            &format!("/api/v1/playback/{session}/stop"),
            Some(&admin),
            json!({"message": " Bandwidth is needed for a backup "}),
        )
        .await;
    assert_eq!(r.status, StatusCode::NO_CONTENT, "{}", r.text());
    let answer = report(&h, &viewer, film, &session, "playing").await;
    assert_eq!(
        (
            &answer["sessionEnded"],
            &answer["sessionStopped"],
            &answer["stopReason"]
        ),
        (&json!(true), &json!(true), &json!("stopped")),
        "{answer}"
    );
    assert_eq!(
        answer["stopMessage"]["text"],
        "Bandwidth is needed for a backup"
    );
    assert_eq!(answer["stopMessage"]["senderName"], "admin");
    assert_eq!(texts(&answer), ["Heads up"]);
    let again = report(&h, &viewer, film, &session, "playing").await;
    assert_eq!(again["stopReason"], "stopped", "told again");
    assert!(texts(&again).is_empty(), "messages are sent once");
    let mut stopped = false;
    while let Ok(event) = bus.try_recv() {
        stopped |= matches!(&*event, truckbed_core::events::Event::PlaybackStopped { session_id, .. } if *session_id == session);
    }
    assert!(stopped, "playback_stopped is published");

    // Without a message, the stop is told without one.
    for body in [json!({}), json!({"message": "  "})] {
        let session = start(&h, &viewer, film, None).await;
        let uri = format!("/api/v1/playback/{session}/stop");
        let r = h.post(&uri, Some(&admin), body.clone()).await;
        assert_eq!(r.status, StatusCode::NO_CONTENT, "{body}: {}", r.text());
        let answer = report(&h, &viewer, film, &session, "playing").await;
        assert_eq!(
            (&answer["stopReason"], &answer["stopMessage"]),
            (&json!("stopped"), &Value::Null),
            "{body}: {answer}"
        );
    }

    // One's own playback ends without anyone having stopped it, an admin's too.
    for token in [&viewer, &admin] {
        let session = start(&h, token, film, None).await;
        let r = h
            .delete(&format!("/api/v1/playback/{session}"), Some(token))
            .await;
        assert_eq!(r.status, StatusCode::NO_CONTENT, "{}", r.text());
        let answer = report(&h, token, film, &session, "playing").await;
        assert_eq!(
            (&answer["sessionEnded"], &answer["stopReason"]),
            (&json!(true), &Value::Null),
            "{answer}"
        );
    }
}

#[tokio::test]
async fn a_playback_paused_too_long_ends_and_the_viewer_is_told() {
    let h = Harness::new().await;
    let admin = h.admin().await;
    let (_, film) = movie(&h, "Film").await;
    let (_, viewer) = user(&h, &admin, "viewer", json!({})).await;
    h.state.playbacks.set_policy(PlaybackPolicy {
        paused_timeout_minutes: 30,
        ..PlaybackPolicy::default()
    });
    let session = start(&h, &viewer, film, None).await;
    let playing = start(&h, &admin, film, None).await;
    report(&h, &admin, film, &playing, "playing").await;
    report(&h, &viewer, film, &session, "playing").await;
    report(&h, &viewer, film, &session, "paused").await;

    // Reports keep coming while paused (as they do every 10 s); the time counts from the pause.
    for minutes in [10, 10, 9] {
        h.state
            .playbacks
            .skip_ahead(Duration::from_secs(minutes * 60));
        report(&h, &viewer, film, &session, "paused").await;
        report(&h, &admin, film, &playing, "playing").await;
        truckbed_api::playbacks::reap(&h.state).await;
    }
    assert_eq!(
        report(&h, &viewer, film, &session, "paused").await["sessionEnded"],
        false,
        "29 minutes"
    );
    h.state.playbacks.skip_ahead(Duration::from_secs(60 + 1));
    truckbed_api::playbacks::reap(&h.state).await;

    let answer = report(&h, &viewer, film, &session, "paused").await;
    assert_eq!(
        (
            &answer["sessionEnded"],
            &answer["sessionStopped"],
            &answer["stopReason"],
            &answer["stopMessage"]
        ),
        (
            &json!(true),
            &json!(false),
            &json!("paused_timeout"),
            &Value::Null
        ),
        "{answer}"
    );
    // The playback that kept playing goes on.
    assert_eq!(
        report(&h, &admin, film, &playing, "playing").await["sessionEnded"],
        false
    );
    let list = h.get("/api/v1/playback", Some(&admin)).await.json_ok();
    let ids: Vec<&str> = list
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, [playing.as_str()]);
}

#[tokio::test]
async fn every_live_feed_gets_a_last_event_when_the_server_stops() {
    let h = Harness::new().await;
    let admin = h.admin().await;
    let (_, viewer) = user(&h, &admin, "viewer", json!({})).await;
    h.state.playbacks.set_policy(PlaybackPolicy {
        shutdown_message: Some("Back in five minutes".into()),
        ..PlaybackPolicy::default()
    });
    let mut feeds = vec![
        open_events(&h, &viewer, "").await,
        open_events(&h, &admin, "?logs=true").await,
    ];
    h.state.lifecycle.begin_shutdown();
    for feed in &mut feeds {
        let seen = read_until(feed, |seen| seen.iter().any(|(name, _)| name == "server")).await;
        assert_eq!(
            seen.iter().find(|(name, _)| name == "server").unwrap().1,
            json!({"type": "server_stopping", "restart": false, "message": "Back in five minutes"}),
            "{seen:?}"
        );
        // Then the stream ends.
        while let Some(frame) = next_frame(feed).await {
            assert!(!frame.contains("event: server"), "after the last: {frame}");
        }
    }
}

#[tokio::test]
async fn a_restart_says_so_in_the_last_event() {
    let h = Harness::builder().restartable().build().await;
    let admin = h.admin().await;
    let mut feed = open_events(&h, &admin, "").await;
    assert!(h.state.lifecycle.request_restart());
    h.state.lifecycle.begin_shutdown();
    let seen = read_until(&mut feed, |seen| {
        seen.iter().any(|(name, _)| name == "server")
    })
    .await;
    assert_eq!(
        seen.iter().find(|(name, _)| name == "server").unwrap().1,
        json!({"type": "server_stopping", "restart": true, "message": null})
    );
    while next_frame(&mut feed).await.is_some() {}
}
