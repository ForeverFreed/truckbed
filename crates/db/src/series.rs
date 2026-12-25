//! Per-series playback choices and ordered episodes.

use sqlx::AssertSqlSafe;

use crate::{Db, Result, now_ms};

/// `ORDER BY` for the episodes `e` of a series with their seasons `s`: season by season, with
/// the specials (season 0) after the others.
pub(crate) const EPISODE_ORDER: &str = "s.index_number IS 0, s.index_number IS NULL,
    s.index_number, s.sort_title COLLATE NOCASE, s.id,
    e.index_number IS NULL, e.index_number, e.sort_title COLLATE NOCASE, e.id";

/// The episode after `after`, or else the first unwatched one, in the order seasons and
/// episodes are watched. The specials come last, and a show's last episode isn't followed by
/// them. Only an episode with a file on disk is answered.
pub async fn next_episode(
    db: &Db,
    series_id: i64,
    user_id: i64,
    after: Option<i64>,
) -> Result<Option<i64>> {
    #[derive(sqlx::FromRow)]
    struct Row {
        id: i64,
        played: bool,
        on_disk: bool,
        special: bool,
    }
    let rows: Vec<Row> = sqlx::query_as(AssertSqlSafe(format!(
        "SELECT e.id, COALESCE(u.played, 0) AS played,
                EXISTS(SELECT 1 FROM media_files f WHERE f.item_id = e.id AND f.missing_since IS NULL) AS on_disk,
                s.index_number IS 0 AS special
         FROM items e JOIN items s ON e.parent_id = s.id
         LEFT JOIN user_item_data u ON u.item_id = e.id AND u.user_id = ?
         WHERE s.parent_id = ? AND s.kind = 'season' AND e.kind = 'episode' AND e.missing_since IS NULL
         ORDER BY {EPISODE_ORDER}"
    )))
    .bind(user_id)
    .bind(series_id)
    .fetch_all(db.pool())
    .await?;
    if let Some(current) = after {
        let Some(index) = rows.iter().position(|r| r.id == current) else {
            return Ok(None);
        };
        Ok(rows[index + 1..]
            .iter()
            .find(|r| r.on_disk && r.special == rows[index].special)
            .map(|r| r.id))
    } else {
        Ok(rows.iter().find(|r| !r.played && r.on_disk).map(|r| r.id))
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

#[cfg(test)]
mod tests {
    use truckbed_core::model::{BuiltinRole, ItemKind, LibraryKind};

    use super::*;
    use crate::items::{ScannedItem, upsert_scanned};
    use crate::media::upsert_file;
    use crate::{playlists, test_support, user_data};

    /// A show with two specials and two seasons of two episodes: Play starts with the first
    /// season and offers the specials last, a playlist queues them last, and the end of the
    /// show doesn't run on into them.
    #[tokio::test]
    async fn specials_come_after_the_seasons() {
        let db = test_support::db().await;
        let user = test_support::user(&db, "ada", BuiltinRole::Default).await;
        let library = test_support::library(&db, LibraryKind::Shows).await;
        let item = async |parent, kind, identity: &str, index| {
            let item = ScannedItem {
                library_id: library,
                parent_id: parent,
                kind,
                identity,
                title: identity,
                year: None,
                index_number: index,
                index_number_end: None,
                path: None,
            };
            upsert_scanned(&db, &item).await.unwrap().0
        };
        let series = item(None, ItemKind::Series, "show", None).await;
        let mut episodes = Vec::new();
        for season in [0, 1, 2] {
            let name = format!("s{season}");
            let parent = item(Some(series), ItemKind::Season, &name, Some(season)).await;
            for n in [1, 2] {
                let name = format!("s{season}e{n}");
                let id = item(Some(parent), ItemKind::Episode, &name, Some(n)).await;
                upsert_file(&db, id, &format!("/{name}.mkv"), 1, 1)
                    .await
                    .unwrap();
                episodes.push(id);
            }
        }
        let [x1, x2, a1, a2, b1, b2] = episodes[..] else {
            panic!("{episodes:?}");
        };
        let next = async |after| next_episode(&db, series, user, after).await.unwrap();

        assert_eq!(next(Some(a2)).await, Some(b1), "crosses seasons");
        assert_eq!(next(Some(b2)).await, None, "the show is over");
        assert_eq!(next(Some(x1)).await, Some(x2), "among the specials");
        assert_eq!(next(Some(x2)).await, None);
        for id in [a1, a2, b1, b2, x1, x2] {
            assert_eq!(next(None).await, Some(id));
            user_data::set_played(&db, user, id, true).await.unwrap();
        }
        assert_eq!(next(None).await, None);

        let playlist = playlists::create(&db, user, "All").await.unwrap();
        playlists::add(&db, user, playlist, &[series], None)
            .await
            .unwrap();
        let queued: Vec<i64> = playlists::entries(&db, playlist, user, None)
            .await
            .unwrap()
            .iter()
            .map(|e| e.summary.id)
            .collect();
        assert_eq!(queued, [a1, a2, b1, b2, x1, x2]);
    }
}
