//! Acting on someone else's account: whether it is within the caller's reach is settled by the
//! write itself, not by a look at the account before it.

use std::fmt::Write as _;
use std::time::Duration;

use axum::http::{Method, StatusCode};
use serde_json::json;
use truckbed_db::sqlx::sqlite::SqliteConnection;
use truckbed_db::{accounts, sqlx};

use crate::accounts::harness;
use crate::common::{Harness, role, user};
use crate::turns::after_turns;

/// What someone who manages users does to an account, with the rows that show it was done.
const ACTS: [(Method, &str, &str); 5] = [
    (Method::DELETE, "sessions", "sessions"),
    (Method::DELETE, "mfa", "user_totp"),
    (Method::DELETE, "history", "watch_history"),
    (Method::DELETE, "history/{entry}", "watch_history"),
    (Method::POST, "password-reset", "email_tokens"),
];

/// How many rows of `table` are about the account.
async fn rows(connection: &mut SqliteConnection, table: &str, id: i64) -> i64 {
    let sql = format!("SELECT COUNT(*) FROM {table} WHERE user_id = ?");
    sqlx::query_scalar(sqlx::AssertSqlSafe(sql))
        .bind(id)
        .fetch_one(connection)
        .await
        .unwrap()
}

/// Signs the account in, gives it an authenticator app and a history of one entry, and takes
/// back its reset links. Returns the entry.
async fn furnish(h: &Harness, id: i64) -> i64 {
    let db = &h.state.db;
    truckbed_auth::create_session(db, id, "TV", "tv", Duration::from_secs(60))
        .await
        .unwrap();
    accounts::begin_totp(db, id, b"secret").await.unwrap();
    sqlx::query("DELETE FROM email_tokens")
        .execute(db.pool())
        .await
        .unwrap();
    sqlx::query_scalar(
        "INSERT INTO watch_history (user_id, kind, title, started_at, ended_at, play_method)
         VALUES (?, 'movie', 'Film', 1, 2, 'direct') RETURNING id",
    )
    .bind(id)
    .fetch_one(db.pool())
    .await
    .unwrap()
}

/// An account that is given more than the caller has while the caller's request about it runs:
/// what the request hadn't done by then is refused.
#[tokio::test]
async fn an_account_raised_during_a_request_is_out_of_its_reach() {
    let h = harness().await;
    let admin = h.admin().await;
    let helpers = json!({"name": "Helpers", "permissions": ["manage_users"]});
    let helpers = role(&h, &admin, helpers).await;
    let raised = json!({"name": "Raised", "settingsAreas": ["email"]});
    let raised = role(&h, &admin, raised).await;
    let (_, helper) = user(&h, &admin, "helper", json!({"roleId": helpers})).await;
    let extra = json!({"email": "sam@example.com"});
    let (sam, _) = user(&h, &admin, "sam", extra).await;
    let plain: i64 = sqlx::query_scalar("SELECT role_id FROM users WHERE id = ?")
        .bind(sam)
        .fetch_one(h.state.db.pool())
        .await
        .unwrap();

    let mut failures = String::new();
    for (method, part, table) in ACTS {
        for turns in 0.. {
            let entry = furnish(&h, sam).await;
            h.take_mail();
            let before = rows(&mut h.state.db.pool().acquire().await.unwrap(), table, sam).await;
            let part = part.replace("{entry}", &entry.to_string());
            let uri = format!("/api/v1/users/{sam}/{part}");
            let request = h.send(method.clone(), &uri, Some(&helper), None, &[]);
            let mut done = None;
            let meanwhile = async |connection: &mut SqliteConnection| {
                done = Some(rows(connection, table, sam).await != before);
                set_role(connection, sam, raised).await;
            };
            let (r, reached) = after_turns(&h, turns, request, meanwhile).await;
            let mut connection = h.state.db.pool().acquire().await.unwrap();
            let after = rows(&mut connection, table, sam).await;
            set_role(&mut connection, sam, plain).await;
            drop(connection);
            let mailed = !h.take_mail().is_empty();
            let right = if done == Some(false) {
                r.status == StatusCode::FORBIDDEN && after == before && !mailed
            } else {
                r.status.is_success() && after != before
            };
            if !right {
                writeln!(
                    failures,
                    "{method} {uri}, raised after {turns} turns, done by then: {done:?}: {}, \
                     {before} rows and then {after}, mailed: {mailed}",
                    r.status
                )
                .unwrap();
            }
            if !reached {
                break;
            }
        }
    }
    assert!(failures.is_empty(), "\n{failures}");
}

async fn set_role(connection: &mut SqliteConnection, id: i64, role: i64) {
    sqlx::query("UPDATE users SET role_id = ? WHERE id = ?")
        .bind(role)
        .bind(id)
        .execute(connection)
        .await
        .unwrap();
}
