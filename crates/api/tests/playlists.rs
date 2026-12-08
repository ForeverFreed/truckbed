//! Playlists: private to their account, a series or season added as its episodes in order,
//! each title once, ordered by moves, hidden (not removed) outside the account's libraries,
//! capped, and switched off per role.

mod common;

use axum::http::StatusCode;
use common::{Harness, movie, role, user};
use serde_json::{Value, json};
use truckbed_db::sqlx;

/// A shows library with one series of two seasons, two episodes each, made out of order so
/// the order has to come from the numbers. Returns `(library, series, [seasons],
/// [episodes in order])`.
async fn series(h: &Harness, title: &str) -> (i64, i64, [i64; 2], [i64; 4]) {
    let lib = truckbed_db::libraries::create(
        &h.state.db,
        &format!("{title} library"),
        truckbed_core::model::LibraryKind::Shows,
        &[],
    )
    .await
    .unwrap();
    let insert = async |parent: Option<i64>, kind: &str, name: &str, index: Option<i32>| -> i64 {
        sqlx::query_scalar(
            "INSERT INTO items (library_id, parent_id, kind, identity, title, sort_title,
                 index_number, runtime_ms, created_at, updated_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, 60000, 0, 0) RETURNING id",
        )
        .bind(lib)
        .bind(parent)
        .bind(kind)
        .bind(format!("{kind}:{title}:{name}"))
        .bind(name)
        .bind(name.to_lowercase())
        .bind(index)
        .fetch_one(h.state.db.pool())
        .await
        .unwrap()
    };
    let show = insert(None, "series", title, None).await;
    let s2 = insert(Some(show), "season", "Season 2", Some(2)).await;
    let s1 = insert(Some(show), "season", "Season 1", Some(1)).await;
    let s2e2 = insert(Some(s2), "episode", "Two two", Some(2)).await;
    let s2e1 = insert(Some(s2), "episode", "Two one", Some(1)).await;
    let s1e2 = insert(Some(s1), "episode", "One two", Some(2)).await;
    let s1e1 = insert(Some(s1), "episode", "One one", Some(1)).await;
    (lib, show, [s1, s2], [s1e1, s1e2, s2e1, s2e2])
}

async fn create(h: &Harness, token: &str, name: &str) -> i64 {
    let r = h
        .post("/api/v1/playlists", Some(token), json!({"name": name}))
        .await;
    r.json_at(StatusCode::CREATED)["id"].as_i64().unwrap()
}

async fn add(h: &Harness, token: &str, playlist: i64, body: Value) -> Value {
    let r = h
        .post(
            &format!("/api/v1/playlists/{playlist}/items"),
            Some(token),
            body,
        )
        .await;
    r.json_ok()
}

/// The ids of the entries the caller sees, in order.
async fn order(h: &Harness, token: &str, playlist: i64) -> Vec<i64> {
    let detail = h
        .get(&format!("/api/v1/playlists/{playlist}"), Some(token))
        .await
        .json_ok();
    detail["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["item"]["id"].as_i64().unwrap())
        .collect()
}

async fn move_before(h: &Harness, token: &str, playlist: i64, item: i64, before: Option<i64>) {
    let r = h
        .post(
            &format!("/api/v1/playlists/{playlist}/items/{item}/move"),
            Some(token),
            json!({"before": before}),
        )
        .await;
    assert_eq!(r.status, StatusCode::NO_CONTENT, "{}", r.text());
}

#[tokio::test]
async fn make_fill_reorder_rename_and_delete_a_playlist() {
    let h = Harness::new().await;
    let admin = h.admin().await;
    let (_, token) = user(&h, &admin, "pat", json!({})).await;
    let (_, alien) = movie(&h, "Alien").await;
    let (_, show, [season1, _], [s1e1, s1e2, s2e1, s2e2]) = series(&h, "Show").await;

    let list = h.get("/api/v1/playlists", Some(&token)).await.json_ok();
    assert_eq!(list, json!([]));
    let id = create(&h, &token, "  Friday night  ").await;

    // A movie, then a series: its episodes in order.
    let done = add(&h, &token, id, json!({"itemIds": [s1e2, alien]})).await;
    assert_eq!(done, json!({"added": 2, "alreadyThere": 0}));
    let done = add(&h, &token, id, json!({"itemIds": [show]})).await;
    assert_eq!(
        done,
        json!({"added": 3, "alreadyThere": 1}),
        "S1E2 was in it"
    );
    let done = add(&h, &token, id, json!({"itemIds": [season1]})).await;
    assert_eq!(
        done,
        json!({"added": 0, "alreadyThere": 2}),
        "adding again is no error"
    );
    assert_eq!(order(&h, &token, id).await, [s1e2, alien, s1e1, s2e1, s2e2]);

    let detail = h
        .get(&format!("/api/v1/playlists/{id}"), Some(&token))
        .await
        .json_ok();
    assert_eq!(
        detail["playlist"]["name"], "Friday night",
        "the name is trimmed"
    );
    assert_eq!(detail["playlist"]["itemCount"], 5);
    assert_eq!(
        detail["playlist"]["runtimeMs"],
        6_000_000 + 4 * 60_000,
        "{detail}"
    );
    let first = &detail["entries"][0];
    assert_eq!(first["item"]["kind"], "episode");
    assert_eq!(first["seriesTitle"], "Show");
    assert_eq!(first["seasonNumber"], 1);
    assert_eq!(detail["entries"][1]["seriesTitle"], Value::Null);

    // Moves: down, to the front, to the end. Then remove one and put it back where it was.
    move_before(&h, &token, id, s1e2, Some(s2e1)).await;
    assert_eq!(order(&h, &token, id).await, [alien, s1e1, s1e2, s2e1, s2e2]);
    move_before(&h, &token, id, s1e1, Some(alien)).await;
    move_before(&h, &token, id, alien, None).await;
    assert_eq!(order(&h, &token, id).await, [s1e1, s1e2, s2e1, s2e2, alien]);
    let r = h
        .delete(
            &format!("/api/v1/playlists/{id}/items/{s2e1}"),
            Some(&token),
        )
        .await;
    assert_eq!(r.status, StatusCode::NO_CONTENT, "{}", r.text());
    let done = add(&h, &token, id, json!({"itemIds": [s2e1], "before": s2e2})).await;
    assert_eq!(done, json!({"added": 1, "alreadyThere": 0}));
    assert_eq!(order(&h, &token, id).await, [s1e1, s1e2, s2e1, s2e2, alien]);
    let r = h
        .delete(
            &format!("/api/v1/playlists/{id}/items/{s2e1}"),
            Some(&token),
        )
        .await;
    assert_eq!(r.status, StatusCode::NO_CONTENT);
    let r = h
        .delete(
            &format!("/api/v1/playlists/{id}/items/{s2e1}"),
            Some(&token),
        )
        .await;
    assert_eq!(r.status, StatusCode::NOT_FOUND, "already gone");

    // Rename, list, delete.
    let r = h
        .patch(
            &format!("/api/v1/playlists/{id}"),
            Some(&token),
            json!({"name": "Saturday"}),
        )
        .await;
    assert_eq!(r.json_ok()["name"], "Saturday");
    let list = h.get("/api/v1/playlists", Some(&token)).await.json_ok();
    assert_eq!(list[0]["name"], "Saturday");
    assert_eq!(list[0]["itemCount"], 4);
    let r = h
        .delete(&format!("/api/v1/playlists/{id}"), Some(&token))
        .await;
    assert_eq!(r.status, StatusCode::NO_CONTENT);
    let r = h
        .get(&format!("/api/v1/playlists/{id}"), Some(&token))
        .await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn bad_requests_and_other_peoples_playlists() {
    let h = Harness::new().await;
    let admin = h.admin().await;
    let (_, pat) = user(&h, &admin, "pat", json!({})).await;
    let (_, sam) = user(&h, &admin, "sam", json!({})).await;
    let (_, alien) = movie(&h, "Alien").await;
    let id = create(&h, &pat, "Mine").await;

    for name in [
        json!(""),
        json!("   "),
        json!("x".repeat(81)),
        json!("two\nlines"),
    ] {
        let r = h
            .post("/api/v1/playlists", Some(&pat), json!({"name": name}))
            .await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{name}: {}", r.text());
    }
    let r = h
        .post(
            &format!("/api/v1/playlists/{id}/items"),
            Some(&pat),
            json!({"itemIds": []}),
        )
        .await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST, "{}", r.text());
    let r = h
        .post(
            &format!("/api/v1/playlists/{id}/items"),
            Some(&pat),
            json!({"itemIds": [alien, 999_999]}),
        )
        .await;
    assert_eq!(r.status, StatusCode::NOT_FOUND, "{}", r.text());
    assert!(order(&h, &pat, id).await.is_empty(), "nothing added");

    // Someone else's playlist is not there for them, whatever they try.
    add(&h, &pat, id, json!({"itemIds": [alien]})).await;
    assert_eq!(
        h.get("/api/v1/playlists", Some(&sam)).await.json_ok(),
        json!([])
    );
    let tries = [
        h.get(&format!("/api/v1/playlists/{id}"), Some(&sam)).await,
        h.patch(
            &format!("/api/v1/playlists/{id}"),
            Some(&sam),
            json!({"name": "x"}),
        )
        .await,
        h.post(
            &format!("/api/v1/playlists/{id}/items"),
            Some(&sam),
            json!({"itemIds": [alien]}),
        )
        .await,
        h.post(
            &format!("/api/v1/playlists/{id}/items/{alien}/move"),
            Some(&sam),
            json!({"before": null}),
        )
        .await,
        h.delete(&format!("/api/v1/playlists/{id}/items/{alien}"), Some(&sam))
            .await,
        h.delete(&format!("/api/v1/playlists/{id}"), Some(&sam))
            .await,
    ];
    for r in tries {
        assert_eq!(r.status, StatusCode::NOT_FOUND, "{}", r.text());
    }
    assert_eq!(order(&h, &pat, id).await, [alien]);

    // Signed out: 401.
    let r = h.get("/api/v1/playlists", None).await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED);
}

/// An entry in a library the account can't see is left out of the answers, and comes back
/// when it can see that library again.
#[tokio::test]
async fn entries_outside_the_accounts_libraries_are_hidden_not_removed() {
    let h = Harness::new().await;
    let admin = h.admin().await;
    let (films, alien) = movie(&h, "Alien").await;
    let (_, brazil) = movie(&h, "Brazil").await;
    let (pat_id, pat) = user(&h, &admin, "pat", json!({})).await;
    let id = create(&h, &pat, "Both").await;
    add(&h, &pat, id, json!({"itemIds": [alien, brazil]})).await;

    let set_libraries = async |body: Value| {
        let r = h
            .patch(&format!("/api/v1/users/{pat_id}"), Some(&admin), body)
            .await;
        r.json_ok()
    };
    set_libraries(json!({"libraryAccess": "own", "libraryIds": [films]})).await;
    assert_eq!(order(&h, &pat, id).await, [alien]);
    let list = h.get("/api/v1/playlists", Some(&pat)).await.json_ok();
    assert_eq!(list[0]["itemCount"], 1);
    // A hidden title can't be added either, and moves keep it in its place.
    let r = h
        .post(
            &format!("/api/v1/playlists/{id}/items"),
            Some(&pat),
            json!({"itemIds": [brazil]}),
        )
        .await;
    assert_eq!(r.status, StatusCode::NOT_FOUND, "{}", r.text());
    move_before(&h, &pat, id, alien, None).await;

    set_libraries(json!({"libraryAccess": "role"})).await;
    assert_eq!(order(&h, &pat, id).await, [brazil, alien]);
}

/// The role switch: off answers 403 everywhere and hides nothing for good; on again, the
/// playlists are back. The built-in Admin role keeps them.
#[tokio::test]
async fn a_role_without_playlists_gets_403_and_keeps_them() {
    let h = Harness::new().await;
    let admin = h.admin().await;
    let (_, alien) = movie(&h, "Alien").await;
    let listeners = role(&h, &admin, json!({"name": "Listeners"})).await;
    let (_, token) = user(&h, &admin, "lee", json!({"roleId": listeners})).await;
    let me = h.get("/api/v1/auth/me", Some(&token)).await.json_ok();
    assert_eq!(me["playlists"], true);
    let id = create(&h, &token, "Kept").await;
    add(&h, &token, id, json!({"itemIds": [alien]})).await;

    let r = h
        .patch(
            &format!("/api/v1/roles/{listeners}"),
            Some(&admin),
            json!({"playlists": false}),
        )
        .await;
    assert_eq!(r.json_ok()["playlists"], false);
    let me = h.get("/api/v1/auth/me", Some(&token)).await.json_ok();
    assert_eq!(me["playlists"], false);
    let tries = [
        h.get("/api/v1/playlists", Some(&token)).await,
        h.post("/api/v1/playlists", Some(&token), json!({"name": "x"}))
            .await,
        h.get(&format!("/api/v1/playlists/{id}"), Some(&token))
            .await,
        h.post(
            &format!("/api/v1/playlists/{id}/items"),
            Some(&token),
            json!({"itemIds": [alien]}),
        )
        .await,
        h.delete(&format!("/api/v1/playlists/{id}"), Some(&token))
            .await,
    ];
    for r in tries {
        assert_eq!(r.status, StatusCode::FORBIDDEN, "{}", r.text());
        assert_eq!(r.json()["code"], "forbidden");
    }

    h.patch(
        &format!("/api/v1/roles/{listeners}"),
        Some(&admin),
        json!({"playlists": true}),
    )
    .await
    .json_ok();
    assert_eq!(order(&h, &token, id).await, [alien], "nothing was deleted");

    // A role made without playlists, and the Admin role, which always has them.
    let quiet = role(&h, &admin, json!({"name": "Quiet", "playlists": false})).await;
    let roles = h.get("/api/v1/roles", Some(&admin)).await.json_ok();
    let find = |id: i64| {
        roles
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["id"] == id)
            .unwrap()
            .clone()
    };
    assert_eq!(find(quiet)["playlists"], false);
    let admin_role = roles[0]["id"].as_i64().unwrap();
    assert_eq!(find(admin_role)["playlists"], true);
    let r = h
        .patch(
            &format!("/api/v1/roles/{admin_role}"),
            Some(&admin),
            json!({"playlists": false}),
        )
        .await;
    assert_eq!(r.status, StatusCode::CONFLICT, "{}", r.text());
}

#[tokio::test]
async fn the_caps_answer_409() {
    let h = Harness::new().await;
    let admin = h.admin().await;
    let (pat_id, pat) = user(&h, &admin, "pat", json!({})).await;
    let (_, alien) = movie(&h, "Alien").await;

    // One short of the cap, made directly; the API makes the last one, then refuses.
    sqlx::query(
        "WITH RECURSIVE n(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM n WHERE x < ?)
         INSERT INTO playlists (user_id, name, created_at, updated_at)
         SELECT ?, 'p' || x, 0, 0 FROM n",
    )
    .bind(truckbed_db::playlists::MAX_PLAYLISTS - 1)
    .bind(pat_id)
    .execute(h.state.db.pool())
    .await
    .unwrap();
    let last = create(&h, &pat, "Last").await;
    let r = h
        .post("/api/v1/playlists", Some(&pat), json!({"name": "One more"}))
        .await;
    assert_eq!(r.status, StatusCode::CONFLICT, "{}", r.text());
    assert_eq!(r.json()["code"], "playlist_limit");

    // A playlist at the entry cap refuses a new title, but not one it holds.
    let lib: i64 = sqlx::query_scalar("SELECT library_id FROM items WHERE id = ?")
        .bind(alien)
        .fetch_one(h.state.db.pool())
        .await
        .unwrap();
    sqlx::query(
        "WITH RECURSIVE n(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM n WHERE x < ?)
         INSERT INTO items (library_id, kind, identity, title, sort_title, created_at, updated_at)
         SELECT ?, 'movie', 'filler' || x, 'filler', 'filler', 0, 0 FROM n",
    )
    .bind(truckbed_db::playlists::MAX_ENTRIES)
    .bind(lib)
    .execute(h.state.db.pool())
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO playlist_entries (playlist_id, item_id, position, added_at)
         SELECT ?, id, id, 0 FROM items WHERE identity LIKE 'filler%'",
    )
    .bind(last)
    .execute(h.state.db.pool())
    .await
    .unwrap();
    let r = h
        .post(
            &format!("/api/v1/playlists/{last}/items"),
            Some(&pat),
            json!({"itemIds": [alien]}),
        )
        .await;
    assert_eq!(r.status, StatusCode::CONFLICT, "{}", r.text());
    assert_eq!(r.json()["code"], "playlist_full");
    let filler: i64 =
        sqlx::query_scalar("SELECT item_id FROM playlist_entries WHERE playlist_id = ? LIMIT 1")
            .bind(last)
            .fetch_one(h.state.db.pool())
            .await
            .unwrap();
    let done = add(&h, &pat, last, json!({"itemIds": [filler]})).await;
    assert_eq!(done, json!({"added": 0, "alreadyThere": 1}));
}
