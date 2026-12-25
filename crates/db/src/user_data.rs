//! `user_item_data`: per-user watch state.

use crate::{Db, Result, now_ms};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct UserItemData {
    pub position_ms: i64,
    pub played: bool,
    pub play_count: i64,
    pub last_played_at: Option<i64>,
}

/// Fraction of the runtime after which an item counts as watched (credits).
pub const PLAYED_THRESHOLD: f64 = 0.9;
/// Positions this close to the start aren't worth resuming from.
pub const MIN_RESUME_MS: i64 = 120_000;

pub async fn get(db: &Db, user_id: i64, item_id: i64) -> Result<UserItemData> {
    let row: Option<(i64, bool, i64, Option<i64>)> = sqlx::query_as(
        "SELECT position_ms, played, play_count, last_played_at FROM user_item_data
         WHERE user_id = ? AND item_id = ?",
    )
    .bind(user_id)
    .bind(item_id)
    .fetch_optional(db.pool())
    .await?;
    Ok(row
        .map(
            |(position_ms, played, play_count, last_played_at)| UserItemData {
                position_ms,
                played,
                play_count,
                last_played_at,
            },
        )
        .unwrap_or_default())
}

/// Records a playback position. Past [`PLAYED_THRESHOLD`] of `duration_ms` the item is
/// marked played and the position reset; before [`MIN_RESUME_MS`] the position is dropped.
/// Returns whether the item is now played.
pub async fn set_progress(
    db: &Db,
    user_id: i64,
    item_id: i64,
    position_ms: i64,
    duration_ms: Option<i64>,
) -> Result<bool> {
    let finished = duration_ms
        .filter(|d| *d > 0)
        .is_some_and(|d| position_ms as f64 >= d as f64 * PLAYED_THRESHOLD);
    if finished {
        set_played(db, user_id, item_id, true).await?;
        return Ok(true);
    }
    let position = if position_ms < MIN_RESUME_MS {
        0
    } else {
        position_ms
    };
    let now = now_ms();
    sqlx::query(
        "INSERT INTO user_item_data (user_id, item_id, position_ms, played, play_count, last_played_at, updated_at)
         VALUES (?, ?, ?, 0, 0, ?, ?)
         ON CONFLICT (user_id, item_id) DO UPDATE SET
            position_ms = excluded.position_ms, last_played_at = excluded.last_played_at,
            played = CASE WHEN excluded.position_ms > 0 THEN 0 ELSE played END,
            updated_at = excluded.updated_at",
    )
    .bind(user_id)
    .bind(item_id)
    .bind(position)
    .bind(now)
    .bind(now)
    .execute(db.pool())
    .await?;
    Ok(false)
}

/// Marks an item (and, for a series/season, every episode below it) played or unplayed.
/// Episodes missing from disk keep the state they have.
pub async fn set_played(db: &Db, user_id: i64, item_id: i64, played: bool) -> Result<()> {
    let targets: Vec<i64> = sqlx::query_scalar(
        "SELECT id FROM items WHERE id = ? AND kind IN ('movie', 'episode')
         UNION SELECT id FROM items
               WHERE kind = 'episode' AND parent_id = ? AND missing_since IS NULL
         UNION SELECT e.id FROM items e JOIN items s ON e.parent_id = s.id
               WHERE e.kind = 'episode' AND s.parent_id = ? AND e.missing_since IS NULL",
    )
    .bind(item_id)
    .bind(item_id)
    .bind(item_id)
    .fetch_all(db.pool())
    .await?;
    let now = now_ms();
    let mut tx = db.pool().begin().await?;
    for id in targets {
        sqlx::query(
            "INSERT INTO user_item_data (user_id, item_id, position_ms, played, play_count, last_played_at, updated_at)
             VALUES (?, ?, 0, ?, ?, CASE WHEN ? THEN ? ELSE NULL END, ?)
             ON CONFLICT (user_id, item_id) DO UPDATE SET
                position_ms = 0,
                played = excluded.played,
                play_count = play_count + CASE WHEN excluded.played AND NOT played THEN 1 ELSE 0 END,
                last_played_at = COALESCE(excluded.last_played_at, last_played_at),
                updated_at = excluded.updated_at",
        )
        .bind(user_id)
        .bind(id)
        .bind(played)
        .bind(i64::from(played))
        .bind(played)
        .bind(now)
        .bind(now)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(())
}

// ---- preferences --------------------------------------------------------------------------

/// The user's stored preferences document (JSON), if any.
pub async fn preferences(db: &Db, user_id: i64) -> Result<Option<String>> {
    Ok(
        sqlx::query_scalar("SELECT data FROM user_preferences WHERE user_id = ?")
            .bind(user_id)
            .fetch_optional(db.pool())
            .await?,
    )
}

pub async fn set_preferences(db: &Db, user_id: i64, data: &str) -> Result<()> {
    sqlx::query(
        "INSERT INTO user_preferences (user_id, data, updated_at) VALUES (?, ?, ?)
         ON CONFLICT (user_id) DO UPDATE SET data = excluded.data, updated_at = excluded.updated_at",
    )
    .bind(user_id)
    .bind(data)
    .bind(crate::now_ms())
    .execute(db.pool())
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::items::{ScannedItem, upsert_scanned};
    use crate::test_support;
    use truckbed_core::model::{BuiltinRole, ItemKind, LibraryKind};

    #[tokio::test]
    async fn progress_thresholds_and_played_toggle() {
        let db = test_support::db().await;
        let user = test_support::user(&db, "u", BuiltinRole::Default).await;
        let lib = test_support::library(&db, LibraryKind::Movies).await;
        let (movie, _) = upsert_scanned(
            &db,
            &ScannedItem {
                library_id: lib,
                parent_id: None,
                kind: ItemKind::Movie,
                identity: "movie:x",
                title: "X",
                year: None,
                index_number: None,
                index_number_end: None,
                path: None,
            },
        )
        .await
        .unwrap();

        assert!(
            !set_progress(&db, user, movie, 100_000, Some(1_000_000))
                .await
                .unwrap()
        );
        assert_eq!(
            get(&db, user, movie).await.unwrap().position_ms,
            0,
            "too early to resume"
        );

        set_progress(&db, user, movie, 400_000, Some(1_000_000))
            .await
            .unwrap();
        assert_eq!(get(&db, user, movie).await.unwrap().position_ms, 400_000);

        assert!(
            set_progress(&db, user, movie, 950_000, Some(1_000_000))
                .await
                .unwrap()
        );
        let data = get(&db, user, movie).await.unwrap();
        assert!(data.played && data.position_ms == 0 && data.play_count == 1);

        set_played(&db, user, movie, true).await.unwrap();
        assert_eq!(
            get(&db, user, movie).await.unwrap().play_count,
            1,
            "no double count"
        );
        set_played(&db, user, movie, false).await.unwrap();
        assert!(!get(&db, user, movie).await.unwrap().played);
    }
}
