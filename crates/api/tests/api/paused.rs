//! Paused converted playbacks: only the paused timeout, the viewer or an admin ends one whose
//! player is there, and one whose player has gone ends by itself.

use std::time::Duration;

use axum::http::StatusCode;
use serde_json::{Value, json};
use truckbed_api::playbacks::{PlaybackPolicy, reap};

use crate::common::{Harness, movie, user, wait_for};
use crate::messages::report;
use crate::ownership::{convert, with_idle_ffmpeg};

/// How long the server gets for its next round of housekeeping, which comes every 5 s.
const ROUND: Duration = Duration::from_secs(20);
const MINUTE: Duration = Duration::from_secs(60);

/// Lets `by` pass on both clocks the server measures playbacks with, without waiting.
async fn pass(h: &Harness, by: Duration) {
    h.state.playbacks.skip_ahead(by);
    tokio::time::pause();
    tokio::time::advance(by).await;
    tokio::time::resume();
}

/// Lets `minutes` pass while the player of `session` reports every minute that it is paused.
/// Every answer must say the playback is live.
async fn stay_paused(h: &Harness, token: &str, item: i64, session: &str, minutes: u32) {
    for minute in 1..=minutes {
        pass(h, MINUTE).await;
        reap(&h.state).await;
        let answer = report(h, token, item, session, "paused").await;
        assert_eq!(
            answer["sessionEnded"], false,
            "after {minute} minutes paused: {answer}"
        );
    }
}

/// `GET /playback`'s row for `session`, if it is live.
async fn listed(h: &Harness, admin: &str, session: &str) -> Option<Value> {
    let list = h.get("/api/v1/playback", Some(admin)).await.json_ok();
    let rows = list.as_array().unwrap();
    rows.iter().find(|p| p["id"] == session).cloned()
}

/// Waits until `session` has ended by itself.
async fn wait_until_gone(h: &Harness, admin: &str, session: &str) {
    wait_for("the playback to end", ROUND, async || {
        reap(&h.state).await;
        match listed(h, admin, session).await {
            None => Ok(()),
            Some(row) => Err(row.to_string()),
        }
    })
    .await;
}

/// How many of a playback's renditions have an encoder running.
fn encoders(row: &Value) -> usize {
    let renditions = row["renditions"].as_array().unwrap();
    renditions.iter().filter(|r| r["active"] == true).count()
}

/// Waits until `session` runs `count` encoders.
async fn wait_for_encoders(h: &Harness, admin: &str, session: &str, count: usize) {
    wait_for("the encoders to start or stop", ROUND, async || {
        let row = listed(h, admin, session).await.ok_or("it ended")?;
        match encoders(&row) {
            n if n == count => Ok(()),
            n => Err(format!("{n} encoders run, not {count}")),
        }
    })
    .await;
}

#[tokio::test]
async fn a_paused_conversion_stays_with_its_slot_and_one_whose_player_went_ends() {
    let h = with_idle_ffmpeg().await;
    let admin = h.admin().await;
    let (_, film) = movie(&h, "Film").await;
    let (_, viewer) = user(&h, &admin, "viewer", json!({})).await;
    let paused = convert(&h, &viewer, film, None).await;
    let gone = convert(&h, &viewer, film, None).await;
    for session in [&paused, &gone] {
        report(&h, &viewer, film, session, "playing").await;
        report(&h, &viewer, film, session, "paused").await;
    }

    // Twice the idle time. The other player crashed: nothing more comes from it.
    stay_paused(&h, &viewer, film, &paused, 10).await;
    wait_until_gone(&h, &admin, &gone).await;
    wait_for_encoders(&h, &admin, &paused, 0).await;
    let row = listed(&h, &admin, &paused).await.unwrap();
    assert_eq!(
        (&row["state"], &row["positionMs"]),
        (&json!("paused"), &json!(4_000)),
        "{row}"
    );

    // It holds one of the four slots, without an encoder; the other one's is free again.
    let mut others = Vec::new();
    for _ in 0..3 {
        others.push(convert(&h, &admin, film, None).await);
    }
    let mut body = crate::common::direct();
    body["forceTranscode"] = json!(true);
    let uri = format!("/api/v1/items/{film}/playback");
    let refused = h.post(&uri, Some(&admin), body).await;
    assert_eq!(
        refused.status,
        StatusCode::SERVICE_UNAVAILABLE,
        "{}",
        refused.text()
    );

    // The player goes on: its request starts an encoder, though every slot is taken. (This
    // one writes nothing, so the request itself is never answered.)
    let rendition = row["renditions"][0]["id"].as_str().unwrap();
    let segment = format!("/api/v1/playback/{paused}/{rendition}/50.m4s");
    tokio::select! {
        answer = h.get(&segment, Some(&viewer)) => panic!("answered {}", answer.status),
        () = wait_for_encoders(&h, &admin, &paused, 1) => {}
    }
    for session in others.iter().chain([&paused]) {
        h.delete(&format!("/api/v1/playback/{session}"), Some(&admin))
            .await;
    }
}

#[tokio::test]
async fn a_conversion_paused_too_long_ends_with_the_reason() {
    let h = with_idle_ffmpeg().await;
    let admin = h.admin().await;
    let (_, film) = movie(&h, "Film").await;
    h.state.playbacks.set_policy(PlaybackPolicy {
        paused_timeout_minutes: 30,
        ..PlaybackPolicy::default()
    });
    let session = convert(&h, &admin, film, None).await;
    report(&h, &admin, film, &session, "playing").await;
    report(&h, &admin, film, &session, "paused").await;
    stay_paused(&h, &admin, film, &session, 29).await;

    pass(&h, MINUTE + Duration::from_secs(1)).await;
    reap(&h.state).await;
    let answer = report(&h, &admin, film, &session, "paused").await;
    assert_eq!(
        (&answer["sessionEnded"], &answer["stopReason"]),
        (&json!(true), &json!("paused_timeout")),
        "{answer}"
    );
    assert!(
        h.state.transcoder.get(&session).is_none(),
        "its slot is free"
    );
}

#[tokio::test]
async fn a_conversion_ends_when_its_paused_player_stops_reporting() {
    let h = with_idle_ffmpeg().await;
    let admin = h.admin().await;
    let (_, film) = movie(&h, "Film").await;
    let session = convert(&h, &admin, film, None).await;
    report(&h, &admin, film, &session, "paused").await;
    stay_paused(&h, &admin, film, &session, 10).await;

    pass(&h, Duration::from_secs(91)).await;
    wait_until_gone(&h, &admin, &session).await;
    let answer = report(&h, &admin, film, &session, "paused").await;
    assert_eq!(
        (&answer["sessionEnded"], &answer["stopReason"]),
        (&json!(true), &Value::Null),
        "it carries on at the next play: {answer}"
    );
}

/// A player has buffer left when it goes on after a pause, so its first request takes a while.
#[tokio::test]
async fn the_idle_time_counts_from_the_end_of_a_pause() {
    let h = with_idle_ffmpeg().await;
    let admin = h.admin().await;
    let (_, film) = movie(&h, "Film").await;
    let session = convert(&h, &admin, film, None).await;
    report(&h, &admin, film, &session, "paused").await;
    // Two that nobody plays, to see housekeeping at work: a round ends what is due one after
    // the other, so once the second is gone the round that ended the first is over.
    stay_paused(&h, &admin, film, &session, 3).await;
    let first = convert(&h, &admin, film, None).await;
    stay_paused(&h, &admin, film, &session, 2).await;
    let second = convert(&h, &admin, film, None).await;
    stay_paused(&h, &admin, film, &session, 2).await;
    report(&h, &admin, film, &session, "playing").await;

    // Its last request is far past the idle time, and its last paused report counts no more.
    pass(&h, Duration::from_secs(100)).await;
    wait_until_gone(&h, &admin, &first).await;
    pass(&h, Duration::from_secs(90)).await;
    wait_until_gone(&h, &admin, &second).await;
    let answer = report(&h, &admin, film, &session, "playing").await;
    assert_eq!(answer["sessionEnded"], false, "{answer}");

    // A player that says it plays but asks for nothing doesn't keep it.
    pass(&h, Duration::from_secs(120)).await;
    wait_until_gone(&h, &admin, &session).await;
}
