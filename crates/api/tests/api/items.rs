//! Items: marking one or many watched and unwatched, progress reports, and finding titles by
//! their external ids.

use std::cell::Cell;
use std::collections::BTreeSet;

use crate::common::{Harness, Resp, movie, role, series, user};
use axum::http::StatusCode;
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
        {"kind": "movie", "ids": {"tmdb": "0", "imdb": "tt1160419"}},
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

/// Marks `ids` watched or unwatched in one request.
async fn mark(h: &Harness, token: &str, ids: &[i64], played: bool) -> Resp {
    let body = json!({"ids": ids, "played": played});
    h.post("/api/v1/items/bulk/played", Some(token), body).await
}

/// How many titles are marked watched, for everyone.
async fn marked(h: &Harness) -> i64 {
    sqlx::query_scalar("SELECT COUNT(*) FROM user_item_data WHERE played")
        .fetch_one(h.state.db.pool())
        .await
        .unwrap()
}

/// The harness's database has one connection, handed out in turn: this reader gets it between
/// any two transactions of the request.
#[tokio::test]
async fn many_titles_are_marked_in_one_step() {
    let h = Harness::new().await;
    let admin = h.admin().await;
    let mut ids = Vec::new();
    for n in 0..30 {
        ids.push(movie(&h, &format!("Film {n}")).await.1);
    }
    let all = ids.len() as i64;
    for (played, before, after) in [(true, 0, all), (false, all, 0)] {
        let done = Cell::new(false);
        let request = async {
            let answer = mark(&h, &admin, &ids, played).await;
            done.set(true);
            answer.json_ok()
        };
        let reader = async {
            let mut seen = BTreeSet::new();
            while !done.get() {
                seen.insert(marked(&h).await);
            }
            seen
        };
        let (answer, seen) = futures::future::join(request, reader).await;
        assert_eq!(answer, json!({"succeeded": ids, "failed": []}));
        assert!(
            seen.contains(&before),
            "it read during the request: {seen:?}"
        );
        assert!(
            seen.iter().all(|n| [before, after].contains(n)),
            "half of the request was there to see: {seen:?}"
        );
        assert_eq!(marked(&h).await, after);
    }
}

#[tokio::test]
async fn a_mark_that_cannot_be_written_leaves_none_of_its_request() {
    let h = Harness::new().await;
    let admin = h.admin().await;
    let (_, first) = movie(&h, "First").await;
    let (_, second) = movie(&h, "Second").await;
    // Stands in for a disk that fills up in the middle.
    let full = format!(
        "CREATE TRIGGER full BEFORE INSERT ON user_item_data WHEN NEW.item_id = {second}
         BEGIN SELECT RAISE(ABORT, 'full'); END"
    );
    sqlx::query(sqlx::AssertSqlSafe(full))
        .execute(h.state.db.pool())
        .await
        .unwrap();
    let mut events = h.state.bus.subscribe();
    let answer = mark(&h, &admin, &[first, second], true).await;
    let error = answer.json_at(StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(error["code"], "internal");
    assert_eq!(marked(&h).await, 0);
    assert!(events.try_recv().is_err(), "nobody hears of it either");
}

/// The answer names every id that was sent, in order, and each title that was marked is an
/// event.
#[tokio::test]
async fn marking_many_answers_for_each_title() {
    let h = Harness::new().await;
    let admin = h.admin().await;
    let (films, film) = movie(&h, "Film").await;
    let (shows, show, [season, _], [first, _, third, _]) = series(&h, "Show").await;
    let (_, hidden) = movie(&h, "Hidden").await;
    let (_, gone) = movie(&h, "Gone").await;
    let missing = "UPDATE items SET missing_since = 1 WHERE id IN (?, ?)";
    sqlx::query(missing)
        .bind(gone)
        .bind(third)
        .execute(h.state.db.pool())
        .await
        .unwrap();
    let sees = json!({"name": "Some", "allLibraries": false, "libraryIds": [films, shows]});
    let some = role(&h, &admin, sees).await;
    let (viewer_id, viewer) = user(&h, &admin, "viewer", json!({"roleId": some})).await;
    sqlx::query("UPDATE items SET library_id = ? WHERE id = ?")
        .bind(films)
        .bind(gone)
        .execute(h.state.db.pool())
        .await
        .unwrap();

    let mut events = h.state.bus.subscribe();
    let sent = [show, hidden, film, 999_999, season, first, gone, film];
    let answer = mark(&h, &viewer, &sent, true).await.json_ok();
    let refused = |id: i64| json!({"id": id, "code": "not_found", "message": "item not found"});
    let expected = json!({
        "succeeded": [show, film, season, first, film],
        "failed": [refused(hidden), refused(999_999), refused(gone)],
    });
    assert_eq!(answer, expected);
    // Published before the answer, so they are waiting already.
    let heard: Vec<i64> = std::iter::from_fn(|| events.try_recv().ok())
        .filter_map(|e| match *e {
            Event::ItemPlayed {
                user_id,
                item_id,
                played: true,
            } if user_id == viewer_id => Some(item_id),
            _ => None,
        })
        .collect();
    assert_eq!(heard, [show, film, season, first, film]);

    // The film and the three episodes on disk, once each, though some were named twice.
    let rows = "SELECT item_id, play_count FROM user_item_data WHERE played ORDER BY item_id";
    let rows: Vec<(i64, i64)> = sqlx::query_as(rows)
        .fetch_all(h.state.db.pool())
        .await
        .unwrap();
    assert_eq!(rows.len(), 4, "{rows:?}");
    assert!(rows.iter().all(|(_, count)| *count == 1), "{rows:?}");
    assert!(
        rows.iter()
            .all(|(id, _)| ![hidden, gone, third].contains(id))
    );

    let nothing = mark(&h, &viewer, &[], true).await.json_ok();
    assert_eq!(nothing, json!({"succeeded": [], "failed": []}));
}
