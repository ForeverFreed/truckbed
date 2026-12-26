//! `sessions`: one row per logged-in device. Only the SHA-256 of a token is stored.

use sqlx::{AssertSqlSafe, FromRow};
use truckbed_core::model::Permissions;

use crate::{Db, Result, now_ms, users};

#[derive(Debug, Clone, PartialEq, FromRow)]
pub struct Session {
    pub id: i64,
    pub user_id: i64,
    pub device_name: String,
    pub client: String,
    pub created_at: i64,
    pub last_seen_at: i64,
    pub expires_at: i64,
}

pub struct NewSession<'a> {
    pub user_id: i64,
    pub token_hash: &'a [u8],
    pub device_name: &'a str,
    pub client: &'a str,
    pub expires_at: i64,
}

const COLUMNS: &str = "id, user_id, device_name, client, created_at, last_seen_at, expires_at";

/// Creates a session. Signing in counts as activity, so the account's `last_active_at` is
/// written in the same transaction.
pub async fn create(db: &Db, new: &NewSession<'_>) -> Result<i64> {
    let now = now_ms();
    let mut tx = db.pool().begin_with("BEGIN IMMEDIATE").await?;
    let id = sqlx::query_scalar(
        "INSERT INTO sessions (user_id, token_hash, device_name, client, created_at, last_seen_at, expires_at)
         VALUES (?, ?, ?, ?, ?, ?, ?) RETURNING id",
    )
    .bind(new.user_id)
    .bind(new.token_hash)
    .bind(new.device_name)
    .bind(new.client)
    .bind(now)
    .bind(now)
    .bind(new.expires_at)
    .fetch_one(&mut *tx)
    .await?;
    mark_active(&mut tx, new.user_id, now).await?;
    tx.commit().await?;
    Ok(id)
}

/// Sets the account's `last_active_at`, never moving it back.
async fn mark_active(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    user_id: i64,
    at: i64,
) -> Result<()> {
    sqlx::query(
        "UPDATE users SET last_active_at = MAX(COALESCE(last_active_at, 0), ?) WHERE id = ?",
    )
    .bind(at)
    .bind(user_id)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// The unexpired session for a token hash.
pub async fn find_valid(db: &Db, token_hash: &[u8]) -> Result<Option<Session>> {
    Ok(sqlx::query_as(AssertSqlSafe(format!(
        "SELECT {COLUMNS} FROM sessions WHERE token_hash = ? AND expires_at > ?"
    )))
    .bind(token_hash)
    .bind(now_ms())
    .fetch_optional(db.pool())
    .await?)
}

/// Whether session `id` still exists and hasn't expired.
pub async fn is_valid(db: &Db, id: i64) -> Result<bool> {
    let found: Option<i64> =
        sqlx::query_scalar("SELECT id FROM sessions WHERE id = ? AND expires_at > ?")
            .bind(id)
            .bind(now_ms())
            .fetch_optional(db.pool())
            .await?;
    Ok(found.is_some())
}

/// Records activity and slides the expiry forward, on the session and on its account
/// (`users.last_active_at`), in one transaction: the caller decides how often (at most once
/// a minute per session), and the account costs no write of its own.
pub async fn touch(db: &Db, id: i64, expires_at: i64) -> Result<()> {
    let now = now_ms();
    let mut tx = db.pool().begin_with("BEGIN IMMEDIATE").await?;
    let user_id: Option<i64> = sqlx::query_scalar(
        "UPDATE sessions SET last_seen_at = ?, expires_at = MAX(expires_at, ?) WHERE id = ?
         RETURNING user_id",
    )
    .bind(now)
    .bind(expires_at)
    .bind(id)
    .fetch_optional(&mut *tx)
    .await?;
    if let Some(user_id) = user_id {
        mark_active(&mut tx, user_id, now).await?;
    }
    tx.commit().await?;
    Ok(())
}

/// A user's unexpired sessions (signed-in devices), most recently used first.
pub async fn list_for_user(db: &Db, user_id: i64) -> Result<Vec<Session>> {
    Ok(sqlx::query_as(AssertSqlSafe(format!(
        "SELECT {COLUMNS} FROM sessions WHERE user_id = ? AND expires_at > ?
         ORDER BY last_seen_at DESC, id DESC"
    )))
    .bind(user_id)
    .bind(now_ms())
    .fetch_all(db.pool())
    .await?)
}

/// Deletes one of a user's sessions. `false` if it isn't theirs (or doesn't exist).
pub async fn delete_own(db: &Db, user_id: i64, id: i64) -> Result<bool> {
    let result = sqlx::query("DELETE FROM sessions WHERE id = ? AND user_id = ?")
        .bind(id)
        .bind(user_id)
        .execute(db.pool())
        .await?;
    Ok(result.rows_affected() > 0)
}

pub async fn delete(db: &Db, id: i64) -> Result<()> {
    sqlx::query("DELETE FROM sessions WHERE id = ?")
        .bind(id)
        .execute(db.pool())
        .await?;
    Ok(())
}

/// Logs a user out everywhere, optionally keeping one session (e.g. the current one).
pub async fn delete_for_user(db: &Db, user_id: i64, keep: Option<i64>) -> Result<u64> {
    delete_all(&mut *db.pool().acquire().await?, user_id, keep).await
}

/// [`delete_for_user`] for someone whose role holds `cap`; `false` when there is no such
/// account. Refused when its role has a permission or a settings area beyond `cap`.
pub async fn delete_for_user_as(
    db: &Db,
    user_id: i64,
    keep: Option<i64>,
    cap: Permissions,
) -> Result<bool> {
    let mut tx = db.pool().begin_with("BEGIN IMMEDIATE").await?;
    if !users::in_reach(&mut tx, user_id, cap).await? {
        return Ok(false);
    }
    delete_all(&mut tx, user_id, keep).await?;
    tx.commit().await?;
    Ok(true)
}

async fn delete_all(
    conn: &mut sqlx::SqliteConnection,
    user_id: i64,
    keep: Option<i64>,
) -> Result<u64> {
    let result = sqlx::query("DELETE FROM sessions WHERE user_id = ? AND id IS NOT ?")
        .bind(user_id)
        .bind(keep)
        .execute(conn)
        .await?;
    Ok(result.rows_affected())
}

pub async fn delete_expired(db: &Db) -> Result<u64> {
    let result = sqlx::query("DELETE FROM sessions WHERE expires_at <= ?")
        .bind(now_ms())
        .execute(db.pool())
        .await?;
    Ok(result.rows_affected())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support;
    use truckbed_core::model::BuiltinRole;

    #[tokio::test]
    async fn lifecycle() {
        let db = test_support::db().await;
        let user = test_support::user(&db, "bob", BuiltinRole::Default).await;
        let far = now_ms() + 60_000;
        let id = create(
            &db,
            &NewSession {
                user_id: user,
                token_hash: b"hash-a",
                device_name: "Firefox",
                client: "web",
                expires_at: far,
            },
        )
        .await
        .unwrap();
        create(
            &db,
            &NewSession {
                user_id: user,
                token_hash: b"hash-expired",
                device_name: "Old",
                client: "web",
                expires_at: now_ms() - 1,
            },
        )
        .await
        .unwrap();

        assert_eq!(find_valid(&db, b"hash-a").await.unwrap().unwrap().id, id);
        let listed = list_for_user(&db, user).await.unwrap();
        assert_eq!(
            listed.iter().map(|s| s.id).collect::<Vec<_>>(),
            [id],
            "expired left out"
        );
        let other = test_support::user(&db, "eve", BuiltinRole::Default).await;
        assert!(!delete_own(&db, other, id).await.unwrap(), "not eve's");
        assert!(find_valid(&db, b"hash-expired").await.unwrap().is_none());
        assert!(find_valid(&db, b"nope").await.unwrap().is_none());

        assert_eq!(delete_expired(&db).await.unwrap(), 1);
        assert_eq!(delete_for_user(&db, user, Some(id)).await.unwrap(), 0);
        assert_eq!(delete_for_user(&db, user, None).await.unwrap(), 1);
        assert!(find_valid(&db, b"hash-a").await.unwrap().is_none());
    }

    /// Signing in and the once-a-minute touch both mark the account active, and signing its
    /// devices out keeps that.
    #[tokio::test]
    async fn activity_is_kept_on_the_account() {
        let db = test_support::db().await;
        let user = test_support::user(&db, "bob", BuiltinRole::Default).await;
        let last_active = async || {
            crate::users::get(&db, user)
                .await
                .unwrap()
                .unwrap()
                .last_active_at
        };
        assert_eq!(last_active().await, None, "never used");
        let id = create(
            &db,
            &NewSession {
                user_id: user,
                token_hash: b"hash-a",
                device_name: "Firefox",
                client: "web",
                expires_at: now_ms() + 60_000,
            },
        )
        .await
        .unwrap();
        let signed_in = last_active().await.expect("signing in counts");
        sqlx::query("UPDATE users SET last_active_at = 5 WHERE id = ?")
            .bind(user)
            .execute(db.pool())
            .await
            .unwrap();
        touch(&db, id, now_ms() + 60_000).await.unwrap();
        let touched = last_active().await.expect("a touch counts");
        assert!(touched >= signed_in, "{touched} < {signed_in}");
        assert_eq!(delete_for_user(&db, user, None).await.unwrap(), 1);
        assert_eq!(last_active().await, Some(touched), "kept after signing out");
        // A touch for a session that is gone changes nothing.
        touch(&db, id, now_ms() + 60_000).await.unwrap();
        assert_eq!(last_active().await, Some(touched));
    }
}
