//! End-to-end API flows against an in-memory database and a temp library folder.

use std::time::Duration;

use crate::common::{Harness, SETUP_TOKEN, direct, role, start, user, wait_for};
use crate::contract::file_answers;
use crate::direct_play::film_on_disk;
use axum::body::Body;
use axum::http::{Method, Request, StatusCode, header};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tower::ServiceExt;
use truckbed_api::playbacks::PlaybackPolicy;
use truckbed_db::sqlx;

#[tokio::test]
async fn series_next_episode_and_user_track_preferences() {
    let h = Harness::new().await;
    let admin = h.admin().await;
    let db = h.state.db.pool();
    let library: i64 = sqlx::query_scalar("INSERT INTO libraries (name, kind, created_at, updated_at) VALUES ('Shows', 'shows', 0, 0) RETURNING id")
        .fetch_one(db).await.unwrap();
    async fn item(
        db: &sqlx::SqlitePool,
        lib: i64,
        parent: Option<i64>,
        kind: &str,
        name: &str,
        index: Option<i64>,
    ) -> i64 {
        sqlx::query_scalar("INSERT INTO items (library_id, parent_id, kind, identity, title, sort_title, index_number, created_at, updated_at) VALUES (?, ?, ?, ?, ?, ?, ?, 0, 0) RETURNING id")
            .bind(lib).bind(parent).bind(kind).bind(name).bind(name).bind(name).bind(index).fetch_one(db).await.unwrap()
    }
    let series = item(db, library, None, "series", "Show", None).await;
    let s1 = item(db, library, Some(series), "season", "One", Some(1)).await;
    let s2 = item(db, library, Some(series), "season", "Two", Some(2)).await;
    let e1 = item(db, library, Some(s1), "episode", "Episode one", Some(1)).await;
    let e2 = item(db, library, Some(s2), "episode", "Episode two", Some(1)).await;
    for (id, path) in [(e1, "/one.mkv"), (e2, "/two.mkv")] {
        sqlx::query("INSERT INTO media_files (item_id, path, size, mtime_ms, created_at, updated_at) VALUES (?, ?, 1, 0, 0, 0)")
            .bind(id).bind(path).execute(db).await.unwrap();
    }
    sqlx::query("UPDATE items SET overview = 'It begins.' WHERE id = ?")
        .bind(e1)
        .execute(db)
        .await
        .unwrap();
    let episodes = h
        .get(&format!("/api/v1/items/{s1}/children"), Some(&admin))
        .await;
    assert_eq!(episodes.status, StatusCode::OK);
    assert_eq!(episodes.json()[0]["overview"], "It begins.");
    let next = |id| format!("/api/v1/items/{id}/next-episode");
    assert_eq!(
        h.get(&next(series), Some(&admin)).await.json_ok()["episode"]["id"],
        e1
    );
    assert_eq!(
        h.get(&next(e1), Some(&admin)).await.json_ok()["episode"]["id"],
        e2,
        "crosses seasons"
    );
    assert_eq!(
        h.get(&next(e2), Some(&admin)).await.json_ok()["episode"],
        Value::Null
    );
    h.send(
        Method::POST,
        &format!("/api/v1/items/{e1}/played"),
        Some(&admin),
        None,
        &[],
    )
    .await;
    assert_eq!(
        h.get(&next(series), Some(&admin)).await.json_ok()["episode"]["id"],
        e2
    );

    let tracks = |id| format!("/api/v1/items/{id}/track-preferences");
    assert_eq!(
        h.get(&tracks(e1), Some(&admin)).await.json_ok()["preferences"],
        Value::Null
    );
    let choice =
        json!({"audio": {"language": "eng", "title": null, "channels": 2}, "subtitle": null});
    assert_eq!(
        h.put(&tracks(e1), Some(&admin), choice.clone())
            .await
            .status,
        StatusCode::OK
    );
    assert_eq!(
        h.get(&tracks(e2), Some(&admin)).await.json_ok()["preferences"],
        choice
    );

    let created = h
        .post(
            "/api/v1/users",
            Some(&admin),
            json!({"username":"other", "password":"other password 1"}),
        )
        .await;
    assert_eq!(created.status, StatusCode::CREATED);
    let other = h.login("other", "other password 1").await.json_ok()["token"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(
        h.get(&tracks(e2), Some(&other)).await.json_ok()["preferences"],
        Value::Null
    );
    assert_eq!(
        h.get(&next(series), Some(&other)).await.json_ok()["episode"]["id"],
        e1
    );
}

#[tokio::test]
async fn chapter_and_commentary_metadata_reaches_playback_and_item_detail() {
    use truckbed_core::model::StreamKind;
    use truckbed_db::media::{self, Chapter, MediaStream, ProbeResult};
    let h = Harness::new().await;
    let admin = h.admin().await;
    let db = h.state.db.pool();
    let lib: i64 = sqlx::query_scalar("INSERT INTO libraries (name, kind, created_at, updated_at) VALUES ('Movies', 'movies', 0, 0) RETURNING id").fetch_one(db).await.unwrap();
    let item: i64 = sqlx::query_scalar("INSERT INTO items (library_id, kind, identity, title, sort_title, created_at, updated_at) VALUES (?, 'movie', 'chapter-test', 'Movie', 'movie', 0, 0) RETURNING id").bind(lib).fetch_one(db).await.unwrap();
    let file: i64 = sqlx::query_scalar("INSERT INTO media_files (item_id, path, size, mtime_ms, created_at, updated_at) VALUES (?, '/chapter.mp4', 1, 0, 0, 0) RETURNING id").bind(item).fetch_one(db).await.unwrap();
    media::set_probe(
        &h.state.db,
        file,
        &ProbeResult {
            container: Some("mov,mp4,m4a,3gp,3g2,mj2".into()),
            duration_ms: Some(10000),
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
                    is_commentary: true,
                    ..Default::default()
                },
                MediaStream {
                    index: 2,
                    kind: Some(StreamKind::Subtitle),
                    codec: Some("subrip".into()),
                    language: Some("eng".into()),
                    is_forced: true,
                    is_hearing_impaired: true,
                    is_commentary: true,
                    ..Default::default()
                },
            ],
            chapters: vec![Chapter {
                start_ms: 1000,
                end_ms: 5000,
                title: Some("Opening".into()),
            }],
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let detail = h
        .get(&format!("/api/v1/items/{item}"), Some(&admin))
        .await
        .json_ok();
    assert_eq!(detail["files"][0]["streams"][1]["isCommentary"], true);
    let expected = json!([{"startMs": 1000, "endMs": 5000, "title": "Opening"}]);
    assert_eq!(detail["files"][0]["chapters"], expected);
    let playback = h.post(&format!("/api/v1/items/{item}/playback"), Some(&admin), json!({"capabilities": {"containers": ["mp4"], "videoCodecs": ["h264"], "audioCodecs": ["aac"]}})).await;
    assert_eq!(playback.status, StatusCode::OK, "{:?}", playback.json());
    let body = playback.json();
    assert_eq!(body["chapters"], expected);
    assert_eq!(body["subtitles"][0]["isForced"], true);
    assert_eq!(body["subtitles"][0]["isHearingImpaired"], true);
    assert_eq!(body["subtitles"][0]["isCommentary"], true);
}

#[tokio::test]
async fn setup_then_login_and_throttling() {
    let h = Harness::new().await;
    assert_eq!(
        h.get("/api/v1/setup", None).await.json_ok()["setupRequired"],
        true
    );
    assert_eq!(
        h.get("/api/v1/auth/me", None).await.status,
        StatusCode::UNAUTHORIZED
    );

    let wrong = h
        .post(
            "/api/v1/setup",
            None,
            json!({"setupToken": "nope", "username": "admin", "password": "correct horse battery"}),
        )
        .await;
    assert_eq!(wrong.status, StatusCode::FORBIDDEN);

    let r = h
        .post(
            "/api/v1/setup",
            None,
            json!({"setupToken": SETUP_TOKEN, "username": "admin", "password": "correct horse battery"}),
        )
        .await;
    assert_eq!(r.status, StatusCode::CREATED);
    let cookie = r.headers[header::SET_COOKIE].to_str().unwrap();
    assert!(cookie.contains("HttpOnly") && cookie.contains("SameSite=Lax"));
    let token = r.json()["token"].as_str().unwrap().to_owned();

    let again = h
        .post("/api/v1/setup", None, json!({"setupToken": SETUP_TOKEN, "username": "x", "password": "correct horse battery"}))
        .await;
    assert_eq!(again.status, StatusCode::CONFLICT, "setup is one-time");
    assert_eq!(
        h.get("/api/v1/setup", None).await.json_ok()["setupRequired"],
        false
    );

    let me = h.get("/api/v1/auth/me", Some(&token)).await;
    assert_eq!(me.json_ok()["roleName"], "Admin");

    assert_eq!(
        h.login("ADMIN", "correct horse battery").await.status,
        StatusCode::OK
    );
    for _ in 0..3 {
        assert_eq!(
            h.login("admin", "wrong").await.status,
            StatusCode::UNAUTHORIZED
        );
    }
    let locked = h.login("admin", "correct horse battery").await;
    assert_eq!(locked.status, StatusCode::TOO_MANY_REQUESTS);
    assert!(locked.headers.contains_key(header::RETRY_AFTER));

    let out = h
        .send(Method::POST, "/api/v1/auth/logout", Some(&token), None, &[])
        .await;
    assert_eq!(out.status, StatusCode::NO_CONTENT);
    assert_eq!(
        h.get("/api/v1/auth/me", Some(&token)).await.status,
        StatusCode::UNAUTHORIZED
    );
}

/// A movie library holding one fake film, "Heat (1995)", scanned. Returns the library's
/// and the film's ids.
async fn heat_library(h: &Harness, admin: &str) -> (i64, i64) {
    let movie_dir = h.media.path().join("Heat (1995)");
    std::fs::create_dir_all(&movie_dir).unwrap();
    std::fs::write(movie_dir.join("Heat (1995).mkv"), b"0123456789abcdef").unwrap();

    let created = h
        .post(
            "/api/v1/libraries",
            Some(admin),
            json!({"name": "Movies", "kind": "movies", "paths": [h.media.path().to_string_lossy()]}),
        )
        .await;
    assert_eq!(created.status, StatusCode::CREATED, "{:?}", created.json());
    let lib = created.json()["id"].as_i64().unwrap();
    // Run the scan inline instead of waiting for the queued one.
    h.state.library.scan(lib, false).await.unwrap();
    let page = h
        .get(
            &format!("/api/v1/libraries/{lib}/items?sort=title"),
            Some(admin),
        )
        .await
        .json_ok();
    let item = page["items"][0]["id"].as_i64().unwrap();
    (lib, item)
}

#[tokio::test]
async fn a_library_folder_that_does_not_exist_is_refused() {
    let h = Harness::new().await;
    let admin = h.admin().await;
    let bad = h
        .post(
            "/api/v1/libraries",
            Some(&admin),
            json!({"name": "Movies", "kind": "movies", "paths": ["/nope"]}),
        )
        .await;
    assert_eq!(bad.status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn a_scanned_movie_is_listed_with_its_file() {
    let h = Harness::new().await;
    let admin = h.admin().await;
    let (lib, item) = heat_library(&h, &admin).await;

    let page = h
        .get(
            &format!("/api/v1/libraries/{lib}/items?sort=title"),
            Some(&admin),
        )
        .await
        .json_ok();
    assert_eq!(page["total"], 1);
    assert_eq!(page["items"][0]["id"], item);
    assert_eq!(page["items"][0]["title"], "Heat");
    assert_eq!(page["items"][0]["year"], 1995);

    let detail = h
        .get(&format!("/api/v1/items/{item}"), Some(&admin))
        .await
        .json_ok();
    assert_eq!(detail["kind"], "movie");
    assert_eq!(detail["files"][0]["fileName"], "Heat (1995).mkv");
    assert!(detail["files"][0]["path"].is_string(), "admins see paths");
}

#[tokio::test]
async fn direct_streams_answer_ranges_and_refuse_a_sign_in_token_in_the_query() {
    let h = Harness::new().await;
    let admin = h.admin().await;
    let (item, _) = film_on_disk(&h, "Film").await;
    let session = start(&h, &admin, item, None).await;
    let url = format!("/api/v1/items/{item}/stream?session={session}");

    // Direct play with a range request.
    let partial = h
        .send(
            Method::GET,
            &url,
            Some(&admin),
            None,
            &[("range", "bytes=4-7")],
        )
        .await;
    assert_eq!(partial.status, StatusCode::PARTIAL_CONTENT);
    assert_eq!(partial.body, b"4567");
    // A sign-in token is never accepted in the query (it would end up in logs and history);
    // players without the cookie use a scoped stream token (`?st=`) instead.
    let via_query = h.get(&format!("{url}&token={admin}"), None).await;
    assert_eq!(via_query.status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn progress_resumes_and_played_finishes_a_movie() {
    let h = Harness::new().await;
    let admin = h.admin().await;
    let (_, item) = heat_library(&h, &admin).await;

    let progress = h
        .post(
            &format!("/api/v1/items/{item}/progress"),
            Some(&admin),
            json!({"positionMs": 600_000, "durationMs": 10_000_000}),
        )
        .await;
    assert_eq!(progress.json_ok()["positionMs"], 600_000);
    let resume = h.get("/api/v1/items/resume", Some(&admin)).await.json_ok();
    assert_eq!(resume[0]["id"], item);
    let played = h
        .send(
            Method::POST,
            &format!("/api/v1/items/{item}/played"),
            Some(&admin),
            None,
            &[],
        )
        .await;
    assert_eq!(played.json_ok()["played"], true);
    assert_eq!(
        h.get("/api/v1/items/resume", Some(&admin)).await.json_ok(),
        json!([])
    );
    let latest = h.get("/api/v1/items/latest", Some(&admin)).await.json_ok();
    assert_eq!(latest[0]["userData"]["played"], true);
}

#[tokio::test]
async fn search_is_a_case_insensitive_literal_substring() {
    let h = Harness::new().await;
    let admin = h.admin().await;
    let (_, item) = heat_library(&h, &admin).await;

    let found = h.get("/api/v1/search?q=eA", Some(&admin)).await.json_ok();
    assert_eq!(found[0]["id"], item, "search is case-insensitive substring");
    assert_eq!(
        h.get("/api/v1/search?q=100%25", Some(&admin))
            .await
            .json_ok(),
        json!([]),
        "wildcards match literally"
    );
}

#[tokio::test]
async fn library_access_decides_what_a_user_sees() {
    let h = Harness::new().await;
    let admin = h.admin().await;
    let (lib, item) = heat_library(&h, &admin).await;
    // The admin's watch state, which the other user doesn't share.
    let played = h
        .send(
            Method::POST,
            &format!("/api/v1/items/{item}/played"),
            Some(&admin),
            None,
            &[],
        )
        .await;
    assert_eq!(played.json_ok()["played"], true);

    // A user without access to this library sees nothing and gets 404s, not 403s.
    let created = h
        .post(
            "/api/v1/users",
            Some(&admin),
            json!({"username": "kid", "password": "kid password 1", "libraryAccess": "own", "libraryIds": []}),
        )
        .await;
    assert_eq!(created.status, StatusCode::CREATED);
    let kid = h.login("kid", "kid password 1").await.json_ok()["token"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(
        h.get("/api/v1/libraries", Some(&kid)).await.json_ok(),
        json!([])
    );
    assert_eq!(
        h.get(&format!("/api/v1/items/{item}"), Some(&kid))
            .await
            .status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        h.get("/api/v1/users", Some(&kid)).await.status,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        h.get("/api/v1/search?q=heat", Some(&kid)).await.json_ok(),
        json!([]),
        "search only covers accessible libraries"
    );

    // Granting access makes it visible, without paths.
    let kid_id = created.json()["id"].as_i64().unwrap();
    let patched = h
        .send(
            Method::PATCH,
            &format!("/api/v1/users/{kid_id}"),
            Some(&admin),
            Some(json!({"libraryIds": [lib]})),
            &[],
        )
        .await;
    assert_eq!(patched.status, StatusCode::OK);
    let libs = h.get("/api/v1/libraries", Some(&kid)).await.json_ok();
    assert_eq!(libs[0]["id"], lib);
    assert!(libs[0].get("paths").is_none());
    let detail = h
        .get(&format!("/api/v1/items/{item}"), Some(&kid))
        .await
        .json_ok();
    assert!(detail["files"][0].get("path").is_none());
    assert_eq!(
        detail["userData"]["played"], false,
        "watch state is per user"
    );
}

#[tokio::test]
async fn cookie_auth_rejects_cross_origin_writes() {
    let h = Harness::new().await;
    let admin = h.admin().await;
    let cookie = format!("truckbed_session={admin}");
    let foreign = h
        .send(
            Method::POST,
            "/api/v1/auth/logout",
            None,
            None,
            &[
                ("cookie", &cookie),
                ("origin", "https://evil.example"),
                ("host", "media.local:8420"),
            ],
        )
        .await;
    assert_eq!(foreign.status, StatusCode::FORBIDDEN);
    let same = h
        .send(
            Method::POST,
            "/api/v1/auth/logout",
            None,
            None,
            &[
                ("cookie", &cookie),
                ("origin", "http://media.local:8420"),
                ("host", "media.local:8420"),
            ],
        )
        .await;
    assert_eq!(same.status, StatusCode::NO_CONTENT);
}

#[tokio::test]
async fn images_are_resized_and_cached() {
    let h = Harness::new().await;
    let admin = h.admin().await;
    let movie_dir = h.media.path().join("Alien (1979)");
    std::fs::create_dir_all(&movie_dir).unwrap();
    std::fs::write(movie_dir.join("Alien (1979).mkv"), b"x").unwrap();
    image::RgbImage::from_pixel(1000, 1500, image::Rgb([109, 40, 217]))
        .save(movie_dir.join("poster.png"))
        .unwrap();
    let lib = truckbed_db::libraries::create(
        &h.state.db,
        "Movies",
        truckbed_core::model::LibraryKind::Movies,
        &[h.media.path().to_string_lossy().into_owned()],
    )
    .await
    .unwrap();
    h.state.library.scan(lib, false).await.unwrap();
    let item =
        truckbed_db::items::list_by_kind(&h.state.db, lib, truckbed_core::model::ItemKind::Movie)
            .await
            .unwrap()[0]
            .id;
    // NoMetadata is used here, so register the local poster directly.
    truckbed_db::images::set_image(
        &h.state.db,
        item,
        truckbed_core::model::ImageKind::Poster,
        &movie_dir.join("poster.png").to_string_lossy(),
        "local",
    )
    .await
    .unwrap();
    let summary = h
        .get(&format!("/api/v1/items/{item}"), Some(&admin))
        .await
        .json_ok();
    let tag = summary["images"][0]["tag"].as_i64().unwrap();
    assert!(
        summary["images"][0].get("color").is_none(),
        "no color until computed"
    );
    truckbed_db::images::set_image_color(
        &h.state.db,
        item,
        truckbed_core::model::ImageKind::Poster,
        tag,
        "#6d28d9",
    )
    .await
    .unwrap();
    let summary = h
        .get(&format!("/api/v1/items/{item}"), Some(&admin))
        .await
        .json_ok();
    assert_eq!(summary["images"][0]["color"], "#6d28d9");
    truckbed_db::images::set_image_color(
        &h.state.db,
        item,
        truckbed_core::model::ImageKind::Poster,
        tag,
        "",
    )
    .await
    .unwrap();
    let summary = h
        .get(&format!("/api/v1/items/{item}"), Some(&admin))
        .await
        .json_ok();
    assert!(
        summary["images"][0].get("color").is_none(),
        "unreadable marker isn't exposed"
    );

    let r = h
        .get(
            &format!("/api/v1/items/{item}/images/poster?maxWidth=300&tag={tag}"),
            Some(&admin),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK);
    assert!(
        r.headers[header::CACHE_CONTROL]
            .to_str()
            .unwrap()
            .contains("immutable")
    );
    let img = image::load_from_memory(&r.body).unwrap();
    assert_eq!(
        (img.width(), img.height()),
        (320, 480),
        "bucketed to 320 wide"
    );

    let missing = h
        .get(
            &format!("/api/v1/items/{item}/images/backdrop"),
            Some(&admin),
        )
        .await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND);
}

/// Real ffprobe/ffmpeg on `dev/truckbed gen-media` output, which `TRUCKBED_SAMPLE_MEDIA` points at.
/// The sample movies (`TRUCKBED_SAMPLE_MEDIA`) in a library, scanned and with their keyframe
/// index, an admin, and a second user ("guest") who can see every library.
struct Samples {
    h: Harness,
    admin: String,
    guest: String,
    page: Value,
}

impl Samples {
    async fn new() -> Self {
        let media = std::env::var("TRUCKBED_SAMPLE_MEDIA")
            .expect("TRUCKBED_SAMPLE_MEDIA points at the sample media (dev/truckbed gen-media)");
        let h = Harness::builder().ffprobe("ffprobe").build().await;
        let admin = h.admin().await;
        let movies = std::path::Path::new(&media).join("movies");
        let created = h
            .post(
                "/api/v1/libraries",
                Some(&admin),
                json!({"name": "Movies", "kind": "movies", "paths": [movies.to_string_lossy()]}),
            )
            .await;
        let lib = created.json_at(StatusCode::CREATED)["id"].as_i64().unwrap();
        h.state.library.scan(lib, false).await.unwrap();
        // The background worker would do this after a scan.
        let prober = truckbed_library::Prober::new("ffprobe");
        for item in truckbed_db::items::list_by_kind(
            &h.state.db,
            lib,
            truckbed_core::model::ItemKind::Movie,
        )
        .await
        .unwrap()
        {
            for f in truckbed_db::media::files_for_item(&h.state.db, item.id)
                .await
                .unwrap()
            {
                let kf = prober
                    .keyframes(std::path::Path::new(&f.path), Duration::from_secs(60))
                    .await
                    .unwrap();
                truckbed_db::media::set_keyframes(&h.state.db, f.id, &kf)
                    .await
                    .unwrap();
            }
        }
        let page = h
            .get(
                &format!("/api/v1/libraries/{lib}/items?sort=title"),
                Some(&admin),
            )
            .await
            .json_ok();
        let r = h
            .post(
                "/api/v1/users",
                Some(&admin),
                json!({"username": "guest", "password": "guest password"}),
            )
            .await;
        assert_eq!(r.status, StatusCode::CREATED, "{}", r.text());
        let guest = h.login("guest", "guest password").await.json_ok()["token"]
            .as_str()
            .unwrap()
            .to_owned();
        Self {
            h,
            admin,
            guest,
            page,
        }
    }

    /// The id of the sample movie called `title`.
    fn find(&self, title: &str) -> i64 {
        self.page["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|i| i["title"] == title)
            .unwrap_or_else(|| panic!("no sample movie {title:?}: {}", self.page))["id"]
            .as_i64()
            .unwrap()
    }

    /// Starts playing `item` for `token` with the request body `body`.
    async fn play(&self, item: i64, token: &str, body: Value) -> Value {
        self.h
            .post(&format!("/api/v1/items/{item}/playback"), Some(token), body)
            .await
            .json_ok()
    }
}

/// A browser that plays HLS with H.264 in MP4 or WebM.
fn browser_caps() -> Value {
    json!({
        "containers": ["mp4", "webm"],
        "videoCodecs": ["h264"],
        "audioCodecs": ["aac", "mp3", "opus", "flac"],
        "hls": true
    })
}

/// A player that plays the MKV samples as they are, without HLS.
fn mkv_caps() -> Value {
    json!({"containers": ["mkv"], "videoCodecs": ["h264"], "audioCodecs": ["aac"], "hls": false})
}

/// A player that draws ASS and PGS subtitles itself.
fn native_subtitle_caps() -> Value {
    json!({
        "containers": ["mp4"], "videoCodecs": ["h264"], "audioCodecs": ["aac"], "hls": true,
        "subtitleFormats": ["ass", "pgs"]
    })
}

#[tokio::test]
#[ignore = "needs TRUCKBED_SAMPLE_MEDIA (dev/truckbed check sets it)"]
async fn hls_remux_serves_playlists_and_segments_from_keyframes() {
    let s = Samples::new().await;
    let (h, admin) = (&s.h, &s.admin);
    let browser = browser_caps();

    // MKV with H.264 + AAC: remuxed, video untouched.
    let one = s.find("Test Pattern One");
    let r = h
        .post(
            &format!("/api/v1/items/{one}/playback"),
            Some(admin),
            json!({"capabilities": browser}),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.json());
    let info = r.json();
    assert_eq!(info["mode"], "remux");
    assert_eq!(info["reasons"], json!(["container_not_supported"]));
    assert_eq!(info["video"]["action"], "copy");
    let session = info["sessionId"].as_str().unwrap().to_owned();
    let url = info["url"].as_str().unwrap().to_owned();

    let master = h.get(&url, Some(admin)).await;
    assert_eq!(master.status, StatusCode::OK);
    assert_eq!(
        master.headers[header::CONTENT_TYPE],
        "application/vnd.apple.mpegurl"
    );
    let master = String::from_utf8(master.body).unwrap();
    let variant = master
        .lines()
        .find(|l| l.ends_with("index.m3u8"))
        .unwrap()
        .to_owned();
    let base = format!(
        "/api/v1/playback/{session}/{}",
        variant.trim_end_matches("index.m3u8")
    );
    let media =
        String::from_utf8(h.get(&format!("{base}index.m3u8"), Some(admin)).await.body).unwrap();
    assert!(media.contains("#EXT-X-MAP:URI=\"init.mp4\""));
    assert!(media.ends_with("#EXT-X-ENDLIST\n"));
    let init = h.get(&format!("{base}init.mp4"), Some(admin)).await;
    assert_eq!(init.status, StatusCode::OK);
    let seg = h.get(&format!("{base}1.m4s"), Some(admin)).await;
    assert_eq!(seg.status, StatusCode::OK);
    assert_eq!(seg.headers[header::CONTENT_TYPE], "video/mp4");
    let tracks = truckbed_transcode::mp4::parse_init(&init.body);
    let start = truckbed_transcode::mp4::segment_start_ms(&tracks, &seg.body).unwrap();
    assert!(
        (10_300..10_700).contains(&start),
        "segment 1 starts at the second keyframe: {start}"
    );
    assert_eq!(
        h.get(&format!("{base}9999.m4s"), Some(admin)).await.status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        h.get(
            &format!("/api/v1/playback/{session}/other/index.m3u8"),
            Some(admin)
        )
        .await
        .status,
        StatusCode::NOT_FOUND
    );
    h.state.transcoder.stop_all().await;
}

#[tokio::test]
#[ignore = "needs TRUCKBED_SAMPLE_MEDIA (dev/truckbed check sets it)"]
async fn hls_sessions_are_private_listed_for_admins_and_stoppable() {
    let s = Samples::new().await;
    let (h, admin, guest) = (&s.h, &s.admin, &s.guest);
    let browser = browser_caps();
    let one = s.find("Test Pattern One");
    let info = s.play(one, admin, json!({"capabilities": browser})).await;
    assert_eq!(info["mode"], "remux");
    let session = info["sessionId"].as_str().unwrap().to_owned();
    let url = info["url"].as_str().unwrap().to_owned();
    // The player fetches the copy's playlist, so the list shows that rendition.
    let master = String::from_utf8(h.get(&url, Some(admin)).await.body).unwrap();
    let variant = master
        .lines()
        .find(|l| l.ends_with("index.m3u8"))
        .unwrap()
        .to_owned();
    let index = h
        .get(
            &format!("/api/v1/playback/{session}/{variant}"),
            Some(admin),
        )
        .await;
    assert_eq!(index.status, StatusCode::OK);

    // Other users can't see it; admins can list it.
    assert_eq!(h.get(&url, Some(guest)).await.status, StatusCode::NOT_FOUND);
    assert_eq!(
        h.get("/api/v1/playback", Some(guest)).await.status,
        StatusCode::FORBIDDEN
    );
    let list = h.get("/api/v1/playback", Some(admin)).await.json_ok();
    assert_eq!(list[0]["id"], session.as_str());
    assert_eq!(list[0]["mode"], "remux");

    let stop = h
        .send(
            Method::DELETE,
            &format!("/api/v1/playback/{session}"),
            Some(admin),
            None,
            &[],
        )
        .await;
    assert_eq!(stop.status, StatusCode::NO_CONTENT);
    assert_eq!(h.get(&url, Some(admin)).await.status, StatusCode::NOT_FOUND);
    h.state.transcoder.stop_all().await;
}

/// The URLs a player of an HLS playback asks for: the master playlist, and the first
/// rendition's playlist, init segment and first segment.
async fn hls_urls(h: &Harness, token: &str, info: &Value) -> Vec<String> {
    let master_url = info["url"].as_str().unwrap();
    let master = h.get(master_url, Some(token)).await;
    assert_eq!(master.status, StatusCode::OK, "{}", master.text());
    let master = master.text();
    let variant = master.lines().find(|l| l.ends_with("index.m3u8")).unwrap();
    let folder = format!(
        "{}{}",
        master_url.trim_end_matches("master.m3u8"),
        variant.trim_end_matches("index.m3u8")
    );
    let files = ["index.m3u8", "init.mp4", "0.m4s"].map(|name| format!("{folder}{name}"));
    [master_url.to_owned()].into_iter().chain(files).collect()
}

/// The init segment and the segments of a conversion are files like the others.
#[tokio::test]
#[ignore = "needs TRUCKBED_SAMPLE_MEDIA (dev/truckbed check sets it)"]
async fn hls_files_answer_ranges_and_conditions() {
    let s = Samples::new().await;
    let one = s.find("Test Pattern One");
    let body = json!({"capabilities": browser_caps(), "forceTranscode": true});
    let info = s.play(one, &s.guest, body).await;
    let urls = hls_urls(&s.h, &s.guest, &info).await;
    let files: Vec<_> = urls.iter().filter(|u| !u.ends_with(".m3u8")).collect();
    assert_eq!(files.len(), 2, "{urls:?}");
    for uri in files {
        file_answers(&s.h, &s.guest, uri).await;
    }
    s.h.state.transcoder.stop_all().await;
}

/// Managing users is about playbacks, not about what they play: the Admin role itself gets
/// none of the video of someone else's conversion.
#[tokio::test]
#[ignore = "needs TRUCKBED_SAMPLE_MEDIA (dev/truckbed check sets it)"]
async fn hls_a_conversions_files_are_for_its_own_account() {
    let s = Samples::new().await;
    let (h, admin, guest) = (&s.h, &s.admin, &s.guest);
    let one = s.find("Test Pattern One");
    let body = json!({"capabilities": browser_caps(), "forceTranscode": true});
    let info = s.play(one, guest, body).await;
    assert_eq!(info["mode"], "transcode", "{info}");
    let session = info["sessionId"].as_str().unwrap();
    for uri in hls_urls(h, guest, &info).await {
        let own = h.get(&uri, Some(guest)).await;
        assert_eq!(own.status, StatusCode::OK, "{uri}: {}", own.text());
        assert!(!own.body.is_empty(), "{uri}");
        let refused = h.get(&uri, Some(admin)).await;
        assert_eq!(refused.status, StatusCode::NOT_FOUND, "{uri}");
        assert_eq!(refused.json()["code"], "not_found", "{uri}");
        let unknown = h.get(&uri.replace(session, "nope"), Some(admin)).await;
        assert_eq!(refused.text(), unknown.text(), "{uri}");
    }
    let state = format!("/api/v1/playback/{session}");
    assert_eq!(h.get(&state, Some(admin)).await.json_ok()["id"], session);
    h.state.transcoder.stop_all().await;
}

/// Files the encoder has made already are refused too, once the library is out of reach.
#[tokio::test]
#[ignore = "needs TRUCKBED_SAMPLE_MEDIA (dev/truckbed check sets it)"]
async fn hls_a_conversions_files_go_with_the_library() {
    let s = Samples::new().await;
    let (h, admin) = (&s.h, &s.admin);
    let one = s.find("Test Pattern One");
    let title = format!("/api/v1/items/{one}");
    let library = h.get(&title, Some(admin)).await.json_ok()["libraryId"].clone();
    let films = json!({"name": "Films", "allLibraries": false, "libraryIds": [library]});
    let films = role(h, admin, films).await;
    let (_, viewer) = user(h, admin, "viewer", json!({"roleId": films})).await;
    let sees = async |libraries: Value| {
        let uri = format!("/api/v1/roles/{films}");
        let body = json!({"libraryIds": libraries});
        h.patch(&uri, Some(admin), body).await.json_ok();
    };
    for n in 0..4 {
        sees(json!([library])).await;
        let body = json!({"capabilities": browser_caps(), "forceTranscode": true});
        let info = s.play(one, &viewer, body).await;
        assert_eq!(info["mode"], "transcode", "{info}");
        let urls = hls_urls(h, &viewer, &info).await;
        for uri in &urls {
            let own = h.get(uri, Some(&viewer)).await;
            assert_eq!(own.status, StatusCode::OK, "{uri}: {}", own.text());
        }
        sees(json!([])).await;
        let refused = h.get(&urls[n], Some(&viewer)).await;
        assert_eq!(refused.status, StatusCode::NOT_FOUND, "{}", urls[n]);
        let titles = h.get(&title, Some(&viewer)).await;
        assert_eq!(refused.text(), titles.text(), "{}", urls[n]);
        let playbacks = h.get("/api/v1/playback", Some(admin)).await.json_ok();
        assert_eq!(playbacks, json!([]), "{}", urls[n]);
        let session = info["sessionId"].as_str().unwrap();
        assert!(h.state.transcoder.get(session).is_none(), "{}", urls[n]);
    }
}

/// Tone-mapping 4K on the processor doesn't keep up with playback: without a graphics card
/// that does it, HDR is converted to 1080p at most, for a client that shows HDR as well.
#[tokio::test]
#[ignore = "needs TRUCKBED_SAMPLE_MEDIA (dev/truckbed check sets it)"]
async fn hls_converted_hdr_is_sdr_at_a_size_the_processor_keeps_up_with() {
    let s = Samples::new().await;
    let hdr = s.find("HDR Test Pattern");
    for shows_hdr in [false, true] {
        let mut caps = browser_caps();
        caps["videoCodecs"] = json!(["h264", "hevc"]);
        caps["hdr"] = json!(shows_hdr);
        let info = s
            .play(
                hdr,
                &s.guest,
                json!({"capabilities": caps, "forceTranscode": true}),
            )
            .await;
        assert_eq!(info["mode"], "transcode");
        assert_eq!(
            (&info["video"]["height"], &info["video"]["tonemap"]),
            (&json!(1080), &json!(true)),
            "shows HDR: {shows_hdr}: {info}"
        );
    }
    s.h.state.transcoder.stop_all().await;
}

/// A film whose sound outlasts its video, across a segment boundary, plays to its last segment.
#[tokio::test]
#[ignore = "needs TRUCKBED_SAMPLE_MEDIA (dev/truckbed check sets it)"]
async fn hls_a_film_ends_with_its_last_listed_segment() {
    let media = std::env::var("TRUCKBED_SAMPLE_MEDIA")
        .expect("TRUCKBED_SAMPLE_MEDIA points at the sample media (dev/truckbed gen-media)");
    let clip = std::path::Path::new(&media).join("conversion/long-sound.mkv");
    let h = Harness::builder().ffprobe("ffprobe").build().await;
    let admin = h.admin().await;
    let films = tempfile::tempdir().unwrap();
    let folder = films.path().join("Long Sound (2020)");
    std::fs::create_dir(&folder).unwrap();
    std::fs::copy(&clip, folder.join("Long Sound (2020).mkv")).unwrap();
    let created = h
        .post(
            "/api/v1/libraries",
            Some(&admin),
            json!({"name": "Films", "kind": "movies", "paths": [films.path().to_string_lossy()]}),
        )
        .await;
    let lib = created.json_at(StatusCode::CREATED)["id"].as_i64().unwrap();
    h.state.library.scan(lib, false).await.unwrap();
    let page = h
        .get(&format!("/api/v1/libraries/{lib}/items"), Some(&admin))
        .await
        .json_ok();
    let film = page["items"][0]["id"].as_i64().unwrap();
    let info = h
        .post(
            &format!("/api/v1/items/{film}/playback"),
            Some(&admin),
            json!({"capabilities": browser_caps(), "forceTranscode": true}),
        )
        .await
        .json_ok();
    let master_url = info["url"].as_str().unwrap();
    let base = master_url.trim_end_matches("master.m3u8");
    let master = String::from_utf8(h.get(master_url, Some(&admin)).await.body).unwrap();
    let variant = master.lines().find(|l| l.ends_with("index.m3u8")).unwrap();
    let folder = format!("{base}{}", variant.trim_end_matches("index.m3u8"));
    let playlist = h.get(&format!("{folder}index.m3u8"), Some(&admin)).await;
    let playlist = String::from_utf8(playlist.body).unwrap();
    let segments: Vec<&str> = playlist.lines().filter(|l| l.ends_with(".m4s")).collect();
    assert_eq!(segments, ["0.m4s", "1.m4s"], "{playlist}");
    for name in segments {
        let r = h.get(&format!("{folder}{name}"), Some(&admin)).await;
        assert_eq!(r.status, StatusCode::OK, "{name}");
    }
    h.state.transcoder.stop_all().await;
}

#[tokio::test]
#[ignore = "needs TRUCKBED_SAMPLE_MEDIA (dev/truckbed check sets it)"]
async fn a_legacy_codec_is_transcoded_from_mid_file() {
    let s = Samples::new().await;
    let (h, guest) = (&s.h, &s.guest);
    let browser = browser_caps();

    // MPEG-4 Part 2 in AVI: transcoded, starting mid-file.
    let legacy = s.find("Legacy Codec Test");
    let info = h
        .post(
            &format!("/api/v1/items/{legacy}/playback"),
            Some(guest),
            json!({"capabilities": browser, "startMs": 12_500}),
        )
        .await
        .json_ok();
    assert_eq!(info["mode"], "transcode", "{info:?}");
    assert_eq!(info["video"]["codec"], "h264");
    assert_eq!(info["encoder"], "software");
    let url = info["url"].as_str().unwrap();
    let master = String::from_utf8(h.get(url, Some(guest)).await.body).unwrap();
    assert!(master.contains("CODECS=\"avc1."), "{master}");
    h.state.transcoder.stop_all().await;
}

#[tokio::test]
#[ignore = "needs TRUCKBED_SAMPLE_MEDIA (dev/truckbed check sets it)"]
async fn direct_play_is_a_session_kept_by_reports_and_ended_by_a_replacement_or_a_stop() {
    let s = Samples::new().await;
    let (h, admin, guest) = (&s.h, &s.admin, &s.guest);
    let one = s.find("Test Pattern One");

    // Direct play stays direct.
    let mp4 = mkv_caps();
    let info = h
        .post(
            &format!("/api/v1/items/{one}/playback"),
            Some(guest),
            json!({"capabilities": mp4}),
        )
        .await
        .json_ok();
    assert_eq!(info["mode"], "direct");
    let direct_url = info["url"].as_str().unwrap().to_owned();
    assert!(direct_url.contains("/stream?fileId="));

    // It is a session all the same: listed for admins with its device and state, kept
    // alive by reports, and its pauses and its end are events.
    let direct = info["sessionId"].as_str().unwrap().to_owned();
    assert!(direct_url.ends_with(&format!("&session={direct}")));
    let mut bus = h.state.bus.subscribe();
    let list = h.get("/api/v1/playback", Some(admin)).await.json_ok();
    let row = list
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["id"] == direct.as_str())
        .unwrap_or_else(|| panic!("the direct session is listed: {list}"));
    assert_eq!(row["mode"], "direct");
    assert_eq!(row["state"], "buffering");
    assert!(row["username"].is_string(), "{row}");
    assert!(
        row["device"].is_string() && row["client"].is_string(),
        "{row}"
    );
    assert_eq!(row["renditions"], json!([]));
    assert!(row["startedAt"].as_i64().unwrap() > 0);
    let report = async |session: &str, state: &str| {
        h.post(
            &format!("/api/v1/items/{one}/progress"),
            Some(guest),
            json!({"positionMs": 4_000, "sessionId": session, "state": state}),
        )
        .await
        .json_ok()
    };
    assert_eq!(report(&direct, "playing").await["sessionEnded"], false);
    assert_eq!(report(&direct, "paused").await["sessionEnded"], false);
    assert_eq!(report(&direct, "playing").await["sessionEnded"], false);
    let own = h
        .get(&format!("/api/v1/playback/{direct}"), Some(guest))
        .await
        .json_ok();
    assert_eq!(own["mode"], "direct");
    assert_eq!(h.get(&direct_url, Some(guest)).await.status, StatusCode::OK);
    // A change of track that stays direct carries the playback on under a new session.
    let again = h
        .post(
            &format!("/api/v1/items/{one}/playback"),
            Some(guest),
            json!({"capabilities": mp4, "replacesSession": direct}),
        )
        .await
        .json_ok();
    let carried = again["sessionId"].as_str().unwrap().to_owned();
    assert_ne!(carried, direct);
    assert_eq!(
        h.get(&direct_url, Some(guest)).await.status,
        StatusCode::NOT_FOUND,
        "the replaced session's URL"
    );
    let told = report(&direct, "playing").await;
    assert_eq!(
        (&told["sessionEnded"], &told["sessionStopped"]),
        (&json!(true), &json!(false)),
        "replaced, not stopped"
    );
    // An admin stops it: the file stops answering and the player is told.
    let stop = h
        .post(
            &format!("/api/v1/playback/{carried}/stop"),
            Some(admin),
            json!({}),
        )
        .await;
    assert_eq!(stop.status, StatusCode::NO_CONTENT);
    assert_eq!(
        h.get(again["url"].as_str().unwrap(), Some(guest))
            .await
            .status,
        StatusCode::NOT_FOUND
    );
    let told = report(&carried, "playing").await;
    assert_eq!(
        (&told["sessionEnded"], &told["sessionStopped"]),
        (&json!(true), &json!(true)),
        "stopped by someone else"
    );
    let mut seen = Vec::new();
    while let Ok(event) = bus.try_recv() {
        let json = serde_json::to_value(&*event).unwrap();
        if json["type"].as_str().unwrap().starts_with("playback_")
            && json["type"] != "playback_progress"
        {
            seen.push((
                json["type"].as_str().unwrap().to_owned(),
                json["sessionId"].as_str().unwrap().to_owned(),
            ));
        }
    }
    assert_eq!(
        seen,
        [
            ("playback_paused".to_owned(), direct.clone()),
            ("playback_resumed".to_owned(), direct.clone()),
            ("playback_stopped".to_owned(), carried.clone()),
        ],
        "one playback: paused, resumed, stopped; the replacement is neither a stop nor a start"
    );
    h.state.transcoder.stop_all().await;
}

#[tokio::test]
#[ignore = "needs TRUCKBED_SAMPLE_MEDIA (dev/truckbed check sets it)"]
async fn adaptive_playback_of_a_direct_file_is_repackaged_with_lower_renditions() {
    let s = Samples::new().await;
    let (h, guest) = (&s.h, &s.guest);
    let one = s.find("Test Pattern One");

    // Unless the player asks for qualities to switch between: then it's repackaged, with
    // lower renditions under the copy.
    let adaptive = h
        .post(
            &format!("/api/v1/items/{one}/playback"),
            Some(guest),
            json!({"capabilities": {"containers": ["mkv"], "videoCodecs": ["h264"], "audioCodecs": ["aac"]}, "adaptive": true}),
        )
        .await.json_ok();
    assert_eq!(adaptive["mode"], "remux", "{adaptive:?}");
    assert_eq!(adaptive["reasons"], json!(["adaptive_requested"]));
    let session = adaptive["sessionId"].as_str().unwrap().to_owned();
    let master = String::from_utf8(
        h.get(adaptive["url"].as_str().unwrap(), Some(guest))
            .await
            .body,
    )
    .unwrap();
    assert!(master.matches("#EXT-X-STREAM-INF").count() > 1, "{master}");
    let stop = h
        .send(
            Method::DELETE,
            &format!("/api/v1/playback/{session}"),
            Some(guest),
            None,
            &[],
        )
        .await;
    assert_eq!(stop.status, StatusCode::NO_CONTENT);
    h.state.transcoder.stop_all().await;
}

#[tokio::test]
#[ignore = "needs TRUCKBED_SAMPLE_MEDIA (dev/truckbed check sets it)"]
async fn text_subtitles_are_listed_with_playback_and_served_as_webvtt() {
    let s = Samples::new().await;
    let (h, guest) = (&s.h, &s.guest);
    let one = s.find("Test Pattern One");
    let mp4 = mkv_caps();
    let info = s.play(one, guest, json!({"capabilities": mp4})).await;
    assert_eq!(info["mode"], "direct");

    // Subtitles: listed with the playback info, text ones as WebVTT.
    let subs = &info["subtitles"];
    let keys: Vec<&str> = subs
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["key"].as_str().unwrap())
        .collect();
    assert_eq!(keys.len(), 2, "{subs:?}");
    assert_eq!(keys[0], "s3");
    assert!(keys[1].starts_with('x'));
    assert_eq!(subs[1]["language"], "spa");
    for track in subs.as_array().unwrap() {
        let r = h.get(track["url"].as_str().unwrap(), Some(guest)).await;
        assert_eq!(r.status, StatusCode::OK);
        assert!(
            r.headers[header::CONTENT_TYPE]
                .to_str()
                .unwrap()
                .starts_with("text/vtt")
        );
        assert!(String::from_utf8(r.body).unwrap().starts_with("WEBVTT"));
    }
    let file_id = info["fileId"].as_i64().unwrap();
    let missing = h
        .get(
            &format!("/api/v1/items/{one}/files/{file_id}/subtitles/s0.vtt"),
            Some(guest),
        )
        .await;
    assert_eq!(
        missing.status,
        StatusCode::NOT_FOUND,
        "a video stream isn't a subtitle"
    );
    h.state.transcoder.stop_all().await;
}

#[tokio::test]
#[ignore = "needs TRUCKBED_SAMPLE_MEDIA (dev/truckbed check sets it)"]
async fn image_subtitles_have_no_webvtt_and_are_burned_in_on_request() {
    let s = Samples::new().await;
    let (h, guest) = (&s.h, &s.guest);
    let browser = browser_caps();

    // Image subtitles: no WebVTT, burned in on request.
    let st = s.find("Subtitle Test");
    let info = h
        .post(
            &format!("/api/v1/items/{st}/playback"),
            Some(guest),
            json!({"capabilities": browser}),
        )
        .await
        .json_ok();
    let subs = info["subtitles"].as_array().unwrap().clone();
    let pgs = subs.iter().find(|s| s["format"] == "image").unwrap();
    assert!(pgs["url"].is_null());
    let ass = subs.iter().find(|s| s["codec"] == "ass").unwrap();
    assert_eq!(ass["styled"], true);
    let file_id = info["fileId"].as_i64().unwrap();
    let image_vtt = h
        .get(
            &format!(
                "/api/v1/items/{st}/files/{file_id}/subtitles/{}.vtt",
                pgs["key"].as_str().unwrap()
            ),
            Some(guest),
        )
        .await;
    assert_eq!(image_vtt.status, StatusCode::UNPROCESSABLE_ENTITY);
    let external = subs.iter().find(|s| s["external"] == true).unwrap();
    for key in [
        pgs["key"].as_str().unwrap(),
        external["key"].as_str().unwrap(),
    ] {
        let info = h
            .post(
                &format!("/api/v1/items/{st}/playback"),
                Some(guest),
                json!({"capabilities": browser, "burnSubtitle": key, "subtitleOffsetMs": 1500}),
            )
            .await
            .json_ok();
        assert_eq!(info["mode"], "transcode", "{info:?}");
        assert_eq!(info["burnSubtitle"], key);
        assert!(
            info["reasons"]
                .as_array()
                .unwrap()
                .contains(&json!("subtitle_burn_in"))
        );
        let master = h.get(info["url"].as_str().unwrap(), Some(guest)).await;
        assert_eq!(master.status, StatusCode::OK, "{key}");
    }
    let out_of_range = h
        .post(
            &format!("/api/v1/items/{st}/playback"),
            Some(guest),
            json!({"capabilities": browser, "burnSubtitle": pgs["key"], "subtitleOffsetMs": 700_000}),
        )
        .await;
    assert_eq!(out_of_range.status, StatusCode::BAD_REQUEST);
    for bad in ["x99999", "nope"] {
        let r = h
            .post(
                &format!("/api/v1/items/{st}/playback"),
                Some(guest),
                json!({"capabilities": browser, "burnSubtitle": bad}),
            )
            .await;
        assert!(r.status.is_client_error(), "{bad}: {}", r.status);
    }
    h.state.transcoder.stop_all().await;
}

/// Starts "Subtitle Test" for the guest on a player that draws ASS and PGS itself, with a
/// stream token. Returns the playback info and the PGS and ASS tracks' original URLs.
async fn native_subtitle_playback(s: &Samples) -> (Value, String, String) {
    let st = s.find("Subtitle Test");
    let native = native_subtitle_caps();
    let info = s
        .play(
            st,
            &s.guest,
            json!({"capabilities": native, "streamToken": true}),
        )
        .await;
    let subs = info["subtitles"].as_array().unwrap().clone();
    let pgs = subs.iter().find(|s| s["format"] == "image").unwrap();
    let ass = subs.iter().find(|s| s["codec"] == "ass").unwrap();
    let pgs_url = pgs["nativeUrl"].as_str().unwrap().to_owned();
    let ass_url = ass["nativeUrl"].as_str().unwrap().to_owned();
    (info, pgs_url, ass_url)
}

#[tokio::test]
#[ignore = "needs TRUCKBED_SAMPLE_MEDIA (dev/truckbed check sets it)"]
async fn a_player_that_draws_subtitles_gets_the_originals() {
    let s = Samples::new().await;
    let (h, guest) = (&s.h, &s.guest);

    // A player that draws ASS and PGS itself gets the originals, not burn-in.
    let (info, pgs_url, ass_url) = native_subtitle_playback(&s).await;
    let subs = info["subtitles"].as_array().unwrap().clone();
    assert!(
        pgs_url.ends_with(".sup") && ass_url.ends_with(".ass"),
        "{subs:?}"
    );
    assert!(
        subs.iter()
            .filter(|s| s["codec"] == "subrip")
            .all(|s| s["nativeUrl"].is_null())
    );
    let sup = h.get(&pgs_url, Some(guest)).await;
    assert_eq!(sup.status, StatusCode::OK);
    assert!(
        sup.body.starts_with(b"PG"),
        "a .sup starts with a PG segment header"
    );
    let ass_file = h.get(&ass_url, Some(guest)).await;
    assert_eq!(ass_file.status, StatusCode::OK);
    assert!(
        String::from_utf8(ass_file.body)
            .unwrap()
            .contains("[Script Info]")
    );
    // Originals only in their own format.
    let wrong = pgs_url.replace(".sup", ".ass");
    assert_eq!(
        h.get(&wrong, Some(guest)).await.status,
        StatusCode::NOT_FOUND
    );
    h.state.transcoder.stop_all().await;
}

#[tokio::test]
#[ignore = "needs TRUCKBED_SAMPLE_MEDIA (dev/truckbed check sets it)"]
async fn a_stream_token_opens_only_its_own_playback_until_it_ends() {
    let s = Samples::new().await;
    let (h, guest) = (&s.h, &s.guest);
    let one = s.find("Test Pattern One");
    let st = s.find("Subtitle Test");
    let direct = s
        .play(one, guest, json!({"capabilities": mkv_caps()}))
        .await;
    let file_id = direct["fileId"].as_i64().unwrap();
    let (info, pgs_url, _) = native_subtitle_playback(&s).await;
    let token = info["streamToken"].as_str().unwrap().to_owned();
    let session = info["sessionId"].as_str().unwrap().to_owned();

    // Stream tokens: no cookie or header, only `?st=`, and only this playback's URLs.
    let master = h
        .get(
            &format!("{}?st={token}", info["url"].as_str().unwrap()),
            None,
        )
        .await;
    assert_eq!(master.status, StatusCode::OK);
    let master = String::from_utf8(master.body).unwrap();
    let variant = master
        .lines()
        .find(|l| l.contains("index.m3u8"))
        .unwrap()
        .to_owned();
    assert!(
        variant.ends_with(&format!("index.m3u8?st={token}")),
        "{master}"
    );
    let base = format!("/api/v1/playback/{session}/");
    let media = h.get(&format!("{base}{variant}"), None).await;
    assert_eq!(media.status, StatusCode::OK);
    let media = String::from_utf8(media.body).unwrap();
    assert!(
        media.contains(&format!("URI=\"init.mp4?st={token}\"")),
        "{media}"
    );
    let rendition = variant.split('/').next().unwrap();
    let seg = media.lines().find(|l| l.contains(".m4s")).unwrap();
    assert_eq!(
        h.get(&format!("{base}{rendition}/{seg}"), None)
            .await
            .status,
        StatusCode::OK
    );
    assert_eq!(
        h.get(&format!("{pgs_url}?st={token}"), None).await.status,
        StatusCode::OK
    );
    for other in [
        format!("/api/v1/playback/{session}?st={token}"),
        format!("/api/v1/items/{st}?st={token}"),
        format!("/api/v1/libraries?st={token}"),
        format!("/api/v1/items/{one}/stream?fileId={file_id}&st={token}"),
    ] {
        let r = h.get(&other, None).await;
        assert!(
            r.status == StatusCode::FORBIDDEN || r.status == StatusCode::UNAUTHORIZED,
            "{other}: {}",
            r.status
        );
    }
    assert_eq!(
        h.get(&format!("{base}master.m3u8?st=forged"), None)
            .await
            .status,
        StatusCode::UNAUTHORIZED
    );
    // It ends with its session.
    h.send(
        Method::DELETE,
        &format!("/api/v1/playback/{session}"),
        Some(guest),
        None,
        &[],
    )
    .await;
    assert_eq!(
        h.get(&format!("{base}master.m3u8?st={token}"), None)
            .await
            .status,
        StatusCode::UNAUTHORIZED
    );
    h.state.transcoder.stop_all().await;
}

#[tokio::test]
#[ignore = "needs TRUCKBED_SAMPLE_MEDIA (dev/truckbed check sets it)"]
async fn a_direct_play_stream_token_covers_its_file_and_is_issued_only_on_request() {
    let s = Samples::new().await;
    let (h, guest) = (&s.h, &s.guest);
    let one = s.find("Test Pattern One");
    let mp4 = mkv_caps();

    // Direct play: the token covers the file it was issued for.
    let info = h
        .post(
            &format!("/api/v1/items/{one}/playback"),
            Some(guest),
            json!({"capabilities": mp4, "streamToken": true}),
        )
        .await
        .json_ok();
    assert_eq!(info["mode"], "direct");
    let token = info["streamToken"].as_str().unwrap();
    let file = h
        .get(
            &format!("{}&st={token}", info["url"].as_str().unwrap()),
            None,
        )
        .await;
    assert_eq!(file.status, StatusCode::OK);
    // Not asked for, not issued.
    let info = h
        .post(
            &format!("/api/v1/items/{one}/playback"),
            Some(guest),
            json!({"capabilities": mp4}),
        )
        .await
        .json_ok();
    assert!(info["streamToken"].is_null());
    h.state.transcoder.stop_all().await;
}
#[derive(Debug, PartialEq, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
#[serde(default, deny_unknown_fields)]
struct Demo {
    /// How many.
    #[schemars(extend("x-restart" = true))]
    count: u32,
    /// A password.
    #[schemars(extend("x-secret" = true))]
    secret: Option<String>,
    /// Applies to existing titles after a metadata refresh.
    #[schemars(extend("x-rescan" = true))]
    language: String,
}

impl Default for Demo {
    fn default() -> Self {
        Self {
            count: 3,
            secret: None,
            language: "en-US".into(),
        }
    }
}

impl truckbed_settings::SettingsSection for Demo {
    const KEY: &'static str = "demo";
    const TITLE: &'static str = "Demo";
    const AREA: truckbed_core::model::SettingsArea = truckbed_core::model::SettingsArea::Server;

    fn validate(&self) -> Result<(), String> {
        if self.count > 10 {
            return Err("count must be at most 10".into());
        }
        Ok(())
    }
}

/// Playing a file that isn't analyzed yet analyzes it first: 422 when ffprobe refuses the
/// file, which is remembered, and 503 when the server can't say anything about it for now.
#[tokio::test]
async fn a_file_that_cannot_be_analyzed_now_is_not_the_files_fault() {
    // An ffprobe that runs and refuses every file: this test binary, which exits with an
    // error for options it doesn't know.
    let refusing = std::env::current_exe().unwrap();
    for (ffprobe, status, code, stored) in [
        (
            "/nonexistent/ffprobe",
            StatusCode::SERVICE_UNAVAILABLE,
            "analysis_unavailable",
            0,
        ),
        (
            refusing.to_str().unwrap(),
            StatusCode::UNPROCESSABLE_ENTITY,
            "not_analysed",
            1,
        ),
    ] {
        let h = Harness::builder().ffprobe(ffprobe).build().await;
        let admin = h.admin().await;
        // Paused, so that only the playback analyzes the file.
        h.state.library.set_index_paused(true).await.unwrap();
        let (library, folder) = films_library(&h).await;
        std::fs::write(folder.path().join("Heat (1995).mkv"), b"not a video").unwrap();
        h.state.library.scan(library, false).await.unwrap();
        let item = truckbed_db::items::list_by_kind(
            &h.state.db,
            library,
            truckbed_core::model::ItemKind::Movie,
        )
        .await
        .unwrap()[0]
            .id;
        for attempt in ["first", "again"] {
            let answer = h
                .post(
                    &format!("/api/v1/items/{item}/playback"),
                    Some(&admin),
                    direct(),
                )
                .await
                .json_at(status);
            assert_eq!(answer["code"], code, "{attempt}: {answer}");
            let refused = truckbed_db::media::probe_error_count(&h.state.db, library)
                .await
                .unwrap();
            assert_eq!(refused, stored, "{attempt}: {ffprobe}");
        }
    }
}

/// A scan only finds files (titles show at once); the index reads them beside it, can be
/// paused and resumed by an admin, and playback analyzes a file the index hasn't reached.
#[tokio::test]
#[ignore = "needs TRUCKBED_SAMPLE_MEDIA (dev/truckbed check sets it)"]
async fn scans_are_quick_and_the_index_can_be_paused() {
    let media = std::env::var("TRUCKBED_SAMPLE_MEDIA")
        .expect("TRUCKBED_SAMPLE_MEDIA points at the sample media (dev/truckbed gen-media)");
    let h = Harness::builder().ffprobe("ffprobe").build().await;
    let admin = h.admin().await;
    let activity = || async {
        let r = h.get("/api/v1/libraries/activity", Some(&admin)).await;
        assert_eq!(r.status, StatusCode::OK);
        r.json()["index"].clone()
    };

    let paused = h
        .post("/api/v1/libraries/index/pause", Some(&admin), json!({}))
        .await;
    assert_eq!(paused.status, StatusCode::OK, "{:?}", paused.json());
    assert_eq!(paused.json()["index"]["state"], "paused");

    let movies = std::path::Path::new(&media).join("movies");
    let created = h
        .post(
            "/api/v1/libraries",
            Some(&admin),
            json!({"name": "Movies", "kind": "movies", "paths": [movies.to_string_lossy()]}),
        )
        .await;
    assert_eq!(created.status, StatusCode::CREATED, "{:?}", created.json());
    let lib = created.json()["id"].as_i64().unwrap();
    h.state.library.scan(lib, false).await.unwrap();

    // Every title is there, and no file has been read.
    let page = h
        .get(
            &format!("/api/v1/libraries/{lib}/items?sort=title"),
            Some(&admin),
        )
        .await
        .json_ok();
    let files = page["total"].as_u64().unwrap();
    assert!(files >= 4, "{page}");
    let index = activity().await;
    assert_eq!(index["state"], "paused");
    assert_eq!(index["phase"], Value::Null);
    assert_eq!(index["files"], files);
    assert_eq!(index["analyzed"], 0);
    assert_eq!(
        index["keyframes"],
        Value::Null,
        "this server doesn't index keyframes"
    );

    // Playing one analyzes just that file.
    let item = page["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["title"].as_str().unwrap().starts_with("Test Pattern One"))
        .unwrap()["id"]
        .as_i64()
        .unwrap();
    let played = h
        .post(
            &format!("/api/v1/items/{item}/playback"),
            Some(&admin),
            json!({"capabilities": {"containers": ["mp4"], "videoCodecs": ["h264"], "audioCodecs": ["aac"]}}),
        )
        .await;
    assert_eq!(played.status, StatusCode::OK, "{:?}", played.json());
    assert_eq!(activity().await["analyzed"], 1);

    // Resumed, it reads the rest and says when it's done.
    let resumed = h
        .post("/api/v1/libraries/index/resume", Some(&admin), json!({}))
        .await;
    assert_eq!(resumed.status, StatusCode::OK);
    assert_ne!(resumed.json()["index"]["state"], "paused");
    let index = wait_for("the index to finish", Duration::from_secs(60), async || {
        let index = activity().await;
        if index["state"] == "done" {
            Ok(index)
        } else {
            Err(index.to_string())
        }
    })
    .await;
    assert_eq!(index["analyzed"], files);
}

#[tokio::test]
async fn settings_are_viewed_validated_and_saved() {
    let mut registry = truckbed_settings::SettingsRegistry::new();
    registry.register::<Demo>();
    let h = Harness::builder().settings(registry).build().await;
    let config_file = h.config_file.clone();
    let admin = h.admin().await;

    let view = h.get("/api/v1/settings", Some(&admin)).await.json_ok();
    assert_eq!(view["values"]["demo"]["count"], 3);
    assert_eq!(
        view["schema"]["properties"]["demo"]["properties"]["count"]["description"],
        "How many."
    );
    assert_eq!(view["restartRequired"], false);

    let put = |body: Value| {
        h.send(
            Method::PUT,
            "/api/v1/settings/demo",
            Some(&admin),
            Some(body),
            &[],
        )
    };
    let bad = put(json!({"count": 11})).await;
    assert_eq!(bad.status, StatusCode::BAD_REQUEST);
    assert!(
        bad.json()["message"]
            .as_str()
            .unwrap()
            .contains("at most 10")
    );
    assert!(!config_file.exists(), "nothing written");

    let ok = put(json!({"count": 5, "secret": "hunter2"})).await;
    assert_eq!(ok.status, StatusCode::OK, "{:?}", ok.json());
    let view = ok.json();
    assert_eq!(view["values"]["demo"]["count"], 5);
    assert_eq!(
        view["values"]["demo"]["secret"], "********",
        "secrets are never sent back"
    );
    assert_eq!(view["restartRequired"], true);
    // Sending the mask back keeps the secret.
    put(json!({"secret": "********", "count": 6})).await;
    let file = std::fs::read_to_string(&config_file).unwrap();
    assert!(
        file.contains("hunter2") && file.contains("count = 6"),
        "{file}"
    );

    // Versions: a save based on an old version is refused and changes nothing.
    let view = h.get("/api/v1/settings", Some(&admin)).await.json_ok();
    let version = view["versions"]["demo"].as_str().unwrap().to_owned();
    assert_eq!(view["canRestart"], false);
    let saved = h
        .send(
            Method::PUT,
            "/api/v1/settings/demo",
            Some(&admin),
            Some(json!({"count": 7})),
            &[("if-match", &format!("\"{version}\""))],
        )
        .await;
    assert_eq!(saved.status, StatusCode::OK);
    assert_ne!(saved.json()["versions"]["demo"], version.as_str());
    let stale = h
        .send(
            Method::PUT,
            "/api/v1/settings/demo",
            Some(&admin),
            Some(json!({"count": 8})),
            &[("if-match", &version)],
        )
        .await;
    assert_eq!(stale.status, StatusCode::PRECONDITION_FAILED);
    assert_eq!(stale.json()["code"], "settings_changed");
    assert!(
        std::fs::read_to_string(&config_file)
            .unwrap()
            .contains("count = 7")
    );

    // The audit log names who changed what; secrets stay masked.
    let log = h
        .get("/api/v1/settings/audit", Some(&admin))
        .await
        .json_ok();
    let log = log.as_array().unwrap();
    assert_eq!(log.len(), 3, "{log:?}");
    assert_eq!(log[0]["username"], "admin");
    assert_eq!(log[0]["changes"][0]["key"], "count");
    assert_eq!(log[0]["changes"][0]["from"], 6);
    assert_eq!(log[0]["changes"][0]["to"], 7);
    let first = &log[2]["changes"];
    assert!(
        first
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["key"] == "secret" && c["to"] == "********"),
        "{first:?}"
    );
    assert!(!serde_json::to_string(&log).unwrap().contains("hunter2"));

    // Export leaves secrets out; import applies a file and is audited.
    let export = h.get("/api/v1/settings/export", Some(&admin)).await;
    assert_eq!(export.status, StatusCode::OK);
    let text = String::from_utf8(export.body).unwrap();
    assert!(
        text.contains("count = 7") && !text.contains("hunter2"),
        "{text}"
    );
    let bad = h
        .post(
            "/api/v1/settings/import",
            Some(&admin),
            json!({"toml": "[demo]\ncount = 99\n"}),
        )
        .await;
    assert_eq!(bad.status, StatusCode::BAD_REQUEST);
    let imported = h
        .post(
            "/api/v1/settings/import",
            Some(&admin),
            json!({"toml": "[demo]\ncount = 2\n"}),
        )
        .await;
    assert_eq!(imported.status, StatusCode::OK, "{:?}", imported.json());
    assert_eq!(imported.json()["values"]["demo"]["count"], 2);
    let log = h
        .get("/api/v1/settings/audit?limit=1", Some(&admin))
        .await
        .json_ok();
    assert_eq!(log[0]["action"], "import");
    assert!(
        std::fs::read_to_string(&config_file)
            .unwrap()
            .contains("hunter2"),
        "import keeps secrets it doesn't mention"
    );

    // An `x-rescan` setting: with libraries, existing titles need a metadata refresh, which
    // clears the suggestion.
    assert_eq!(imported.json()["metadataRefreshSuggested"], false);
    let lang = put(json!({"language": "de-DE"})).await.json_ok();
    assert_eq!(lang["metadataRefreshSuggested"], false, "no libraries yet");
    let folder = tempfile::tempdir().unwrap();
    h.post(
        "/api/v1/libraries",
        Some(&admin),
        json!({"name": "Films", "kind": "movies", "paths": [folder.path()]}),
    )
    .await;
    assert_eq!(
        put(json!({"count": 4})).await.json_ok()["metadataRefreshSuggested"],
        false,
        "not an x-rescan setting"
    );
    assert_eq!(
        put(json!({"language": "fr-FR"})).await.json_ok()["metadataRefreshSuggested"],
        true
    );
    let view = h.get("/api/v1/settings", Some(&admin)).await.json_ok();
    assert_eq!(view["metadataRefreshSuggested"], true, "remembered");
    let plain = h
        .post("/api/v1/libraries/scan", Some(&admin), json!({}))
        .await;
    assert_eq!(plain.status, StatusCode::ACCEPTED);
    let view = h.get("/api/v1/settings", Some(&admin)).await.json_ok();
    assert_eq!(
        view["metadataRefreshSuggested"], true,
        "a plain scan keeps it"
    );
    h.post(
        "/api/v1/libraries/scan?refreshMetadata=true",
        Some(&admin),
        json!({}),
    )
    .await;
    let view = h.get("/api/v1/settings", Some(&admin)).await.json_ok();
    assert_eq!(view["metadataRefreshSuggested"], false);

    // This harness can't restart itself.
    assert_eq!(
        h.post("/api/v1/system/restart", Some(&admin), json!({}))
            .await
            .status,
        StatusCode::SERVICE_UNAVAILABLE
    );

    assert_eq!(
        h.send(
            Method::PUT,
            "/api/v1/settings/nope",
            Some(&admin),
            Some(json!({})),
            &[]
        )
        .await
        .status,
        StatusCode::NOT_FOUND
    );
    h.post(
        "/api/v1/users",
        Some(&admin),
        json!({"username": "plain", "password": "plain password"}),
    )
    .await;
    let user = h.login("plain", "plain password").await.json_ok()["token"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(
        h.get("/api/v1/settings", Some(&user)).await.status,
        StatusCode::FORBIDDEN
    );
}

#[tokio::test]
async fn preferences_round_trip_and_are_per_user() {
    let h = Harness::new().await;
    let admin = h.admin().await;
    let defaults = h.get("/api/v1/me/preferences", Some(&admin)).await;
    assert_eq!(defaults.status, StatusCode::OK);
    let d = defaults.json();
    assert_eq!(d["showTechBadges"], false);
    assert_eq!(d["autoplayNext"], true);
    assert_eq!(d["density"], "comfortable");
    assert_eq!(d["subtitleColor"], "white");
    assert_eq!(d["subtitleEdge"], "outline");

    let saved = h
        .patch(
            "/api/v1/me/preferences",
            Some(&admin),
            json!({
                "showTechBadges": true,
                "subtitleColor": "yellow",
                "subtitleEdge": "raised",
                "libraries": {"3": {"view": "list", "sort": "date_added", "order": "desc",
                                    "group": "genre",
                                    "filters": {"played": false, "resolutions": ["uhd"]}}}
            }),
        )
        .await;
    assert_eq!(saved.status, StatusCode::OK, "{:?}", saved.json());
    let got = h
        .get("/api/v1/me/preferences", Some(&admin))
        .await
        .json_ok();
    assert_eq!(got["showTechBadges"], true);
    assert_eq!(
        (&got["subtitleColor"], &got["subtitleEdge"]),
        (&json!("yellow"), &json!("raised"))
    );
    assert_eq!(got["autoplayNext"], true, "missing fields keep defaults");
    assert_eq!(got["libraries"]["3"]["view"], "list");
    assert_eq!(got["libraries"]["3"]["group"], "genre");
    assert_eq!(got["libraries"]["3"]["filters"]["resolutions"][0], "uhd");

    // A stored document with a field that is gone is still read, without it; a request with one
    // is refused (`unknown_fields.rs`) and changes nothing.
    let mut stored = got.clone();
    stored["unknownField"] = json!(1);
    stored["libraries"]["3"]["unknownField"] = json!(1);
    let me = h.get("/api/v1/auth/me", Some(&admin)).await.json_ok();
    let id = me["id"].as_i64().unwrap();
    truckbed_db::user_data::set_preferences(&h.state.db, id, &stored.to_string())
        .await
        .unwrap();
    let r = h
        .patch("/api/v1/me/preferences", Some(&admin), stored)
        .await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST, "{}", r.text());
    let read = h.get("/api/v1/me/preferences", Some(&admin)).await;
    assert_eq!(read.json_ok(), got);

    let bad = h
        .patch(
            "/api/v1/me/preferences",
            Some(&admin),
            json!({"libraries": {"movies": {}}}),
        )
        .await;
    assert_eq!(bad.status, StatusCode::BAD_REQUEST);
    let bad = h
        .patch(
            "/api/v1/me/preferences",
            Some(&admin),
            json!({"density": "huge"}),
        )
        .await;
    assert!(bad.status.is_client_error());

    // Another user starts from defaults.
    let r = h
        .post(
            "/api/v1/users",
            Some(&admin),
            json!({"username": "kid", "password": "kid password 1"}),
        )
        .await;
    assert_eq!(r.status, StatusCode::CREATED, "{:?}", r.json());
    let kid = h.login("kid", "kid password 1").await.json_ok()["token"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(
        h.get("/api/v1/me/preferences", Some(&kid)).await.json_ok()["showTechBadges"],
        false
    );
    assert_eq!(
        h.get("/api/v1/me/preferences", None).await.status,
        StatusCode::UNAUTHORIZED
    );
}

#[tokio::test]
async fn library_filters_similar_and_bad_params() {
    let h = Harness::new().await;
    let admin = h.admin().await;
    let lib = truckbed_db::libraries::create(
        &h.state.db,
        "Movies",
        truckbed_core::model::LibraryKind::Movies,
        &[h.media.path().to_string_lossy().into_owned()],
    )
    .await
    .unwrap();
    for title in ["Alien (1979)", "Aliens (1986)"] {
        let dir = h.media.path().join(title);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(format!("{title}.mkv")), b"x").unwrap();
    }
    h.state.library.scan(lib, false).await.unwrap();
    let movies =
        truckbed_db::items::list_by_kind(&h.state.db, lib, truckbed_core::model::ItemKind::Movie)
            .await
            .unwrap();
    for m in &movies {
        let genres = if m.title.starts_with("Aliens") {
            vec!["Action", "Science Fiction"]
        } else {
            vec!["Horror", "Science Fiction"]
        };
        truckbed_db::items::set_metadata(
            &h.state.db,
            m.id,
            &truckbed_db::items::ItemMetadata {
                genres: Some(genres.into_iter().map(Into::into).collect()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    }

    let page = h
        .get(
            &format!("/api/v1/libraries/{lib}/items?played=false&sort=size&order=desc"),
            Some(&admin),
        )
        .await;
    assert_eq!(page.status, StatusCode::OK, "{:?}", page.json());
    assert_eq!(page.json()["total"], 2);
    assert!(page.json()["items"][0]["media"]["size"].is_i64());
    let none = h
        .get(
            &format!("/api/v1/libraries/{lib}/items?resolution=uhd,fhd"),
            Some(&admin),
        )
        .await;
    assert_eq!(
        none.json_ok()["total"],
        0,
        "unprobed files have no resolution"
    );
    let bad = h
        .get(
            &format!("/api/v1/libraries/{lib}/items?resolution=8k"),
            Some(&admin),
        )
        .await;
    assert_eq!(bad.status, StatusCode::BAD_REQUEST);
    assert_eq!(bad.json()["code"], "bad_request");

    let options = h
        .get(&format!("/api/v1/libraries/{lib}/filters"), Some(&admin))
        .await;
    assert_eq!(options.status, StatusCode::OK);
    assert_eq!(options.json()["videoCodecs"], json!([]));
    assert_eq!(
        h.get("/api/v1/libraries/999/filters", Some(&admin))
            .await
            .status,
        StatusCode::NOT_FOUND
    );

    let alien = movies.iter().find(|m| m.title == "Alien").unwrap().id;
    let similar = h
        .get(&format!("/api/v1/items/{alien}/similar"), Some(&admin))
        .await;
    assert_eq!(similar.status, StatusCode::OK);
    assert_eq!(similar.json().as_array().unwrap().len(), 1);
    assert_eq!(similar.json()[0]["title"], "Aliens");

    // The filter builder (`filter`, JSON) on top of the chips, and ids for select-all.
    let enc = |s: &str| -> String {
        s.bytes()
            .map(|b| {
                if b.is_ascii_alphanumeric() {
                    (b as char).to_string()
                } else {
                    format!("%{b:02X}")
                }
            })
            .collect()
    };
    let filter = json!({"match": "any", "rules": [
        {"field": "genre", "op": "is", "value": "horror"},
        {"field": "title", "op": "contains", "value": "nope"}
    ]});
    let filtered = h
        .get(
            &format!(
                "/api/v1/libraries/{lib}/items?filter={}",
                enc(&filter.to_string())
            ),
            Some(&admin),
        )
        .await;
    assert_eq!(filtered.status, StatusCode::OK, "{:?}", filtered.json());
    assert_eq!(filtered.json()["total"], 1);
    assert_eq!(filtered.json()["items"][0]["title"], "Alien");
    let ids = h
        .get(
            &format!("/api/v1/libraries/{lib}/items/ids?sort=title&order=desc"),
            Some(&admin),
        )
        .await;
    assert_eq!(ids.status, StatusCode::OK);
    let aliens = movies.iter().find(|m| m.title == "Aliens").unwrap().id;
    assert_eq!(ids.json()["ids"], json!([aliens, alien]));
    for bad in [
        json!({"match": "all", "rules": [{"field": "year", "op": "contains", "value": 1}]}),
        json!({"match": "all", "rules": [{"field": "year", "op": "gt", "value": "x"}]}),
        json!({"match": "all", "rules": [{"field": "resolution", "op": "is", "value": "8k"}]}),
        json!({"match": "all", "groups": [{"match": "all", "groups": [{"match": "all", "groups": [{"match": "all"}]}]}]}),
        json!({"match": "maybe"}),
    ] {
        let r = h
            .get(
                &format!(
                    "/api/v1/libraries/{lib}/items?filter={}",
                    enc(&bad.to_string())
                ),
                Some(&admin),
            )
            .await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{bad}");
    }
    assert_eq!(
        options.json()["genres"],
        json!(["Action", "Horror", "Science Fiction"])
    );

    // The other sorts; sort by year became sort by release date, and the old value is refused.
    for sort in [
        "release_date",
        "resolution",
        "rating",
        "runtime",
        "date_added",
    ] {
        for order in ["asc", "desc"] {
            let r = h
                .get(
                    &format!("/api/v1/libraries/{lib}/items?sort={sort}&order={order}"),
                    Some(&admin),
                )
                .await;
            assert_eq!(r.status, StatusCode::OK, "{sort} {order}: {}", r.text());
            assert_eq!(r.json()["total"], 2, "{sort} {order}");
        }
    }
    assert_eq!(
        h.get(
            &format!("/api/v1/libraries/{lib}/items?sort=year"),
            Some(&admin)
        )
        .await
        .status,
        StatusCode::BAD_REQUEST
    );

    // Grouping by genre: the sections with their counts, then one section's titles.
    let sections = h
        .get(
            &format!("/api/v1/libraries/{lib}/items/genres?sort=title&limit=1&offset=1"),
            Some(&admin),
        )
        .await;
    assert_eq!(sections.status, StatusCode::OK, "{}", sections.text());
    assert_eq!(
        sections.json(),
        json!({"sections": [
            {"genre": "Action", "count": 1},
            {"genre": "Horror", "count": 1},
            {"genre": "Science Fiction", "count": 2},
        ], "total": 2})
    );
    let narrowed = h
        .get(
            &format!("/api/v1/libraries/{lib}/items/genres?search=aliens"),
            Some(&admin),
        )
        .await;
    assert_eq!(
        narrowed.json_ok(),
        json!({"sections": [
            {"genre": "Action", "count": 1},
            {"genre": "Science Fiction", "count": 1},
        ], "total": 1}),
        "the view's search and filters apply"
    );
    let section = h
        .get(
            &format!("/api/v1/libraries/{lib}/items?genre=science%20FICTION&sort=title&order=desc"),
            Some(&admin),
        )
        .await;
    assert_eq!(section.status, StatusCode::OK, "{}", section.text());
    assert_eq!(section.json()["total"], 2);
    assert_eq!(section.json()["items"][0]["title"], "Aliens");
    let section = h
        .get(
            &format!("/api/v1/libraries/{lib}/items/ids?genre=Horror"),
            Some(&admin),
        )
        .await;
    assert_eq!(section.json_ok()["ids"].as_array().unwrap().len(), 1);
    let without = h
        .get(
            &format!("/api/v1/libraries/{lib}/items?noGenre=true"),
            Some(&admin),
        )
        .await;
    assert_eq!(without.json_ok()["total"], 0);
    for bad in [
        "genre=x&noGenre=true",
        "genre=%20",
        &format!("genre={}", "x".repeat(201)),
    ] {
        for path in ["items", "items/genres"] {
            let r = h
                .get(
                    &format!("/api/v1/libraries/{lib}/{path}?{bad}"),
                    Some(&admin),
                )
                .await;
            assert_eq!(r.status, StatusCode::BAD_REQUEST, "{path}?{bad}");
            assert_eq!(r.json()["code"], "bad_request", "{path}?{bad}");
        }
    }
    assert_eq!(
        h.get("/api/v1/libraries/999/items/genres", Some(&admin))
            .await
            .status,
        StatusCode::NOT_FOUND
    );

    // Smart views: saved per user, validated, deleted with you. A view remembers its grouping.
    let view = json!({"libraryId": lib, "name": "  Horror  ", "query": {
        "sort": "release_date", "order": "desc", "group": "genre", "filters": {"played": false}, "filter": filter
    }});
    let mut by_year = view.clone();
    by_year["query"]["sort"] = json!("year");
    let refused = h.post("/api/v1/me/views", Some(&admin), by_year).await;
    assert!(
        refused.status.is_client_error(),
        "a view sorted by year: {}",
        refused.status
    );
    let created = h.post("/api/v1/me/views", Some(&admin), view.clone()).await;
    assert_eq!(created.status, StatusCode::CREATED, "{:?}", created.json());
    assert_eq!(created.json()["name"], "Horror");
    assert_eq!(created.json()["query"]["sort"], "release_date");
    assert_eq!(created.json()["query"]["group"], "genre");
    assert_eq!(created.json()["query"]["filter"]["rules"], filter["rules"]);
    assert_eq!(created.json()["query"]["filters"]["played"], false);
    let id = created.json()["id"].as_i64().unwrap();
    let mut bad_view = view.clone();
    bad_view["query"]["filter"] =
        json!({"match": "all", "rules": [{"field": "hdr", "op": "gt", "value": true}]});
    assert_eq!(
        h.post("/api/v1/me/views", Some(&admin), bad_view)
            .await
            .status,
        StatusCode::BAD_REQUEST
    );
    let mut no_name = view.clone();
    no_name["name"] = json!(" ");
    assert_eq!(
        h.post("/api/v1/me/views", Some(&admin), no_name)
            .await
            .status,
        StatusCode::BAD_REQUEST
    );
    let mut renamed = view.clone();
    renamed["name"] = json!("Scary");
    let r = h
        .put(&format!("/api/v1/me/views/{id}"), Some(&admin), renamed)
        .await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.json());
    let list = h.get("/api/v1/me/views", Some(&admin)).await;
    assert_eq!(list.json_ok().as_array().unwrap().len(), 1);
    assert_eq!(list.json()[0]["name"], "Scary");
    // Someone else's view is invisible to you.
    h.post(
        "/api/v1/users",
        Some(&admin),
        json!({"username": "sam", "password": "sam password 1"}),
    )
    .await;
    let sam = h.login("sam", "sam password 1").await.json_ok()["token"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(
        h.get("/api/v1/me/views", Some(&sam)).await.json_ok(),
        json!([])
    );
    assert_eq!(
        h.send(
            Method::DELETE,
            &format!("/api/v1/me/views/{id}"),
            Some(&sam),
            None,
            &[]
        )
        .await
        .status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        h.send(
            Method::DELETE,
            &format!("/api/v1/me/views/{id}"),
            Some(&admin),
            None,
            &[]
        )
        .await
        .status,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        h.get("/api/v1/me/views", Some(&admin)).await.json_ok(),
        json!([])
    );
}

/// A user "sam", signed in on two devices ("Phone" and "TV"). Returns sam's id and the
/// two tokens.
async fn sam_on_two_devices(h: &Harness, admin: &str) -> (i64, String, String) {
    h.post(
        "/api/v1/users",
        Some(admin),
        json!({"username": "sam", "password": "sam password 1"}),
    )
    .await;
    let login = |device: &'static str| {
        h.post(
            "/api/v1/auth/login",
            None,
            json!({"username": "sam", "password": "sam password 1", "deviceName": device}),
        )
    };
    let phone = login("Phone").await.json_ok()["token"]
        .as_str()
        .unwrap()
        .to_owned();
    let tv = login("TV").await.json_ok()["token"]
        .as_str()
        .unwrap()
        .to_owned();
    let users = h.get("/api/v1/users", Some(admin)).await.json_ok();
    let sam = users
        .as_array()
        .unwrap()
        .iter()
        .find(|u| u["username"] == "sam")
        .unwrap()["id"]
        .as_i64()
        .unwrap();
    (sam, phone, tv)
}

#[tokio::test]
async fn devices_are_listed_and_signed_out() {
    let h = Harness::new().await;
    let admin = h.admin().await;
    let (sam, phone, tv) = sam_on_two_devices(&h, &admin).await;

    // Devices: yours, the current one marked; sign out one, then (admin) all.
    let mine = h.get("/api/v1/me/sessions", Some(&tv)).await.json_ok();
    let mine = mine.as_array().unwrap();
    assert_eq!(mine.len(), 2);
    let current: Vec<_> = mine.iter().filter(|d| d["current"] == true).collect();
    assert_eq!(current.len(), 1);
    assert_eq!(current[0]["deviceName"], "TV");
    let phone_id = mine.iter().find(|d| d["deviceName"] == "Phone").unwrap()["id"]
        .as_i64()
        .unwrap();
    let r = h
        .send(
            Method::DELETE,
            &format!("/api/v1/me/sessions/{phone_id}"),
            Some(&tv),
            None,
            &[],
        )
        .await;
    assert_eq!(r.status, StatusCode::NO_CONTENT);
    assert_eq!(
        h.get("/api/v1/me/sessions", Some(&phone)).await.status,
        StatusCode::UNAUTHORIZED
    );
    let admin_sessions = h.get("/api/v1/me/sessions", Some(&admin)).await.json_ok();
    let admin_session = admin_sessions[0]["id"].as_i64().unwrap();
    let r = h
        .send(
            Method::DELETE,
            &format!("/api/v1/me/sessions/{admin_session}"),
            Some(&tv),
            None,
            &[],
        )
        .await;
    assert_eq!(r.status, StatusCode::NOT_FOUND, "someone else's session");
    let listed = h
        .get(&format!("/api/v1/users/{sam}/sessions"), Some(&admin))
        .await
        .json_ok();
    assert_eq!(listed.as_array().unwrap().len(), 1);
    assert_eq!(
        h.get(&format!("/api/v1/users/{sam}/sessions"), Some(&tv))
            .await
            .status,
        StatusCode::FORBIDDEN
    );
}

#[tokio::test]
async fn live_events_carry_only_your_own_and_end_when_you_are_signed_out() {
    let h = Harness::new().await;
    let admin = h.admin().await;
    let (sam, _phone, tv) = sam_on_two_devices(&h, &admin).await;

    // Live events: the user sees their own watch state, not other users'.
    let req = Request::builder()
        .uri("/api/v1/events")
        .header(header::AUTHORIZATION, format!("Bearer {tv}"))
        .body(Body::empty())
        .unwrap();
    let response = h.app.clone().oneshot(req).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert!(
        response.headers()[header::CONTENT_TYPE]
            .to_str()
            .unwrap()
            .starts_with("text/event-stream")
    );
    let mut body = response.into_body();
    let mut next = async || -> String {
        let frame = tokio::time::timeout(Duration::from_secs(5), body.frame())
            .await
            .expect("an event in time")
            .unwrap()
            .unwrap();
        String::from_utf8(frame.into_data().unwrap().to_vec()).unwrap()
    };
    assert!(next().await.starts_with("event: ready"));
    let admin_id = 1;
    h.state.bus.publish(truckbed_events::Event::ItemPlayed {
        user_id: admin_id,
        item_id: 5,
        played: true,
    });
    h.state
        .bus
        .publish(truckbed_events::Event::UserCreated { user_id: 9 });
    h.state.bus.publish(truckbed_events::Event::ItemPlayed {
        user_id: sam,
        item_id: 6,
        played: true,
    });
    let frame = next().await;
    assert!(frame.starts_with("event: server"), "{frame}");
    assert!(
        frame.contains("\"itemId\":6"),
        "only sam's own event: {frame}"
    );
    // Signed out everywhere: the open stream ends too, and can't be reopened.
    sqlx::query("DELETE FROM sessions WHERE user_id = ?")
        .bind(sam)
        .execute(h.state.db.pool())
        .await
        .unwrap();
    h.state
        .bus
        .publish(truckbed_events::Event::UserUpdated { user_id: sam });
    let end = tokio::time::timeout(Duration::from_secs(5), body.frame())
        .await
        .expect("the stream ends in time");
    assert!(end.is_none(), "{end:?}");
    assert_eq!(
        h.get("/api/v1/events", Some(&tv)).await.status,
        StatusCode::UNAUTHORIZED
    );
}

#[tokio::test]
async fn logs_are_filtered_by_level_and_text() {
    use truckbed_events::logs::LogLevel;
    let h = Harness::new().await;
    let admin = h.admin().await;

    // Logs: filtered by level and text; admins only.
    h.state
        .logs
        .push(1, LogLevel::Info, "truckbed_api".into(), "hello".into());
    h.state.logs.push(
        2,
        LogLevel::Warn,
        "truckbed_transcode".into(),
        "slow encoder".into(),
    );
    let warn = h
        .get("/api/v1/system/logs?level=warn", Some(&admin))
        .await
        .json_ok();
    assert_eq!(warn.as_array().unwrap().len(), 1);
    assert_eq!(warn[0]["message"], "slow encoder");
    assert_eq!(warn[0]["level"], "warn");
    let found = h
        .get("/api/v1/system/logs?q=HELLO", Some(&admin))
        .await
        .json_ok();
    assert_eq!(found[0]["message"], "hello");
    let seq = found[0]["seq"].as_u64().unwrap();
    let newer = h
        .get(&format!("/api/v1/system/logs?after={seq}"), Some(&admin))
        .await
        .json_ok();
    assert!(
        newer
            .as_array()
            .unwrap()
            .iter()
            .all(|l| l["seq"].as_u64().unwrap() > seq)
    );
}

#[tokio::test]
async fn problems_name_a_missing_library_folder_and_logged_errors() {
    use truckbed_events::logs::LogLevel;
    let h = Harness::new().await;
    let admin = h.admin().await;

    // Problems: a library folder that disappeared, and errors in the log.
    assert_eq!(
        h.get("/api/v1/system/problems", Some(&admin))
            .await
            .json_ok(),
        json!([])
    );
    let gone = tempfile::tempdir().unwrap();
    let r = h
        .post(
            "/api/v1/libraries",
            Some(&admin),
            json!({"name": "Films", "kind": "movies", "paths": [gone.path()]}),
        )
        .await;
    assert_eq!(r.status, StatusCode::CREATED);
    drop(gone);
    h.state.logs.push(
        truckbed_db::now_ms(),
        LogLevel::Error,
        "x".into(),
        "boom".into(),
    );
    let problems = h
        .get("/api/v1/system/problems", Some(&admin))
        .await
        .json_ok();
    assert_eq!(
        problems[0]["code"], "library_folder_missing",
        "errors first: {problems}"
    );
    assert_eq!(problems[0]["severity"], "error");
    assert_eq!(problems[0]["params"]["library"], "Films");
    assert_eq!(problems[1]["code"], "errors_logged");
    assert_eq!(problems[1]["params"]["count"], "1");
}

/// A stored library view the server can't read (its sort is none there is) is the default
/// view, not an error: for a smart view, and for the remembered views in the preferences.
#[tokio::test]
async fn a_stored_view_with_an_unknown_sort_is_the_default_view() {
    let h = Harness::new().await;
    let admin = h.admin().await;
    let (library, _folder) = films_library(&h).await;
    let db = &h.state.db;
    let query = r#"{"sort":"year","order":"desc","search":"x"}"#;
    truckbed_db::views::create(db, 1, library, "By year", query)
        .await
        .unwrap()
        .unwrap();
    let preferences = json!({"libraries": {library.to_string(): {"sort": "year", "view": "list"}}});
    truckbed_db::user_data::set_preferences(db, 1, &preferences.to_string())
        .await
        .unwrap();

    let views = h.get("/api/v1/me/views", Some(&admin)).await.json_ok();
    assert_eq!(views[0]["name"], "By year");
    let query = &views[0]["query"];
    assert_eq!(
        json!([query["sort"], query["order"], query["search"]]),
        json!(["title", "asc", null])
    );
    let preferences = h.get("/api/v1/me/preferences", Some(&admin)).await;
    assert_eq!(preferences.json_ok()["libraries"], json!({}));
}

/// A movie library "Films" over an empty folder, created without a scan, so the test's own
/// rows stay. Returns its id and the folder.
async fn films_library(h: &Harness) -> (i64, tempfile::TempDir) {
    let folder = tempfile::tempdir().unwrap();
    let library = truckbed_db::libraries::create(
        &h.state.db,
        "Films",
        truckbed_core::model::LibraryKind::Movies,
        &[folder.path().to_string_lossy().into_owned()],
    )
    .await
    .unwrap();
    (library, folder)
}

#[tokio::test]
async fn scan_failures_are_a_warning_until_a_clean_scan() {
    let h = Harness::new().await;
    let admin = h.admin().await;
    let (library, _folder) = films_library(&h).await;

    // Files the last scan couldn't handle: a warning until a clean scan.
    truckbed_db::libraries::set_scanned(&h.state.db, library, 2)
        .await
        .unwrap();
    let problems = h
        .get("/api/v1/system/problems", Some(&admin))
        .await
        .json_ok();
    let failures = problems
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["code"] == "scan_failures")
        .unwrap_or_else(|| panic!("{problems}"));
    assert_eq!(failures["severity"], "warning");
    assert_eq!(failures["params"]["count"], "2");
    assert_eq!(failures["params"]["library"], "Films");
    assert_eq!(failures["params"]["libraryId"], library.to_string());
    truckbed_db::libraries::set_scanned(&h.state.db, library, 0)
        .await
        .unwrap();
    let problems = h
        .get("/api/v1/system/problems", Some(&admin))
        .await
        .json_ok();
    assert!(
        !problems.to_string().contains("scan_failures"),
        "{problems}"
    );
}

#[tokio::test]
async fn bulk_actions_carry_on_past_failures_and_report_them() {
    let h = Harness::new().await;
    let admin = h.admin().await;
    let (library, _folder) = films_library(&h).await;

    let movie: i64 = sqlx::query_scalar("INSERT INTO items (library_id, kind, identity, title, sort_title, created_at, updated_at) VALUES (?, 'movie', 'm', 'Movie', 'movie', 0, 0) RETURNING id")
        .bind(library)
        .fetch_one(h.state.db.pool())
        .await
        .unwrap();
    let result = h
        .post(
            "/api/v1/items/bulk/played",
            Some(&admin),
            json!({"ids": [movie, 999_999], "played": true}),
        )
        .await
        .json_ok();
    assert_eq!(result["succeeded"], json!([movie]));
    assert_eq!(result["failed"][0]["id"], 999_999);
    assert_eq!(result["failed"][0]["code"], "not_found");
    let item = h
        .get(&format!("/api/v1/items/{movie}"), Some(&admin))
        .await
        .json_ok();
    assert_eq!(item["userData"]["played"], true);
    let refreshed = h
        .post(
            "/api/v1/items/bulk/refresh",
            Some(&admin),
            json!({"ids": [movie]}),
        )
        .await
        .json_ok();
    assert_eq!(refreshed["succeeded"], json!([movie]));
    let too_many: Vec<i64> = (0..1001).collect();
    assert_eq!(
        h.post(
            "/api/v1/items/bulk/played",
            Some(&admin),
            json!({"ids": too_many, "played": true})
        )
        .await
        .status,
        StatusCode::BAD_REQUEST
    );
}

#[tokio::test]
async fn the_playback_list_is_empty_when_nothing_plays() {
    let h = Harness::new().await;
    let admin = h.admin().await;
    // Active sessions name the user and title (none running here).
    assert_eq!(
        h.get("/api/v1/playback", Some(&admin)).await.json_ok(),
        json!([])
    );
}

#[tokio::test]
async fn own_profile_name_and_picture() {
    let h = Harness::new().await;
    let admin = h.admin().await;
    h.post(
        "/api/v1/users",
        Some(&admin),
        json!({"username": "sam", "password": "sam password 1"}),
    )
    .await;
    let sam = h
        .post(
            "/api/v1/auth/login",
            None,
            json!({"username": "sam", "password": "sam password 1"}),
        )
        .await
        .json_ok()["token"]
        .as_str()
        .unwrap()
        .to_owned();

    // Display name: trimmed, validated.
    let r = h
        .send(
            Method::PATCH,
            "/api/v1/me",
            Some(&sam),
            Some(json!({"displayName": "  Sam Q.  "})),
            &[],
        )
        .await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(r.json()["displayName"], "Sam Q.");
    assert_eq!(
        h.get("/api/v1/auth/me", Some(&sam)).await.json_ok()["displayName"],
        "Sam Q."
    );
    for bad in [
        json!({"displayName": "   "}),
        json!({"displayName": "a\u{7}b"}),
    ] {
        let r = h
            .send(Method::PATCH, "/api/v1/me", Some(&sam), Some(bad), &[])
            .await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST);
    }
    let r = h
        .send(
            Method::PATCH,
            "/api/v1/me",
            Some(&sam),
            Some(json!({"role": "admin"})),
            &[],
        )
        .await;
    assert!(r.status.is_client_error(), "can't change anything else");
    assert_eq!(
        h.get("/api/v1/auth/me", Some(&sam)).await.json_ok()["roleName"],
        "User"
    );

    // Picture: any shape in, a small upright square JPEG out.
    let mut png = Vec::new();
    image::RgbImage::from_pixel(900, 600, image::Rgb([200, 30, 30]))
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .unwrap();
    let upload = |body: Vec<u8>| {
        let req = Request::builder()
            .method(Method::PUT)
            .uri("/api/v1/me/avatar")
            .header(header::AUTHORIZATION, format!("Bearer {sam}"))
            .header(header::CONTENT_TYPE, "application/octet-stream")
            .body(Body::from(body))
            .unwrap();
        h.app.clone().oneshot(req)
    };
    let r = upload(png).await.unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    let me: Value =
        serde_json::from_slice(&r.into_body().collect().await.unwrap().to_bytes()).unwrap();
    let url = me["avatarUrl"].as_str().unwrap().to_owned();
    assert!(
        url.starts_with("/api/v1/users/") && url.contains("?v="),
        "{url}"
    );
    let pic = h.get(&url, Some(&admin)).await;
    assert_eq!(pic.status, StatusCode::OK, "others see it too");
    let img = image::load_from_memory(&pic.body).unwrap();
    assert_eq!((img.width(), img.height()), (256, 256));
    assert_eq!(
        image::guess_format(&pic.body).unwrap(),
        image::ImageFormat::Jpeg
    );
    assert_eq!(h.get(&url, None).await.status, StatusCode::UNAUTHORIZED);

    let svg = b"<svg xmlns='http://www.w3.org/2000/svg'><script>alert(1)</script></svg>".to_vec();
    let r = upload(svg).await.unwrap();
    assert_eq!(
        r.status(),
        StatusCode::BAD_REQUEST,
        "only real raster pictures"
    );
    let r = upload(b"\x89PNG\r\n\x1a\nnot really".to_vec())
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::BAD_REQUEST);

    let r = h
        .send(Method::DELETE, "/api/v1/me/avatar", Some(&sam), None, &[])
        .await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(r.json()["avatarUrl"], Value::Null);
    assert_eq!(
        h.get(&url, Some(&admin)).await.status,
        StatusCode::NOT_FOUND
    );
}

/// The contract and the server agree on which routes need a sign-in: a route the contract
/// marks as open (`security: []`) answers without one, and every other route answers 401.
#[tokio::test]
async fn the_contract_says_which_routes_need_a_sign_in() {
    let h = Harness::new().await;
    h.admin().await;
    let doc = serde_json::to_value(truckbed_api::openapi()).unwrap();
    let mut open = Vec::new();
    for (path, operations) in doc["paths"].as_object().unwrap() {
        for (method, operation) in operations.as_object().unwrap() {
            let Ok(method) = Method::from_bytes(method.to_uppercase().as_bytes()) else {
                panic!("{path}: unexpected key `{method}`");
            };
            let is_open = operation
                .get("security")
                .is_some_and(|s| s.as_array().is_some_and(Vec::is_empty));
            // Any value does for a path parameter: who's asking is checked first.
            let mut uri = String::new();
            for part in path.split('/').skip(1) {
                uri.push('/');
                uri.push_str(if part.starts_with('{') { "1" } else { part });
            }
            let status = h.send(method.clone(), &uri, None, None, &[]).await.status;
            if is_open {
                assert_ne!(status, StatusCode::UNAUTHORIZED, "{method} {path}");
                open.push(format!("{method} {path}"));
            } else {
                assert_eq!(status, StatusCode::UNAUTHORIZED, "{method} {path}");
            }
        }
    }
    for expected in [
        "GET /api/v1/setup",
        "POST /api/v1/setup",
        "POST /api/v1/auth/login",
        "GET /health",
    ] {
        assert!(open.iter().any(|o| o == expected), "{expected}: {open:?}");
    }
}

/// An account's username and its email address share one throttle, whatever case or padding
/// they're typed with.
#[tokio::test]
async fn sign_in_throttling_follows_the_account() {
    let h = Harness::new().await;
    let admin = h.admin().await;
    let created = h
        .post(
            "/api/v1/users",
            Some(&admin),
            json!({"username": "sam", "password": "sam password 1"}),
        )
        .await;
    assert_eq!(created.status, StatusCode::CREATED);
    sqlx::query(
        "UPDATE users SET email = 'sam@example.com', email_verified = 1 WHERE username = 'sam'",
    )
    .execute(h.state.db.pool())
    .await
    .unwrap();
    assert_eq!(
        h.login(" Sam@Example.com ", "sam password 1").await.status,
        StatusCode::OK,
        "the address works as a login, padded or not"
    );

    // The harness allows three failures a minute. Three names for one account:
    for name in ["sam", "sam@example.com", "SAM@EXAMPLE.COM "] {
        assert_eq!(
            h.login(name, "wrong").await.status,
            StatusCode::UNAUTHORIZED,
            "{name}"
        );
    }
    // Locked: the right password is refused like a wrong one, under every name (a 429 here
    // would say which names are the same account).
    for name in ["sam", "sam@example.com"] {
        let r = h.login(name, "sam password 1").await;
        assert_eq!(r.status, StatusCode::UNAUTHORIZED, "{name}");
        assert_eq!(r.json()["code"], "invalid_credentials", "{name}");
    }
    // A name typed wrong too often is refused as such, whoever it belongs to.
    assert_eq!(
        h.login("sam@example.com", "sam password 1").await.status,
        StatusCode::TOO_MANY_REQUESTS
    );
    assert_eq!(
        h.login("nobody", "x").await.status,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        h.login("admin", "correct horse battery").await.status,
        StatusCode::OK,
        "other accounts aren't affected"
    );
}

/// Continue watching follows `playback.continue_watching_count` and
/// `playback.continue_watching_weeks`, applied without a restart; a client's `limit` asks for
/// fewer, never more.
#[tokio::test]
async fn continue_watching_follows_the_playback_settings() {
    let h = Harness::new().await;
    let admin = h.admin().await;
    let lib = truckbed_db::libraries::create(
        &h.state.db,
        "Movies",
        truckbed_core::model::LibraryKind::Movies,
        &[h.media.path().to_string_lossy().into_owned()],
    )
    .await
    .unwrap();
    let titles = ["Today (2001)", "Last week (2002)", "Last year (2003)"];
    for title in titles {
        let dir = h.media.path().join(title);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(format!("{title}.mkv")), b"x").unwrap();
    }
    h.state.library.scan(lib, false).await.unwrap();
    let movies =
        truckbed_db::items::list_by_kind(&h.state.db, lib, truckbed_core::model::ItemKind::Movie)
            .await
            .unwrap();
    assert_eq!(movies.len(), 3);
    let day = 86_400_000;
    for (title, days_ago) in [("Today", 0), ("Last week", 8), ("Last year", 365)] {
        let id = movies.iter().find(|m| m.title == title).unwrap().id;
        let r = h
            .post(
                &format!("/api/v1/items/{id}/progress"),
                Some(&admin),
                json!({"positionMs": 600_000, "durationMs": 6_000_000}),
            )
            .await;
        assert_eq!(r.status, StatusCode::OK, "{}", r.text());
        sqlx::query("UPDATE user_item_data SET last_played_at = ? WHERE item_id = ?")
            .bind(truckbed_db::now_ms() - days_ago * day)
            .bind(id)
            .execute(h.state.db.pool())
            .await
            .unwrap();
    }
    let resume = |query: &'static str| {
        let h = &h;
        let admin = admin.clone();
        async move {
            let r = h
                .get(&format!("/api/v1/items/resume{query}"), Some(&admin))
                .await;
            assert_eq!(r.status, StatusCode::OK, "{query}: {}", r.text());
            r.json()
                .as_array()
                .unwrap()
                .iter()
                .map(|i| i["title"].as_str().unwrap().to_owned())
                .collect::<Vec<_>>()
        }
    };
    // The defaults: the 20 most recent, however old.
    assert_eq!(resume("").await, ["Today", "Last week", "Last year"]);
    assert_eq!(resume("?limit=2").await, ["Today", "Last week"]);

    h.state.playbacks.set_policy(PlaybackPolicy {
        continue_watching_count: 2,
        ..PlaybackPolicy::default()
    });
    assert_eq!(resume("").await, ["Today", "Last week"]);
    assert_eq!(
        resume("?limit=50").await,
        ["Today", "Last week"],
        "a client can't ask for more than the server's count"
    );
    assert_eq!(resume("?limit=1").await, ["Today"]);

    h.state.playbacks.set_policy(PlaybackPolicy {
        continue_watching_weeks: 1,
        ..PlaybackPolicy::default()
    });
    assert_eq!(resume("").await, ["Today"]);
    h.state.playbacks.set_policy(PlaybackPolicy {
        continue_watching_weeks: 2,
        ..PlaybackPolicy::default()
    });
    assert_eq!(resume("").await, ["Today", "Last week"]);
}
