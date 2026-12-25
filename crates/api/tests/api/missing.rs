//! Titles whose files are gone from disk: hidden on every route until a file is back, with
//! everyone's watch state kept, and named to whoever runs the server.

use axum::http::{Method, StatusCode};
use serde_json::{Value, json};
use truckbed_core::model::{ImageKind, LibraryKind, PlayMode};
use truckbed_db::{history, images, items, libraries, sqlx, user_data};

use crate::common::{Harness, direct, movie, series};

/// Whether an answer names the item `id`: as an `id` or `itemId`, or in a list of ids.
fn names(answer: &Value, id: i64) -> bool {
    match answer {
        Value::Object(fields) => fields.iter().any(|(key, value)| {
            (["id", "itemId", "seriesId"].contains(&key.as_str()) && value.as_i64() == Some(id))
                || names(value, id)
        }),
        Value::Array(values) => values
            .iter()
            .any(|v| v.as_i64() == Some(id) || names(v, id)),
        _ => false,
    }
}

/// Marks an item, and its files, as a scan that didn't find them does.
async fn mark(h: &Harness, id: i64, missing_since: Option<i64>) {
    for sql in [
        "UPDATE items SET missing_since = ? WHERE id = ?",
        "UPDATE media_files SET missing_since = ? WHERE item_id = ?",
    ] {
        sqlx::query(sql)
            .bind(missing_since)
            .bind(id)
            .execute(h.state.db.pool())
            .await
            .unwrap();
    }
}

/// Every route that answers with titles, before, while and after one of each kind is
/// missing: a movie, and a series' only episode with its season and the series itself.
#[tokio::test]
async fn a_missing_title_is_on_no_route() {
    let h = Harness::new().await;
    let admin = h.admin().await;
    let db = &h.state.db;
    let me: i64 = sqlx::query_scalar("SELECT id FROM users")
        .fetch_one(db.pool())
        .await
        .unwrap();
    // Item ids far from every other id, so an answer can't name a title by accident.
    let filler = libraries::create(db, "Filler", LibraryKind::Movies, &[])
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO items (id, library_id, kind, identity, title, sort_title, created_at, updated_at)
         VALUES (5000, ?, 'movie', 'filler', 'Filler', 'filler', 0, 0)",
    )
    .bind(filler)
    .execute(db.pool())
    .await
    .unwrap();

    let (lib, film) = movie(&h, "Gone film").await;
    let (_, other) = movie(&h, "Other film").await;
    let (shows, show, seasons, episodes) = series(&h, "Gone show").await;
    // One season with one episode, so that all of the series can be missing.
    sqlx::query("DELETE FROM items WHERE id = ?")
        .bind(seasons[1])
        .execute(db.pool())
        .await
        .unwrap();
    let (season, episode, second) = (seasons[0], episodes[0], episodes[1]);
    let episode_file: i64 = sqlx::query_scalar(
        "INSERT INTO media_files (item_id, path, size, mtime_ms, probed_at, created_at, updated_at)
         VALUES (?, '/episode.mp4', 1, 0, 1, 0, 0) RETURNING id",
    )
    .bind(episode)
    .fetch_one(db.pool())
    .await
    .unwrap();
    sqlx::query("UPDATE items SET library_id = ? WHERE id = ?")
        .bind(lib)
        .bind(other)
        .execute(db.pool())
        .await
        .unwrap();
    sqlx::query("UPDATE items SET genres = '[\"Horror\"]' WHERE parent_id IS NULL")
        .execute(db.pool())
        .await
        .unwrap();
    let poster = h.media.path().join("poster.png");
    image::RgbImage::new(4, 4).save(&poster).unwrap();
    for id in [film, show] {
        items::set_external_id(db, id, "tmdb", &id.to_string())
            .await
            .unwrap();
        images::set_image(db, id, ImageKind::Poster, poster.to_str().unwrap(), "local")
            .await
            .unwrap();
    }
    let playlist = truckbed_db::playlists::create(db, me, "Weekend")
        .await
        .unwrap();
    truckbed_db::playlists::add(db, me, playlist, &[film, episode, other], None)
        .await
        .unwrap();
    let progress = history::Progress {
        ended_at: 2_000,
        played_ms: 1_000,
        position_ms: None,
        play_method: PlayMode::Direct,
        device: String::new(),
        client: String::new(),
        address: None,
        buffering_count: 0,
        bitrate: None,
    };
    for id in [film, episode] {
        user_data::set_progress(db, me, id, 400_000, Some(1_000_000))
            .await
            .unwrap();
        history::insert(db, me, id, 1_000, &progress).await.unwrap();
    }
    let file: i64 = sqlx::query_scalar("SELECT id FROM media_files WHERE item_id = ?")
        .bind(film)
        .fetch_one(db.pool())
        .await
        .unwrap();

    // The routes that list titles: `(route, the titles it names while they are there)`.
    let lists: Vec<(String, Vec<i64>)> = vec![
        (format!("/libraries/{lib}/items"), vec![film]),
        (format!("/libraries/{lib}/items?genre=Horror"), vec![film]),
        (format!("/libraries/{lib}/items/ids"), vec![film]),
        (format!("/libraries/{shows}/items"), vec![show]),
        (format!("/libraries/{shows}/items/ids"), vec![show]),
        ("/items/latest".into(), vec![film, show]),
        ("/items/resume".into(), vec![film, episode]),
        ("/search?q=gone".into(), vec![film, show]),
        ("/search?q=one%20one".into(), vec![episode]),
        (format!("/items/{other}/similar"), vec![film]),
        (format!("/playlists/{playlist}"), vec![film, episode]),
        ("/me/history".into(), vec![film, episode, show]),
        (format!("/users/{me}/history"), vec![film, episode, show]),
        ("/statistics/most-played".into(), vec![film, show]),
    ];
    let matches = json!({"items": [
        {"kind": "movie", "ids": {"tmdb": film.to_string()}},
        {"kind": "series", "ids": {"tmdb": show.to_string()}},
    ]});
    let check_lists = async |there: bool| {
        for (route, titles) in &lists {
            let answer = h
                .get(&format!("/api/v1{route}"), Some(&admin))
                .await
                .json_ok();
            for id in titles {
                assert_eq!(names(&answer, *id), there, "{route}: {id} in {answer}");
            }
        }
        let answer = h
            .post("/api/v1/items/match", Some(&admin), matches.clone())
            .await
            .json_ok();
        let expected = if there {
            json!([film, show])
        } else {
            json!([null, null])
        };
        assert_eq!(answer["matches"], expected);
        // Counts of titles.
        let count = |n: i64| if there { n } else { n - 1 };
        for (library, all) in [(lib, 2), (shows, 1)] {
            let page = h
                .get(&format!("/api/v1/libraries/{library}/items"), Some(&admin))
                .await
                .json_ok();
            assert_eq!(page["total"], count(all));
            let genres = h
                .get(
                    &format!("/api/v1/libraries/{library}/items/genres"),
                    Some(&admin),
                )
                .await
                .json_ok();
            assert_eq!(genres["total"], count(all), "{genres}");
        }
        let filters = h
            .get(&format!("/api/v1/libraries/{shows}/filters"), Some(&admin))
            .await
            .json_ok();
        assert_eq!(
            filters["genres"],
            if there { json!(["Horror"]) } else { json!([]) }
        );
        let playlists = h.get("/api/v1/playlists", Some(&admin)).await.json_ok();
        assert_eq!(
            playlists[0]["itemCount"],
            if there { 3 } else { 1 },
            "{playlists}"
        );
        // What was watched stays listed by name.
        let watched = h.get("/api/v1/me/history", Some(&admin)).await.json_ok();
        assert_eq!(watched["entries"].as_array().unwrap().len(), 2);
        assert!(watched.to_string().contains("Gone film"), "{watched}");
    };

    // The routes that take a title's id, with what each needs to be reached.
    let playback = direct();
    let tracks = json!({"audio": null, "subtitle": null});
    let mut by_id: Vec<(Method, String, Option<Value>)> = Vec::new();
    for id in [film, show, season, episode] {
        by_id.push((Method::GET, format!("/items/{id}"), None));
        by_id.push((Method::GET, format!("/items/{id}/children"), None));
        by_id.push((Method::GET, format!("/items/{id}/similar"), None));
        by_id.push((Method::POST, format!("/items/{id}/played"), None));
        by_id.push((Method::DELETE, format!("/items/{id}/played"), None));
        by_id.push((Method::POST, format!("/items/{id}/refresh"), None));
        by_id.push((
            Method::POST,
            format!("/playlists/{playlist}/items"),
            Some(json!({"itemIds": [id]})),
        ));
    }
    for id in [film, show] {
        by_id.push((Method::GET, format!("/items/{id}/images/poster"), None));
    }
    for id in [show, episode] {
        by_id.push((Method::GET, format!("/items/{id}/next-episode"), None));
        by_id.push((Method::GET, format!("/items/{id}/track-preferences"), None));
        by_id.push((
            Method::PUT,
            format!("/items/{id}/track-preferences"),
            Some(tracks.clone()),
        ));
    }
    for (id, file) in [(film, file), (episode, episode_file)] {
        by_id.push((Method::GET, format!("/items/{id}/stream"), None));
        by_id.push((
            Method::GET,
            format!("/items/{id}/files/{file}/subtitles/s0.vtt"),
            None,
        ));
        by_id.push((
            Method::POST,
            format!("/items/{id}/playback"),
            Some(playback.clone()),
        ));
        by_id.push((
            Method::POST,
            format!("/items/{id}/progress"),
            Some(json!({"positionMs": 500_000, "durationMs": 1_000_000})),
        ));
    }

    // Before: every list names them, and no route by id says there is no such item.
    check_lists(true).await;
    for (method, route, body) in &by_id {
        if *method != Method::GET {
            continue;
        }
        let r = h
            .send(
                method.clone(),
                &format!("/api/v1{route}"),
                Some(&admin),
                None,
                &[],
            )
            .await;
        assert!(body.is_none());
        assert!(
            r.status != StatusCode::NOT_FOUND || !r.text().contains("item not found"),
            "{route}: {}",
            r.text()
        );
    }

    let state = async |id| user_data::get(db, me, id).await.unwrap();
    let before = (state(film).await, state(episode).await);
    // An episode of a season that is there: the season and the series list what is left.
    sqlx::query(
        "INSERT INTO media_files (item_id, path, size, mtime_ms, created_at, updated_at)
         VALUES (?, '/second.mp4', 1, 0, 0, 0)",
    )
    .bind(second)
    .execute(db.pool())
    .await
    .unwrap();
    mark(&h, episode, Some(1)).await;
    let children = h
        .get(&format!("/api/v1/items/{season}/children"), Some(&admin))
        .await
        .json_ok();
    assert!(
        !names(&children, episode) && names(&children, second),
        "{children}"
    );
    let children = h
        .get(&format!("/api/v1/items/{show}/children"), Some(&admin))
        .await
        .json_ok();
    assert_eq!(children[0]["childCount"], 1, "{children}");
    let next = h
        .get(&format!("/api/v1/items/{show}/next-episode"), Some(&admin))
        .await
        .json_ok();
    assert!(names(&next, second), "{next}");
    // Marking the series watched leaves the missing episode's state alone.
    let r = h
        .post(
            &format!("/api/v1/items/{show}/played"),
            Some(&admin),
            json!({}),
        )
        .await;
    assert_eq!(r.json_ok()["played"], true);
    assert_eq!(state(episode).await, before.1);

    // All of it missing.
    for id in [film, show, season, second] {
        mark(&h, id, Some(1)).await;
    }
    check_lists(false).await;
    for (method, route, body) in &by_id {
        let r = h
            .send(
                method.clone(),
                &format!("/api/v1{route}"),
                Some(&admin),
                body.clone(),
                &[],
            )
            .await;
        assert_eq!(
            r.status,
            StatusCode::NOT_FOUND,
            "{method} {route}: {}",
            r.text()
        );
        assert!(
            r.text().contains("item not found"),
            "{method} {route}: {}",
            r.text()
        );
    }
    for (route, body) in [
        (
            "/items/bulk/played",
            json!({"ids": [film, show], "played": true}),
        ),
        ("/items/bulk/refresh", json!({"ids": [film, show]})),
    ] {
        let done = h
            .post(&format!("/api/v1{route}"), Some(&admin), body)
            .await
            .json_ok();
        assert_eq!(done["succeeded"], json!([]), "{route}: {done}");
        assert_eq!(done["failed"].as_array().unwrap().len(), 2, "{done}");
    }

    // Back: as it was.
    for id in [film, show, season, episode, second] {
        mark(&h, id, None).await;
    }
    check_lists(true).await;
    assert_eq!((state(film).await, state(episode).await), before);
}

/// A scan hides a title whose file is gone and the problems list counts it; a folder that is
/// empty although the library has files in it is reported instead, and nothing is hidden.
#[tokio::test]
async fn the_owner_is_told_about_missing_titles_and_emptied_folders() {
    let h = Harness::new().await;
    let admin = h.admin().await;
    for name in ["Alien (1979)", "Brazil (1985)", "Clue (1985)"] {
        std::fs::write(h.media.path().join(format!("{name}.mkv")), b"x").unwrap();
    }
    let folder = h.media.path().to_string_lossy().into_owned();
    let lib = libraries::create(
        &h.state.db,
        "Films",
        LibraryKind::Movies,
        std::slice::from_ref(&folder),
    )
    .await
    .unwrap();
    let scan = async || h.state.library.scan(lib, false).await.unwrap();
    let problems = async || -> Vec<(String, Value)> {
        h.get("/api/v1/system/problems", Some(&admin))
            .await
            .json_ok()
            .as_array()
            .unwrap()
            .iter()
            .filter(|p| p["code"].as_str().unwrap().starts_with("library_"))
            .map(|p| (p["code"].as_str().unwrap().to_owned(), p.clone()))
            .collect()
    };
    let titles = async || {
        h.get(&format!("/api/v1/libraries/{lib}/items"), Some(&admin))
            .await
            .json_ok()["total"]
            .clone()
    };
    scan().await;
    assert_eq!(titles().await, 3);
    assert_eq!(problems().await, vec![]);

    std::fs::remove_file(h.media.path().join("Alien (1979).mkv")).unwrap();
    scan().await;
    assert_eq!(titles().await, 2);
    let found = problems().await;
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].0, "library_titles_missing");
    assert_eq!(found[0].1["severity"], "warning");
    assert_eq!(
        found[0].1["params"],
        json!({"library": "Films", "libraryId": lib.to_string(), "count": "1", "days": "30"})
    );

    for name in ["Brazil (1985)", "Clue (1985)"] {
        std::fs::remove_file(h.media.path().join(format!("{name}.mkv"))).unwrap();
    }
    let found = problems().await;
    assert_eq!(
        found[0].0, "library_folder_missing",
        "before any scan looks: {found:?}"
    );
    assert_eq!(found[0].1["severity"], "error");
    assert_eq!(found[0].1["params"]["path"], folder);
    scan().await;
    assert_eq!(titles().await, 2, "nothing more is hidden");
    let found = problems().await;
    let codes: Vec<&str> = found.iter().map(|(code, _)| code.as_str()).collect();
    assert_eq!(codes, ["library_folder_missing", "library_titles_missing"]);
    assert_eq!(found[1].1["params"]["count"], "1");
}
