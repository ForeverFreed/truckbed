//! `settings_audit`: a record of every change to the server settings.

use sqlx::FromRow;

use crate::{Db, Result, now_ms};

#[derive(Debug, Clone, PartialEq, FromRow)]
pub struct AuditEntry {
    pub id: i64,
    pub at: i64,
    pub user_id: Option<i64>,
    pub username: String,
    pub action: String,
    /// JSON array of `{section, key, from, to}`.
    pub changes: String,
}

/// Records a change. `changes` is the JSON array described on [`AuditEntry`].
pub async fn record(
    db: &Db,
    user_id: i64,
    username: &str,
    action: &str,
    changes: &str,
) -> Result<i64> {
    Ok(sqlx::query_scalar(
        "INSERT INTO settings_audit (at, user_id, username, action, changes)
         VALUES (?, ?, ?, ?, ?) RETURNING id",
    )
    .bind(now_ms())
    .bind(user_id)
    .bind(username)
    .bind(action)
    .bind(changes)
    .fetch_one(db.pool())
    .await?)
}

/// Newest first; `before` (an entry id) pages further back.
pub async fn list(db: &Db, limit: i64, before: Option<i64>) -> Result<Vec<AuditEntry>> {
    Ok(sqlx::query_as(
        "SELECT id, at, user_id, username, action, changes FROM settings_audit
         WHERE id < COALESCE(?, 9223372036854775807) ORDER BY id DESC LIMIT ?",
    )
    .bind(before)
    .bind(limit)
    .fetch_all(db.pool())
    .await?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support;
    use truckbed_core::model::Role;

    #[tokio::test]
    async fn records_and_pages_newest_first() {
        let db = test_support::db().await;
        let user = test_support::user(&db, "ann", Role::Admin).await;
        let a = record(&db, user, "ann", "save", "[1]").await.unwrap();
        let b = record(&db, user, "ann", "import", "[2]").await.unwrap();
        let all = list(&db, 10, None).await.unwrap();
        assert_eq!(all.iter().map(|e| e.id).collect::<Vec<_>>(), [b, a]);
        assert_eq!(all[0].action, "import");
        let older = list(&db, 10, Some(b)).await.unwrap();
        assert_eq!(older.len(), 1);
        assert_eq!(older[0].changes, "[1]");

        // Deleting the user keeps the entry and its name.
        test_support::user(&db, "owner", Role::Admin).await;
        crate::users::delete(&db, user).await.unwrap();
        let kept = list(&db, 10, None).await.unwrap();
        assert_eq!(kept[0].user_id, None);
        assert_eq!(kept[0].username, "ann");
    }
}
