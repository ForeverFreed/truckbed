//! Watch state of single items: marking watched and unwatched, and progress reports.

mod common;

use common::{Harness, movie, series};
use serde_json::json;
use truckbed_core::events::Event;
use truckbed_db::sqlx;

#[tokio::test]
async fn marking_played_answers_what_the_lists_show() {
    let h = Harness::new().await;
    let admin = h.admin().await;
    let (lib, show, [season1, _], _) = series(&h, "Show").await;
    let (h, admin) = (&h, admin.as_str());
    let played = |id: i64| async move {
        h.post(
            &format!("/api/v1/items/{id}/played"),
            Some(admin),
            json!({}),
        )
        .await
        .json_ok()["played"]
            .clone()
    };
    let unplayed = |id: i64| async move {
        h.delete(&format!("/api/v1/items/{id}/played"), Some(admin))
            .await
            .json_ok()["played"]
            .clone()
    };
    assert_eq!(played(show).await, true);
    assert_eq!(unplayed(season1).await, false);
    assert_eq!(
        played(season1).await,
        true,
        "season 1 is watched again; season 2 still is"
    );

    // A season without episodes has nothing to watch: it stays unwatched, as lists show it.
    let empty: i64 = sqlx::query_scalar(
        "INSERT INTO items (library_id, parent_id, kind, identity, title, sort_title,
             index_number, created_at, updated_at)
         VALUES (?, ?, 'season', 'season:Show:3', 'Season 3', 'season 3', 3, 0, 0)
         RETURNING id",
    )
    .bind(lib)
    .bind(show)
    .fetch_one(h.state.db.pool())
    .await
    .unwrap();
    assert_eq!(played(empty).await, false);
}

#[tokio::test]
async fn progress_events_carry_the_stored_position() {
    let h = Harness::new().await;
    let admin = h.admin().await;
    let (_, item) = movie(&h, "Film").await;
    let mut events = h.state.bus.subscribe();
    let r = h
        .post(
            &format!("/api/v1/items/{item}/progress"),
            Some(&admin),
            json!({"positionMs": -5000}),
        )
        .await;
    assert_eq!(r.json_ok()["positionMs"], 0);
    // The event is published before the answer, so it is waiting already.
    let position = std::iter::from_fn(|| events.try_recv().ok()).find_map(|e| match *e {
        Event::PlaybackProgress {
            item_id,
            position_ms,
            ..
        } if item_id == item => Some(position_ms),
        _ => None,
    });
    assert_eq!(position, Some(0), "the position the database holds");
}
