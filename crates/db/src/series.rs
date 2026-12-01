//! Per-series playback choices and ordered episodes.

use crate::{Db, Result, now_ms};

/// Ordered playable episodes; keep the current episode even if its file has gone missing so
/// the player can still advance past it. A series starts at its first unwatched episode.
pub async fn next_episode(
    db: &Db,
    series_id: i64,
    user_id: i64,
    after: Option<i64>,
) -> Result<Option<i64>> {
    let rows: Vec<(i64, bool, bool)> = sqlx::query_as(
        "SELECT e.id, COALESCE(u.played, 0), EXISTS(SELECT 1 FROM media_files f WHERE f.item_id = e.id AND f.missing_since IS NULL)
         FROM items e JOIN items s ON e.parent_id = s.id
         LEFT JOIN user_item_data u ON u.item_id = e.id AND u.user_id = ?
         WHERE s.parent_id = ? AND s.kind = 'season' AND e.kind = 'episode' AND e.missing_since IS NULL
         ORDER BY s.index_number IS NULL, s.index_number, s.sort_title COLLATE NOCASE, s.id,
                  e.index_number IS NULL, e.index_number, e.sort_title COLLATE NOCASE, e.id",
    )
    .bind(user_id)
    .bind(series_id)
    .fetch_all(db.pool())
    .await?;
    if let Some(current) = after {
        let Some(index) = rows.iter().position(|r| r.0 == current) else {
            return Ok(None);
        };
        Ok(rows.iter().skip(index + 1).find(|r| r.2).map(|r| r.0))
    } else {
        Ok(rows.iter().find(|r| !r.1 && r.2).map(|r| r.0))
    }
}

pub async fn track_preferences(db: &Db, user_id: i64, series_id: i64) -> Result<Option<String>> {
    Ok(sqlx::query_scalar(
        "SELECT data FROM user_series_tracks WHERE user_id = ? AND series_id = ?",
    )
    .bind(user_id)
    .bind(series_id)
    .fetch_optional(db.pool())
    .await?)
}

pub async fn set_track_preferences(
    db: &Db,
    user_id: i64,
    series_id: i64,
    data: &str,
) -> Result<()> {
    sqlx::query("INSERT INTO user_series_tracks (user_id, series_id, data, updated_at) VALUES (?, ?, ?, ?)
                 ON CONFLICT (user_id, series_id) DO UPDATE SET data = excluded.data, updated_at = excluded.updated_at")
        .bind(user_id).bind(series_id).bind(data).bind(now_ms()).execute(db.pool()).await?;
    Ok(())
}
