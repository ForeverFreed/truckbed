//! What belongs to one account: its playbacks and its saved views. Another account is
//! answered as if they didn't exist; one with `manage_users` may also look at a playback's
//! state and stop it (`POST /playback/{session}/stop`), but what it plays, and a view, stay
//! their owner's.

use axum::http::{Method, StatusCode};
use serde_json::{Value, json};

use crate::common::{Harness, movie, role, start, user};
use crate::direct_play::{CONTENT, film_on_disk};

/// The owner, another account like it, and one that manages users.
struct Accounts {
    owner: String,
    stranger: String,
    manager: String,
}

async fn accounts(h: &Harness, admin: &str) -> Accounts {
    let managers = role(
        h,
        admin,
        json!({"name": "Helpers", "permissions": ["manage_users"]}),
    )
    .await;
    let account = async |name: &str, extra: Value| user(h, admin, name, extra).await.1;
    Accounts {
        owner: account("ann", json!({})).await,
        stranger: account("sam", json!({})).await,
        manager: account("mia", json!({"roleId": managers})).await,
    }
}

/// Someone who manages users ends another account's playback by stopping it, which its viewer
/// is told: `DELETE` is for one's own, and is answered to anyone else as for no playback.
async fn stop_is_the_managers_way_to_end(h: &Harness, who: &Accounts, session: &str) {
    let uri = format!("/api/v1/playback/{session}");
    let unknown = "/api/v1/playback/nope";
    is_unknown_to(h, &who.manager, Method::DELETE, &uri, unknown, None).await;
    let kept = h.get(&uri, Some(&who.owner)).await;
    assert_eq!(kept.status, StatusCode::OK, "{}", kept.text());
    let stop = format!("{uri}/stop");
    let stopped = h.post(&stop, Some(&who.manager), json!({})).await;
    assert_eq!(stopped.status, StatusCode::NO_CONTENT, "{}", stopped.text());
}

/// `method` on `uri` must be answered exactly as on `unknown`, the same request naming
/// something that doesn't exist: 404 `not_found`.
async fn is_unknown_to(
    h: &Harness,
    token: &str,
    method: Method,
    uri: &str,
    unknown: &str,
    body: Option<Value>,
) {
    let refused = h
        .send(method.clone(), uri, Some(token), body.clone(), &[])
        .await;
    assert_eq!(
        refused.status,
        StatusCode::NOT_FOUND,
        "{method} {uri}: {}",
        refused.text()
    );
    assert_eq!(refused.json()["code"], "not_found", "{method} {uri}");
    let missing = h
        .send(method.clone(), unknown, Some(token), body, &[])
        .await;
    assert_eq!(
        (refused.status, refused.text()),
        (missing.status, missing.text()),
        "{method} {uri} tells more than {unknown}"
    );
}

#[tokio::test]
async fn a_direct_playback_is_its_accounts_own() {
    let h = Harness::new().await;
    let admin = h.admin().await;
    let who = accounts(&h, &admin).await;
    let (film, file) = film_on_disk(&h, "Film").await;
    let session = start(&h, &who.owner, film, None).await;
    let info_of = |session: &str| format!("/api/v1/playback/{session}");
    let file_of =
        |session: &str| format!("/api/v1/items/{film}/stream?fileId={file}&session={session}");
    let still_the_owners = async |when: &str| {
        let info = h.get(&info_of(&session), Some(&who.owner)).await;
        assert_eq!(info.status, StatusCode::OK, "{when}: {}", info.text());
        let served = h.get(&file_of(&session), Some(&who.owner)).await;
        assert_eq!(served.status, StatusCode::OK, "{when}: {}", served.text());
        assert_eq!(served.body, CONTENT, "{when}");
    };
    still_the_owners("to begin with").await;

    for (method, uri, unknown) in [
        (Method::GET, info_of(&session), info_of("nope")),
        (Method::DELETE, info_of(&session), info_of("nope")),
        (Method::GET, file_of(&session), file_of("nope")),
    ] {
        is_unknown_to(&h, &who.stranger, method, &uri, &unknown, None).await;
    }
    for (what, body) in [("stop", json!({})), ("message", json!({"text": "hi"}))] {
        let uri = format!("{}/{what}", info_of(&session));
        let r = h.post(&uri, Some(&who.stranger), body).await;
        assert_eq!(r.status, StatusCode::FORBIDDEN, "{uri}: {}", r.text());
    }
    // A report that names it is told the playback isn't there, and changes nothing about it.
    let report = json!({"positionMs": 5000, "sessionId": session, "state": "paused"});
    let progress = h
        .post(
            &format!("/api/v1/items/{film}/progress"),
            Some(&who.stranger),
            report,
        )
        .await
        .json_ok();
    assert_eq!(progress["sessionEnded"], true, "{progress}");
    let playbacks = h.get("/api/v1/playback", Some(&admin)).await.json_ok();
    assert_eq!(playbacks[0]["state"], "buffering", "{playbacks}");
    assert_eq!(playbacks[0]["positionMs"], 0, "{playbacks}");
    still_the_owners("after another account's requests").await;

    // Naming it as the one to take over from is ignored: the other account gets a playback
    // of its own, next to the owner's.
    let theirs = start(&h, &who.stranger, film, Some(&session)).await;
    assert_ne!(theirs, session);
    still_the_owners("after another account tried to take over").await;
    let playbacks = h.get("/api/v1/playback", Some(&admin)).await.json_ok();
    let mut ids: Vec<&str> = playbacks
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["id"].as_str().unwrap())
        .collect();
    ids.sort_unstable();
    let mut expected = [session.as_str(), theirs.as_str()];
    expected.sort_unstable();
    assert_eq!(ids, expected);

    // Managing users opens the playback's state and stops it, not its file.
    is_unknown_to(
        &h,
        &who.manager,
        Method::GET,
        &file_of(&session),
        &file_of("nope"),
        None,
    )
    .await;
    let seen = h
        .get(&info_of(&session), Some(&who.manager))
        .await
        .json_ok();
    assert_eq!(seen["id"], session.as_str(), "{seen}");
    stop_is_the_managers_way_to_end(&h, &who, &session).await;
    let gone = h.get(&info_of(&session), Some(&who.owner)).await;
    assert_eq!(gone.status, StatusCode::NOT_FOUND, "{}", gone.text());
}

/// A harness whose ffmpeg needs no media: it starts, writes nothing and runs until its
/// session kills it. Playlists don't wait for it.
#[cfg(unix)]
pub async fn with_idle_ffmpeg() -> Harness {
    Harness::builder()
        .ffmpeg(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../transcode/tests/fixtures/idle-ffmpeg.sh"
        ))
        .build()
        .await
}

/// Starts converting `item` (taking over from `replaces`) and returns the session.
#[cfg(unix)]
pub async fn convert(h: &Harness, token: &str, item: i64, replaces: Option<&str>) -> String {
    let mut body = crate::common::direct();
    body["forceTranscode"] = json!(true);
    if let Some(old) = replaces {
        body["replacesSession"] = json!(old);
    }
    let uri = format!("/api/v1/items/{item}/playback");
    let info = h.post(&uri, Some(token), body).await.json_ok();
    assert_eq!(info["mode"], "transcode", "{info}");
    info["sessionId"].as_str().unwrap().to_owned()
}

#[cfg(unix)]
#[tokio::test]
async fn an_hls_playback_is_its_accounts_own() {
    let h = with_idle_ffmpeg().await;
    let admin = h.admin().await;
    let who = accounts(&h, &admin).await;
    let (_, film) = movie(&h, "Film").await;
    let session = convert(&h, &who.owner, film, None).await;

    // The master playlist and the segments wait for the encoder, which here writes nothing:
    // the owner's own requests below are for what answers without it.
    let master_of = |session: &str| format!("/api/v1/playback/{session}/master.m3u8");
    let own = h
        .get(&format!("/api/v1/playback/{session}"), Some(&who.owner))
        .await
        .json_ok();
    let rendition = own["renditions"][0]["id"]
        .as_str()
        .unwrap_or_else(|| panic!("no rendition in {own}"))
        .to_owned();
    let file = h
        .get(&format!("/api/v1/items/{film}"), Some(&who.owner))
        .await
        .json_ok()["files"][0]["id"]
        .as_i64()
        .unwrap();
    // Every URL that serves what the playback plays, with `session` in it.
    let media_of = |session: &str| {
        let base = format!("/api/v1/playback/{session}");
        [
            format!("{base}/{rendition}/index.m3u8"),
            master_of(session),
            format!("{base}/{rendition}/init.mp4"),
            format!("{base}/{rendition}/0.m4s"),
            format!("/api/v1/items/{film}/stream?fileId={file}&session={session}"),
        ]
    };
    for token in [&who.stranger, &who.manager] {
        for (uri, unknown) in media_of(&session).into_iter().zip(media_of("nope")) {
            is_unknown_to(&h, token, Method::GET, &uri, &unknown, None).await;
        }
    }
    let state_of = |session: &str| format!("/api/v1/playback/{session}");
    for method in [Method::GET, Method::DELETE] {
        let (uri, unknown) = (state_of(&session), state_of("nope"));
        is_unknown_to(&h, &who.stranger, method, &uri, &unknown, None).await;
    }

    let still_the_owners = async |when: &str| {
        for uri in [
            format!("/api/v1/playback/{session}/{rendition}/index.m3u8"),
            format!("/api/v1/playback/{session}"),
        ] {
            let r = h.get(&uri, Some(&who.owner)).await;
            assert_eq!(r.status, StatusCode::OK, "{when}, {uri}: {}", r.text());
        }
    };
    still_the_owners("after another account's requests").await;
    // Taking over from it is ignored, by a conversion and by the file played as it is.
    let converted = convert(&h, &who.stranger, film, Some(&session)).await;
    still_the_owners("after another account's conversion named it").await;
    let as_it_is = start(&h, &who.stranger, film, Some(&session)).await;
    still_the_owners("after another account's direct play named it").await;
    for theirs in [converted, as_it_is] {
        let uri = format!("/api/v1/playback/{theirs}");
        let ended = h.delete(&uri, Some(&who.stranger)).await;
        assert_eq!(ended.status, StatusCode::NO_CONTENT, "{}", ended.text());
    }

    // Managing users shows its state and stops it.
    let seen = h.get(&state_of(&session), Some(&who.manager)).await;
    assert_eq!(seen.json_ok()["id"], session.as_str());
    stop_is_the_managers_way_to_end(&h, &who, &session).await;
    let playlist = format!("/api/v1/playback/{session}/{rendition}/index.m3u8");
    let gone = h.get(&playlist, Some(&who.owner)).await;
    assert_eq!(gone.status, StatusCode::NOT_FOUND, "{}", gone.text());
}

#[tokio::test]
async fn a_saved_view_is_rewritten_and_deleted_by_its_account_only() {
    let h = Harness::new().await;
    let admin = h.admin().await;
    let who = accounts(&h, &admin).await;
    let (library, _) = movie(&h, "Film").await;
    let view = h
        .post(
            "/api/v1/me/views",
            Some(&who.owner),
            json!({"libraryId": library, "name": "Mine", "query": {"search": "heat"}}),
        )
        .await
        .json_at(StatusCode::CREATED);
    let uri = format!("/api/v1/me/views/{}", view["id"]);
    let unknown = "/api/v1/me/views/999999";
    let rewrite = json!({"libraryId": library, "name": "Theirs", "query": {}});

    for (name, token) in [
        ("another account", &who.stranger),
        ("a manager", &who.manager),
    ] {
        for (method, body) in [(Method::PUT, Some(rewrite.clone())), (Method::DELETE, None)] {
            is_unknown_to(&h, token, method, &uri, unknown, body).await;
        }
        let kept = h.get("/api/v1/me/views", Some(&who.owner)).await.json_ok();
        assert_eq!(kept, json!([view]), "after {name}");
        let theirs = h.get("/api/v1/me/views", Some(token)).await.json_ok();
        assert_eq!(theirs, json!([]), "{name}");
    }
}
