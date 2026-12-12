//! Single items: marking watched and unwatched, progress reports, and finding titles by
//! their external ids.

mod common;

use axum::http::StatusCode;
use common::{Harness, movie, role, series, user};
use serde_json::{Value, json};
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

#[tokio::test]
async fn match_answers_visible_titles_in_order() {
    let h = Harness::new().await;
    let admin = h.admin().await;
    let (_, dune) = movie(&h, "Dune").await;
    let (shows, show, [season, _], [episode, ..]) = series(&h, "Show").await;
    for (item, provider, value) in [
        (dune, "tmdb", "438631"),
        (dune, "imdb", "tt1160419"),
        (show, "tmdb", "1399"),
        (season, "tmdb", "5"),
        (episode, "tmdb", "6"),
    ] {
        truckbed_db::items::set_external_id(&h.state.db, item, provider, value)
            .await
            .unwrap();
    }
    let matches = |token: String, items: Value| {
        let h = &h;
        async move {
            let r = h
                .post(
                    "/api/v1/items/match",
                    Some(&token),
                    json!({ "items": items }),
                )
                .await;
            r.json_ok()["matches"].clone()
        }
    };
    let wanted = json!([
        {"kind": "series", "ids": {"tmdb": "1399"}},
        {"kind": "movie", "ids": {"tmdb": "1"}},
        {"kind": "movie", "ids": {"tmdb": "0", "imdb": "tt1160419"}, "extra": true},
        {"kind": "series", "ids": {"tmdb": "438631"}},
        {"kind": "movie", "ids": {"tmdb": "1399"}},
        {"kind": "series", "ids": {"tmdb": "5"}},
        {"kind": "series", "ids": {"tmdb": "6"}},
    ]);
    assert_eq!(
        matches(admin.clone(), wanted.clone()).await,
        json!([show, null, dune, null, null, null, null]),
        "in order; the kind is part of the match; seasons and episodes aren't titles"
    );
    assert_eq!(matches(admin.clone(), json!([])).await, json!([]));

    // A role that sees only the shows library gets null for the movie.
    let viewers = role(
        &h,
        &admin,
        json!({"name": "Shows only", "allLibraries": false, "libraryIds": [shows]}),
    )
    .await;
    let (_, viewer) = user(&h, &admin, "viewer", json!({"roleId": viewers})).await;
    assert_eq!(
        matches(viewer, wanted).await,
        json!([show, null, null, null, null, null, null])
    );
}

#[tokio::test]
async fn match_refuses_what_breaks_the_rules() {
    let h = Harness::new().await;
    let admin = h.admin().await;
    let refused = |body: Value| {
        let (h, admin) = (&h, admin.as_str());
        async move {
            let r = h.post("/api/v1/items/match", Some(admin), body).await;
            r.json_at(StatusCode::BAD_REQUEST)
        }
    };
    let one = json!({"kind": "movie", "ids": {"tmdb": "1"}});
    let fifty_one = json!({ "items": vec![one.clone(); 51] });
    assert!(
        refused(fifty_one).await["message"]
            .as_str()
            .unwrap()
            .contains("50")
    );
    let fifty = h
        .post(
            "/api/v1/items/match",
            Some(&admin),
            json!({ "items": vec![one.clone(); 50] }),
        )
        .await;
    assert_eq!(fifty.json_ok()["matches"].as_array().unwrap().len(), 50);

    for body in [
        json!({"items": [{"kind": "episode", "ids": {"tmdb": "1"}}]}),
        json!({"items": [{"kind": "movie", "ids": {"TMDB": "1"}}]}),
        json!({"items": [{"kind": "movie", "ids": {"": "1"}}]}),
        json!({"items": [{"kind": "movie", "ids": {("a".repeat(33)): "1"}}]}),
        json!({"items": [{"kind": "movie", "ids": {"tmdb": ""}}]}),
        json!({"items": [{"kind": "movie", "ids": {"tmdb": "1".repeat(65)}}]}),
        json!({"items": [{"kind": "movie", "ids": {"tmdb": 1}}]}),
        json!({"items": [{"kind": "movie", "ids": {"a": "1", "b": "1", "c": "1", "d": "1", "e": "1", "f": "1", "g": "1", "h": "1", "i": "1"}}]}),
        json!({"items": "no"}),
    ] {
        let error = refused(body.clone()).await;
        assert_eq!(error["code"], "bad_request", "{body}");
        assert!(
            error["message"].as_str().is_some_and(|m| !m.is_empty()),
            "{body}"
        );
    }

    let r = h
        .post("/api/v1/items/match", None, json!({ "items": [one] }))
        .await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED);
}
