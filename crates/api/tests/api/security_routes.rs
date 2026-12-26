//! What the routes that sign devices out, replace recovery codes, delete and scan libraries
//! and list folders do when they succeed.

use std::time::Duration;

use axum::http::StatusCode;
use serde_json::{Value, json};
use truckbed_db::accounts;

use crate::common::{ADMIN_PASSWORD, Harness, PASSWORD, Resp, movie, role, user, wait_for};

#[track_caller]
fn no_content(r: &Resp) {
    assert_eq!(r.status, StatusCode::NO_CONTENT, "{}", r.text());
}

/// Another sign-in of an account [`user`] made.
async fn sign_in_again(h: &Harness, name: &str) -> String {
    let signed_in = h.login(name, PASSWORD).await.json_ok();
    signed_in["token"].as_str().unwrap().to_owned()
}

/// The status each token gets for its own account.
async fn statuses(h: &Harness, tokens: &[&str]) -> Vec<StatusCode> {
    let mut statuses = Vec::new();
    for token in tokens {
        statuses.push(h.get("/api/v1/auth/me", Some(token)).await.status);
    }
    statuses
}

const IN: StatusCode = StatusCode::OK;
const OUT: StatusCode = StatusCode::UNAUTHORIZED;

#[tokio::test]
async fn signing_out_other_devices_keeps_the_one_asking() {
    let h = Harness::new().await;
    let admin = h.admin().await;
    let (_, phone) = user(&h, &admin, "sam", json!({})).await;
    let laptop = sign_in_again(&h, "sam").await;
    let tv = sign_in_again(&h, "sam").await;
    let all = [&phone, &laptop, &tv, &admin].map(String::as_str);
    assert_eq!(statuses(&h, &all).await, [IN, IN, IN, IN]);

    // Asked from the one in the middle, so neither the first sign-in nor the last is kept
    // for its place.
    no_content(&h.delete("/api/v1/me/sessions", Some(&laptop)).await);
    assert_eq!(statuses(&h, &all).await, [OUT, IN, OUT, IN]);
    let devices = h.get("/api/v1/me/sessions", Some(&laptop)).await.json_ok();
    assert_eq!(devices.as_array().map(Vec::len), Some(1), "{devices}");
    assert_eq!(devices[0]["current"], true, "{devices}");
}

#[tokio::test]
async fn signing_a_user_out_ends_every_one_of_their_sessions() {
    let h = Harness::new().await;
    let admin = h.admin().await;
    let second = h.login("admin", ADMIN_PASSWORD).await.json_ok()["token"]
        .as_str()
        .unwrap()
        .to_owned();
    let (sam, phone) = user(&h, &admin, "sam", json!({})).await;
    let tv = sign_in_again(&h, "sam").await;
    let (_, other) = user(&h, &admin, "ann", json!({})).await;
    let all = [&phone, &tv, &other, &admin, &second].map(String::as_str);

    let uri = format!("/api/v1/users/{sam}/sessions");
    no_content(&h.delete(&uri, Some(&admin)).await);
    assert_eq!(statuses(&h, &all).await, [OUT, OUT, IN, IN, IN]);

    // Asked about yourself, the device you ask from stays signed in.
    let me = h.get("/api/v1/auth/me", Some(&admin)).await.json_ok()["id"].clone();
    let uri = format!("/api/v1/users/{me}/sessions");
    no_content(&h.delete(&uri, Some(&admin)).await);
    assert_eq!(statuses(&h, &all).await, [OUT, OUT, IN, IN, OUT]);
}

#[tokio::test]
async fn new_recovery_codes_replace_the_old_ones() {
    let h = Harness::new().await;
    let admin = h.admin().await;
    let (sam, token) = user(&h, &admin, "sam", json!({})).await;
    let password = json!({"password": PASSWORD});

    let setup = h
        .post("/api/v1/me/totp", Some(&token), password.clone())
        .await;
    assert_eq!(setup.status, StatusCode::OK, "{}", setup.text());
    let secret = accounts::totp(&h.state.db, sam)
        .await
        .unwrap()
        .unwrap()
        .secret;
    let code = truckbed_auth::mfa::totp_code(&secret, truckbed_auth::mfa::unix_secs());
    let codes =
        |answer: Value| -> Vec<String> { serde_json::from_value(answer["codes"].clone()).unwrap() };
    let old = codes(
        h.post(
            "/api/v1/me/totp/confirm",
            Some(&token),
            json!({"code": code}),
        )
        .await
        .json_ok(),
    );
    let new = codes(
        h.post("/api/v1/me/totp/recovery-codes", Some(&token), password)
            .await
            .json_ok(),
    );
    assert_eq!((old.len(), new.len()), (10, 10));
    assert!(
        new.iter().all(|code| !old.contains(code)),
        "{old:?} {new:?}"
    );
    let status = h.get("/api/v1/me/totp", Some(&token)).await.json_ok();
    assert_eq!(status["recoveryCodesLeft"], 10, "{status}");

    let sign_in_with = async |code: &str| {
        let challenge = h.login("sam", PASSWORD).await;
        let mfa = challenge.json_at(StatusCode::ACCEPTED)["mfaToken"].clone();
        h.post(
            "/api/v1/auth/login/mfa",
            None,
            json!({"mfaToken": mfa, "code": code}),
        )
        .await
    };
    let refused = sign_in_with(&old[0]).await;
    assert_eq!(
        refused.json_at(StatusCode::UNAUTHORIZED)["code"],
        "invalid_code"
    );
    let signed_in = sign_in_with(&new[0]).await;
    assert_eq!(signed_in.status, StatusCode::OK, "{}", signed_in.text());
}

/// An open session isn't enough to turn two-step sign-in off: for an account whose only second
/// step is a passkey, removing it would.
#[tokio::test]
async fn removing_a_passkey_asks_for_the_password() {
    let h = Harness::new().await;
    let admin = h.admin().await;
    let (sam, token) = user(&h, &admin, "sam", json!({})).await;
    let (_, other) = user(&h, &admin, "ann", json!({})).await;
    let db = &h.state.db;
    let key = accounts::add_passkey(db, sam, b"key", "media.example.com", "Phone", "{}")
        .await
        .unwrap();
    let second_step = async || h.login("sam", PASSWORD).await.status == StatusCode::ACCEPTED;
    let uri = format!("/api/v1/me/passkeys/{key}");
    let remove = format!("{uri}/remove");
    let right = json!({"password": PASSWORD});

    let without = h.delete(&uri, Some(&token)).await;
    assert_eq!(without.status, StatusCode::METHOD_NOT_ALLOWED);
    let without = h.post(&remove, Some(&token), json!({})).await;
    assert_eq!(
        without.status,
        StatusCode::BAD_REQUEST,
        "{}",
        without.text()
    );
    let wrong = json!({"password": "not the password"});
    let wrong = h.post(&remove, Some(&token), wrong).await;
    assert_eq!(
        wrong.json_at(StatusCode::FORBIDDEN)["code"],
        "wrong_password"
    );
    // Someone else's password doesn't reach it either.
    let foreign = h.post(&remove, Some(&other), right.clone()).await;
    assert_eq!(foreign.status, StatusCode::NOT_FOUND, "{}", foreign.text());
    assert!(second_step().await, "the passkey is still there");

    no_content(&h.post(&remove, Some(&token), right.clone()).await);
    assert!(!second_step().await);
    let again = h.post(&remove, Some(&token), right).await;
    assert_eq!(again.status, StatusCode::NOT_FOUND, "{}", again.text());
}

#[tokio::test]
async fn deleting_a_library_takes_its_titles_with_it() {
    let h = Harness::new().await;
    let admin = h.admin().await;
    let (gone, gone_item) = movie(&h, "Gone film").await;
    let (kept, kept_item) = movie(&h, "Kept film").await;
    // What the owner sees: the libraries, what search finds and how each is answered.
    let seen = async || {
        let ids = |list: Value| -> Vec<i64> {
            let list = list.as_array().unwrap();
            list.iter().map(|x| x["id"].as_i64().unwrap()).collect()
        };
        let libraries = ids(h.get("/api/v1/libraries", Some(&admin)).await.json_ok());
        let mut found = ids(h.get("/api/v1/search?q=film", Some(&admin)).await.json_ok());
        found.sort_unstable();
        let mut statuses = Vec::new();
        for uri in [
            format!("/api/v1/libraries/{gone}"),
            format!("/api/v1/items/{gone_item}"),
            format!("/api/v1/libraries/{kept}"),
            format!("/api/v1/items/{kept_item}"),
        ] {
            statuses.push(h.get(&uri, Some(&admin)).await.status);
        }
        (libraries, found, statuses)
    };
    let ok = StatusCode::OK;
    let not_found = StatusCode::NOT_FOUND;
    assert_eq!(
        seen().await,
        (
            vec![gone, kept],
            vec![gone_item, kept_item],
            vec![ok, ok, ok, ok]
        )
    );

    let uri = format!("/api/v1/libraries/{gone}");
    no_content(&h.delete(&uri, Some(&admin)).await);
    assert_eq!(
        seen().await,
        (
            vec![kept],
            vec![kept_item],
            vec![not_found, not_found, ok, ok]
        )
    );
    let again = h.delete(&uri, Some(&admin)).await;
    assert_eq!(again.status, not_found, "{}", again.text());
}

#[tokio::test]
async fn asking_for_a_scan_finds_a_new_file() {
    let h = Harness::new().await;
    let admin = h.admin().await;
    let films = h.media.path().join("films");
    tokio::fs::create_dir(&films).await.unwrap();
    tokio::fs::write(films.join("First (2001).mp4"), b"x")
        .await
        .unwrap();
    let library = h
        .post(
            "/api/v1/libraries",
            Some(&admin),
            json!({"name": "Films", "kind": "movies", "paths": [films]}),
        )
        .await
        .json_at(StatusCode::CREATED)["id"]
        .as_i64()
        .unwrap();

    // The titles the library lists once it has `count` of them and no scan is left to do.
    let listed_when_idle = async |count: usize| {
        wait_for(
            &format!("{count} titles and no scan"),
            Duration::from_secs(20),
            async || {
                let activity = h
                    .get("/api/v1/libraries/activity", Some(&admin))
                    .await
                    .json_ok();
                let uri = format!("/api/v1/libraries/{library}/items?sort=title");
                let page = h.get(&uri, Some(&admin)).await.json_ok();
                let titles: Vec<String> = page["items"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|i| i["title"].as_str().unwrap().to_owned())
                    .collect();
                let idle = activity["running"].is_null() && activity["queued"] == json!([]);
                if idle && titles.len() == count {
                    Ok(titles)
                } else {
                    Err(format!("{titles:?}, {activity}"))
                }
            },
        )
        .await
    };
    // Adding the library scans it. Nothing watches the folder here, so only another scan
    // finds what is put in it afterwards.
    assert_eq!(listed_when_idle(1).await, ["First"]);
    tokio::fs::write(films.join("Second (2002).mp4"), b"x")
        .await
        .unwrap();

    let uri = format!("/api/v1/libraries/{library}/scan");
    let queued = h
        .send(axum::http::Method::POST, &uri, Some(&admin), None, &[])
        .await;
    assert_eq!(queued.status, StatusCode::ACCEPTED, "{}", queued.text());
    assert_eq!(listed_when_idle(2).await, ["First", "Second"]);
}

#[tokio::test]
async fn the_folder_list_has_the_folders_of_the_folder_asked_about() {
    let h = Harness::new().await;
    let admin = h.admin().await;
    let libraries = role(
        &h,
        &admin,
        json!({"name": "Librarians", "permissions": ["manage_libraries"]}),
    )
    .await;
    let (_, librarian) = user(&h, &admin, "lee", json!({"roleId": libraries})).await;
    let root = h.media.path().join("root");
    for folder in ["beta", "Alpha", "gamma/deeper", ".hidden"] {
        tokio::fs::create_dir_all(root.join(folder)).await.unwrap();
    }
    tokio::fs::write(root.join("a file.txt"), b"x")
        .await
        .unwrap();

    let text = |path: &std::path::Path| path.to_str().unwrap().to_owned();
    // A temporary folder's path may hold characters a query can't.
    let query: String = text(&root).bytes().map(|b| format!("%{b:02X}")).collect();
    let listing = h
        .get(
            &format!("/api/v1/system/directories?path={query}"),
            Some(&librarian),
        )
        .await
        .json_ok();
    let entry = |name: &str| json!({"name": name, "path": text(&root.join(name))});
    assert_eq!(
        listing,
        json!({
            "path": text(&root),
            "parent": text(h.media.path()),
            "directories": [entry("Alpha"), entry("beta"), entry("gamma")],
        })
    );
}
