//! Watch history and statistics: which playbacks become entries, who may see and clear
//! whose, what file details off hides, and what clearing resets.

mod common;

use std::time::Duration;

use axum::http::StatusCode;
use common::{Harness, open_events, read_until};
use serde_json::{Value, json};
use truckbed_api::playbacks::PlaybackPolicy;
use truckbed_core::model::StreamKind;
use truckbed_db::items::{self, MediaStream, ProbeResult};
use truckbed_db::sqlx;

const PASSWORD: &str = "a good password 1";
/// The test file's bitrate.
const BITRATE: i64 = 5_000_000;

/// A client that plays the test file as it is.
fn direct() -> Value {
    json!({"capabilities": {"containers": ["mp4"], "videoCodecs": ["h264"], "audioCodecs": ["aac"]}})
}

/// Creates an account (`extra` adds request fields), signs it in, and returns its id and token.
async fn user(h: &Harness, admin: &str, name: &str, extra: Value) -> (i64, String) {
    let mut body = json!({"username": name, "password": PASSWORD});
    for (key, value) in extra.as_object().unwrap() {
        body[key] = value.clone();
    }
    let created = h.post("/api/v1/users", Some(admin), body).await;
    let id = created.json_at(StatusCode::CREATED)["id"].as_i64().unwrap();
    let token = h.login(name, PASSWORD).await.json_ok()["token"]
        .as_str()
        .unwrap()
        .to_owned();
    (id, token)
}

/// A library with one movie whose analysed file plays as it is. Returns `(library, movie)`.
async fn movie(h: &Harness, title: &str) -> (i64, i64) {
    let db = h.state.db.pool();
    let lib: i64 = sqlx::query_scalar(
        "INSERT INTO libraries (name, kind, created_at, updated_at)
         VALUES (?, 'movies', 0, 0) RETURNING id",
    )
    .bind(format!("{title} library"))
    .fetch_one(db)
    .await
    .unwrap();
    let item: i64 = sqlx::query_scalar(
        "INSERT INTO items (library_id, kind, identity, title, sort_title, runtime_ms, created_at, updated_at)
         VALUES (?, 'movie', ?, ?, ?, 6000000, 0, 0) RETURNING id",
    )
    .bind(lib)
    .bind(format!("movie:{title}"))
    .bind(title)
    .bind(title.to_lowercase())
    .fetch_one(db)
    .await
    .unwrap();
    let file: i64 = sqlx::query_scalar(
        "INSERT INTO media_files (item_id, path, size, mtime_ms, created_at, updated_at)
         VALUES (?, ?, 1, 0, 0, 0) RETURNING id",
    )
    .bind(item)
    .bind(format!("/{title}.mp4"))
    .fetch_one(db)
    .await
    .unwrap();
    items::set_probe(
        &h.state.db,
        file,
        &ProbeResult {
            container: Some("mov,mp4,m4a,3gp,3g2,mj2".into()),
            duration_ms: Some(6_000_000),
            bitrate: Some(BITRATE),
            streams: vec![
                MediaStream {
                    index: 0,
                    kind: Some(StreamKind::Video),
                    codec: Some("h264".into()),
                    ..Default::default()
                },
                MediaStream {
                    index: 1,
                    kind: Some(StreamKind::Audio),
                    codec: Some("aac".into()),
                    ..Default::default()
                },
            ],
            chapters: vec![],
        },
    )
    .await
    .unwrap();
    (lib, item)
}

/// Starts playing `item` (taking over from `replaces`) and returns the session.
async fn start(h: &Harness, token: &str, item: i64, replaces: Option<&str>) -> String {
    let mut body = direct();
    if let Some(old) = replaces {
        body["replacesSession"] = json!(old);
    }
    let r = h
        .post(&format!("/api/v1/items/{item}/playback"), Some(token), body)
        .await;
    let info = r.json_ok();
    assert_eq!(info["mode"], "direct", "{info}");
    info["sessionId"].as_str().unwrap().to_owned()
}

/// Reports `session` as playing.
async fn playing(h: &Harness, token: &str, item: i64, session: &str) {
    let r = h
        .post(
            &format!("/api/v1/items/{item}/progress"),
            Some(token),
            json!({"positionMs": 0, "sessionId": session, "state": "playing"}),
        )
        .await;
    assert_eq!(r.json_ok()["sessionEnded"], false, "{}", r.text());
}

/// Plays `secs` seconds on `session`, a report every 10 s.
async fn play_for(h: &Harness, token: &str, item: i64, session: &str, secs: u64) {
    for _ in 0..secs / 10 {
        h.state.playbacks.skip_ahead(Duration::from_secs(10));
        playing(h, token, item, session).await;
    }
}

async fn stop(h: &Harness, token: &str, session: &str) {
    let r = h
        .delete(&format!("/api/v1/playback/{session}"), Some(token))
        .await;
    assert_eq!(r.status, StatusCode::NO_CONTENT, "{}", r.text());
    h.state.playbacks.flush().await;
}

/// A whole playback of `secs` seconds of playing.
async fn watch(h: &Harness, token: &str, item: i64, secs: u64) {
    let session = start(h, token, item, None).await;
    playing(h, token, item, &session).await;
    play_for(h, token, item, &session, secs).await;
    stop(h, token, &session).await;
}

/// Playing time is what the test skipped plus the little real time that passed meanwhile.
#[track_caller]
fn assert_played(ms: &Value, secs: i64) {
    let ms = ms.as_i64().unwrap_or_else(|| panic!("not a number: {ms}"));
    assert!(
        (secs * 1000..secs * 1000 + 1000).contains(&ms),
        "{ms} ms played, expected {secs} s"
    );
}

fn entries(page: &Value) -> &Vec<Value> {
    page["entries"].as_array().unwrap()
}

fn set_min_seconds(h: &Harness, history_min_seconds: u32) {
    h.state.playbacks.set_policy(PlaybackPolicy {
        history_min_seconds,
    });
}

#[tokio::test]
async fn a_playback_long_enough_is_one_entry_across_a_change_of_stream() {
    let h = Harness::new().await;
    let admin = h.admin().await;
    let (_, viewer) = user(&h, &admin, "viewer", json!({})).await;
    let (_, alien) = movie(&h, "Alien").await;

    // Under the threshold (60 s by default): no entry.
    watch(&h, &viewer, alien, 50).await;
    let page = h.get("/api/v1/me/history", Some(&viewer)).await.json_ok();
    assert!(entries(&page).is_empty(), "{page}");

    // 40 s, a change of quality, 30 s more: one entry for the whole playback.
    let first = start(&h, &viewer, alien, None).await;
    playing(&h, &viewer, alien, &first).await;
    play_for(&h, &viewer, alien, &first, 40).await;
    let second = start(&h, &viewer, alien, Some(&first)).await;
    playing(&h, &viewer, alien, &second).await;
    play_for(&h, &viewer, alien, &second, 30).await;
    // It is listed while it still runs.
    h.state.playbacks.flush().await;
    let page = h.get("/api/v1/me/history", Some(&viewer)).await.json_ok();
    assert_eq!(entries(&page).len(), 1, "{page}");
    stop(&h, &viewer, &second).await;

    let page = h.get("/api/v1/me/history", Some(&viewer)).await.json_ok();
    let list = entries(&page);
    assert_eq!(list.len(), 1, "{page}");
    let entry = &list[0];
    assert_eq!(entry["itemId"], alien);
    assert_eq!(entry["kind"], "movie");
    assert_eq!(entry["title"], "Alien");
    assert_played(&entry["playedMs"], 70);
    assert_eq!(entry["playMethod"], "direct");
    assert_eq!(entry["bitrate"], BITRATE);
    assert_eq!(entry["bufferingCount"], 0);
    assert_eq!(page["nextBefore"], Value::Null);

    let stats = h
        .get("/api/v1/me/statistics", Some(&viewer))
        .await
        .json_ok();
    assert_eq!(stats["plays"], 1);
    assert_played(&stats["playedMs"], 70);
    assert_eq!(stats["bitrate"], BITRATE);
    let methods = stats["playMethods"].as_array().unwrap();
    assert_eq!(methods.len(), 1, "{stats}");
    assert_eq!(methods[0]["playMethod"], "direct");
    assert_eq!(methods[0]["plays"], 1);
    assert_played(&methods[0]["playedMs"], 70);
    assert_eq!(stats["devices"].as_array().unwrap().len(), 1);
    let week = h
        .get("/api/v1/me/statistics?days=7", Some(&viewer))
        .await
        .json_ok();
    assert_eq!(
        (week["days"].clone(), week["plays"].clone()),
        (json!(7), json!(1))
    );

    // With the threshold at 0, every playback counts.
    set_min_seconds(&h, 0);
    watch(&h, &viewer, alien, 0).await;
    let page = h.get("/api/v1/me/history", Some(&viewer)).await.json_ok();
    assert_eq!(entries(&page).len(), 2, "{page}");
    assert_played(&entries(&page)[0]["playedMs"], 0);

    // Pages of one, with a cursor.
    let first_page = h
        .get("/api/v1/me/history?limit=1", Some(&viewer))
        .await
        .json_ok();
    let before = first_page["nextBefore"].as_i64().unwrap();
    let rest = h
        .get(
            &format!("/api/v1/me/history?limit=1&before={before}"),
            Some(&viewer),
        )
        .await
        .json_ok();
    assert_played(&entries(&rest)[0]["playedMs"], 70);
}

#[tokio::test]
async fn who_sees_and_clears_whose_history() {
    let h = Harness::new().await;
    let admin = h.admin().await;
    set_min_seconds(&h, 0);
    let (viewer_id, viewer) = user(&h, &admin, "viewer", json!({})).await;
    let manager_role = h
        .post(
            "/api/v1/roles",
            Some(&admin),
            json!({"name": "Managers", "permissions": ["manage_users"]}),
        )
        .await
        .json_at(StatusCode::CREATED)["id"]
        .as_i64()
        .unwrap();
    let (_, manager) = user(&h, &admin, "manager", json!({"roleId": manager_role})).await;
    let admin_id = h.get("/api/v1/auth/me", Some(&admin)).await.json_ok()["id"]
        .as_i64()
        .unwrap();
    let (_, alien) = movie(&h, "Alien").await;
    watch(&h, &viewer, alien, 0).await;
    watch(&h, &admin, alien, 0).await;
    let admin_entry = entries(&h.get("/api/v1/me/history", Some(&admin)).await.json_ok())[0]["id"]
        .as_i64()
        .unwrap();
    let viewer_entry =
        entries(&h.get("/api/v1/me/history", Some(&viewer)).await.json_ok())[0]["id"]
            .as_i64()
            .unwrap();

    // Someone else's is for `manage_users` only.
    for path in [
        format!("/api/v1/users/{admin_id}/history"),
        format!("/api/v1/users/{admin_id}/statistics"),
        "/api/v1/statistics/most-played".to_owned(),
        "/api/v1/statistics/users".to_owned(),
    ] {
        let r = h.get(&path, Some(&viewer)).await;
        assert_eq!(r.status, StatusCode::FORBIDDEN, "{path}: {}", r.text());
        assert_eq!(r.json()["code"], "forbidden");
        let r = h.get(&path, Some(&manager)).await;
        assert_eq!(r.status, StatusCode::OK, "{path}: {}", r.text());
    }
    for r in [
        h.delete(&format!("/api/v1/users/{admin_id}/history"), Some(&viewer))
            .await,
        h.delete(
            &format!("/api/v1/users/{admin_id}/history/{admin_entry}"),
            Some(&viewer),
        )
        .await,
    ] {
        assert_eq!(r.status, StatusCode::FORBIDDEN, "{}", r.text());
    }
    let theirs = h
        .get(
            &format!("/api/v1/users/{viewer_id}/history"),
            Some(&manager),
        )
        .await
        .json_ok();
    assert_eq!(entries(&theirs)[0]["id"], viewer_entry);

    // An unknown user, an entry of someone else, a period that isn't one.
    for path in [
        "/api/v1/users/9999/history",
        "/api/v1/users/9999/statistics",
    ] {
        let r = h.get(path, Some(&admin)).await;
        assert_eq!(r.status, StatusCode::NOT_FOUND, "{path}: {}", r.text());
    }
    let r = h
        .delete(&format!("/api/v1/me/history/{admin_entry}"), Some(&viewer))
        .await;
    assert_eq!(r.status, StatusCode::NOT_FOUND, "{}", r.text());
    let r = h
        .delete(
            &format!("/api/v1/users/{viewer_id}/history/{admin_entry}"),
            Some(&admin),
        )
        .await;
    assert_eq!(r.status, StatusCode::NOT_FOUND, "{}", r.text());
    for path in [
        "/api/v1/me/statistics?days=15",
        "/api/v1/statistics/most-played?days=0",
        "/api/v1/statistics/users?days=365",
    ] {
        let r = h.get(path, Some(&admin)).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{path}: {}", r.text());
        assert_eq!(r.json()["code"], "bad_request");
    }

    // Nobody reaches past their own permissions: a manager can't clear an admin's.
    let r = h
        .delete(&format!("/api/v1/users/{admin_id}/history"), Some(&manager))
        .await;
    assert_eq!(r.status, StatusCode::FORBIDDEN, "{}", r.text());
    let r = h
        .delete(
            &format!("/api/v1/users/{viewer_id}/history/{viewer_entry}"),
            Some(&manager),
        )
        .await;
    assert_eq!(r.status, StatusCode::NO_CONTENT, "{}", r.text());
    let r = h
        .delete(
            &format!("/api/v1/users/{viewer_id}/history"),
            Some(&manager),
        )
        .await;
    assert_eq!(r.status, StatusCode::NO_CONTENT, "{}", r.text());

    // Most played and the users table.
    let most = h
        .get("/api/v1/statistics/most-played?days=30", Some(&admin))
        .await
        .json_ok();
    assert_eq!(
        most["movies"],
        json!([{"itemId": alien, "title": "Alien", "plays": 1}])
    );
    assert_eq!(most["series"], json!([]));
    let totals = h
        .get("/api/v1/statistics/users", Some(&admin))
        .await
        .json_ok();
    let users = totals["users"].as_array().unwrap();
    assert_eq!(users.len(), 3);
    let row = |id: i64| users.iter().find(|u| u["userId"] == id).unwrap();
    assert_eq!(row(admin_id)["plays"], 1);
    assert!(row(admin_id)["lastPlayedAt"].is_i64());
    assert_eq!(row(viewer_id)["plays"], 0);
    assert_eq!(row(viewer_id)["lastPlayedAt"], Value::Null);
}

#[tokio::test]
async fn file_details_off_hides_the_bitrate_and_titles_follow_library_access() {
    let h = Harness::new().await;
    let admin = h.admin().await;
    set_min_seconds(&h, 0);
    let (films, alien) = movie(&h, "Alien").await;
    let (_, heat) = movie(&h, "Heat").await;
    let no_details = h
        .post(
            "/api/v1/roles",
            Some(&admin),
            json!({"name": "Plain", "fileDetails": false, "allLibraries": false, "libraryIds": [films]}),
        )
        .await
        .json_at(StatusCode::CREATED)["id"]
        .as_i64()
        .unwrap();
    let (_, plain) = user(&h, &admin, "plain", json!({"roleId": no_details})).await;
    let restricted = h
        .post(
            "/api/v1/roles",
            Some(&admin),
            json!({"name": "Managers", "permissions": ["manage_users"], "allLibraries": false, "libraryIds": [films]}),
        )
        .await
        .json_at(StatusCode::CREATED)["id"]
        .as_i64()
        .unwrap();
    let (_, manager) = user(&h, &admin, "manager", json!({"roleId": restricted})).await;
    let admin_id = h.get("/api/v1/auth/me", Some(&admin)).await.json_ok()["id"]
        .as_i64()
        .unwrap();
    watch(&h, &plain, alien, 0).await;
    watch(&h, &admin, heat, 0).await;

    let page = h.get("/api/v1/me/history", Some(&plain)).await.json_ok();
    assert_eq!(entries(&page)[0]["bitrate"], Value::Null);
    assert_eq!(entries(&page)[0]["itemId"], alien);
    let stats = h.get("/api/v1/me/statistics", Some(&plain)).await.json_ok();
    assert_eq!(
        (stats["plays"].clone(), stats["bitrate"].clone()),
        (json!(1), Value::Null)
    );
    let mine = h.get("/api/v1/me/history", Some(&admin)).await.json_ok();
    assert_eq!(entries(&mine)[0]["bitrate"], BITRATE);

    // A manager who can't see the title gets its name, not its id.
    let theirs = h
        .get(&format!("/api/v1/users/{admin_id}/history"), Some(&manager))
        .await
        .json_ok();
    assert_eq!(entries(&theirs)[0]["title"], "Heat");
    assert_eq!(entries(&theirs)[0]["itemId"], Value::Null);
    let most = h
        .get("/api/v1/statistics/most-played", Some(&manager))
        .await
        .json_ok();
    let movies = most["movies"].as_array().unwrap();
    let ids: Vec<(String, Value)> = movies
        .iter()
        .map(|m| (m["title"].as_str().unwrap().to_owned(), m["itemId"].clone()))
        .collect();
    assert!(ids.contains(&("Alien".into(), json!(alien))), "{most}");
    assert!(ids.contains(&("Heat".into(), Value::Null)), "{most}");
}

#[tokio::test]
async fn clearing_resets_continue_watching_and_tells_open_clients() {
    let h = Harness::new().await;
    let admin = h.admin().await;
    set_min_seconds(&h, 0);
    let (viewer_id, viewer) = user(&h, &admin, "viewer", json!({})).await;
    let (_, alien) = movie(&h, "Alien").await;
    let (_, heat) = movie(&h, "Heat").await;
    let resume_ids = async |token: &str| -> Vec<i64> {
        h.get("/api/v1/items/resume", Some(token))
            .await
            .json_ok()
            .as_array()
            .unwrap()
            .iter()
            .map(|i| i["id"].as_i64().unwrap())
            .collect()
    };
    let midway = async |item: i64| {
        let r = h
            .post(
                &format!("/api/v1/items/{item}/progress"),
                Some(&viewer),
                json!({"positionMs": 600_000, "durationMs": 6_000_000}),
            )
            .await;
        assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    };
    for item in [alien, heat] {
        watch(&h, &viewer, item, 0).await;
        midway(item).await;
    }
    let mut resume = resume_ids(&viewer).await;
    resume.sort_unstable();
    assert_eq!(resume, [alien, heat]);

    // One entry: that title's position goes, the other stays.
    let page = h.get("/api/v1/me/history", Some(&viewer)).await.json_ok();
    let alien_entry = entries(&page)
        .iter()
        .find(|e| e["itemId"] == alien)
        .unwrap()["id"]
        .as_i64()
        .unwrap();
    let mut events = open_events(&h, &viewer, "").await;
    let r = h
        .delete(&format!("/api/v1/me/history/{alien_entry}"), Some(&viewer))
        .await;
    assert_eq!(r.status, StatusCode::NO_CONTENT, "{}", r.text());
    let seen = read_until(&mut events, |seen| {
        seen.iter().any(|(_, data)| data["type"] == "item_played")
    })
    .await;
    let played = seen
        .iter()
        .find(|(_, data)| data["type"] == "item_played")
        .unwrap();
    assert_eq!(
        played.1,
        json!({"type": "item_played", "userId": viewer_id, "itemId": alien, "played": false})
    );
    assert_eq!(resume_ids(&viewer).await, [heat]);

    // Everything: Continue watching is empty, and open clients hear of it.
    let r = h.delete("/api/v1/me/history", Some(&viewer)).await;
    assert_eq!(r.status, StatusCode::NO_CONTENT, "{}", r.text());
    let seen = read_until(&mut events, |seen| {
        seen.iter()
            .any(|(_, data)| data["type"] == "watch_history_cleared")
    })
    .await;
    let cleared = seen
        .iter()
        .find(|(_, data)| data["type"] == "watch_history_cleared")
        .unwrap();
    assert_eq!(
        cleared.1,
        json!({"type": "watch_history_cleared", "userId": viewer_id})
    );
    assert!(resume_ids(&viewer).await.is_empty());
    let page = h.get("/api/v1/me/history", Some(&viewer)).await.json_ok();
    assert!(entries(&page).is_empty(), "{page}");
    let stats = h
        .get("/api/v1/me/statistics", Some(&viewer))
        .await
        .json_ok();
    assert_eq!(stats["plays"], 0);
}
