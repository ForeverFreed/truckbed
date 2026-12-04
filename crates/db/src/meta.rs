//! `meta`: small server-wide values that aren't settings (markers, flags).

use crate::{Db, Result};

/// Set when a setting changed that existing titles only pick up from a metadata refresh
/// (`x-rescan`); cleared when every library's metadata is refreshed.
pub const METADATA_REFRESH_SUGGESTED: &str = "metadata_refresh_suggested";

/// Set while the owner has the library index paused.
pub const LIBRARY_INDEX_PAUSED: &str = "library_index_paused";

pub async fn get(db: &Db, key: &str) -> Result<Option<String>> {
    Ok(sqlx::query_scalar("SELECT value FROM meta WHERE key = ?")
        .bind(key)
        .fetch_optional(db.pool())
        .await?)
}

pub async fn set(db: &Db, key: &str, value: &str) -> Result<()> {
    sqlx::query(
        "INSERT INTO meta (key, value) VALUES (?, ?)
         ON CONFLICT (key) DO UPDATE SET value = excluded.value",
    )
    .bind(key)
    .bind(value)
    .execute(db.pool())
    .await?;
    Ok(())
}

pub async fn delete(db: &Db, key: &str) -> Result<()> {
    sqlx::query("DELETE FROM meta WHERE key = ?")
        .bind(key)
        .execute(db.pool())
        .await?;
    Ok(())
}

/// A flag is a key that's present.
pub async fn flag(db: &Db, key: &str) -> Result<bool> {
    Ok(get(db, key).await?.is_some())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support;

    #[tokio::test]
    async fn set_overwrites_and_delete_clears() {
        let db = test_support::db().await;
        assert!(!flag(&db, "x").await.unwrap());
        set(&db, "x", "1").await.unwrap();
        set(&db, "x", "2").await.unwrap();
        assert_eq!(get(&db, "x").await.unwrap().as_deref(), Some("2"));
        assert!(flag(&db, "x").await.unwrap());
        delete(&db, "x").await.unwrap();
        assert!(!flag(&db, "x").await.unwrap());
    }
}
