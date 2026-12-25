//! Stream limits: which playbacks are remote (`server.local_networks`), the remote bitrate
//! limit, and how many remote playbacks a role lets one account run at once.

use crate::common::{Harness, Resp, direct, movie, role, role_settings, user};
use axum::http::{Method, StatusCode};
use serde_json::{Value, json};
use truckbed_api::accounts::IpNet;
#[cfg(unix)]
use truckbed_api::playbacks::PlaybackPolicy;
#[cfg(unix)]
use truckbed_db::sqlx;

/// An address outside the default local networks.
const AWAY: &str = "203.0.113.7";
/// One inside them.
const HOME: &str = "192.168.1.20";

/// Starts playing `item` from `address`, as `body` asks.
async fn play_from(h: &Harness, token: &str, item: i64, address: &str, body: Value) -> Resp {
    h.send(
        Method::POST,
        &format!("/api/v1/items/{item}/playback"),
        Some(token),
        Some(body),
        &[("x-forwarded-for", address)],
    )
    .await
}

/// Starts playing `item` as it is from `address` and returns the session.
async fn start_from(h: &Harness, token: &str, item: i64, address: &str) -> String {
    let info = play_from(h, token, item, address, direct()).await.json_ok();
    assert_eq!(info["mode"], "direct", "{info}");
    info["sessionId"].as_str().unwrap().to_owned()
}

/// `GET /playback` as `admin`: each session's `remote` flag, by id.
async fn remote_flags(h: &Harness, admin: &str) -> Vec<(String, bool)> {
    let list = h.get("/api/v1/playback", Some(admin)).await.json_ok();
    list.as_array()
        .unwrap()
        .iter()
        .map(|s| {
            (
                s["id"].as_str().unwrap().to_owned(),
                s["remote"].as_bool().unwrap(),
            )
        })
        .collect()
}

/// An account in a role that allows `limit` remote streams.
async fn limited(h: &Harness, admin: &str, name: &str, limit: u32) -> String {
    let role = role(
        h,
        admin,
        json!({"name": format!("{name} role"), "remoteStreams": limit}),
    )
    .await;
    user(h, admin, name, json!({"roleId": role})).await.1
}

#[tokio::test]
async fn a_role_caps_remote_playbacks_and_local_ones_are_free() {
    let h = Harness::new().await;
    let admin = h.admin().await;
    let (_, film) = movie(&h, "Film").await;
    let (_, other) = movie(&h, "Other").await;
    let viewer = limited(&h, &admin, "viewer", 2).await;

    let a = start_from(&h, &viewer, film, AWAY).await;
    let b = start_from(&h, &viewer, other, AWAY).await;
    let refused = play_from(&h, &viewer, film, AWAY, direct()).await;
    assert_eq!(refused.status, StatusCode::TOO_MANY_REQUESTS);
    let body = refused.json();
    assert_eq!(body["code"], "remote_stream_limit", "{body}");
    // A start without a known address is remote too.
    let unknown = h
        .post(
            &format!("/api/v1/items/{film}/playback"),
            Some(&viewer),
            direct(),
        )
        .await;
    assert_eq!(unknown.status, StatusCode::TOO_MANY_REQUESTS);

    // Local playbacks don't count and aren't counted.
    let home = start_from(&h, &viewer, film, HOME).await;
    let mut flags = remote_flags(&h, &admin).await;
    flags.sort();
    let mut expected = vec![(a.clone(), true), (b.clone(), true), (home, false)];
    expected.sort();
    assert_eq!(flags, expected);

    // Replacing its own remote stream (a change of quality) doesn't count twice, and the
    // playback stays remote, wherever the new request comes from.
    let mut body = direct();
    body["replacesSession"] = json!(a);
    let a2 = play_from(&h, &viewer, film, HOME, body).await.json_ok();
    let a2 = a2["sessionId"].as_str().unwrap().to_owned();
    assert!(remote_flags(&h, &admin).await.contains(&(a2.clone(), true)));

    // Ending one frees its place.
    assert_eq!(
        h.delete(&format!("/api/v1/playback/{b}"), Some(&viewer))
            .await
            .status,
        StatusCode::NO_CONTENT
    );
    start_from(&h, &viewer, other, AWAY).await;
    assert_eq!(
        play_from(&h, &viewer, other, AWAY, direct()).await.status,
        StatusCode::TOO_MANY_REQUESTS
    );

    // The limit is per account, and the Admin role has none.
    let other_viewer = {
        let role_id = h.get("/api/v1/auth/me", Some(&viewer)).await.json_ok()["roleId"].clone();
        user(&h, &admin, "other", json!({ "roleId": role_id }))
            .await
            .1
    };
    start_from(&h, &other_viewer, film, AWAY).await;
    for _ in 0..3 {
        start_from(&h, &admin, film, AWAY).await;
    }
}

#[tokio::test]
async fn the_local_networks_apply_without_a_restart() {
    let h = Harness::new().await;
    let admin = h.admin().await;
    let (_, film) = movie(&h, "Film").await;
    let viewer = limited(&h, &admin, "viewer", 1).await;
    let vpn = "100.100.4.5";
    start_from(&h, &viewer, film, vpn).await;
    assert_eq!(
        play_from(&h, &viewer, film, vpn, direct()).await.status,
        StatusCode::TOO_MANY_REQUESTS,
        "100.64.0.0/10 isn't local by default"
    );
    h.set_policy(|p| {
        p.local_networks
            .push(IpNet::parse("100.64.0.0/10").unwrap())
    });
    start_from(&h, &viewer, film, vpn).await;
    start_from(&h, &viewer, film, vpn).await;
}

#[tokio::test]
async fn the_role_field_is_bounded_and_fixed_for_the_admin_role() {
    let h = Harness::new().await;
    let admin = h.admin().await;
    let roles = h.get("/api/v1/roles", Some(&admin)).await.json_ok();
    let builtin = |name: &str| {
        roles
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["builtin"] == name)
            .unwrap_or_else(|| panic!("no {name} role in {roles}"))
            .clone()
    };
    let (owner, default) = (builtin("admin"), builtin("default"));
    assert_eq!(
        (&owner["remoteStreams"], &default["remoteStreams"]),
        (&json!(0), &json!(0))
    );

    let r = h
        .patch(
            &format!("/api/v1/roles/{}", owner["id"]),
            Some(&admin),
            json!({"remoteStreams": 2}),
        )
        .await;
    assert_eq!(r.status, StatusCode::CONFLICT, "{}", r.text());
    // Its settings sent back as they are change nothing.
    let mut same = role_settings(&owner);
    same["name"] = json!("Owners");
    h.patch(
        &format!("/api/v1/roles/{}", owner["id"]),
        Some(&admin),
        same,
    )
    .await
    .json_ok();

    let url = format!("/api/v1/roles/{}", default["id"]);
    let changed = h
        .patch(&url, Some(&admin), json!({"remoteStreams": 3}))
        .await
        .json_ok();
    assert_eq!(changed["remoteStreams"], 3);
    let r = h
        .patch(&url, Some(&admin), json!({"remoteStreams": 101}))
        .await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    let r = h
        .post(
            "/api/v1/roles",
            Some(&admin),
            json!({"name": "Many", "remoteStreams": 101}),
        )
        .await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    let created = h
        .post("/api/v1/roles", Some(&admin), json!({"name": "Plain"}))
        .await
        .json_at(StatusCode::CREATED);
    assert_eq!(created["remoteStreams"], 0, "no limit by default");
}

/// A harness whose ffmpeg needs no media: a subtitle conversion (`-f ass`) takes a moment
/// and writes an empty file; anything else (a session's encoder) starts, writes nothing and
/// runs until its session kills it. Keep the folder for as long as the harness.
#[cfg(unix)]
async fn with_stand_in_ffmpeg() -> (Harness, tempfile::TempDir) {
    use std::os::unix::fs::PermissionsExt;
    let bin = tempfile::tempdir().unwrap();
    let ffmpeg = bin.path().join("ffmpeg");
    std::fs::write(
        &ffmpeg,
        "#!/bin/sh\n\
         for last; do :; done\n\
         case \" $* \" in *\" -f ass \"*) sleep 0.3; : > \"$last\"; exit 0;; esac\n\
         exec sleep 600\n",
    )
    .unwrap();
    std::fs::set_permissions(&ffmpeg, std::fs::Permissions::from_mode(0o755)).unwrap();
    let h = Harness::builder()
        .ffmpeg(ffmpeg.to_str().unwrap())
        .build()
        .await;
    (h, bin)
}

#[cfg(unix)]
#[tokio::test]
async fn the_remote_bitrate_limit_converts_what_is_above_it() {
    let (h, _bin) = with_stand_in_ffmpeg().await;
    let admin = h.admin().await;
    let (_, film) = movie(&h, "Film").await;
    // The film is 6 Mbit/s and plays as it is.
    h.state.playbacks.set_policy(PlaybackPolicy {
        remote_max_bitrate_mbps: 8,
        ..PlaybackPolicy::default()
    });
    start_from(&h, &admin, film, AWAY).await;

    h.state.playbacks.set_policy(PlaybackPolicy {
        remote_max_bitrate_mbps: 3,
        ..PlaybackPolicy::default()
    });
    start_from(&h, &admin, film, HOME).await;
    let info = play_from(&h, &admin, film, AWAY, direct()).await.json_ok();
    assert_eq!(info["mode"], "transcode", "{info}");
    assert_eq!(info["reasons"], json!(["remote_bitrate_limit"]));
    let video = info["video"]["bitrate"].as_u64().unwrap();
    let audio = info["audio"]["bitrate"].as_u64().unwrap_or(0);
    assert!(video + audio <= 3_000_000, "{info}");
    let session = info["sessionId"].as_str().unwrap();
    let stopped = h
        .delete(&format!("/api/v1/playback/{session}"), Some(&admin))
        .await;
    assert_eq!(stopped.status, StatusCode::NO_CONTENT);
}

/// Many starts at once for one account: exactly as many as its role allows get through.
/// Each start burns in a subtitle, whose conversion is awaited between the check and the
/// playback being registered, so a check that only counted would let them all through.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn simultaneous_remote_starts_get_exactly_the_limit() {
    let (h, _bin) = with_stand_in_ffmpeg().await;
    let admin = h.admin().await;
    let (_, film) = movie(&h, "Film").await;
    let viewer = limited(&h, &admin, "viewer", 3).await;
    let srt = h.media.path().join("Film.en.srt");
    std::fs::write(&srt, "1\n00:00:01,000 --> 00:00:02,000\nHello\n").unwrap();
    let subtitle: i64 = sqlx::query_scalar(
        "INSERT INTO external_subtitles (file_id, path, codec)
         SELECT id, ?, 'subrip' FROM media_files WHERE item_id = ? RETURNING id",
    )
    .bind(srt.to_str().unwrap())
    .bind(film)
    .fetch_one(h.state.db.pool())
    .await
    .unwrap();

    let mut body = direct();
    body["burnSubtitle"] = json!(format!("x{subtitle}"));
    let answers = futures::future::join_all(
        (0..20).map(|_| play_from(&h, &viewer, film, AWAY, body.clone())),
    )
    .await;
    let mut statuses: Vec<StatusCode> = answers.iter().map(|r| r.status).collect();
    statuses.sort();
    let ok = statuses.iter().filter(|s| **s == StatusCode::OK).count();
    let refused = statuses
        .iter()
        .filter(|s| **s == StatusCode::TOO_MANY_REQUESTS)
        .count();
    assert_eq!((ok, refused), (3, 17), "{statuses:?}");
    for r in answers.iter().filter(|r| r.status == StatusCode::OK) {
        assert_eq!(r.json()["mode"], "transcode");
    }
    let remote = remote_flags(&h, &admin).await;
    assert_eq!(remote.len(), 3);
    assert!(remote.iter().all(|(_, remote)| *remote));
}

/// Views saved at the same moment: exactly as many as there is room for. A count followed by
/// an insert would let more through.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn simultaneous_views_get_exactly_the_limit() {
    let h = Harness::new().await;
    let admin = h.admin().await;
    let (library, _) = movie(&h, "Film").await;
    let (sam, token) = user(&h, &admin, "sam", json!({})).await;
    truckbed_db::sqlx::query(
        "WITH RECURSIVE n(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM n WHERE x < 97)
         INSERT INTO smart_views (user_id, library_id, name, query, position, created_at, updated_at)
         SELECT ?, ?, 'v' || x, '{}', x, 0, 0 FROM n",
    )
    .bind(sam)
    .bind(library)
    .execute(h.state.db.pool())
    .await
    .unwrap();
    let answers = futures::future::join_all((0..20).map(|n| {
        h.post(
            "/api/v1/me/views",
            Some(&token),
            json!({"libraryId": library, "name": format!("New {n}"), "query": {}}),
        )
    }))
    .await;
    let with = |status: StatusCode| answers.iter().filter(|r| r.status == status).count();
    assert_eq!(
        (with(StatusCode::CREATED), with(StatusCode::CONFLICT)),
        (3, 17),
        "{:?}",
        answers.iter().map(|r| r.status).collect::<Vec<_>>()
    );
    let refused = answers
        .iter()
        .find(|r| r.status == StatusCode::CONFLICT)
        .unwrap();
    assert_eq!(refused.json()["code"], "view_limit", "{}", refused.text());
    let kept = h.get("/api/v1/me/views", Some(&token)).await.json_ok();
    assert_eq!(kept.as_array().unwrap().len(), 100);
}
