//! Library folders don't overlap: a folder that is, contains or lies inside a folder of any
//! library is refused, and an overlap stored before that rule is reported until it is changed.

use axum::http::StatusCode;
use serde_json::{Value, json};
use truckbed_core::model::LibraryKind;
use truckbed_db::libraries;

use crate::common::{Harness, Resp};

/// A folder below the harness's media folder, made if it isn't there.
fn folder(h: &Harness, relative: &str) -> String {
    let path = relative
        .split('/')
        .fold(h.media.path().to_path_buf(), |path, part| path.join(part));
    std::fs::create_dir_all(&path).unwrap();
    path.to_string_lossy().into_owned()
}

async fn add(h: &Harness, admin: &str, name: &str, paths: &[String]) -> Resp {
    h.post(
        "/api/v1/libraries",
        Some(admin),
        json!({"name": name, "kind": "movies", "paths": paths}),
    )
    .await
}

async fn change(h: &Harness, admin: &str, id: i64, body: Value) -> Resp {
    h.patch(&format!("/api/v1/libraries/{id}"), Some(admin), body)
        .await
}

#[track_caller]
fn refused(r: &Resp, names: &[&str]) {
    assert_eq!(r.status, StatusCode::BAD_REQUEST, "{}", r.text());
    assert_eq!(r.json()["code"], "library_folder_overlaps");
    let message = r.json()["message"].as_str().unwrap().to_owned();
    for name in names {
        assert!(message.contains(name), "{name}: {message}");
    }
}

#[tokio::test]
async fn a_folder_that_overlaps_another_librarys_is_refused() {
    let h = Harness::new().await;
    let admin = h.admin().await;
    let movies = folder(&h, "media/Movies");
    let kids = folder(&h, "media/Movies/Kids");
    let beside = folder(&h, "media/Movies2");
    let parent = folder(&h, "media");
    let r = add(&h, &admin, "Films", std::slice::from_ref(&movies)).await;
    let films = r.json_at(StatusCode::CREATED)["id"].as_i64().unwrap();

    // The same folder however it is written, one inside it and one around it.
    let same = [
        movies.clone(),
        format!("{movies}/"),
        format!("{parent}/./Movies//"),
        format!("{beside}/../Movies"),
    ];
    for path in same.iter().chain([&kids, &parent]) {
        let r = add(&h, &admin, "Other", std::slice::from_ref(path)).await;
        refused(&r, &["Films", &movies]);
    }
    // One good folder doesn't carry a bad one in, and nothing is stored.
    let r = add(&h, &admin, "Other", &[beside.clone(), kids.clone()]).await;
    refused(&r, &[&kids]);
    assert_eq!(libraries::list(&h.state.db).await.unwrap().len(), 1);

    // A name that only starts the same is another folder.
    let r = add(&h, &admin, "Other", std::slice::from_ref(&beside)).await;
    let other = r.json_at(StatusCode::CREATED)["id"].as_i64().unwrap();
    let r = change(&h, &admin, other, json!({"name": "New", "paths": [kids]})).await;
    refused(&r, &["Films"]);
    let stored = libraries::get(&h.state.db, other).await.unwrap().unwrap();
    assert_eq!(
        (stored.name.as_str(), stored.paths),
        ("Other", vec![beside]),
        "a refused change stores none of it"
    );

    // Its own folders: one inside another is refused, the ones it has are not.
    let r = change(&h, &admin, films, json!({"paths": [movies, kids]})).await;
    refused(&r, &[&movies, &kids]);
    let r = change(
        &h,
        &admin,
        films,
        json!({"name": "Cinema", "paths": [movies]}),
    )
    .await;
    assert_eq!(r.json_ok()["name"], "Cinema");
    // Moving to a folder inside its own old one: the old one is going.
    let r = change(&h, &admin, films, json!({"paths": [kids]})).await;
    assert_eq!(r.json_ok()["paths"], json!([kids]));
}

#[tokio::test]
async fn an_overlap_that_exists_is_reported_until_it_is_changed() {
    let h = Harness::new().await;
    let admin = h.admin().await;
    let movies = folder(&h, "Movies");
    let kids = folder(&h, "Movies/Kids");
    let docs = folder(&h, "Movies/Docs");
    let elsewhere = folder(&h, "Elsewhere");
    // Stored before the rule.
    let films = libraries::create(
        &h.state.db,
        "Films",
        LibraryKind::Movies,
        std::slice::from_ref(&movies),
    )
    .await
    .unwrap();
    let children = libraries::create(
        &h.state.db,
        "Children",
        LibraryKind::Movies,
        &[docs.clone(), kids.clone()],
    )
    .await
    .unwrap();
    let overlaps = async || -> Vec<Value> {
        let problems = h.get("/api/v1/system/problems", Some(&admin)).await;
        problems
            .json_ok()
            .as_array()
            .unwrap()
            .iter()
            .filter(|p| p["code"] == "library_folders_overlap")
            .cloned()
            .collect()
    };
    let found = overlaps().await;
    assert_eq!(found.len(), 2, "one for each pair: {found:?}");
    assert!(found.iter().all(|p| p["severity"] == "warning"));
    assert!(
        found.iter().any(|p| p["params"]
            == json!({
                "library": "Children", "libraryId": children.to_string(), "path": kids,
                "otherLibrary": "Films", "otherLibraryId": films.to_string(), "otherPath": movies,
            })),
        "{found:?}"
    );

    // The library still saves with the folders it has, and gives them up one at a time.
    let r = change(
        &h,
        &admin,
        children,
        json!({"name": "Kids", "paths": [docs, kids]}),
    )
    .await;
    assert_eq!(r.json_ok()["name"], "Kids");
    assert_eq!(overlaps().await.len(), 2);
    let r = change(&h, &admin, children, json!({"paths": [kids]})).await;
    assert_eq!(r.json_ok()["paths"], json!([kids]));
    assert_eq!(overlaps().await.len(), 1);
    let r = change(&h, &admin, children, json!({"paths": [elsewhere]})).await;
    assert_eq!(r.json_ok()["paths"], json!([elsewhere]));
    assert_eq!(overlaps().await, Vec::<Value>::new());
}
