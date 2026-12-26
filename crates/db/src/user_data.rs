//! `user_item_data`: per-user watch state.

use std::collections::HashSet;

use sqlx::{QueryBuilder, Sqlite, SqliteConnection};

use crate::items::{json_ids, push_library_filter};
use crate::{Db, DbError, Result, now_ms};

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
    let mut connection = db.pool().acquire().await?;
    set_played_on(&mut connection, user_id, &[item_id], played).await
}

/// [`set_played`] for each of `item_ids` that is in one of `libraries` (`None`: any) and not
/// missing from disk, in one transaction: they are all marked or none is. Returns the ids of
/// those; the other ids are left alone.
pub async fn set_played_all(
    db: &Db,
    user_id: i64,
    libraries: Option<&[i64]>,
    item_ids: &[i64],
    played: bool,
) -> Result<HashSet<i64>> {
    let mut tx = db.pool().begin_with("BEGIN IMMEDIATE").await?;
    let mut qb = QueryBuilder::<Sqlite>::new(
        "SELECT i.id FROM items i
         WHERE i.missing_since IS NULL AND i.id IN (SELECT value FROM json_each(",
    );
    qb.push_bind(json_ids(item_ids)?).push("))");
    push_library_filter(&mut qb, libraries);
    let seen: Vec<i64> = qb.build_query_scalar().fetch_all(&mut *tx).await?;
    set_played_on(&mut tx, user_id, &seen, played).await?;
    tx.commit().await?;
    Ok(seen.into_iter().collect())
}

/// Marks the movies and episodes among `item_ids`, and every episode on disk below the
/// others, in one statement.
async fn set_played_on(
    connection: &mut SqliteConnection,
    user_id: i64,
    item_ids: &[i64],
    played: bool,
) -> Result<()> {
    // `WHERE true` keeps SQLite from reading `ON CONFLICT` as a join's condition.
    sqlx::query(
        "WITH wanted AS (SELECT value AS id FROM json_each(?1))
         INSERT INTO user_item_data (user_id, item_id, position_ms, played, play_count, last_played_at, updated_at)
         SELECT ?2, id, 0, ?3, ?3, CASE WHEN ?3 THEN ?4 END, ?4 FROM (
             SELECT id FROM items
                 WHERE id IN (SELECT id FROM wanted) AND kind IN ('movie', 'episode')
             UNION SELECT id FROM items
                 WHERE parent_id IN (SELECT id FROM wanted)
                   AND kind = 'episode' AND missing_since IS NULL
             UNION SELECT e.id FROM items s JOIN items e ON e.parent_id = s.id
                 WHERE s.parent_id IN (SELECT id FROM wanted)
                   AND e.kind = 'episode' AND e.missing_since IS NULL
         ) WHERE true
         ON CONFLICT (user_id, item_id) DO UPDATE SET
            position_ms = 0,
            played = excluded.played,
            play_count = play_count + CASE WHEN excluded.played AND NOT played THEN 1 ELSE 0 END,
            last_played_at = COALESCE(excluded.last_played_at, last_played_at),
            updated_at = excluded.updated_at",
    )
    .bind(json_ids(item_ids)?)
    .bind(user_id)
    .bind(played)
    .bind(now_ms())
    .execute(connection)
    .await?;
    Ok(())
}

// ---- preferences --------------------------------------------------------------------------

/// The user's stored preferences document (JSON), if any.
pub async fn preferences(db: &Db, user_id: i64) -> Result<Option<String>> {
    preferences_on(&mut *db.pool().acquire().await?, user_id).await
}

/// Stores a whole document in place of the one there is. What a person changes goes through
/// [`change_preferences`].
pub async fn set_preferences(db: &Db, user_id: i64, data: &str) -> Result<()> {
    set_preferences_on(&mut *db.pool().acquire().await?, user_id, data).await
}

/// Reads the user's stored preferences document and saves what `change` makes of it, in one
/// transaction: of two changes made at the same moment, the second starts from what the first
/// saved. `change` answers with the document to save (`None`: leave what is stored) and with
/// what the caller gets back. An error saves nothing.
pub async fn change_preferences<T, E: From<DbError>>(
    db: &Db,
    user_id: i64,
    change: impl FnOnce(Option<&str>) -> Result<(Option<String>, T), E>,
) -> Result<T, E> {
    let begun = db.pool().begin_with("BEGIN IMMEDIATE").await;
    let mut tx = begun.map_err(DbError::from)?;
    let stored = preferences_on(&mut tx, user_id).await?;
    let (data, answer) = change(stored.as_deref())?;
    if let Some(data) = data {
        set_preferences_on(&mut tx, user_id, &data).await?;
        tx.commit().await.map_err(DbError::from)?;
    }
    Ok(answer)
}

async fn preferences_on(connection: &mut SqliteConnection, user_id: i64) -> Result<Option<String>> {
    Ok(
        sqlx::query_scalar("SELECT data FROM user_preferences WHERE user_id = ?")
            .bind(user_id)
            .fetch_optional(connection)
            .await?,
    )
}

async fn set_preferences_on(
    connection: &mut SqliteConnection,
    user_id: i64,
    data: &str,
) -> Result<()> {
    sqlx::query(
        "INSERT INTO user_preferences (user_id, data, updated_at) VALUES (?, ?, ?)
         ON CONFLICT (user_id) DO UPDATE SET data = excluded.data, updated_at = excluded.updated_at",
    )
    .bind(user_id)
    .bind(data)
    .bind(now_ms())
    .execute(connection)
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

    /// A series and a season stand for their episodes on disk; an id the account can't see
    /// marks nothing, not even what is below it.
    #[tokio::test]
    async fn many_are_marked_where_the_account_sees_them() {
        let db = test_support::db().await;
        let user = test_support::user(&db, "u", BuiltinRole::Default).await;
        let films = test_support::library(&db, LibraryKind::Movies).await;
        let shows = test_support::library(&db, LibraryKind::Shows).await;
        let add = async |lib: i64, parent_id: Option<i64>, kind: ItemKind, name: &str| {
            let item = ScannedItem {
                parent_id,
                ..test_support::scanned(lib, kind, name, name)
            };
            upsert_scanned(&db, &item).await.unwrap().0
        };
        let film = add(films, None, ItemKind::Movie, "film").await;
        let show = add(shows, None, ItemKind::Series, "show").await;
        let season = add(shows, Some(show), ItemKind::Season, "season").await;
        let one = add(shows, Some(season), ItemKind::Episode, "one").await;
        let two = add(shows, Some(season), ItemKind::Episode, "two").await;
        let lost = add(shows, Some(season), ItemKind::Episode, "lost").await;
        sqlx::query("UPDATE items SET missing_since = 1 WHERE id = ?")
            .bind(lost)
            .execute(db.pool())
            .await
            .unwrap();
        let played = async || {
            let mut all = Vec::new();
            for id in [film, show, season, one, two, lost] {
                if get(&db, user, id).await.unwrap().played {
                    all.push(id);
                }
            }
            all
        };
        let mark = async |libraries: Option<&[i64]>, ids: &[i64], played: bool| {
            let marked = set_played_all(&db, user, libraries, ids, played).await;
            let mut marked: Vec<i64> = marked.unwrap().into_iter().collect();
            marked.sort_unstable();
            marked
        };
        let all = [film, show, season, one, lost, 999];

        assert!(mark(Some(&[]), &all, true).await.is_empty());
        assert!(mark(None, &[], true).await.is_empty());
        assert_eq!(played().await, [0; 0]);
        assert_eq!(mark(Some(&[films]), &all, true).await, [film]);
        assert_eq!(played().await, [film]);
        assert_eq!(mark(None, &all, true).await, [film, show, season, one]);
        assert_eq!(played().await, [film, one, two]);
        for id in [film, one, two] {
            let count = get(&db, user, id).await.unwrap().play_count;
            assert_eq!(count, 1, "named in several ways, or marked already: {id}");
        }
        assert_eq!(mark(Some(&[shows]), &[season], false).await, [season]);
        assert_eq!(played().await, [film]);
        let kept = get(&db, user, one).await.unwrap();
        assert!(kept.play_count == 1 && kept.last_played_at.is_some());
    }

    #[tokio::test]
    async fn a_change_starts_from_what_is_stored_and_an_error_saves_nothing() {
        let db = test_support::db().await;
        let user = test_support::user(&db, "u", BuiltinRole::Default).await;
        let other = test_support::user(&db, "o", BuiltinRole::Default).await;
        // Answers with the document the change started from.
        let change = async |saves: Result<Option<&str>>| {
            change_preferences(&db, user, |stored| {
                Ok::<_, DbError>((saves?.map(str::to_owned), stored.map(str::to_owned)))
            })
            .await
        };
        let stored = async || preferences(&db, user).await.unwrap();

        assert_eq!(change(Ok(None)).await.unwrap(), None);
        assert_eq!(stored().await, None, "there was nothing to save");
        assert_eq!(change(Ok(Some("a"))).await.unwrap(), None);
        assert_eq!(change(Ok(Some("b"))).await.unwrap().as_deref(), Some("a"));
        assert_eq!(change(Ok(None)).await.unwrap().as_deref(), Some("b"));
        let refused = change(Err(DbError::Corrupt("no".into()))).await;
        assert!(matches!(refused, Err(DbError::Corrupt(_))), "{refused:?}");
        assert_eq!(stored().await.as_deref(), Some("b"));
        assert_eq!(preferences(&db, other).await.unwrap(), None);
    }
}
