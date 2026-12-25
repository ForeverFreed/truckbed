//! `settings_audit`: a record of every change to the server settings.

use std::str::FromStr;

use sqlx::FromRow;

use crate::{Db, Result, now_ms, parse_enum};

/// How settings were changed. Stored as its text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuditAction {
    /// Saved from the settings page or a plugin's settings.
    Save,
    /// Imported from a `truckbed.toml`.
    Import,
}

impl AuditAction {
    pub const ALL: [AuditAction; 2] = [AuditAction::Save, AuditAction::Import];

    pub fn as_str(self) -> &'static str {
        match self {
            AuditAction::Save => "save",
            AuditAction::Import => "import",
        }
    }
}

impl FromStr for AuditAction {
    type Err = String;

    fn from_str(s: &str) -> std::result::Result<Self, Self::Err> {
        Self::ALL
            .into_iter()
            .find(|a| a.as_str() == s)
            .ok_or_else(|| format!("unknown settings audit action `{s}`"))
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct AuditEntry {
    pub id: i64,
    pub at: i64,
    pub user_id: Option<i64>,
    pub username: String,
    pub action: AuditAction,
    /// JSON array of `{section, key, from, to}`.
    pub changes: String,
}

#[derive(FromRow)]
struct AuditRow {
    id: i64,
    at: i64,
    user_id: Option<i64>,
    username: String,
    action: String,
    changes: String,
}

impl TryFrom<AuditRow> for AuditEntry {
    type Error = crate::DbError;

    fn try_from(r: AuditRow) -> Result<Self> {
        Ok(AuditEntry {
            id: r.id,
            at: r.at,
            user_id: r.user_id,
            username: r.username,
            action: parse_enum(&r.action)?,
            changes: r.changes,
        })
    }
}

/// Records a change. `changes` is the JSON array described on [`AuditEntry`].
pub async fn record(
    db: &Db,
    user_id: i64,
    username: &str,
    action: AuditAction,
    changes: &str,
) -> Result<i64> {
    Ok(sqlx::query_scalar(
        "INSERT INTO settings_audit (at, user_id, username, action, changes)
         VALUES (?, ?, ?, ?, ?) RETURNING id",
    )
    .bind(now_ms())
    .bind(user_id)
    .bind(username)
    .bind(action.as_str())
    .bind(changes)
    .fetch_one(db.pool())
    .await?)
}

/// Newest first; `before` (an entry id) pages further back.
pub async fn list(db: &Db, limit: i64, before: Option<i64>) -> Result<Vec<AuditEntry>> {
    let rows: Vec<AuditRow> = sqlx::query_as(
        "SELECT id, at, user_id, username, action, changes FROM settings_audit
         WHERE id < COALESCE(?, 9223372036854775807) ORDER BY id DESC LIMIT ?",
    )
    .bind(before)
    .bind(limit)
    .fetch_all(db.pool())
    .await?;
    rows.into_iter().map(TryInto::try_into).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support;
    use truckbed_core::model::BuiltinRole;

    #[test]
    fn actions_round_trip_through_their_text() {
        for action in AuditAction::ALL {
            // Exhaustive: a new action fails to compile here until it is in `ALL`.
            match action {
                AuditAction::Save | AuditAction::Import => {}
            }
            assert_eq!(action.as_str().parse::<AuditAction>(), Ok(action));
        }
        assert!("delete".parse::<AuditAction>().is_err());
    }

    #[tokio::test]
    async fn records_and_pages_newest_first() {
        let db = test_support::db().await;
        let user = test_support::user(&db, "ann", BuiltinRole::Admin).await;
        let a = record(&db, user, "ann", AuditAction::Save, "[1]")
            .await
            .unwrap();
        let b = record(&db, user, "ann", AuditAction::Import, "[2]")
            .await
            .unwrap();
        let all = list(&db, 10, None).await.unwrap();
        assert_eq!(all.iter().map(|e| e.id).collect::<Vec<_>>(), [b, a]);
        assert_eq!(all[0].action, AuditAction::Import);
        let older = list(&db, 10, Some(b)).await.unwrap();
        assert_eq!(older.len(), 1);
        assert_eq!(older[0].changes, "[1]");

        // Deleting the user keeps the entry and its name.
        test_support::user(&db, "owner", BuiltinRole::Admin).await;
        crate::users::delete(&db, user).await.unwrap();
        let kept = list(&db, 10, None).await.unwrap();
        assert_eq!(kept[0].user_id, None);
        assert_eq!(kept[0].username, "ann");
    }
}
