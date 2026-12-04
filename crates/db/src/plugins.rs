//! `plugins`, `plugin_storage`: installed plugins, what admins allowed them, their storage.

use sqlx::{AssertSqlSafe, FromRow};

use crate::{Db, Result, now_ms};

#[derive(Debug, Clone, PartialEq, FromRow)]
pub struct PluginRow {
    pub id: String,
    pub version: String,
    /// The manifest as JSON.
    pub manifest: String,
    pub enabled: bool,
    /// Approved capabilities as JSON.
    pub granted: String,
    pub last_error: Option<String>,
    pub installed_at: i64,
    pub updated_at: i64,
}

const COLUMNS: &str =
    "id, version, manifest, enabled, granted, last_error, installed_at, updated_at";

pub async fn list(db: &Db) -> Result<Vec<PluginRow>> {
    Ok(sqlx::query_as(AssertSqlSafe(format!(
        "SELECT {COLUMNS} FROM plugins ORDER BY id"
    )))
    .fetch_all(db.pool())
    .await?)
}

pub async fn get(db: &Db, id: &str) -> Result<Option<PluginRow>> {
    Ok(sqlx::query_as(AssertSqlSafe(format!(
        "SELECT {COLUMNS} FROM plugins WHERE id = ?"
    )))
    .bind(id)
    .fetch_optional(db.pool())
    .await?)
}

/// Records the file found for `id` (a new plugin starts disabled with nothing approved).
pub async fn upsert(db: &Db, id: &str, version: &str, manifest: &str) -> Result<PluginRow> {
    let now = now_ms();
    Ok(sqlx::query_as(AssertSqlSafe(format!(
        "INSERT INTO plugins (id, version, manifest, installed_at, updated_at)
         VALUES (?, ?, ?, ?, ?)
         ON CONFLICT (id) DO UPDATE SET
             updated_at = CASE WHEN version != excluded.version OR manifest != excluded.manifest
                               THEN excluded.updated_at ELSE updated_at END,
             version = excluded.version, manifest = excluded.manifest
         RETURNING {COLUMNS}"
    )))
    .bind(id)
    .bind(version)
    .bind(manifest)
    .bind(now)
    .bind(now)
    .fetch_one(db.pool())
    .await?)
}

/// Enables a plugin with the capabilities an admin approved, or disables it (keeping them).
pub async fn set_enabled(db: &Db, id: &str, enabled: bool, granted: Option<&str>) -> Result<bool> {
    let done = sqlx::query(
        "UPDATE plugins SET enabled = ?, granted = COALESCE(?, granted), last_error = NULL
         WHERE id = ?",
    )
    .bind(enabled)
    .bind(granted)
    .bind(id)
    .execute(db.pool())
    .await?;
    Ok(done.rows_affected() > 0)
}

pub async fn set_error(db: &Db, id: &str, error: Option<&str>) -> Result<()> {
    sqlx::query("UPDATE plugins SET last_error = ? WHERE id = ?")
        .bind(error)
        .bind(id)
        .execute(db.pool())
        .await?;
    Ok(())
}

/// Forgets a plugin and its storage.
pub async fn delete(db: &Db, id: &str) -> Result<bool> {
    let done = sqlx::query("DELETE FROM plugins WHERE id = ?")
        .bind(id)
        .execute(db.pool())
        .await?;
    Ok(done.rows_affected() > 0)
}

pub async fn storage_get(db: &Db, plugin_id: &str, key: &str) -> Result<Option<Vec<u8>>> {
    Ok(
        sqlx::query_scalar("SELECT value FROM plugin_storage WHERE plugin_id = ? AND key = ?")
            .bind(plugin_id)
            .bind(key)
            .fetch_optional(db.pool())
            .await?,
    )
}

/// Stores a value unless that would take the plugin past `max_keys` keys. Returns whether it
/// was stored.
pub async fn storage_set(
    db: &Db,
    plugin_id: &str,
    key: &str,
    value: &[u8],
    max_keys: i64,
) -> Result<bool> {
    let done = sqlx::query(
        "INSERT INTO plugin_storage (plugin_id, key, value)
         SELECT ?1, ?2, ?3
         WHERE EXISTS (SELECT 1 FROM plugin_storage WHERE plugin_id = ?1 AND key = ?2)
            OR (SELECT COUNT(*) FROM plugin_storage WHERE plugin_id = ?1) < ?4
         ON CONFLICT (plugin_id, key) DO UPDATE SET value = excluded.value",
    )
    .bind(plugin_id)
    .bind(key)
    .bind(value)
    .bind(max_keys)
    .execute(db.pool())
    .await?;
    Ok(done.rows_affected() > 0)
}

pub async fn storage_delete(db: &Db, plugin_id: &str, key: &str) -> Result<()> {
    sqlx::query("DELETE FROM plugin_storage WHERE plugin_id = ? AND key = ?")
        .bind(plugin_id)
        .bind(key)
        .execute(db.pool())
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn plugins_are_recorded_enabled_and_forgotten() {
        let db = Db::in_memory().await.unwrap();
        let row = upsert(&db, "probe", "1.0.0", "{}").await.unwrap();
        assert!(!row.enabled);
        assert_eq!(row.granted, "{}");

        assert!(
            set_enabled(&db, "probe", true, Some(r#"{"storage":true}"#))
                .await
                .unwrap()
        );
        set_error(&db, "probe", Some("boom")).await.unwrap();
        // A new version keeps what was approved; enabling again clears the error.
        let row = upsert(&db, "probe", "1.1.0", "{}").await.unwrap();
        assert_eq!((row.version.as_str(), row.enabled), ("1.1.0", true));
        assert_eq!(row.granted, r#"{"storage":true}"#);
        assert_eq!(row.last_error.as_deref(), Some("boom"));
        set_enabled(&db, "probe", false, None).await.unwrap();
        let row = get(&db, "probe").await.unwrap().unwrap();
        assert!(!row.enabled && row.last_error.is_none());
        assert_eq!(row.granted, r#"{"storage":true}"#);

        assert!(storage_set(&db, "probe", "k", b"v", 10).await.unwrap());
        assert!(delete(&db, "probe").await.unwrap());
        assert!(get(&db, "probe").await.unwrap().is_none());
        upsert(&db, "probe", "1.1.0", "{}").await.unwrap();
        assert_eq!(storage_get(&db, "probe", "k").await.unwrap(), None);
        assert!(!set_enabled(&db, "nope", true, None).await.unwrap());
    }

    #[tokio::test]
    async fn storage_is_per_plugin_and_capped() {
        let db = Db::in_memory().await.unwrap();
        upsert(&db, "a", "1", "{}").await.unwrap();
        upsert(&db, "b", "1", "{}").await.unwrap();
        assert!(storage_set(&db, "a", "k1", b"1", 2).await.unwrap());
        assert!(storage_set(&db, "a", "k2", b"2", 2).await.unwrap());
        assert!(!storage_set(&db, "a", "k3", b"3", 2).await.unwrap());
        // Overwriting an existing key is fine at the cap.
        assert!(storage_set(&db, "a", "k1", b"one", 2).await.unwrap());
        assert!(storage_set(&db, "b", "k1", b"b", 2).await.unwrap());
        assert_eq!(
            storage_get(&db, "a", "k1").await.unwrap().as_deref(),
            Some(&b"one"[..])
        );
        assert_eq!(
            storage_get(&db, "b", "k1").await.unwrap().as_deref(),
            Some(&b"b"[..])
        );
        storage_delete(&db, "a", "k1").await.unwrap();
        assert_eq!(storage_get(&db, "a", "k1").await.unwrap(), None);
        assert!(storage_set(&db, "a", "k3", b"3", 2).await.unwrap());
    }
}
