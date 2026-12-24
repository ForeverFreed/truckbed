//! `playlists` and `playlist_entries`: an account's own ordered lists of movies and episodes
//! (docs/decisions.md#playlists).
//!
//! Every write that depends on what is stored (how many playlists or entries there are,
//! which titles a playlist already holds, where an entry sits) runs as one statement or
//! inside one `BEGIN IMMEDIATE` transaction, so two requests can't both pass a cap that
//! only one of them fits under.
//!
//! Reads take the caller's visible libraries: an entry in a library the account can't see,
//! or whose title is missing from disk, is left out of the answers and the counts, but stays
//! stored.

use sqlx::{FromRow, QueryBuilder, Sqlite, Transaction};
use truckbed_core::model::ItemKind;

use crate::items::{ItemSummary, push_library_filter, push_summary_select_with};
use crate::{Db, Refusal, Result, now_ms, parse_enum};

/// The most playlists one account keeps.
pub const MAX_PLAYLISTS: i64 = 500;
/// The most entries one playlist holds, hidden ones included.
pub const MAX_ENTRIES: i64 = 5000;

/// A playlist, with what the reader can see of it.
#[derive(Debug, Clone, PartialEq, FromRow)]
pub struct Playlist {
    pub id: i64,
    pub user_id: i64,
    pub name: String,
    /// Entries the reader can see.
    pub item_count: i64,
    /// Their running time added up; titles without one count as 0.
    pub runtime_ms: i64,
    pub created_at: i64,
    pub updated_at: i64,
}

/// One entry: the title as a summary, plus where an episode belongs.
#[derive(Debug, Clone, PartialEq, FromRow)]
pub struct Entry {
    #[sqlx(flatten)]
    pub summary: ItemSummary,
    /// An episode's series.
    pub series_title: Option<String>,
    /// An episode's season number.
    pub season_number: Option<i32>,
}

/// What adding titles did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Added {
    /// Movies and episodes added.
    pub added: i64,
    /// Ones the playlist already held, left where they were.
    pub already: i64,
}

/// `SELECT` of [`Playlist`] rows: the visible entries are counted through `libraries`.
fn push_playlist_select(qb: &mut QueryBuilder<Sqlite>, libraries: Option<&[i64]>) {
    qb.push(
        "SELECT p.id, p.user_id, p.name, p.created_at, p.updated_at,
            (SELECT COUNT(*) FROM playlist_entries e JOIN items i ON i.id = e.item_id
             WHERE e.playlist_id = p.id AND i.missing_since IS NULL",
    );
    push_library_filter(qb, libraries);
    qb.push(
        ") AS item_count,
            (SELECT COALESCE(SUM(COALESCE(i.runtime_ms,
                (SELECT MAX(f.duration_ms) FROM media_files f
                 WHERE f.item_id = i.id AND f.missing_since IS NULL), 0)), 0)
             FROM playlist_entries e JOIN items i ON i.id = e.item_id
             WHERE e.playlist_id = p.id AND i.missing_since IS NULL",
    );
    push_library_filter(qb, libraries);
    qb.push(") AS runtime_ms FROM playlists p");
}

/// The account's playlists, by name.
pub async fn list(db: &Db, user_id: i64, libraries: Option<&[i64]>) -> Result<Vec<Playlist>> {
    let mut qb = QueryBuilder::<Sqlite>::new("");
    push_playlist_select(&mut qb, libraries);
    qb.push(" WHERE p.user_id = ");
    qb.push_bind(user_id);
    qb.push(" ORDER BY p.name COLLATE NOCASE, p.id");
    Ok(qb.build_query_as().fetch_all(db.pool()).await?)
}

/// One of the account's playlists (`None` for someone else's).
pub async fn get(
    db: &Db,
    user_id: i64,
    id: i64,
    libraries: Option<&[i64]>,
) -> Result<Option<Playlist>> {
    let mut qb = QueryBuilder::<Sqlite>::new("");
    push_playlist_select(&mut qb, libraries);
    qb.push(" WHERE p.id = ");
    qb.push_bind(id);
    qb.push(" AND p.user_id = ");
    qb.push_bind(user_id);
    Ok(qb.build_query_as().fetch_optional(db.pool()).await?)
}

/// Makes an empty playlist. Refused with [`Refusal::TooManyPlaylists`] when the account
/// already keeps [`MAX_PLAYLISTS`]: the count and the insert are one statement.
pub async fn create(db: &Db, user_id: i64, name: &str) -> Result<i64> {
    let now = now_ms();
    let id: Option<i64> = sqlx::query_scalar(
        "INSERT INTO playlists (user_id, name, created_at, updated_at)
         SELECT ?1, ?2, ?3, ?3
         WHERE (SELECT COUNT(*) FROM playlists WHERE user_id = ?1) < ?4
         RETURNING id",
    )
    .bind(user_id)
    .bind(name)
    .bind(now)
    .bind(MAX_PLAYLISTS)
    .fetch_optional(db.pool())
    .await?;
    Ok(id.ok_or(Refusal::TooManyPlaylists)?)
}

/// `false` when there is no such playlist of the account's.
pub async fn rename(db: &Db, user_id: i64, id: i64, name: &str) -> Result<bool> {
    let done =
        sqlx::query("UPDATE playlists SET name = ?, updated_at = ? WHERE id = ? AND user_id = ?")
            .bind(name)
            .bind(now_ms())
            .bind(id)
            .bind(user_id)
            .execute(db.pool())
            .await?;
    Ok(done.rows_affected() > 0)
}

/// `false` when there is no such playlist of the account's. Its entries go with it.
pub async fn delete(db: &Db, user_id: i64, id: i64) -> Result<bool> {
    let done = sqlx::query("DELETE FROM playlists WHERE id = ? AND user_id = ?")
        .bind(id)
        .bind(user_id)
        .execute(db.pool())
        .await?;
    Ok(done.rows_affected() > 0)
}

/// The playlist's entries the reader can see, in order. The caller checks that the playlist
/// is the reader's.
pub async fn entries(
    db: &Db,
    playlist_id: i64,
    user_id: i64,
    libraries: Option<&[i64]>,
) -> Result<Vec<Entry>> {
    let mut qb = QueryBuilder::<Sqlite>::new("");
    push_summary_select_with(&mut qb, user_id, |qb| {
        qb.push(
            ", CASE WHEN i.kind = 'episode' THEN (SELECT sr.title FROM items se
                   JOIN items sr ON sr.id = se.parent_id WHERE se.id = i.parent_id) END
                 AS series_title,
               CASE WHEN i.kind = 'episode' THEN (SELECT se.index_number FROM items se
                   WHERE se.id = i.parent_id) END AS season_number",
        );
    });
    qb.push(
        " JOIN playlist_entries pe ON pe.item_id = i.id
         WHERE i.missing_since IS NULL AND pe.playlist_id = ",
    );
    qb.push_bind(playlist_id);
    push_library_filter(&mut qb, libraries);
    qb.push(" ORDER BY pe.position, pe.item_id");
    Ok(qb.build_query_as().fetch_all(db.pool()).await?)
}

/// `true` when the playlist exists and is the account's.
async fn owns(tx: &mut Transaction<'_, Sqlite>, user_id: i64, playlist_id: i64) -> Result<bool> {
    Ok(
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM playlists WHERE id = ? AND user_id = ?)")
            .bind(playlist_id)
            .bind(user_id)
            .fetch_one(&mut **tx)
            .await?,
    )
}

async fn touch(tx: &mut Transaction<'_, Sqlite>, playlist_id: i64) -> Result<()> {
    sqlx::query("UPDATE playlists SET updated_at = ? WHERE id = ?")
        .bind(now_ms())
        .bind(playlist_id)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

/// The movies and episodes an item stands for, in playing order: a movie or an episode
/// itself, a season's episodes, a series' episodes season by season (the order of
/// [`crate::series::next_episode`]). Titles whose files are gone are left out; so is an id
/// that is no item.
async fn playable(tx: &mut Transaction<'_, Sqlite>, item_id: i64) -> Result<Vec<i64>> {
    let kind: Option<String> =
        sqlx::query_scalar("SELECT kind FROM items WHERE id = ? AND missing_since IS NULL")
            .bind(item_id)
            .fetch_optional(&mut **tx)
            .await?;
    let Some(kind) = kind else {
        return Ok(Vec::new());
    };
    let sql = match parse_enum::<ItemKind>(&kind)? {
        ItemKind::Movie | ItemKind::Episode => return Ok(vec![item_id]),
        ItemKind::Season => {
            "SELECT e.id FROM items e
             WHERE e.parent_id = ? AND e.kind = 'episode' AND e.missing_since IS NULL
             ORDER BY e.index_number IS NULL, e.index_number, e.sort_title COLLATE NOCASE, e.id"
        }
        ItemKind::Series => {
            "SELECT e.id FROM items e JOIN items s ON e.parent_id = s.id
             WHERE s.parent_id = ? AND s.kind = 'season' AND e.kind = 'episode'
               AND e.missing_since IS NULL
             ORDER BY s.index_number IS NULL, s.index_number, s.sort_title COLLATE NOCASE, s.id,
                      e.index_number IS NULL, e.index_number, e.sort_title COLLATE NOCASE, e.id"
        }
    };
    Ok(sqlx::query_scalar(sql)
        .bind(item_id)
        .fetch_all(&mut **tx)
        .await?)
}

/// Adds titles to one of the account's playlists, a series or season as its episodes, in
/// the order given. A title the playlist already holds stays where it is. The new entries go
/// before the entry of `before`, or at the end when that's `None` or no entry. `None` when
/// there is no such playlist of the account's; refused with [`Refusal::PlaylistFull`],
/// adding nothing, when the playlist would hold more than [`MAX_ENTRIES`].
pub async fn add(
    db: &Db,
    user_id: i64,
    playlist_id: i64,
    item_ids: &[i64],
    before: Option<i64>,
) -> Result<Option<Added>> {
    let mut tx = db.pool().begin_with("BEGIN IMMEDIATE").await?;
    if !owns(&mut tx, user_id, playlist_id).await? {
        return Ok(None);
    }
    let held: std::collections::HashSet<i64> =
        sqlx::query_scalar("SELECT item_id FROM playlist_entries WHERE playlist_id = ?")
            .bind(playlist_id)
            .fetch_all(&mut *tx)
            .await?
            .into_iter()
            .collect();
    let mut seen = std::collections::HashSet::new();
    let (mut new, mut already) = (Vec::new(), 0);
    for id in item_ids {
        for entry in playable(&mut tx, *id).await? {
            if !seen.insert(entry) {
                continue;
            }
            if held.contains(&entry) {
                already += 1;
            } else {
                new.push(entry);
            }
        }
    }
    let count = i64::try_from(new.len()).unwrap_or(i64::MAX);
    let held_count = i64::try_from(held.len()).unwrap_or(i64::MAX);
    if count > MAX_ENTRIES.saturating_sub(held_count) {
        return Err(Refusal::PlaylistFull.into());
    }
    if count > 0 {
        let at: Option<i64> =
            match before {
                Some(item) => sqlx::query_scalar(
                    "SELECT position FROM playlist_entries WHERE playlist_id = ? AND item_id = ?",
                )
                .bind(playlist_id)
                .bind(item)
                .fetch_optional(&mut *tx)
                .await?,
                None => None,
            };
        let start = match at {
            Some(at) => {
                sqlx::query(
                    "UPDATE playlist_entries SET position = position + ?
                     WHERE playlist_id = ? AND position >= ?",
                )
                .bind(count)
                .bind(playlist_id)
                .bind(at)
                .execute(&mut *tx)
                .await?;
                at
            }
            None => {
                sqlx::query_scalar(
                    "SELECT COALESCE(MAX(position), -1) + 1 FROM playlist_entries
                     WHERE playlist_id = ?",
                )
                .bind(playlist_id)
                .fetch_one(&mut *tx)
                .await?
            }
        };
        let now = now_ms();
        for (offset, item) in (0_i64..).zip(&new) {
            sqlx::query(
                "INSERT INTO playlist_entries (playlist_id, item_id, position, added_at)
                 VALUES (?, ?, ?, ?)",
            )
            .bind(playlist_id)
            .bind(item)
            .bind(start + offset)
            .bind(now)
            .execute(&mut *tx)
            .await?;
        }
        touch(&mut tx, playlist_id).await?;
    }
    tx.commit().await?;
    Ok(Some(Added {
        added: count,
        already,
    }))
}

/// Takes a title out of one of the account's playlists; `false` when it wasn't in one of
/// theirs.
pub async fn remove(db: &Db, user_id: i64, playlist_id: i64, item_id: i64) -> Result<bool> {
    let mut tx = db.pool().begin_with("BEGIN IMMEDIATE").await?;
    if !owns(&mut tx, user_id, playlist_id).await? {
        return Ok(false);
    }
    let done = sqlx::query("DELETE FROM playlist_entries WHERE playlist_id = ? AND item_id = ?")
        .bind(playlist_id)
        .bind(item_id)
        .execute(&mut *tx)
        .await?;
    if done.rows_affected() == 0 {
        return Ok(false);
    }
    touch(&mut tx, playlist_id).await?;
    tx.commit().await?;
    Ok(true)
}

/// Moves an entry of one of the account's playlists before the entry of `before`, or to the
/// end for `None`. The other entries, hidden ones included, keep their order. `false` when
/// either title isn't in one of the account's playlists.
pub async fn move_entry(
    db: &Db,
    user_id: i64,
    playlist_id: i64,
    item_id: i64,
    before: Option<i64>,
) -> Result<bool> {
    let mut tx = db.pool().begin_with("BEGIN IMMEDIATE").await?;
    if !owns(&mut tx, user_id, playlist_id).await? {
        return Ok(false);
    }
    let position = |item: i64| {
        sqlx::query_scalar::<_, i64>(
            "SELECT position FROM playlist_entries WHERE playlist_id = ? AND item_id = ?",
        )
        .bind(playlist_id)
        .bind(item)
    };
    let Some(from) = position(item_id).fetch_optional(&mut *tx).await? else {
        return Ok(false);
    };
    let to = match before {
        Some(target) if target == item_id => return Ok(true),
        Some(target) => match position(target).fetch_optional(&mut *tx).await? {
            Some(at) => at,
            None => return Ok(false),
        },
        None => {
            sqlx::query_scalar(
                "SELECT MAX(position) + 1 FROM playlist_entries WHERE playlist_id = ?",
            )
            .bind(playlist_id)
            .fetch_one(&mut *tx)
            .await?
        }
    };
    // Later: the ones in between move up a place and the entry takes the place before the
    // target. Earlier: the target and the ones up to the entry move down a place.
    let (shift, low, high, to) = if to > from {
        (-1, from + 1, to - 1, to - 1)
    } else {
        (1, to, from - 1, to)
    };
    sqlx::query(
        "UPDATE playlist_entries SET position = position + ?
         WHERE playlist_id = ? AND position BETWEEN ? AND ?",
    )
    .bind(shift)
    .bind(playlist_id)
    .bind(low)
    .bind(high)
    .execute(&mut *tx)
    .await?;
    sqlx::query("UPDATE playlist_entries SET position = ? WHERE playlist_id = ? AND item_id = ?")
        .bind(to)
        .bind(playlist_id)
        .bind(item_id)
        .execute(&mut *tx)
        .await?;
    touch(&mut tx, playlist_id).await?;
    tx.commit().await?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use truckbed_core::model::{LibraryKind, Role};

    use super::*;
    use crate::items::{ScannedItem, upsert_scanned};
    use crate::test_support;

    async fn item(
        db: &Db,
        lib: i64,
        parent: Option<i64>,
        kind: ItemKind,
        identity: &str,
        index: Option<i32>,
    ) -> i64 {
        upsert_scanned(
            db,
            &ScannedItem {
                library_id: lib,
                parent_id: parent,
                kind,
                identity,
                title: identity,
                year: None,
                index_number: index,
                index_number_end: None,
                path: None,
            },
        )
        .await
        .unwrap()
        .0
    }

    /// The stored order, hidden entries included.
    async fn order(db: &Db, playlist_id: i64) -> Vec<i64> {
        sqlx::query_scalar(
            "SELECT item_id FROM playlist_entries WHERE playlist_id = ?
             ORDER BY position, item_id",
        )
        .bind(playlist_id)
        .fetch_all(db.pool())
        .await
        .unwrap()
    }

    fn refusal(e: crate::DbError) -> Refusal {
        match e {
            crate::DbError::Refused(r) => r,
            other => panic!("expected a refusal, got {other}"),
        }
    }

    #[tokio::test]
    async fn playlists_are_private_and_go_with_their_account() {
        let db = test_support::db().await;
        let a = test_support::user(&db, "a", Role::User).await;
        let b = test_support::user(&db, "b", Role::User).await;
        let first = create(&db, a, "Weekend").await.unwrap();
        create(&db, a, "after work").await.unwrap();
        create(&db, b, "B's").await.unwrap();
        let names: Vec<_> = list(&db, a, None)
            .await
            .unwrap()
            .into_iter()
            .map(|p| p.name)
            .collect();
        assert_eq!(names, ["after work", "Weekend"], "by name, any case");

        // Someone else's playlist can't be read, changed, filled or deleted.
        assert!(get(&db, b, first, None).await.unwrap().is_none());
        assert!(!rename(&db, b, first, "x").await.unwrap());
        assert!(add(&db, b, first, &[], None).await.unwrap().is_none());
        assert!(!delete(&db, b, first).await.unwrap());

        assert!(rename(&db, a, first, "Saturday").await.unwrap());
        assert_eq!(
            get(&db, a, first, None).await.unwrap().unwrap().name,
            "Saturday"
        );
        assert!(delete(&db, a, first).await.unwrap());
        assert!(!delete(&db, a, first).await.unwrap());

        crate::users::delete(&db, a).await.unwrap();
        assert!(list(&db, a, None).await.unwrap().is_empty());
        assert_eq!(list(&db, b, None).await.unwrap().len(), 1);
    }

    #[tokio::test]
    async fn a_series_adds_its_episodes_in_order_and_a_title_is_in_once() {
        let db = test_support::db().await;
        let user = test_support::user(&db, "a", Role::User).await;
        let shows = test_support::library(&db, LibraryKind::Shows).await;
        let movies = test_support::library(&db, LibraryKind::Movies).await;
        let movie = item(&db, movies, None, ItemKind::Movie, "Alien", None).await;
        let series = item(&db, shows, None, ItemKind::Series, "Show", None).await;
        // Made out of order, to show the order comes from the numbers.
        let s2 = item(&db, shows, Some(series), ItemKind::Season, "S2", Some(2)).await;
        let s1 = item(&db, shows, Some(series), ItemKind::Season, "S1", Some(1)).await;
        let s2e1 = item(&db, shows, Some(s2), ItemKind::Episode, "S2E1", Some(1)).await;
        let s1e2 = item(&db, shows, Some(s1), ItemKind::Episode, "S1E2", Some(2)).await;
        let s1e1 = item(&db, shows, Some(s1), ItemKind::Episode, "S1E1", Some(1)).await;

        let id = create(&db, user, "Mixed").await.unwrap();
        let done = add(&db, user, id, &[s1e2, movie], None).await.unwrap();
        assert_eq!(
            done,
            Some(Added {
                added: 2,
                already: 0
            })
        );
        let done = add(&db, user, id, &[series, s1], None).await.unwrap();
        assert_eq!(
            done,
            Some(Added {
                added: 2,
                already: 1
            }),
            "S1E2 was there; the season repeats what the series added"
        );
        assert_eq!(order(&db, id).await, [s1e2, movie, s1e1, s2e1]);

        let entries = entries(&db, id, user, None).await.unwrap();
        let first = &entries[0];
        assert_eq!(first.summary.id, s1e2);
        assert_eq!(first.series_title.as_deref(), Some("Show"));
        assert_eq!(first.season_number, Some(1));
        assert_eq!(entries[1].series_title, None);
        let playlist = get(&db, user, id, None).await.unwrap().unwrap();
        assert_eq!(playlist.item_count, 4);

        // An id that is no item adds nothing.
        let done = add(&db, user, id, &[999_999], None).await.unwrap();
        assert_eq!(
            done,
            Some(Added {
                added: 0,
                already: 0
            })
        );

        // An entry goes when its title leaves the library.
        sqlx::query("DELETE FROM items WHERE id = ?")
            .bind(movie)
            .execute(db.pool())
            .await
            .unwrap();
        assert_eq!(order(&db, id).await, [s1e2, s1e1, s2e1]);
    }

    #[tokio::test]
    async fn entries_move_and_insert_around_hidden_ones() {
        let db = test_support::db().await;
        let user = test_support::user(&db, "a", Role::User).await;
        let lib = test_support::library(&db, LibraryKind::Movies).await;
        let other = test_support::library(&db, LibraryKind::Movies).await;
        let mut ids = Vec::new();
        for name in ["a", "b", "c", "d"] {
            ids.push(item(&db, lib, None, ItemKind::Movie, name, None).await);
        }
        let hidden = item(&db, other, None, ItemKind::Movie, "hidden", None).await;
        let [a, b, c, d] = ids[..] else {
            unreachable!()
        };
        let id = create(&db, user, "Order").await.unwrap();
        add(&db, user, id, &[a, hidden, b, c, d], None)
            .await
            .unwrap();

        // Down past several, up to the front, to the end, before itself.
        assert!(move_entry(&db, user, id, a, Some(d)).await.unwrap());
        assert_eq!(order(&db, id).await, [hidden, b, c, a, d]);
        assert!(move_entry(&db, user, id, d, Some(hidden)).await.unwrap());
        assert_eq!(order(&db, id).await, [d, hidden, b, c, a]);
        assert!(move_entry(&db, user, id, b, None).await.unwrap());
        assert_eq!(order(&db, id).await, [d, hidden, c, a, b]);
        assert!(move_entry(&db, user, id, c, Some(c)).await.unwrap());
        assert_eq!(order(&db, id).await, [d, hidden, c, a, b]);
        // A title that isn't in it can't move or be moved before.
        assert!(!move_entry(&db, user, id, 999_999, None).await.unwrap());
        assert!(!move_entry(&db, user, id, a, Some(999_999)).await.unwrap());

        // A removed entry leaves a gap that moves and inserts work around.
        assert!(remove(&db, user, id, c).await.unwrap());
        assert!(!remove(&db, user, id, c).await.unwrap());
        assert!(move_entry(&db, user, id, b, Some(a)).await.unwrap());
        assert_eq!(order(&db, id).await, [d, hidden, b, a]);
        let done = add(&db, user, id, &[c], Some(b)).await.unwrap();
        assert_eq!(
            done,
            Some(Added {
                added: 1,
                already: 0
            })
        );
        assert_eq!(order(&db, id).await, [d, hidden, c, b, a]);

        // What the reader can't see is left out of the answers, not removed.
        let visible: Vec<_> = entries(&db, id, user, Some(&[lib]))
            .await
            .unwrap()
            .into_iter()
            .map(|e| e.summary.id)
            .collect();
        assert_eq!(visible, [d, c, b, a]);
        let playlist = get(&db, user, id, Some(&[lib])).await.unwrap().unwrap();
        assert_eq!(playlist.item_count, 4);
        assert_eq!(
            get(&db, user, id, None).await.unwrap().unwrap().item_count,
            5
        );
    }

    #[tokio::test]
    async fn the_caps_hold() {
        let db = test_support::db().await;
        let user = test_support::user(&db, "a", Role::User).await;
        let lib = test_support::library(&db, LibraryKind::Movies).await;
        let a = item(&db, lib, None, ItemKind::Movie, "a", None).await;
        let b = item(&db, lib, None, ItemKind::Movie, "b", None).await;

        // Fill the account up to the playlist cap in one statement, then try one more.
        sqlx::query(
            "WITH RECURSIVE n(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM n WHERE x < ?)
             INSERT INTO playlists (user_id, name, created_at, updated_at)
             SELECT ?, 'p' || x, 0, 0 FROM n",
        )
        .bind(MAX_PLAYLISTS)
        .bind(user)
        .execute(db.pool())
        .await
        .unwrap();
        let e = create(&db, user, "One more").await.unwrap_err();
        assert_eq!(refusal(e), Refusal::TooManyPlaylists);
        let other = test_support::user(&db, "b", Role::User).await;
        let full = create(&db, other, "Full").await.unwrap();

        // A playlist one short of the entry cap takes one title, not two, and a refused add
        // adds nothing.
        sqlx::query(
            "WITH RECURSIVE n(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM n WHERE x < ?)
             INSERT INTO items (library_id, kind, identity, title, sort_title, genres, studios,
                 created_at, updated_at)
             SELECT ?, 'movie', 'filler' || x, 'filler', 'filler', '[]', '[]', 0, 0 FROM n",
        )
        .bind(MAX_ENTRIES - 1)
        .bind(lib)
        .execute(db.pool())
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO playlist_entries (playlist_id, item_id, position, added_at)
             SELECT ?, id, id, 0 FROM items WHERE identity LIKE 'filler%'",
        )
        .bind(full)
        .execute(db.pool())
        .await
        .unwrap();
        let e = add(&db, other, full, &[a, b], None).await.unwrap_err();
        assert_eq!(refusal(e), Refusal::PlaylistFull);
        assert_eq!(order(&db, full).await.len(), 4999);
        let done = add(&db, other, full, &[a], None).await.unwrap();
        assert_eq!(
            done,
            Some(Added {
                added: 1,
                already: 0
            })
        );
        // Adding what's there already is no error, full or not.
        let done = add(&db, other, full, &[a], None).await.unwrap();
        assert_eq!(
            done,
            Some(Added {
                added: 0,
                already: 1
            })
        );
    }
}
