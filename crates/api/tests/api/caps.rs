//! Caps and single-use counters under requests that overlap: exactly as many get through as
//! there is room for. A count followed by an insert passes any test that sends one request
//! at a time, so these start more than fit and keep them in step with each other.
//!
//! Saved views, remote streams, the sign-in and code throttles, reset emails, first-run
//! setup and transcode slots have theirs beside their other tests.

use std::time::Duration;

use axum::http::{Method, StatusCode};
use futures::future::{join, join_all};
use serde_json::{Value, json};
use truckbed_auth::mfa;
use truckbed_core::model::Permissions;
use truckbed_db::users::{self, UserUpdate};
use truckbed_db::{accounts, notifications, now_ms, playlists, plugins, sqlx, themes};

use crate::accounts::{harness, link_token, user as account};
use crate::common::{Harness, Resp, movie, user, wait_for};

/// How many requests are sent for the three places left under a cap.
const ASKED: usize = 20;
const ROOM: usize = 3;

/// Runs `requests` in step with each other. The database has one connection, held here
/// until every request waits for it: they then take turns at it, so each makes its first
/// query before any makes its second.
pub async fn together<R: IntoIterator<Item: Future>>(
    h: &Harness,
    requests: R,
) -> Vec<<R::Item as Future>::Output> {
    let held = h.state.db.pool().acquire().await.unwrap();
    // `join` polls the requests first, up to where each waits, and only then lets go.
    join(join_all(requests), async { drop(held) }).await.0
}

/// [`together`] for sign-ups, which hash a password between looking at the invite and
/// writing the account: without a second stop, they would reach the write one by one.
async fn sign_up_together<R: IntoIterator<Item: Future>>(
    h: &Harness,
    requests: R,
) -> Vec<<R::Item as Future>::Output> {
    let pool = h.state.db.pool();
    let held = pool.acquire().await.unwrap();
    let in_step = async {
        drop(held);
        // Queued behind the requests, so theirs looks at the invite come first.
        let held = pool.acquire().await.unwrap();
        // Hashes take turns at one place per processor core, first come, first served:
        // theirs are done once two rounds of these are.
        let cores = std::thread::available_parallelism().map_or(1, std::num::NonZero::get);
        for _ in 0..2 {
            let ours = (0..cores).map(|_| truckbed_auth::hash_password("x".into()));
            for hashed in join_all(ours).await {
                hashed.unwrap();
            }
        }
        drop(held);
    };
    join(join_all(requests), in_step).await.0
}

/// Of `answers`, exactly `through` must be `ok` and the rest `refused` with `code`.
#[track_caller]
fn exactly(answers: &[Resp], through: usize, ok: StatusCode, refused: StatusCode, code: &str) {
    let statuses: Vec<StatusCode> = answers.iter().map(|r| r.status).collect();
    let with = |status: StatusCode| statuses.iter().filter(|s| **s == status).count();
    assert_eq!(
        (with(ok), with(refused)),
        (through, answers.len() - through),
        "{statuses:?}"
    );
    for r in answers.iter().filter(|r| r.status == refused) {
        assert_eq!(r.json()["code"], code, "{}", r.text());
    }
}

fn length(list: &Value) -> usize {
    list.as_array().unwrap().len()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn simultaneous_sign_ups_get_exactly_the_invites_uses() {
    let h = Harness::new().await;
    let admin = h.admin().await;
    let invite = h
        .post("/api/v1/invites", Some(&admin), json!({"maxUses": ROOM}))
        .await
        .json_at(StatusCode::CREATED);
    let sign_up = async |n: usize| {
        let body = json!({"username": format!("guest{n}"), "password": "a good password 1",
                          "inviteToken": invite["token"]});
        // Each from an address of its own, so the sign-up throttle stays out of it.
        let from = format!("203.0.113.{n}");
        let headers = [("x-forwarded-for", from.as_str())];
        h.send(
            Method::POST,
            "/api/v1/auth/signup",
            None,
            Some(body),
            &headers,
        )
        .await
    };
    let answers = sign_up_together(&h, (0..ASKED).map(sign_up)).await;
    exactly(
        &answers,
        ROOM,
        StatusCode::CREATED,
        StatusCode::NOT_FOUND,
        "invite_invalid",
    );
    let invites = h.get("/api/v1/invites", Some(&admin)).await.json_ok();
    assert_eq!(invites[0]["uses"], ROOM, "{invites}");
    let users = h.get("/api/v1/users", Some(&admin)).await.json_ok();
    assert_eq!(length(&users), 1 + ROOM, "{users}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn simultaneous_new_playlists_get_exactly_the_room_left() {
    let h = Harness::new().await;
    let admin = h.admin().await;
    let (sam, token) = user(&h, &admin, "sam", json!({})).await;
    sqlx::query(
        "WITH RECURSIVE n(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM n WHERE x < ?)
         INSERT INTO playlists (user_id, name, created_at, updated_at)
         SELECT ?, 'p' || x, 0, 0 FROM n",
    )
    .bind(playlists::MAX_PLAYLISTS - ROOM as i64)
    .bind(sam)
    .execute(h.state.db.pool())
    .await
    .unwrap();
    let requests = (0..ASKED).map(|n| {
        let body = json!({"name": format!("New {n}")});
        h.post("/api/v1/playlists", Some(&token), body)
    });
    exactly(
        &together(&h, requests).await,
        ROOM,
        StatusCode::CREATED,
        StatusCode::CONFLICT,
        "playlist_limit",
    );
    let kept = h.get("/api/v1/playlists", Some(&token)).await.json_ok();
    assert_eq!(length(&kept) as i64, playlists::MAX_PLAYLISTS);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn simultaneous_additions_get_exactly_the_room_left_in_a_playlist() {
    let h = Harness::new().await;
    let admin = h.admin().await;
    let (library, _) = movie(&h, "Film").await;
    let playlist = h
        .post("/api/v1/playlists", Some(&admin), json!({"name": "Long"}))
        .await
        .json_at(StatusCode::CREATED)["id"]
        .as_i64()
        .unwrap();
    // The titles the playlist holds already, and one more for each request.
    let held = playlists::MAX_ENTRIES - ROOM as i64;
    let db = h.state.db.pool();
    let mut titles: Vec<i64> = sqlx::query_scalar(
        "WITH RECURSIVE n(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM n WHERE x < ?)
         INSERT INTO items (library_id, kind, identity, title, sort_title, created_at, updated_at)
         SELECT ?, 'movie', 'filler' || x, 'filler', 'filler', 0, 0 FROM n RETURNING id",
    )
    .bind(held + ASKED as i64)
    .bind(library)
    .fetch_all(db)
    .await
    .unwrap();
    titles.sort_unstable();
    let (first, more) = titles.split_at(held as usize);
    sqlx::query(
        "INSERT INTO playlist_entries (playlist_id, item_id, position, added_at)
         SELECT ?, id, id, 0 FROM items WHERE id BETWEEN ? AND ?",
    )
    .bind(playlist)
    .bind(first.first())
    .bind(first.last())
    .execute(db)
    .await
    .unwrap();

    let uri = format!("/api/v1/playlists/{playlist}/items");
    let requests = more
        .iter()
        .map(|title| h.post(&uri, Some(&admin), json!({"itemIds": [title]})));
    exactly(
        &together(&h, requests).await,
        ROOM,
        StatusCode::OK,
        StatusCode::CONFLICT,
        "playlist_full",
    );
    let lists = h.get("/api/v1/playlists", Some(&admin)).await.json_ok();
    assert_eq!(lists[0]["itemCount"], playlists::MAX_ENTRIES, "{lists}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn simultaneous_new_destinations_get_exactly_the_room_left() {
    let h = Harness::new().await;
    let admin = h.admin().await;
    const DESTINATIONS: &str = "/api/v1/notifications/destinations";
    let webhook = |name: String| {
        json!({"name": name, "kind": "webhook", "secret": "http://127.0.0.1:9/hook",
               "events": []})
    };
    sqlx::query(
        "WITH RECURSIVE n(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM n WHERE x < ?)
         INSERT INTO notification_destinations
             (name, kind, enabled, events, secret, created_at, updated_at)
         SELECT 'd' || x, 'webhook', 0, '[]', 'http://127.0.0.1:9/hook', 0, 0 FROM n",
    )
    .bind(notifications::MAX_DESTINATIONS - ROOM as i64)
    .execute(h.state.db.pool())
    .await
    .unwrap();
    let requests =
        (0..ASKED).map(|n| h.post(DESTINATIONS, Some(&admin), webhook(format!("New {n}"))));
    exactly(
        &together(&h, requests).await,
        ROOM,
        StatusCode::CREATED,
        StatusCode::CONFLICT,
        "destination_limit",
    );
    let kept = h.get(DESTINATIONS, Some(&admin)).await.json_ok();
    assert_eq!(length(&kept) as i64, notifications::MAX_DESTINATIONS);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn simultaneous_new_themes_get_exactly_the_room_left() {
    let h = Harness::new().await;
    let admin = h.admin().await;
    // Colors readable enough for the theme to be saved.
    let colors = json!({
        "bg": "#ffffff", "surface1": "#ffffff", "surface2": "#ffffff", "surface3": "#ffffff",
        "border": "#808080", "text1": "#000000", "text2": "#000000", "text3": "#000000",
        "accent": "#e8a23a", "accentHover": "#f0b358", "onAccent": "#141414",
        "accentText": "#e8a23a",
        "success": "#4caf7a", "warning": "#d9a441", "danger": "#e05a4f",
        "dangerText": "#ec6e64", "info": "#5b9bd5",
    });
    let theme = |name: String| json!({"name": name, "colors": colors});
    let first = h
        .post("/api/v1/themes", Some(&admin), theme("First".into()))
        .await;
    first.json_at(StatusCode::CREATED);
    sqlx::query(
        "WITH RECURSIVE n(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM n WHERE x < ?)
         INSERT INTO themes (name, colors, created_at, updated_at)
         SELECT 't' || x, (SELECT colors FROM themes WHERE name = 'First'), 0, 0 FROM n",
    )
    .bind(themes::MAX_CUSTOM_THEMES - ROOM as i64 - 1)
    .execute(h.state.db.pool())
    .await
    .unwrap();
    let requests =
        (0..ASKED).map(|n| h.post("/api/v1/themes", Some(&admin), theme(format!("New {n}"))));
    exactly(
        &together(&h, requests).await,
        ROOM,
        StatusCode::CREATED,
        StatusCode::CONFLICT,
        "theme_limit",
    );
    let catalog = h.get("/api/v1/themes", Some(&admin)).await.json_ok();
    let themes_listed = catalog["themes"].as_array().unwrap();
    let custom = themes_listed.iter().filter(|t| t["builtin"] == false);
    assert_eq!(custom.count() as i64, themes::MAX_CUSTOM_THEMES);
}

/// A plugin's storage has no route: plugins write it through the host, which calls this.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn simultaneous_plugin_writes_get_exactly_the_keys_allowed() {
    let h = Harness::new().await;
    let db = &h.state.db;
    plugins::upsert(db, "example", "1.0.0", "{}").await.unwrap();
    let keys: Vec<String> = (0..ASKED).map(|n| format!("key{n}")).collect();
    let writes = keys
        .iter()
        .map(|key| plugins::storage_set(db, "example", key, b"v", ROOM as i64));
    let stored = together(&h, writes).await;
    let stored = stored.into_iter().map(Result::unwrap).filter(|&ok| ok);
    assert_eq!(stored.count(), ROOM);
    let kept: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM plugin_storage")
        .fetch_one(db.pool())
        .await
        .unwrap();
    assert_eq!(kept, ROOM as i64);
}

/// As many sign-ins waiting for their second step as the code throttle looks at at once, and
/// one `code` sent for all of them together: it must finish exactly one.
async fn one_of_five_signs_in(h: &Harness, code: &str) {
    let mut challenges = Vec::new();
    for _ in 0..5 {
        let r = h.login("sam", "user-password").await;
        challenges.push(r.json_at(StatusCode::ACCEPTED)["mfaToken"].clone());
    }
    let requests = challenges.into_iter().map(|token| {
        let body = json!({"mfaToken": token, "code": code});
        h.post("/api/v1/auth/login/mfa", None, body)
    });
    exactly(
        &together(h, requests).await,
        1,
        StatusCode::OK,
        StatusCode::UNAUTHORIZED,
        "invalid_code",
    );
}

/// How many devices the account is signed in on.
async fn devices(h: &Harness, admin: &str, id: i64) -> usize {
    let uri = format!("/api/v1/users/{id}/sessions");
    length(&h.get(&uri, Some(admin)).await.json_ok())
}

/// An account `sam` with an authenticator app, its secret and one recovery code.
async fn with_authenticator(h: &Harness, admin: &str) -> (i64, Vec<u8>, String) {
    let sam = account(h, admin, "sam", None).await;
    let secret = truckbed_auth::mfa::new_totp_secret();
    let code = truckbed_auth::mfa::new_recovery_codes().remove(0);
    let db = &h.state.db;
    let begun = truckbed_db::accounts::begin_totp(db, sam, &secret).await;
    assert!(begun.unwrap());
    let hashes = [truckbed_auth::mfa::hash_recovery_code(&code)];
    let enabled = truckbed_db::accounts::enable_totp(db, sam, &hashes).await;
    assert!(enabled.unwrap());
    (sam, secret, code)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_recovery_code_sent_for_several_sign_ins_at_once_finishes_one() {
    let h = harness().await;
    let admin = h.admin().await;
    let (sam, _, code) = with_authenticator(&h, &admin).await;
    one_of_five_signs_in(&h, &code).await;
    assert_eq!(devices(&h, &admin, sam).await, 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_authenticator_code_sent_for_several_sign_ins_at_once_finishes_one() {
    let h = harness().await;
    let admin = h.admin().await;
    let (sam, secret, _) = with_authenticator(&h, &admin).await;
    let code = truckbed_auth::mfa::totp_code(&secret, truckbed_auth::mfa::unix_secs());
    one_of_five_signs_in(&h, &code).await;
    assert_eq!(devices(&h, &admin, sam).await, 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_reset_link_followed_several_times_at_once_sets_one_password() {
    let h = harness().await;
    let admin = h.admin().await;
    account(&h, &admin, "sam", Some("sam@example.com")).await;
    h.set_policy(|p| p.password_reset = true);
    let asked = h
        .post("/api/v1/auth/password-reset", None, json!({"login": "sam"}))
        .await;
    assert_eq!(asked.status, StatusCode::ACCEPTED, "{}", asked.text());
    let mail = wait_for("the reset email", Duration::from_secs(10), async || {
        h.take_mail().pop().ok_or_else(|| "none yet".to_owned())
    })
    .await;
    let token = link_token(&mail);

    let passwords: Vec<String> = (0..ASKED).map(|n| format!("new password {n}")).collect();
    let requests = passwords.iter().map(|password| {
        let body = json!({"token": token, "newPassword": password});
        h.post("/api/v1/auth/password-reset/confirm", None, body)
    });
    let answers = together(&h, requests).await;
    exactly(
        &answers,
        1,
        StatusCode::NO_CONTENT,
        StatusCode::NOT_FOUND,
        "link_invalid",
    );
    // The password set is the one of the request that got through.
    let through = answers
        .iter()
        .position(|r| r.status == StatusCode::NO_CONTENT)
        .unwrap();
    let signed_in = h.login("sam", &passwords[through]).await;
    assert_eq!(signed_in.status, StatusCode::OK, "{}", signed_in.text());
}

/// Each with a recovery code of its own, so that it's the challenge that is used once.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_challenge_answered_several_times_at_once_signs_in_once() {
    let h = harness().await;
    let admin = h.admin().await;
    let (sam, _, _) = with_authenticator(&h, &admin).await;
    let codes = mfa::new_recovery_codes();
    let hashes: Vec<_> = codes.iter().map(|c| mfa::hash_recovery_code(c)).collect();
    let db = &h.state.db;
    accounts::replace_recovery_codes(db, sam, &hashes)
        .await
        .unwrap();
    let challenge = h.login("sam", "user-password").await;
    let challenge = challenge.json_at(StatusCode::ACCEPTED);
    let requests = codes.iter().map(|code| {
        let body = json!({"mfaToken": challenge["mfaToken"], "code": code});
        h.post("/api/v1/auth/login/mfa", None, body)
    });
    exactly(
        &together(&h, requests).await,
        1,
        StatusCode::OK,
        StatusCode::UNAUTHORIZED,
        "mfa_expired",
    );
    assert_eq!(devices(&h, &admin, sam).await, 1);
    let unused = accounts::recovery_codes_left(db, sam).await.unwrap();
    assert_eq!(unused as usize, codes.len() - 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_approved_code_polled_several_times_at_once_signs_in_one_device() {
    let h = harness().await;
    let admin = h.admin().await;
    let (sam, token) = user(&h, &admin, "sam", json!({})).await;
    let before = devices(&h, &admin, sam).await;
    let started = h
        .post("/api/v1/auth/quick-connect", None, json!({}))
        .await
        .json_ok();
    let approve = json!({"code": started["code"]});
    let approved = h.post("/api/v1/me/quick-connect", Some(&token), approve);
    approved.await.json_ok();
    let requests = (0..ASKED).map(|_| {
        let body = json!({"secret": started["secret"]});
        h.post("/api/v1/auth/quick-connect/poll", None, body)
    });
    exactly(
        &together(&h, requests).await,
        1,
        StatusCode::OK,
        StatusCode::NOT_FOUND,
        "quick_connect_expired",
    );
    assert_eq!(devices(&h, &admin, sam).await, before + 1);
}

/// The account waits for its confirmation, so the link also signs in.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_confirmation_link_followed_several_times_at_once_signs_in_once() {
    let h = harness().await;
    let admin = h.admin().await;
    let sam = account(&h, &admin, "sam", Some("sam@example.com")).await;
    let db = &h.state.db;
    let waiting = UserUpdate {
        email_verified: Some(false),
        awaiting_email: Some(true),
        ..UserUpdate::default()
    };
    assert!(users::update(db, sam, &waiting).await.unwrap());
    let link = accounts::NewEmailToken {
        user_id: sam,
        purpose: accounts::EmailPurpose::VerifyEmail,
        token_hash: &truckbed_auth::hash_token("the link"),
        email: "sam@example.com",
        expires_at: now_ms() + 60_000,
    };
    let sent = accounts::claim_email_token(db, &link, 0, Permissions::ALL).await;
    assert!(sent.unwrap().is_some());

    let requests = (0..ASKED).map(|_| {
        h.post(
            "/api/v1/auth/verify-email",
            None,
            json!({"token": "the link"}),
        )
    });
    exactly(
        &together(&h, requests).await,
        1,
        StatusCode::OK,
        StatusCode::NOT_FOUND,
        "link_invalid",
    );
    assert_eq!(devices(&h, &admin, sam).await, 1);
}
