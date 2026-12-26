//! Paused converted playbacks: only the paused timeout, the viewer or an admin ends one whose
//! player is there, also at the very start of a title, and one whose player has gone ends by
//! itself. A title that has finished is ended by its player, which frees its slot.

use std::time::Duration;

use axum::http::StatusCode;
use serde_json::{Value, json};
use truckbed_api::playbacks::{PlaybackPolicy, reap};
use truckbed_core::events::Event;

use crate::common::{Harness, movie, user, wait_for};
use crate::messages::{report, report_at};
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
    stay_paused_at(h, token, item, session, 4_000, minutes).await;
}

/// [`stay_paused`] with the player at `position_ms`.
async fn stay_paused_at(
    h: &Harness,
    token: &str,
    item: i64,
    session: &str,
    position_ms: i64,
    minutes: u32,
) {
    for minute in 1..=minutes {
        pass(h, MINUTE).await;
        reap(&h.state).await;
        let answer = report_at(h, token, item, session, "paused", position_ms).await;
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

/// Starting one more conversion must be refused: every slot is taken.
pub async fn refused(h: &Harness, token: &str, item: i64) {
    let mut body = crate::common::direct();
    body["forceTranscode"] = json!(true);
    let uri = format!("/api/v1/items/{item}/playback");
    let answer = h.post(&uri, Some(token), body).await;
    assert_eq!(
        answer.status,
        StatusCode::SERVICE_UNAVAILABLE,
        "{}",
        answer.text()
    );
}

/// What the server keeps of the account's watching of `item`.
async fn watch_state(h: &Harness, token: &str, item: i64) -> Value {
    let uri = format!("/api/v1/items/{item}");
    let detail = h.get(&uri, Some(token)).await.json_ok();
    json!({
        "positionMs": detail["userData"]["positionMs"],
        "played": detail["userData"]["played"],
        "playCount": detail["playCount"],
        "lastPlayedAt": detail["lastPlayedAt"],
    })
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
    refused(&h, &admin, film).await;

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

/// What the player does when a title has played to its end: the last report, then the end.
#[tokio::test]
async fn a_finished_conversion_its_player_ends_frees_its_slot_at_once() {
    let h = with_idle_ffmpeg().await;
    let admin = h.admin().await;
    let (_, film) = movie(&h, "Film").await;
    let (_, viewer) = user(&h, &admin, "viewer", json!({})).await;
    h.state.playbacks.set_policy(PlaybackPolicy {
        history_min_seconds: 0,
        ..PlaybackPolicy::default()
    });
    let finished = convert(&h, &viewer, film, None).await;
    let mut others = Vec::new();
    for _ in 0..3 {
        others.push(convert(&h, &admin, film, None).await);
    }
    let last_report = async || {
        let uri = format!("/api/v1/items/{film}/progress");
        let body = json!({"positionMs": 6_000_000, "durationMs": 6_000_000, "sessionId": finished, "state": "paused"});
        h.post(&uri, Some(&viewer), body).await.json_ok()
    };
    report(&h, &viewer, film, &finished, "playing").await;
    let answer = last_report().await;
    assert_eq!(
        (&answer["played"], &answer["sessionEnded"]),
        (&json!(true), &json!(false)),
        "{answer}"
    );
    refused(&h, &admin, film).await;

    let uri = format!("/api/v1/playback/{finished}");
    let ended = h.delete(&uri, Some(&viewer)).await;
    assert_eq!(ended.status, StatusCode::NO_CONTENT, "{}", ended.text());
    others.push(convert(&h, &admin, film, None).await);
    assert!(listed(&h, &admin, &finished).await.is_none());

    // A report that comes after the end, or a second end, changes nothing.
    let late = last_report().await;
    assert_eq!(
        (&late["sessionEnded"], &late["stopReason"], &late["played"]),
        (&json!(true), &Value::Null, &json!(true)),
        "{late}"
    );
    let again = h.delete(&uri, Some(&viewer)).await;
    assert_eq!(again.status, StatusCode::NOT_FOUND, "{}", again.text());
    assert!(listed(&h, &admin, &finished).await.is_none());

    // Watched, once, and in the history to its end.
    let state = watch_state(&h, &viewer, film).await;
    assert_eq!(
        (&state["played"], &state["playCount"], &state["positionMs"]),
        (&json!(true), &json!(1), &json!(0)),
        "{state}"
    );
    h.state.playbacks.flush().await;
    let history = h.get("/api/v1/me/history", Some(&viewer)).await.json_ok();
    let entries = history["entries"].as_array().unwrap();
    assert_eq!(entries.len(), 1, "{history}");
    assert_eq!(entries[0]["positionMs"], 6_000_000, "{history}");
    for session in &others {
        h.delete(&format!("/api/v1/playback/{session}"), Some(&admin))
            .await;
    }
}

#[tokio::test]
async fn a_conversion_paused_at_its_very_start_is_held_and_ends_with_the_reason() {
    let h = with_idle_ffmpeg().await;
    let admin = h.admin().await;
    let (_, film) = movie(&h, "Film").await;
    h.state.playbacks.set_policy(PlaybackPolicy {
        paused_timeout_minutes: 30,
        ..PlaybackPolicy::default()
    });
    let session = convert(&h, &admin, film, None).await;
    report_at(&h, &admin, film, &session, "paused", 0).await;
    stay_paused_at(&h, &admin, film, &session, 0, 29).await;
    let row = listed(&h, &admin, &session).await.unwrap();
    assert_eq!(
        (&row["state"], &row["positionMs"]),
        (&json!("paused"), &json!(0)),
        "{row}"
    );
    let mut others = Vec::new();
    for _ in 0..3 {
        others.push(convert(&h, &admin, film, None).await);
    }
    refused(&h, &admin, film).await;

    pass(&h, MINUTE + Duration::from_secs(1)).await;
    reap(&h.state).await;
    let answer = report_at(&h, &admin, film, &session, "paused", 0).await;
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
async fn a_title_paused_at_its_very_start_leaves_no_trace() {
    let h = with_idle_ffmpeg().await;
    let admin = h.admin().await;
    let (_, fresh) = movie(&h, "Fresh").await;
    let (_, started) = movie(&h, "Started").await;
    // Half an hour in, on another day: opened from the start this time.
    let half_an_hour = json!({"positionMs": 1_800_000, "durationMs": 6_000_000});
    h.post(
        &format!("/api/v1/items/{started}/progress"),
        Some(&admin),
        half_an_hour,
    )
    .await
    .json_ok();
    let mut events = h.state.bus.subscribe();

    for item in [started, fresh] {
        let before = watch_state(&h, &admin, item).await;
        let session = convert(&h, &admin, item, None).await;
        let answer = report_at(&h, &admin, item, &session, "paused", 0).await;
        assert_eq!(
            (&answer["positionMs"], &answer["played"]),
            (&before["positionMs"], &before["played"]),
            "{answer}"
        );
        stay_paused_at(&h, &admin, item, &session, 0, 3).await;
        h.delete(&format!("/api/v1/playback/{session}"), Some(&admin))
            .await;
        assert_eq!(watch_state(&h, &admin, item).await, before);
    }
    // Published before the answers, so any would be waiting already.
    let progress = std::iter::from_fn(|| events.try_recv().ok())
        .find(|e| matches!(**e, Event::PlaybackProgress { .. }));
    assert!(progress.is_none(), "{progress:?}");

    let resume = h.get("/api/v1/items/resume", Some(&admin)).await.json_ok();
    let rows: Vec<&Value> = resume.as_array().unwrap().iter().collect();
    assert_eq!(rows.len(), 1, "{resume}");
    assert_eq!(rows[0]["id"], started, "{resume}");
    h.state.playbacks.flush().await;
    let history = h.get("/api/v1/me/history", Some(&admin)).await.json_ok();
    assert_eq!(history["entries"], json!([]), "{history}");
}
