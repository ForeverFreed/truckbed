//! `items`: what the scanner and metadata providers write, sort and search keys, the queries
//! that list titles (library views, search, home rows), external ids and [`ScanBatch`].

use std::collections::HashSet;

use sqlx::{AssertSqlSafe, FromRow, QueryBuilder, Sqlite, SqliteConnection, Transaction};
use truckbed_core::model::ItemKind;

use crate::filter::{GenreSection, ListQuery, Resolution, played_condition};
use crate::media::{FileChange, NewExternalSubtitle, set_external_subtitles_on, upsert_file_on};
use crate::{Db, Result, json_list, now_ms, parse_enum, to_json_list};

// ---- items --------------------------------------------------------------------------------

/// What the scanner knows about an item from the file system alone.
#[derive(Debug, Clone)]
pub struct ScannedItem<'a> {
    pub library_id: i64,
    pub parent_id: Option<i64>,
    pub kind: ItemKind,
    pub identity: &'a str,
    pub title: &'a str,
    pub year: Option<i32>,
    pub index_number: Option<i32>,
    pub index_number_end: Option<i32>,
    pub path: Option<&'a str>,
}

/// Metadata from a provider (NFO, TMDB, ...). `None` fields are left unchanged.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ItemMetadata {
    pub title: Option<String>,
    pub original_title: Option<String>,
    pub sort_title: Option<String>,
    pub year: Option<i32>,
    pub overview: Option<String>,
    pub tagline: Option<String>,
    pub premiere_date: Option<String>,
    pub runtime_ms: Option<i64>,
    pub community_rating: Option<f64>,
    pub official_rating: Option<String>,
    pub genres: Option<Vec<String>>,
    pub studios: Option<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    pub id: i64,
    pub library_id: i64,
    pub parent_id: Option<i64>,
    pub kind: ItemKind,
    pub title: String,
    pub sort_title: String,
    pub original_title: Option<String>,
    pub year: Option<i32>,
    pub index_number: Option<i32>,
    pub index_number_end: Option<i32>,
    pub overview: Option<String>,
    pub tagline: Option<String>,
    pub premiere_date: Option<String>,
    pub runtime_ms: Option<i64>,
    pub community_rating: Option<f64>,
    pub official_rating: Option<String>,
    pub genres: Vec<String>,
    pub studios: Vec<String>,
    pub path: Option<String>,
    pub metadata_refreshed_at: Option<i64>,
    /// Unix ms: since when none of its files are on disk. A title with this set is hidden
    /// from everyone until a file comes back ([`settle_missing`]).
    pub missing_since: Option<i64>,
    pub created_at: i64,
}

#[derive(FromRow)]
struct ItemRow {
    id: i64,
    library_id: i64,
    parent_id: Option<i64>,
    kind: String,
    title: String,
    sort_title: String,
    original_title: Option<String>,
    year: Option<i32>,
    index_number: Option<i32>,
    index_number_end: Option<i32>,
    overview: Option<String>,
    tagline: Option<String>,
    premiere_date: Option<String>,
    runtime_ms: Option<i64>,
    community_rating: Option<f64>,
    official_rating: Option<String>,
    genres: String,
    studios: String,
    path: Option<String>,
    metadata_refreshed_at: Option<i64>,
    missing_since: Option<i64>,
    created_at: i64,
}

impl TryFrom<ItemRow> for Item {
    type Error = crate::DbError;

    fn try_from(r: ItemRow) -> Result<Self> {
        Ok(Item {
            id: r.id,
            library_id: r.library_id,
            parent_id: r.parent_id,
            kind: parse_enum(&r.kind)?,
            title: r.title,
            sort_title: r.sort_title,
            original_title: r.original_title,
            year: r.year,
            index_number: r.index_number,
            index_number_end: r.index_number_end,
            overview: r.overview,
            tagline: r.tagline,
            premiere_date: r.premiere_date,
            runtime_ms: r.runtime_ms,
            community_rating: r.community_rating,
            official_rating: r.official_rating,
            genres: json_list(&r.genres),
            studios: json_list(&r.studios),
            path: r.path,
            metadata_refreshed_at: r.metadata_refreshed_at,
            missing_since: r.missing_since,
            created_at: r.created_at,
        })
    }
}

const ITEM_COLUMNS: &str =
    "id, library_id, parent_id, kind, title, sort_title, original_title, year,
    index_number, index_number_end, overview, tagline, premiere_date, runtime_ms, community_rating,
    official_rating, genres, studios, path, metadata_refreshed_at, missing_since, created_at";

/// Version of the [`sort_title`] and [`search_title`] rules. Bump it when they change:
/// [`upgrade_sort_titles`] then recomputes every stored key once at startup.
pub const SORT_KEY_VERSION: i64 = 3;

/// The key searches compare: a text case-folded and with accents removed, so “amelie” finds
/// “Amélie”. A title's is stored beside it, and what someone searches for is folded alike.
pub fn search_title(title: &str) -> String {
    use unicode_normalization::UnicodeNormalization;
    use unicode_normalization::char::is_combining_mark;

    title
        .trim()
        .nfkd()
        .filter(|c| !is_combining_mark(*c))
        .collect::<String>()
        .to_lowercase()
}

/// Sort key derived from a title (DESIGN.md §15):
/// - case-folded, with accents removed ([`search_title`]: “Élite” sorts with “Elite”);
/// - leading English articles dropped (“The Matrix” sorts under M);
/// - runs of digits zero-padded, so numbers sort naturally (“Part 2” before “Part 10”).
///
/// SQLite can only compare bytes (NOCASE is ASCII-only), so the locale-aware parts live in
/// the key. Idempotent: applying it to a key gives the same key.
pub fn sort_title(title: &str) -> String {
    let folded = search_title(title);
    let mut rest = folded.as_str();
    for article in ["the ", "a ", "an "] {
        if let Some(r) = rest.strip_prefix(article)
            && !r.trim().is_empty()
        {
            rest = r;
            break;
        }
    }
    pad_numbers(rest.trim_start())
}

/// Zero-pads each run of ASCII digits to 8 places (leading zeros dropped first).
fn pad_numbers(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 8);
    let mut digits = String::new();
    let flush = |digits: &mut String, out: &mut String| {
        if digits.is_empty() {
            return;
        }
        let trimmed = digits.trim_start_matches('0');
        let n = if trimmed.is_empty() { "0" } else { trimmed };
        for _ in n.len()..8 {
            out.push('0');
        }
        out.push_str(n);
        digits.clear();
    };
    for c in s.chars() {
        if c.is_ascii_digit() {
            digits.push(c);
        } else {
            flush(&mut digits, &mut out);
            out.push(c);
        }
    }
    flush(&mut digits, &mut out);
    out
}

/// Recomputes stored sort and search keys if they were made by older rules. Sort keys are
/// recomputed from the stored key itself, so sort titles that came from NFO files are kept.
/// Returns how many titles got another key.
pub async fn upgrade_sort_titles(db: &Db) -> Result<u64> {
    let current: Option<String> =
        sqlx::query_scalar("SELECT value FROM meta WHERE key = 'sort_key_version'")
            .fetch_optional(db.pool())
            .await?;
    if current.and_then(|v| v.parse::<i64>().ok()) == Some(SORT_KEY_VERSION) {
        return Ok(0);
    }
    let rows: Vec<(i64, String, String, Option<String>)> =
        sqlx::query_as("SELECT id, title, sort_title, search_title FROM items")
            .fetch_all(db.pool())
            .await?;
    let mut tx = db.pool().begin().await?;
    let mut changed = 0;
    for (id, title, sort, search) in rows {
        let (new_sort, new_search) = (sort_title(&sort), search_title(&title));
        if new_sort != sort || search.as_ref() != Some(&new_search) {
            sqlx::query("UPDATE items SET sort_title = ?, search_title = ? WHERE id = ?")
                .bind(new_sort)
                .bind(new_search)
                .bind(id)
                .execute(&mut *tx)
                .await?;
            changed += 1;
        }
    }
    sqlx::query(
        "INSERT INTO meta (key, value) VALUES ('sort_key_version', ?)
         ON CONFLICT (key) DO UPDATE SET value = excluded.value",
    )
    .bind(SORT_KEY_VERSION.to_string())
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(changed)
}

/// Inserts an item, or updates its file-system facts if `identity` already exists.
/// Returns `(id, created)`. Titles from metadata are never overwritten by a rescan: the title
/// and year on disk are kept beside them ([`crate::matches::Match::scan_title`]).
pub async fn upsert_scanned(db: &Db, item: &ScannedItem<'_>) -> Result<(i64, bool)> {
    upsert_scanned_on(&mut *db.pool().acquire().await?, item).await
}

/// [`upsert_scanned`] on the caller's connection (a [`ScanBatch`]'s transaction).
async fn upsert_scanned_on(
    conn: &mut SqliteConnection,
    item: &ScannedItem<'_>,
) -> Result<(i64, bool)> {
    let now = now_ms();
    // Insert first and fall back to updating, so concurrent scans can't both insert.
    let inserted: Option<i64> = sqlx::query_scalar(
        "INSERT INTO items (library_id, parent_id, kind, identity, title, sort_title, search_title,
            year, scan_title, scan_year, index_number, index_number_end, path, created_at,
            updated_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT (library_id, identity) DO NOTHING
         RETURNING id",
    )
    .bind(item.library_id)
    .bind(item.parent_id)
    .bind(item.kind.as_str())
    .bind(item.identity)
    .bind(item.title)
    .bind(sort_title(item.title))
    .bind(search_title(item.title))
    .bind(item.year)
    .bind(item.title)
    .bind(item.year)
    .bind(item.index_number)
    .bind(item.index_number_end)
    .bind(item.path)
    .bind(now)
    .bind(now)
    .fetch_optional(&mut *conn)
    .await?;
    if let Some(id) = inserted {
        return Ok((id, true));
    }
    if item.kind == ItemKind::Episode {
        // Under another number it is another episode: what was fetched for the old one goes.
        let renumbered: Option<i64> = sqlx::query_scalar(
            "SELECT id FROM items WHERE library_id = ? AND identity = ?
               AND (index_number IS NOT ? OR parent_id IS NOT ?)",
        )
        .bind(item.library_id)
        .bind(item.identity)
        .bind(item.index_number)
        .bind(item.parent_id)
        .fetch_optional(&mut *conn)
        .await?;
        if let Some(id) = renumbered {
            forget_metadata_on(conn, &[id]).await?;
        }
    }
    let id: i64 = sqlx::query_scalar(
        "UPDATE items SET
            parent_id = ?, path = ?, index_number = ?, index_number_end = ?, missing_since = NULL,
            title      = CASE WHEN metadata_refreshed_at IS NULL THEN ? ELSE title END,
            sort_title = CASE WHEN metadata_refreshed_at IS NULL THEN ? ELSE sort_title END,
            search_title = CASE WHEN metadata_refreshed_at IS NULL THEN ? ELSE search_title END,
            year       = CASE WHEN metadata_refreshed_at IS NULL THEN ? ELSE year END,
            scan_title = ?, scan_year = ?, updated_at = ?
         WHERE library_id = ? AND identity = ?
         RETURNING id",
    )
    .bind(item.parent_id)
    .bind(item.path)
    .bind(item.index_number)
    .bind(item.index_number_end)
    .bind(item.title)
    .bind(sort_title(item.title))
    .bind(search_title(item.title))
    .bind(item.year)
    .bind(item.title)
    .bind(item.year)
    .bind(now)
    .bind(item.library_id)
    .bind(item.identity)
    .fetch_one(&mut *conn)
    .await?;
    Ok((id, false))
}

/// Drops what was fetched for items, so that the scan's titles count and the next refresh
/// looks them up afresh. Their files, local artwork, picks and watch state stay. Returns the
/// paths of the artwork that isn't theirs any more.
async fn forget_metadata_on(conn: &mut SqliteConnection, ids: &[i64]) -> Result<Vec<String>> {
    let ids = json_ids(ids)?;
    sqlx::query(
        "UPDATE items SET original_title = NULL, overview = NULL, tagline = NULL,
            premiere_date = NULL, runtime_ms = NULL, community_rating = NULL,
            official_rating = NULL, genres = '[]', studios = '[]', metadata_refreshed_at = NULL,
            match_source = CASE
                WHEN EXISTS (SELECT 1 FROM item_picks p WHERE p.item_id = items.id) THEN 'hand'
            END
         WHERE id IN (SELECT value FROM json_each(?))",
    )
    .bind(&ids)
    .execute(&mut *conn)
    .await?;
    sqlx::query("DELETE FROM item_external_ids WHERE item_id IN (SELECT value FROM json_each(?))")
        .bind(&ids)
        .execute(&mut *conn)
        .await?;
    Ok(sqlx::query_scalar(
        "DELETE FROM item_images
         WHERE item_id IN (SELECT value FROM json_each(?)) AND source != 'local'
         RETURNING path",
    )
    .bind(&ids)
    .fetch_all(&mut *conn)
    .await?)
}

/// [`forget_metadata_on`] for an item and everything below it, which go by the titles in
/// their names on disk from then on. Returns the paths of the artwork that isn't theirs any
/// more, and the ids below the item, parents before children, without the missing ones.
pub(crate) async fn forget_subtree_on(
    conn: &mut SqliteConnection,
    id: i64,
) -> Result<(Vec<String>, Vec<i64>)> {
    let subtree = subtree_on(conn, id, true).await?;
    let ids: Vec<i64> = subtree.iter().map(|(id, _)| *id).collect();
    let artwork = forget_metadata_on(conn, &ids).await?;
    let names: Vec<(i64, String, Option<i32>)> = sqlx::query_as(
        "SELECT id, scan_title, scan_year FROM items
         WHERE id IN (SELECT value FROM json_each(?)) AND scan_title IS NOT NULL",
    )
    .bind(json_ids(&ids)?)
    .fetch_all(&mut *conn)
    .await?;
    for (id, title, year) in names {
        sqlx::query(
            "UPDATE items SET title = ?, sort_title = ?, search_title = ?, year = ?,
                updated_at = ? WHERE id = ?",
        )
        .bind(&title)
        .bind(sort_title(&title))
        .bind(search_title(&title))
        .bind(year)
        .bind(now_ms())
        .bind(id)
        .execute(&mut *conn)
        .await?;
    }
    let below = subtree
        .into_iter()
        .filter_map(|(below, present)| (present && below != id).then_some(below))
        .collect();
    Ok((artwork, below))
}

/// An item, and with `descendants` everything below it, parents before children: each id with
/// whether the item is on disk.
async fn subtree_on(
    conn: &mut SqliteConnection,
    id: i64,
    descendants: bool,
) -> Result<Vec<(i64, bool)>> {
    Ok(sqlx::query_as(
        "WITH RECURSIVE subtree(id, depth) AS (
             SELECT id, 0 FROM items WHERE id = ?
             UNION ALL
             SELECT i.id, s.depth + 1 FROM items i JOIN subtree s ON i.parent_id = s.id
             WHERE ?
         )
         SELECT s.id, i.missing_since IS NULL FROM subtree s JOIN items i ON i.id = s.id
         ORDER BY s.depth, s.id",
    )
    .bind(id)
    .bind(descendants)
    .fetch_all(conn)
    .await?)
}

/// An item by id, a missing one too: what shows titles to a user checks `missing_since`.
pub async fn get(db: &Db, id: i64) -> Result<Option<Item>> {
    let row: Option<ItemRow> = sqlx::query_as(AssertSqlSafe(format!(
        "SELECT {ITEM_COLUMNS} FROM items WHERE id = ?"
    )))
    .bind(id)
    .fetch_optional(db.pool())
    .await?;
    row.map(Item::try_from).transpose()
}

/// Every item of a library of one kind (for metadata refresh jobs).
pub async fn list_by_kind(db: &Db, library_id: i64, kind: ItemKind) -> Result<Vec<Item>> {
    let rows: Vec<ItemRow> = sqlx::query_as(AssertSqlSafe(format!(
        "SELECT {ITEM_COLUMNS} FROM items WHERE library_id = ? AND kind = ? ORDER BY id"
    )))
    .bind(library_id)
    .bind(kind.as_str())
    .fetch_all(db.pool())
    .await?;
    rows.into_iter().map(Item::try_from).collect()
}

/// Items whose metadata was never fetched or is to be fetched again
/// ([`clear_metadata_refreshed`]), oldest first. Missing ones wait until they are back.
pub async fn needing_metadata(db: &Db, library_id: i64) -> Result<Vec<Item>> {
    let rows: Vec<ItemRow> = sqlx::query_as(AssertSqlSafe(format!(
        "SELECT {ITEM_COLUMNS} FROM items
         WHERE library_id = ? AND (metadata_refreshed_at IS NULL OR metadata_wanted)
           AND missing_since IS NULL
         ORDER BY CASE kind WHEN 'series' THEN 0 WHEN 'movie' THEN 1 WHEN 'season' THEN 2 ELSE 3 END, id"
    )))
    .bind(library_id)
    .fetch_all(db.pool())
    .await?;
    rows.into_iter().map(Item::try_from).collect()
}

/// Stores what a refresh found: the item has been refreshed now.
pub async fn set_metadata(db: &Db, id: i64, m: &ItemMetadata) -> Result<()> {
    set_metadata_on(&mut *db.pool().acquire().await?, id, m).await
}

/// [`set_metadata`] on the caller's connection.
pub(crate) async fn set_metadata_on(
    conn: &mut SqliteConnection,
    id: i64,
    m: &ItemMetadata,
) -> Result<()> {
    let sort = m
        .sort_title
        .as_deref()
        .or(m.title.as_deref())
        .map(sort_title);
    sqlx::query(
        "UPDATE items SET
            title            = COALESCE(?, title),
            original_title   = COALESCE(?, original_title),
            sort_title       = COALESCE(?, sort_title),
            search_title     = COALESCE(?, search_title),
            year             = COALESCE(?, year),
            overview         = COALESCE(?, overview),
            tagline          = COALESCE(?, tagline),
            premiere_date    = COALESCE(?, premiere_date),
            runtime_ms       = COALESCE(?, runtime_ms),
            community_rating = COALESCE(?, community_rating),
            official_rating  = COALESCE(?, official_rating),
            genres           = COALESCE(?, genres),
            studios          = COALESCE(?, studios),
            metadata_refreshed_at = ?,
            metadata_wanted  = 0,
            updated_at       = ?
         WHERE id = ?",
    )
    .bind(&m.title)
    .bind(&m.original_title)
    .bind(sort)
    .bind(m.title.as_deref().map(search_title))
    .bind(m.year)
    .bind(&m.overview)
    .bind(&m.tagline)
    .bind(&m.premiere_date)
    .bind(m.runtime_ms)
    .bind(m.community_rating)
    .bind(&m.official_rating)
    .bind(m.genres.as_deref().map(to_json_list))
    .bind(m.studios.as_deref().map(to_json_list))
    .bind(now_ms())
    .bind(now_ms())
    .bind(id)
    .execute(conn)
    .await?;
    Ok(())
}

/// Ids as a JSON array, for `IN (SELECT value FROM json_each(?))`.
pub(crate) fn json_ids(ids: &[i64]) -> Result<String> {
    serde_json::to_string(ids).map_err(|e| crate::DbError::Corrupt(e.to_string()))
}

/// Has an item's metadata, and with `descendants` that of everything below it, fetched again:
/// now by the caller, or else by the next scan. Until that succeeds the items keep what they
/// have, their titles included. Returns the ids to refresh, parents before
/// children (the item first); empty when there is no such item. Missing ones aren't among
/// them: they are refreshed when they are back.
pub async fn clear_metadata_refreshed(db: &Db, id: i64, descendants: bool) -> Result<Vec<i64>> {
    let mut tx = db.pool().begin_with("BEGIN IMMEDIATE").await?;
    let subtree = subtree_on(&mut tx, id, descendants).await?;
    let ids: Vec<i64> = subtree.iter().map(|(id, _)| *id).collect();
    sqlx::query(
        "UPDATE items SET metadata_wanted = 1
         WHERE id IN (SELECT value FROM json_each(?))",
    )
    .bind(json_ids(&ids)?)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(subtree
        .into_iter()
        .filter_map(|(id, present)| present.then_some(id))
        .collect())
}

/// [`clear_metadata_refreshed`] for every item of a library.
pub async fn clear_library_metadata_refreshed(db: &Db, library_id: i64) -> Result<()> {
    sqlx::query("UPDATE items SET metadata_wanted = 1 WHERE library_id = ?")
        .bind(library_id)
        .execute(db.pool())
        .await?;
    Ok(())
}

/// Ends a library scan: records which files are gone and what that means for their titles,
/// in one transaction. Returns the ids of the items it deleted.
///
/// `vanished` are the files the scan looked for and didn't find. Each is marked missing at
/// `now` (Unix ms), unless it is already; one missing for longer than `grace_ms` is deleted.
/// Then movies and episodes that have no file row and have been missing for longer than
/// `grace_ms`, seasons without episodes and series without seasons are deleted, and every
/// other item is marked missing when nothing of it is on disk, or unmarked when something is:
/// a movie or an episode by its files, a season by its episodes, a series by its seasons. A
/// missing item keeps its rows, everyone's watch state included. So does a title whose only
/// file became another title's: it is missing from then on.
pub async fn settle_missing(
    db: &Db,
    library_id: i64,
    vanished: &[i64],
    now: i64,
    grace_ms: i64,
) -> Result<Vec<i64>> {
    let vanished = json_ids(vanished)?;
    let mut tx = db.pool().begin_with("BEGIN IMMEDIATE").await?;
    sqlx::query(
        "UPDATE media_files SET missing_since = ?
         WHERE missing_since IS NULL AND id IN (SELECT value FROM json_each(?))",
    )
    .bind(now)
    .bind(&vanished)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "DELETE FROM media_files
         WHERE missing_since < ? AND id IN (SELECT value FROM json_each(?))",
    )
    .bind(now.saturating_sub(grace_ms))
    .bind(&vanished)
    .execute(&mut *tx)
    .await?;

    let mut removed: Vec<i64> = sqlx::query_scalar(
        "DELETE FROM items WHERE library_id = ? AND kind IN ('movie', 'episode')
           AND missing_since < ?
           AND NOT EXISTS (SELECT 1 FROM media_files f WHERE f.item_id = items.id)
         RETURNING id",
    )
    .bind(library_id)
    .bind(now.saturating_sub(grace_ms))
    .fetch_all(&mut *tx)
    .await?;
    for sql in [
        "DELETE FROM items WHERE library_id = ? AND kind = 'season'
           AND NOT EXISTS (SELECT 1 FROM items c WHERE c.parent_id = items.id)
         RETURNING id",
        "DELETE FROM items WHERE library_id = ? AND kind = 'series'
           AND NOT EXISTS (SELECT 1 FROM items c WHERE c.parent_id = items.id)
         RETURNING id",
    ] {
        let ids: Vec<i64> = sqlx::query_scalar(sql)
            .bind(library_id)
            .fetch_all(&mut *tx)
            .await?;
        removed.extend(ids);
    }

    // Children before parents: a season's mark is read from its episodes' marks.
    for sql in [
        "UPDATE items SET missing_since = CASE WHEN missing_since IS NULL THEN ? END
         WHERE library_id = ? AND kind IN ('movie', 'episode')
           AND (missing_since IS NULL) != EXISTS (SELECT 1 FROM media_files f
               WHERE f.item_id = items.id AND f.missing_since IS NULL)",
        "UPDATE items SET missing_since = CASE WHEN missing_since IS NULL THEN ? END
         WHERE library_id = ? AND kind = 'season'
           AND (missing_since IS NULL) != EXISTS (SELECT 1 FROM items c
               WHERE c.parent_id = items.id AND c.missing_since IS NULL)",
        "UPDATE items SET missing_since = CASE WHEN missing_since IS NULL THEN ? END
         WHERE library_id = ? AND kind = 'series'
           AND (missing_since IS NULL) != EXISTS (SELECT 1 FROM items c
               WHERE c.parent_id = items.id AND c.missing_since IS NULL)",
    ] {
        sqlx::query(sql)
            .bind(now)
            .bind(library_id)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok(removed)
}

/// Movies and episodes of a library that are hidden because none of their files are on disk.
pub async fn missing_count(db: &Db, library_id: i64) -> Result<u64> {
    let count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM items
         WHERE library_id = ? AND kind IN ('movie', 'episode') AND missing_since IS NOT NULL",
    )
    .bind(library_id)
    .fetch_one(db.pool())
    .await?;
    Ok(count.max(0) as u64)
}

/// Parent chain of an item, nearest first (episode → season → series).
pub async fn ancestors(db: &Db, id: i64) -> Result<Vec<Item>> {
    let mut chain = Vec::new();
    let mut next = get(db, id).await?.and_then(|i| i.parent_id);
    while let Some(parent_id) = next {
        let Some(parent) = get(db, parent_id).await? else {
            break;
        };
        next = parent.parent_id;
        chain.push(parent);
        if chain.len() > 8 {
            break; // defensive: the tree is never this deep
        }
    }
    Ok(chain)
}

// ---- browsing -----------------------------------------------------------------------------

/// A row in a grid or list, with the requesting user's watch state.
#[derive(Debug, Clone, PartialEq, FromRow)]
pub struct ItemSummary {
    pub id: i64,
    pub library_id: i64,
    pub parent_id: Option<i64>,
    #[sqlx(try_from = "String")]
    pub kind: KindColumn,
    pub title: String,
    pub year: Option<i32>,
    pub index_number: Option<i32>,
    pub index_number_end: Option<i32>,
    pub premiere_date: Option<String>,
    pub runtime_ms: Option<i64>,
    pub community_rating: Option<f64>,
    /// `updated_at` of each image kind, if present: a cache-busting tag for image URLs.
    pub poster_tag: Option<i64>,
    pub backdrop_tag: Option<i64>,
    pub thumb_tag: Option<i64>,
    pub logo_tag: Option<i64>,
    /// `#rrggbb` placeholder colors of the poster/backdrop/thumb (DESIGN.md §7.1).
    pub poster_color: Option<String>,
    pub backdrop_color: Option<String>,
    pub thumb_color: Option<String>,
    /// Largest video stream among the item's files (for a series: any episode's).
    pub video_width: Option<i64>,
    pub video_height: Option<i64>,
    pub video_codec: Option<String>,
    /// `hdr10` | `hlg` | `dolby_vision`, if any video stream is HDR.
    pub hdr: Option<String>,
    /// Bytes on disk, all files of the item (and its seasons/episodes).
    pub total_size: i64,
    /// No overview, or no poster (movies/series).
    pub missing_metadata: bool,
    pub child_count: i64,
    /// Unwatched episodes below a series/season; 0 for other kinds.
    pub unplayed_count: i64,
    pub position_ms: i64,
    pub played: bool,
    pub created_at: i64,
}

/// Wrapper so `ItemKind` can be decoded straight from a TEXT column.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KindColumn(pub ItemKind);

impl TryFrom<String> for KindColumn {
    type Error = truckbed_core::model::UnknownVariant;

    fn try_from(value: String) -> std::result::Result<Self, Self::Error> {
        value.parse().map(KindColumn)
    }
}

/// What searches look for text in: an item's [`search_title`], or its title as it is until the
/// key is computed ([`upgrade_sort_titles`]).
const SEARCH_KEY: &str = "COALESCE(i.search_title, i.title)";

/// The item and every descendant (seasons, episodes), as a subquery on the outer `i`.
const SUBTREE: &str = "(SELECT i.id UNION ALL SELECT c.id FROM items c WHERE c.parent_id = i.id
    UNION ALL SELECT g.id FROM items g JOIN items c2 ON g.parent_id = c2.id WHERE c2.parent_id = i.id)";

/// `SELECT` of [`ItemSummary`] rows from the items `i`. Sizes, resolutions and counts are of
/// what is on disk; the caller's `WHERE` leaves out the missing items themselves
/// (`i.missing_since IS NULL`).
fn push_summary_select(qb: &mut QueryBuilder<Sqlite>, user_id: i64) {
    push_summary_select_with(qb, user_id, |_| {});
}

/// [`push_summary_select`] with extra columns, pushed (with their binds) by `extra` as
/// `, expr AS name`.
pub(crate) fn push_summary_select_with(
    qb: &mut QueryBuilder<Sqlite>,
    user_id: i64,
    extra: impl FnOnce(&mut QueryBuilder<Sqlite>),
) {
    qb.push(format!(
        "SELECT i.id, i.library_id, i.parent_id, i.kind, i.title, i.year, i.index_number,
            i.index_number_end, i.premiere_date,
            COALESCE(i.runtime_ms, (SELECT MAX(f.duration_ms) FROM media_files f
               WHERE f.item_id = i.id AND f.missing_since IS NULL)) AS runtime_ms,
            i.community_rating,
            (SELECT m.updated_at FROM item_images m WHERE m.item_id = i.id AND m.kind = 'poster') AS poster_tag,
            (SELECT m.updated_at FROM item_images m WHERE m.item_id = i.id AND m.kind = 'backdrop') AS backdrop_tag,
            (SELECT m.updated_at FROM item_images m WHERE m.item_id = i.id AND m.kind = 'thumb') AS thumb_tag,
            (SELECT m.updated_at FROM item_images m WHERE m.item_id = i.id AND m.kind = 'logo') AS logo_tag,
            (SELECT m.color FROM item_images m WHERE m.item_id = i.id AND m.kind = 'poster') AS poster_color,
            (SELECT m.color FROM item_images m WHERE m.item_id = i.id AND m.kind = 'backdrop') AS backdrop_color,
            (SELECT m.color FROM item_images m WHERE m.item_id = i.id AND m.kind = 'thumb') AS thumb_color,
            (SELECT MAX(s.width) FROM media_files f JOIN media_streams s ON s.file_id = f.id AND s.kind = 'video'
               WHERE f.missing_since IS NULL AND f.item_id IN {SUBTREE}) AS video_width,
            (SELECT MAX(s.height) FROM media_files f JOIN media_streams s ON s.file_id = f.id AND s.kind = 'video'
               WHERE f.missing_since IS NULL AND f.item_id IN {SUBTREE}) AS video_height,
            (SELECT s.codec FROM media_files f JOIN media_streams s ON s.file_id = f.id AND s.kind = 'video'
               WHERE f.missing_since IS NULL AND f.item_id IN {SUBTREE}
               ORDER BY s.height DESC, s.stream_index LIMIT 1) AS video_codec,
            (SELECT MAX(s.hdr) FROM media_files f JOIN media_streams s ON s.file_id = f.id AND s.kind = 'video'
               WHERE f.missing_since IS NULL AND f.item_id IN {SUBTREE}) AS hdr,
            (SELECT COALESCE(SUM(f.size), 0) FROM media_files f
               WHERE f.missing_since IS NULL AND f.item_id IN {SUBTREE}) AS total_size,
            (i.overview IS NULL OR (i.kind IN ('movie', 'series') AND NOT EXISTS
               (SELECT 1 FROM item_images m WHERE m.item_id = i.id AND m.kind = 'poster'))) AS missing_metadata,
            (SELECT COUNT(*) FROM items c WHERE c.parent_id = i.id AND c.missing_since IS NULL) AS child_count,
            CASE WHEN i.kind IN ('series', 'season') THEN (
                SELECT COUNT(*) FROM items e
                WHERE e.kind = 'episode' AND e.missing_since IS NULL
                  AND (e.parent_id = i.id OR e.parent_id IN (SELECT s.id FROM items s WHERE s.parent_id = i.id))
                  AND NOT EXISTS (SELECT 1 FROM user_item_data d
                                  WHERE d.item_id = e.id AND d.played = 1 AND d.user_id = "
    ));
    qb.push_bind(user_id);
    qb.push(
        "))
            ELSE 0 END AS unplayed_count,
            COALESCE(u.position_ms, 0) AS position_ms,
            COALESCE(u.played, 0) AS played,
            i.created_at,
            i.sort_title AS sort_key, ",
    );
    qb.push(SEARCH_KEY).push(" AS search_key");
    extra(qb);
    qb.push(
        " FROM items i
         LEFT JOIN user_item_data u ON u.item_id = i.id AND u.user_id = ",
    );
    qb.push_bind(user_id);
}

pub(crate) fn push_library_filter(qb: &mut QueryBuilder<Sqlite>, libraries: Option<&[i64]>) {
    if let Some(ids) = libraries {
        qb.push(" AND i.library_id IN (");
        if ids.is_empty() {
            qb.push("NULL");
        }
        let mut sep = qb.separated(", ");
        for id in ids {
            sep.push_bind(*id);
        }
        qb.push(")");
    }
}

/// Top-level items (movies, series) of a library, filtered, sorted and paged. Returns the
/// page and the total number of matches.
pub async fn list_top_level(
    db: &Db,
    library_id: i64,
    user_id: i64,
    query: &ListQuery,
) -> Result<(Vec<ItemSummary>, i64)> {
    let mut count = QueryBuilder::<Sqlite>::new("SELECT COUNT(*) FROM (");
    push_top_level(&mut count, library_id, user_id, query);
    let total: i64 = count.build_query_scalar().fetch_one(db.pool()).await?;

    let mut qb = QueryBuilder::<Sqlite>::new("SELECT q.* FROM (");
    push_top_level(&mut qb, library_id, user_id, query);
    qb.push(query.order_by());
    qb.push(" LIMIT ");
    qb.push_bind(query.limit.clamp(1, 500));
    qb.push(" OFFSET ");
    qb.push_bind(query.offset.max(0));
    let items = qb.build_query_as().fetch_all(db.pool()).await?;
    Ok((items, total))
}

/// Every match of a library view, in its order: ids only (selecting all for a bulk action).
/// `limit` and `offset` are ignored; at most [`MAX_IDS`].
pub async fn list_top_level_ids(
    db: &Db,
    library_id: i64,
    user_id: i64,
    query: &ListQuery,
) -> Result<Vec<i64>> {
    let mut qb = QueryBuilder::<Sqlite>::new("SELECT q.id FROM (");
    push_top_level(&mut qb, library_id, user_id, query);
    qb.push(query.order_by());
    qb.push(" LIMIT ");
    qb.push_bind(MAX_IDS);
    Ok(qb.build_query_scalar().fetch_all(db.pool()).await?)
}

/// The most ids [`list_top_level_ids`] returns.
pub const MAX_IDS: i64 = 100_000;

/// `<summary subquery>) q WHERE <filters>`: the top level of a library, the summary columns
/// computed in a subquery so the filters can use them.
fn push_top_level(qb: &mut QueryBuilder<Sqlite>, library_id: i64, user_id: i64, query: &ListQuery) {
    push_summary_select(qb, user_id);
    qb.push(" WHERE i.missing_since IS NULL AND i.parent_id IS NULL AND i.library_id = ");
    qb.push_bind(library_id);
    if let Some(s) = query
        .search
        .as_deref()
        .map(search_title)
        .filter(|s| !s.is_empty())
    {
        qb.push(" AND ")
            .push(SEARCH_KEY)
            .push(" LIKE ")
            .push_bind(format!("%{}%", like_escape(&s)))
            .push(" ESCAPE '\\'");
    }
    match &query.genre {
        Some(GenreSection::Named(genre)) => {
            qb.push(" AND EXISTS (SELECT 1 FROM json_each(i.genres) g WHERE g.value = ")
                .push_bind(genre.clone())
                .push(" COLLATE NOCASE)");
        }
        Some(GenreSection::Without) => {
            qb.push(" AND NOT EXISTS (SELECT 1 FROM json_each(i.genres))");
        }
        None => {}
    }
    qb.push(") q WHERE 1 = 1");
    query.push_filters(qb);
}

/// A genre section of a library view: its heading and how many titles it holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GenreCount {
    /// `None`: the titles without a genre.
    pub genre: Option<String>,
    pub count: i64,
}

/// The genre sections of a library view (its search and filters; `genre`, the sort and the
/// paging ignored): one per genre, alphabetical, then the titles without a genre if there
/// are any. Genres that differ only in case are one section, spelled as the variant that sorts
/// first byte by byte (capitals before small letters: "Sci-Fi" over "sci-fi"). A title with
/// several genres counts in each. Also returns the number of titles in the view.
pub async fn genre_sections(
    db: &Db,
    library_id: i64,
    user_id: i64,
    query: &ListQuery,
) -> Result<(Vec<GenreCount>, i64)> {
    let all = ListQuery {
        genre: None,
        ..query.clone()
    };
    let mut qb = QueryBuilder::<Sqlite>::new(
        "SELECT MIN(g.value) AS genre, COUNT(DISTINCT v.id) FROM (SELECT q.id FROM (",
    );
    push_top_level(&mut qb, library_id, user_id, &all);
    qb.push(
        ") v JOIN items gi ON gi.id = v.id, json_each(gi.genres) g
         GROUP BY g.value COLLATE NOCASE ORDER BY genre COLLATE NOCASE, genre",
    );
    let rows: Vec<(String, i64)> = qb.build_query_as().fetch_all(db.pool()).await?;
    let mut sections: Vec<GenreCount> = rows
        .into_iter()
        .map(|(genre, count)| GenreCount {
            genre: Some(genre),
            count,
        })
        .collect();

    let mut count = QueryBuilder::<Sqlite>::new("SELECT COUNT(*) FROM (");
    push_top_level(&mut count, library_id, user_id, &all);
    let total: i64 = count.build_query_scalar().fetch_one(db.pool()).await?;
    let without = ListQuery {
        genre: Some(GenreSection::Without),
        ..all
    };
    let mut count = QueryBuilder::<Sqlite>::new("SELECT COUNT(*) FROM (");
    push_top_level(&mut count, library_id, user_id, &without);
    let none: i64 = count.build_query_scalar().fetch_one(db.pool()).await?;
    if none > 0 {
        sections.push(GenreCount {
            genre: None,
            count: none,
        });
    }
    Ok((sections, total))
}

/// Genres used by a library's top-level titles, for the filter builder's genre values.
pub async fn genres(db: &Db, library_id: i64) -> Result<Vec<String>> {
    Ok(sqlx::query_scalar(
        "SELECT DISTINCT g.value FROM items i, json_each(i.genres) g
         WHERE i.library_id = ? AND i.parent_id IS NULL AND i.missing_since IS NULL
         ORDER BY g.value COLLATE NOCASE",
    )
    .bind(library_id)
    .fetch_all(db.pool())
    .await?)
}

/// Video codecs and resolution classes present in a library, for its filter menus.
pub async fn filter_options(
    db: &Db,
    library_id: i64,
) -> Result<(Vec<String>, Vec<Resolution>, bool)> {
    let codecs: Vec<String> = sqlx::query_scalar(
        "SELECT DISTINCT s.codec FROM media_streams s
         JOIN media_files f ON f.id = s.file_id JOIN items i ON i.id = f.item_id
         WHERE i.library_id = ? AND f.missing_since IS NULL
           AND s.kind = 'video' AND s.codec IS NOT NULL
           AND s.codec NOT IN ('mjpeg', 'png', 'bmp')
         ORDER BY s.codec",
    )
    .bind(library_id)
    .fetch_all(db.pool())
    .await?;
    let sizes: Vec<(i64, i64, Option<String>)> = sqlx::query_as(
        "SELECT MAX(s.width), MAX(s.height), MAX(s.hdr) FROM media_streams s
         JOIN media_files f ON f.id = s.file_id JOIN items i ON i.id = f.item_id
         WHERE i.library_id = ? AND f.missing_since IS NULL
           AND s.kind = 'video' AND s.width IS NOT NULL
         GROUP BY f.id",
    )
    .bind(library_id)
    .fetch_all(db.pool())
    .await?;
    let mut classes = Vec::new();
    let mut hdr = false;
    for (w, h, file_hdr) in sizes {
        hdr |= file_hdr.is_some();
        let class = if w >= 3200 || h >= 2000 {
            Resolution::Uhd
        } else if w >= 1800 || h >= 1000 {
            Resolution::FullHd
        } else if w >= 1200 || h >= 700 {
            Resolution::Hd
        } else {
            Resolution::Sd
        };
        if !classes.contains(&class) {
            classes.push(class);
        }
    }
    classes.sort_by_key(|c| *c as u8);
    Ok((codecs, classes, hdr))
}

/// Top-level items of the same kind sharing genres with `id`, most shared genres first,
/// then by rating. Limited to `libraries` when given.
pub async fn similar(
    db: &Db,
    id: i64,
    user_id: i64,
    libraries: Option<&[i64]>,
    limit: i64,
) -> Result<Vec<ItemSummary>> {
    let Some(item) = get(db, id).await? else {
        return Ok(Vec::new());
    };
    if item.genres.is_empty() || item.parent_id.is_some() {
        return Ok(Vec::new());
    }
    let genres = to_json_list(&item.genres);
    let mut qb = QueryBuilder::<Sqlite>::new("SELECT q.* FROM (");
    push_summary_select_with(&mut qb, user_id, |qb| {
        qb.push(", (SELECT COUNT(*) FROM json_each(i.genres) a WHERE a.value IN (SELECT value FROM json_each(")
            .push_bind(genres)
            .push("))) AS shared, i.community_rating AS rating_key");
    });
    qb.push(" WHERE i.missing_since IS NULL AND i.parent_id IS NULL AND i.id != ")
        .push_bind(id);
    qb.push(" AND i.kind = ").push_bind(item.kind.as_str());
    push_library_filter(&mut qb, libraries);
    qb.push(") q WHERE q.shared > 0 ORDER BY q.shared DESC, q.rating_key IS NULL, q.rating_key DESC, q.id LIMIT ");
    qb.push_bind(limit.clamp(1, 50));
    Ok(qb.build_query_as().fetch_all(db.pool()).await?)
}

/// A child row: the summary plus the overview an episode list shows.
#[derive(Debug, Clone, PartialEq, FromRow)]
pub struct ChildSummary {
    #[sqlx(flatten)]
    pub summary: ItemSummary,
    pub overview: Option<String>,
}

/// Direct children (seasons of a series, episodes of a season), in order.
pub async fn children(db: &Db, parent_id: i64, user_id: i64) -> Result<Vec<ChildSummary>> {
    let mut qb = QueryBuilder::<Sqlite>::new("");
    push_summary_select_with(&mut qb, user_id, |qb| {
        qb.push(", i.overview");
    });
    qb.push(" WHERE i.missing_since IS NULL AND i.parent_id = ");
    qb.push_bind(parent_id);
    qb.push(" ORDER BY i.index_number IS NULL, i.index_number, i.sort_title COLLATE NOCASE, i.id");
    Ok(qb.build_query_as().fetch_all(db.pool()).await?)
}

/// Whether the user has watched the item, by the condition the lists filter on: a series or
/// season is watched when it has episodes and every one is. `None` when there is no such
/// item, or it is missing.
pub async fn watched(db: &Db, id: i64, user_id: i64) -> Result<Option<bool>> {
    let mut qb = QueryBuilder::<Sqlite>::new("SELECT ");
    qb.push(played_condition(true)).push(" FROM (");
    push_summary_select(&mut qb, user_id);
    qb.push(" WHERE i.missing_since IS NULL AND i.id = ")
        .push_bind(id)
        .push(") q");
    Ok(qb.build_query_scalar().fetch_optional(db.pool()).await?)
}

pub async fn summary(db: &Db, id: i64, user_id: i64) -> Result<Option<ItemSummary>> {
    let mut qb = QueryBuilder::<Sqlite>::new("");
    push_summary_select(&mut qb, user_id);
    qb.push(" WHERE i.missing_since IS NULL AND i.id = ");
    qb.push_bind(id);
    Ok(qb.build_query_as().fetch_optional(db.pool()).await?)
}

/// Partially watched movies/episodes, most recently watched first. With `since` (Unix ms),
/// only those last played at or after it.
pub async fn resume(
    db: &Db,
    user_id: i64,
    libraries: Option<&[i64]>,
    since: Option<i64>,
    limit: i64,
) -> Result<Vec<ItemSummary>> {
    let mut qb = QueryBuilder::<Sqlite>::new("");
    push_summary_select(&mut qb, user_id);
    qb.push(
        " WHERE i.missing_since IS NULL AND i.kind IN ('movie', 'episode')
           AND u.position_ms > 0 AND u.played = 0",
    );
    if let Some(since) = since {
        qb.push(" AND u.last_played_at >= ").push_bind(since);
    }
    push_library_filter(&mut qb, libraries);
    qb.push(" ORDER BY u.last_played_at DESC LIMIT ");
    qb.push_bind(limit.clamp(1, 100));
    Ok(qb.build_query_as().fetch_all(db.pool()).await?)
}

/// Recently added top-level items.
pub async fn latest(
    db: &Db,
    user_id: i64,
    libraries: Option<&[i64]>,
    limit: i64,
) -> Result<Vec<ItemSummary>> {
    let mut qb = QueryBuilder::<Sqlite>::new("");
    push_summary_select(&mut qb, user_id);
    qb.push(" WHERE i.missing_since IS NULL AND i.parent_id IS NULL");
    push_library_filter(&mut qb, libraries);
    qb.push(" ORDER BY i.created_at DESC, i.id DESC LIMIT ");
    qb.push_bind(limit.clamp(1, 100));
    Ok(qb.build_query_as().fetch_all(db.pool()).await?)
}

/// Movies, series and episodes whose title contains `query`, without regard to case and
/// accents, best matches first: titles starting with the query, then movies/series before episodes, then
/// by sort title.
pub async fn search(
    db: &Db,
    user_id: i64,
    libraries: Option<&[i64]>,
    query: &str,
    limit: i64,
) -> Result<Vec<ItemSummary>> {
    let query = search_title(query);
    if query.is_empty() {
        return Ok(Vec::new());
    }
    let escaped = like_escape(&query);
    let mut qb = QueryBuilder::<Sqlite>::new("");
    push_summary_select(&mut qb, user_id);
    qb.push(
        " WHERE i.missing_since IS NULL AND i.kind IN ('movie', 'series', 'episode')
           AND ",
    )
    .push(SEARCH_KEY)
    .push(" LIKE ")
    .push_bind(format!("%{escaped}%"))
    .push(" ESCAPE '\\'");
    push_library_filter(&mut qb, libraries);
    qb.push(" ORDER BY (")
        .push(SEARCH_KEY)
        .push(" LIKE ")
        .push_bind(format!("{escaped}%"))
        .push(" ESCAPE '\\') DESC, i.kind = 'episode', i.sort_title COLLATE NOCASE, i.id LIMIT ");
    qb.push_bind(limit.clamp(1, 200));
    Ok(qb.build_query_as().fetch_all(db.pool()).await?)
}

/// Escapes LIKE wildcards so user input matches literally (with `ESCAPE '\'`).
pub(crate) fn like_escape(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_")
}

// ---- external ids -------------------------------------------------------------------------

pub async fn set_external_id(db: &Db, item_id: i64, provider: &str, value: &str) -> Result<()> {
    set_external_id_on(&mut *db.pool().acquire().await?, item_id, provider, value).await
}

/// [`set_external_id`] on the caller's connection.
pub(crate) async fn set_external_id_on(
    conn: &mut SqliteConnection,
    item_id: i64,
    provider: &str,
    value: &str,
) -> Result<()> {
    sqlx::query(
        "INSERT INTO item_external_ids (item_id, provider, value) VALUES (?, ?, ?)
         ON CONFLICT (item_id, provider) DO UPDATE SET value = excluded.value",
    )
    .bind(item_id)
    .bind(provider)
    .bind(value)
    .execute(&mut *conn)
    .await?;
    Ok(())
}

pub async fn external_ids(db: &Db, item_id: i64) -> Result<Vec<(String, String)>> {
    Ok(sqlx::query_as(
        "SELECT provider, value FROM item_external_ids WHERE item_id = ? ORDER BY provider",
    )
    .bind(item_id)
    .fetch_all(db.pool())
    .await?)
}

/// A title to find by its external ids: a movie or a series that has any of `ids`
/// (provider, value).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExternalMatch {
    pub kind: ItemKind,
    pub ids: Vec<(String, String)>,
}

/// For each of `wanted`, in order, the lowest id of a top-level title (movie or series) of
/// that kind, in `libraries` (`None`: any), with any of its ids; `None` when there is none.
/// The kind is part of the match: TMDB numbers movies and series separately. One statement
/// for the whole list.
pub async fn match_external(
    db: &Db,
    libraries: Option<&[i64]>,
    wanted: &[ExternalMatch],
) -> Result<Vec<Option<i64>>> {
    let mut found = vec![None; wanted.len()];
    let pairs = wanted
        .iter()
        .enumerate()
        .flat_map(|(n, w)| w.ids.iter().map(move |(p, v)| (n, w.kind, p, v)));
    let mut qb = QueryBuilder::<Sqlite>::new("WITH wanted (n, kind, provider, value) AS (");
    let mut any = false;
    for (n, kind, provider, value) in pairs {
        qb.push(if any { ", " } else { "VALUES " });
        any = true;
        qb.push("(")
            .push_bind(n as i64)
            .push(", ")
            .push_bind(kind.as_str())
            .push(", ")
            .push_bind(provider.as_str())
            .push(", ")
            .push_bind(value.as_str())
            .push(")");
    }
    if !any {
        return Ok(found);
    }
    qb.push(
        ") SELECT w.n, MIN(i.id) FROM wanted w
         JOIN item_external_ids e ON e.provider = w.provider AND e.value = w.value
         JOIN items i ON i.id = e.item_id
         WHERE i.kind = w.kind AND i.kind IN ('movie', 'series') AND i.missing_since IS NULL",
    );
    push_library_filter(&mut qb, libraries);
    qb.push(" GROUP BY w.n");
    let rows: Vec<(i64, i64)> = qb.build_query_as().fetch_all(db.pool()).await?;
    for (n, id) in rows {
        if let Some(slot) = usize::try_from(n).ok().and_then(|n| found.get_mut(n)) {
            *slot = Some(id);
        }
    }
    Ok(found)
}

// ---- the scanner's batch ------------------------------------------------------------------

/// The scanner's writes for one title (a movie, or a series with its seasons and
/// episodes): items, the ids in their names, files and sidecar subtitle sets, in one
/// `BEGIN IMMEDIATE` transaction. Nothing is written unless [`Self::commit`] is reached;
/// dropped before that, the batch rolls back.
///
/// The batch holds a connection: call no other function of this crate while it is open.
pub struct ScanBatch {
    tx: Transaction<'static, Sqlite>,
}

impl ScanBatch {
    pub async fn begin(db: &Db) -> Result<Self> {
        Ok(Self {
            tx: db.pool().begin_with("BEGIN IMMEDIATE").await?,
        })
    }

    /// [`upsert_scanned`] in the batch.
    pub async fn upsert_scanned(&mut self, item: &ScannedItem<'_>) -> Result<(i64, bool)> {
        upsert_scanned_on(&mut self.tx, item).await
    }

    /// Before a movie or an episode is written: gives its identity to the item of the same
    /// library and kind that one of its files (at `paths`) belongs to, so the
    /// [`Self::upsert_scanned`] that follows updates that item instead of making a new one.
    ///
    /// An item that has the identity already keeps it when one of the files is its own, or
    /// when none of them belongs to an item yet (a new copy of a known title). Otherwise the
    /// files' own item takes the identity over, so it isn't left without a file. The former
    /// holder keeps everything else, and is found again by its files.
    ///
    /// An item whose identity is among `planned`, the identities the scan is writing, stays
    /// what it is. That includes one that took a new identity earlier in the scan: of two
    /// titles whose files belong to one item, the first written gets it.
    ///
    /// Returns the item that took the identity, with the one it had before.
    pub async fn follow_file(
        &mut self,
        item: &ScannedItem<'_>,
        paths: &[String],
        planned: &HashSet<&str>,
    ) -> Result<Option<(i64, String)>> {
        let holder: Option<i64> =
            sqlx::query_scalar("SELECT id FROM items WHERE library_id = ? AND identity = ?")
                .bind(item.library_id)
                .bind(item.identity)
                .fetch_optional(&mut *self.tx)
                .await?;
        let mut follower = None;
        for path in paths {
            let owner: Option<(i64, String)> = sqlx::query_as(
                "SELECT i.id, i.identity FROM media_files f JOIN items i ON i.id = f.item_id
                 WHERE f.path = ? AND i.library_id = ? AND i.kind = ?",
            )
            .bind(path)
            .bind(item.library_id)
            .bind(item.kind.as_str())
            .fetch_optional(&mut *self.tx)
            .await?;
            let Some((id, held)) = owner else {
                continue;
            };
            if Some(id) == holder {
                return Ok(None);
            }
            if follower.is_none() && !planned.contains(held.as_str()) {
                follower = Some((id, held));
            }
        }
        let Some((id, former)) = follower else {
            return Ok(None);
        };
        // The holder first: an identity belongs to one item of a library at a time. What it
        // gets instead is no title's, so a file of its own can take it along again.
        for (identity, id) in holder
            .map(|id| (format!("displaced:{id}"), id))
            .into_iter()
            .chain([(item.identity.to_owned(), id)])
        {
            sqlx::query("UPDATE items SET identity = ? WHERE id = ?")
                .bind(identity)
                .bind(id)
                .execute(&mut *self.tx)
                .await?;
        }
        Ok(Some((id, former)))
    }

    /// Drops what was fetched for an item that turned out to be another title, so that the
    /// scan's title counts and the next refresh looks it up afresh.
    pub async fn forget_metadata(&mut self, id: i64) -> Result<()> {
        forget_metadata_on(&mut self.tx, &[id]).await?;
        Ok(())
    }

    /// Stores the ids in a title's folder or file name (`(provider, id)`), in place of the
    /// ones of the scan before. The ids of the entry the title is matched with are a
    /// refresh's to write ([`crate::matches`]).
    pub async fn set_name_ids(
        &mut self,
        item_id: i64,
        ids: impl Iterator<Item = (&str, &str)>,
    ) -> Result<()> {
        sqlx::query("DELETE FROM item_name_ids WHERE item_id = ?")
            .bind(item_id)
            .execute(&mut *self.tx)
            .await?;
        for (provider, value) in ids {
            sqlx::query("INSERT INTO item_name_ids (item_id, provider, value) VALUES (?, ?, ?)")
                .bind(item_id)
                .bind(provider)
                .bind(value)
                .execute(&mut *self.tx)
                .await?;
        }
        Ok(())
    }

    /// [`crate::media::upsert_file`] in the batch.
    pub async fn upsert_file(
        &mut self,
        item_id: i64,
        path: &str,
        size: i64,
        mtime_ms: i64,
    ) -> Result<(i64, FileChange)> {
        upsert_file_on(&mut self.tx, item_id, path, size, mtime_ms).await
    }

    /// [`crate::media::set_external_subtitles`] in the batch.
    pub async fn set_external_subtitles(
        &mut self,
        file_id: i64,
        subs: &[NewExternalSubtitle],
    ) -> Result<()> {
        set_external_subtitles_on(&mut self.tx, file_id, subs).await
    }

    pub async fn commit(self) -> Result<()> {
        self.tx.commit().await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::filter::{FilterExpr, FilterRule};
    use crate::images::set_image;
    use crate::media::{
        file, files_for_item, files_needing_keyframes, files_needing_probe, index_progress,
        library_file_paths, upsert_file,
    };
    use crate::test_support::{self, add_video, movie_with_video, scanned, titles};
    use truckbed_core::model::{BuiltinRole, ImageKind, LibraryKind};

    #[test]
    fn sort_titles_drop_articles() {
        assert_eq!(sort_title("The Matrix"), "matrix");
        assert_eq!(sort_title("A Quiet Place"), "quiet place");
        assert_eq!(sort_title("The"), "the");
        assert_eq!(sort_title("Alien"), "alien");
    }

    #[test]
    fn sort_titles_fold_accents_and_sort_numbers_naturally() {
        assert_eq!(sort_title("Élite"), "elite");
        assert_eq!(sort_title("Amélie"), sort_title("Amelie"));
        assert!(sort_title("Part 2") < sort_title("Part 10"));
        assert!(sort_title("2001: A Space Odyssey") > sort_title("10 Things I Hate About You"));
        assert_eq!(sort_title("Ocean's 008"), sort_title("Ocean's 8"));
        // Idempotent: upgrade_sort_titles recomputes keys from keys.
        for t in ["The Matrix", "Élite", "Part 10", "A", "The The"] {
            assert_eq!(sort_title(&sort_title(t)), sort_title(t), "{t}");
        }
    }

    #[tokio::test]
    async fn sort_key_upgrade_runs_once() {
        let db = test_support::db().await;
        let lib = test_support::library(&db, LibraryKind::Movies).await;
        let (id, _) = upsert_scanned(&db, &scanned(lib, ItemKind::Movie, "m:1", "Part 2"))
            .await
            .unwrap();
        // A key from the old rules.
        sqlx::query("UPDATE items SET sort_title = 'part 2' WHERE id = ?")
            .bind(id)
            .execute(db.pool())
            .await
            .unwrap();
        assert_eq!(upgrade_sort_titles(&db).await.unwrap(), 1);
        assert_eq!(
            get(&db, id).await.unwrap().unwrap().sort_title,
            "part 00000002"
        );
        assert_eq!(
            upgrade_sort_titles(&db).await.unwrap(),
            0,
            "second run is a no-op"
        );
    }

    /// Search, a library's search and the filter builder's title rule find titles whatever the
    /// case and accents, on both sides, and take `%` and `_` as themselves.
    #[tokio::test]
    async fn titles_are_found_without_regard_to_case_and_accents() {
        let db = test_support::db().await;
        let user = test_support::user(&db, "u", BuiltinRole::Default).await;
        let lib = test_support::library(&db, LibraryKind::Movies).await;
        for title in [
            "Amélie",
            "Élite",
            "Матрица",
            "ΑΘΗΝΑ",
            "100% Wolf",
            "Room 100",
        ] {
            let identity = format!("movie:{title}");
            upsert_scanned(&db, &scanned(lib, ItemKind::Movie, &identity, title))
                .await
                .unwrap();
        }
        // One whose title came from metadata.
        let (id, _) = upsert_scanned(&db, &scanned(lib, ItemKind::Movie, "movie:x", "File"))
            .await
            .unwrap();
        let metadata = ItemMetadata {
            title: Some("Señorita Übermut".into()),
            ..Default::default()
        };
        set_metadata(&db, id, &metadata).await.unwrap();

        // The three ways to look for a text in titles.
        let all = async || -> Vec<(&str, Vec<String>)> {
            let mut answers = Vec::new();
            for text in [
                "amelie",
                "AMÉLIE",
                "élite",
                "elite",
                "матрица",
                "МАТРИЦА",
                "αθηνα",
                "0% w",
                "100_",
                "senorita",
                "ÜBER",
                "file",
                "\u{301}",
            ] {
                let names = |rows: Vec<ItemSummary>| -> Vec<String> {
                    rows.into_iter().map(|r| r.title).collect()
                };
                let found = names(search(&db, user, None, text, 50).await.unwrap());
                let list = async |query: ListQuery| {
                    let query = ListQuery { limit: 50, ..query };
                    names(list_top_level(&db, lib, user, &query).await.unwrap().0)
                };
                let listed = list(ListQuery {
                    search: Some(text.into()),
                    ..Default::default()
                })
                .await;
                let rule = |not| ListQuery {
                    expr: Some(FilterExpr::Rule(FilterRule::Title(text.into(), not))),
                    ..Default::default()
                };
                let ruled = list(rule(false)).await;
                if text != "\u{301}" {
                    assert_eq!(listed, found, "{text}");
                    assert_eq!(ruled, found, "{text}");
                    let others = list(rule(true)).await;
                    assert_eq!(others.len(), 7 - found.len(), "{text}: {others:?}");
                    assert!(others.iter().all(|t| !found.contains(t)), "{text}");
                }
                answers.push((text, found));
            }
            answers
        };
        let wanted = [
            ("amelie", "Amélie"),
            ("AMÉLIE", "Amélie"),
            ("élite", "Élite"),
            ("elite", "Élite"),
            ("матрица", "Матрица"),
            ("МАТРИЦА", "Матрица"),
            ("αθηνα", "ΑΘΗΝΑ"),
            ("0% w", "100% Wolf"),
            ("100_", ""),
            ("senorita", "Señorita Übermut"),
            ("ÜBER", "Señorita Übermut"),
            ("file", ""),
            ("\u{301}", ""),
        ]
        .map(|(text, title)| {
            let titles = Some(title.to_owned()).filter(|t| !t.is_empty());
            (text, titles.into_iter().collect::<Vec<_>>())
        });
        assert_eq!(all().await, wanted);

        // Titles stored before there were search keys get theirs at the next start.
        sqlx::query("UPDATE items SET search_title = NULL")
            .execute(db.pool())
            .await
            .unwrap();
        sqlx::query("UPDATE meta SET value = '2' WHERE key = 'sort_key_version'")
            .execute(db.pool())
            .await
            .unwrap();
        assert_eq!(
            search(&db, user, None, "wolf", 50).await.unwrap().len(),
            1,
            "found by its title until then"
        );
        assert_eq!(upgrade_sort_titles(&db).await.unwrap(), 7);
        assert_eq!(all().await, wanted);
        assert_eq!(upgrade_sort_titles(&db).await.unwrap(), 0);
    }

    #[tokio::test]
    async fn match_external_finds_visible_titles_of_the_kind() {
        let db = test_support::db().await;
        let movies = test_support::library(&db, LibraryKind::Movies).await;
        let shows = test_support::library(&db, LibraryKind::Shows).await;
        let add = |lib: i64, kind: ItemKind, parent: Option<i64>, identity: &'static str| {
            let db = db.clone();
            async move {
                let item = ScannedItem {
                    parent_id: parent,
                    ..scanned(lib, kind, identity, identity)
                };
                upsert_scanned(&db, &item).await.unwrap().0
            }
        };
        let dune = add(movies, ItemKind::Movie, None, "dune").await;
        let dune_copy = add(movies, ItemKind::Movie, None, "dune copy").await;
        let show = add(shows, ItemKind::Series, None, "show").await;
        let season = add(shows, ItemKind::Season, Some(show), "season").await;
        let episode = add(shows, ItemKind::Episode, Some(season), "episode").await;
        let film = add(movies, ItemKind::Movie, None, "film").await;
        for (item, provider, value) in [
            (dune, "tmdb", "438631"),
            (dune, "imdb", "tt1160419"),
            (dune_copy, "tmdb", "438631"),
            (show, "tmdb", "1399"),
            (season, "tmdb", "777"),
            (episode, "tmdb", "888"),
            (show, "tvdb", "121361"),
            // A movie with the series' TMDB number: a different title.
            (film, "tmdb", "1399"),
        ] {
            set_external_id(&db, item, provider, value).await.unwrap();
        }
        let want = |kind: ItemKind, ids: &[(&str, &str)]| ExternalMatch {
            kind,
            ids: ids
                .iter()
                .map(|(p, v)| ((*p).to_owned(), (*v).to_owned()))
                .collect(),
        };
        let all = |wanted: Vec<ExternalMatch>, libraries: Option<Vec<i64>>| {
            let db = db.clone();
            async move {
                match_external(&db, libraries.as_deref(), &wanted)
                    .await
                    .unwrap()
            }
        };

        assert_eq!(
            all(vec![], None).await,
            Vec::<Option<i64>>::new(),
            "empty input"
        );
        assert_eq!(
            all(vec![want(ItemKind::Movie, &[])], None).await,
            vec![None],
            "no ids, no match"
        );
        assert_eq!(
            all(
                vec![
                    want(ItemKind::Movie, &[("tmdb", "438631")]),
                    want(ItemKind::Movie, &[("tmdb", "1")]),
                    want(ItemKind::Series, &[("tmdb", "1399")]),
                ],
                None
            )
            .await,
            vec![Some(dune), None, Some(show)],
            "in order, the lowest id of two copies"
        );
        assert!(dune < dune_copy);
        assert_eq!(
            all(
                vec![want(
                    ItemKind::Movie,
                    &[("tmdb", "0"), ("imdb", "tt1160419")]
                )],
                None
            )
            .await,
            vec![Some(dune)],
            "any of several ids"
        );
        assert_eq!(
            all(
                vec![
                    want(ItemKind::Series, &[("tmdb", "438631")]),
                    want(ItemKind::Movie, &[("tmdb", "1399")]),
                    want(ItemKind::Series, &[("tmdb", "1399")]),
                ],
                None
            )
            .await,
            vec![None, Some(film), Some(show)],
            "a movie's number isn't a series' and the other way round"
        );
        assert_eq!(
            all(
                vec![
                    want(ItemKind::Series, &[("tmdb", "777")]),
                    want(ItemKind::Series, &[("tmdb", "888")]),
                ],
                None
            )
            .await,
            vec![None, None],
            "seasons and episodes aren't matched"
        );
        let both = || {
            vec![
                want(ItemKind::Movie, &[("imdb", "tt1160419")]),
                want(ItemKind::Series, &[("tvdb", "121361")]),
            ]
        };
        assert_eq!(all(both(), Some(vec![shows])).await, vec![None, Some(show)]);
        assert_eq!(
            all(both(), Some(vec![movies])).await,
            vec![Some(dune), None]
        );
        assert_eq!(
            all(both(), Some(vec![])).await,
            vec![None, None],
            "no libraries"
        );
    }

    #[tokio::test]
    async fn clearing_metadata_refreshed_reaches_the_whole_subtree() {
        let db = test_support::db().await;
        let lib = test_support::library(&db, truckbed_core::model::LibraryKind::Shows).await;
        let insert = async |parent: Option<i64>, kind: &str, name: &str| -> i64 {
            sqlx::query_scalar(
                "INSERT INTO items (library_id, parent_id, kind, identity, title, sort_title,
                     metadata_refreshed_at, created_at, updated_at)
                 VALUES (?, ?, ?, ?, ?, ?, 1, 0, 0) RETURNING id",
            )
            .bind(lib)
            .bind(parent)
            .bind(kind)
            .bind(name)
            .bind(name)
            .bind(name)
            .fetch_one(db.pool())
            .await
            .unwrap()
        };
        let show = insert(None, "series", "show").await;
        let s1 = insert(Some(show), "season", "s1").await;
        let e1 = insert(Some(s1), "episode", "e1").await;
        let s2 = insert(Some(show), "season", "s2").await;
        let e2 = insert(Some(s2), "episode", "e2").await;
        let other = insert(None, "series", "other").await;
        let cleared = || async {
            let ids: Vec<i64> = sqlx::query_scalar(
                "SELECT id FROM items WHERE metadata_wanted AND metadata_refreshed_at = 1
                 ORDER BY id",
            )
            .fetch_all(db.pool())
            .await
            .unwrap();
            ids
        };

        assert_eq!(
            clear_metadata_refreshed(&db, s1, false).await.unwrap(),
            [s1]
        );
        assert_eq!(cleared().await, [s1]);
        assert_eq!(
            clear_metadata_refreshed(&db, show, true).await.unwrap(),
            [show, s1, s2, e1, e2],
            "parents before children"
        );
        assert_eq!(cleared().await, [show, s1, e1, s2, e2]);
        assert!(!cleared().await.contains(&other));
        assert!(
            clear_metadata_refreshed(&db, 9_999, true)
                .await
                .unwrap()
                .is_empty()
        );
    }

    #[tokio::test]
    async fn watched_follows_the_list_condition() {
        let db = test_support::db().await;
        let user = test_support::user(&db, "ann", truckbed_core::model::BuiltinRole::Admin).await;
        let lib = test_support::library(&db, truckbed_core::model::LibraryKind::Shows).await;
        let insert = async |parent: Option<i64>, kind: &str, name: &str| -> i64 {
            sqlx::query_scalar(
                "INSERT INTO items (library_id, parent_id, kind, identity, title, sort_title,
                     created_at, updated_at)
                 VALUES (?, ?, ?, ?, ?, ?, 0, 0) RETURNING id",
            )
            .bind(lib)
            .bind(parent)
            .bind(kind)
            .bind(name)
            .bind(name)
            .bind(name)
            .fetch_one(db.pool())
            .await
            .unwrap()
        };
        let show = insert(None, "series", "show").await;
        let season = insert(Some(show), "season", "s1").await;
        let episode = insert(Some(season), "episode", "e1").await;
        let empty = insert(Some(show), "season", "s2").await;
        assert_eq!(watched(&db, show, user).await.unwrap(), Some(false));
        crate::user_data::set_played(&db, user, episode, true)
            .await
            .unwrap();
        assert_eq!(watched(&db, episode, user).await.unwrap(), Some(true));
        assert_eq!(watched(&db, season, user).await.unwrap(), Some(true));
        assert_eq!(
            watched(&db, empty, user).await.unwrap(),
            Some(false),
            "nothing to watch"
        );
        assert_eq!(
            watched(&db, show, user).await.unwrap(),
            Some(true),
            "its only episode is watched"
        );
        assert_eq!(watched(&db, 9_999, user).await.unwrap(), None);
    }

    #[tokio::test]
    async fn genre_sections_group_titles_case_insensitively() {
        let db = test_support::db().await;
        let user = test_support::user(&db, "u", BuiltinRole::Default).await;
        let lib = test_support::library(&db, LibraryKind::Movies).await;
        let mut ids = std::collections::HashMap::new();
        for (title, genres) in [
            ("A", vec!["Drama", "Sci-Fi"]),
            ("B", vec!["sci-fi"]),
            ("C", vec!["Comedy", "comedy"]),
            ("D", vec![]),
            ("E", vec!["Drama"]),
        ] {
            let identity = format!("movie:{title}");
            let (id, _) = upsert_scanned(&db, &scanned(lib, ItemKind::Movie, &identity, title))
                .await
                .unwrap();
            set_metadata(
                &db,
                id,
                &ItemMetadata {
                    genres: Some(genres.into_iter().map(Into::into).collect()),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
            ids.insert(title, id);
        }
        crate::user_data::set_played(&db, user, ids["E"], true)
            .await
            .unwrap();
        let section = |genre: Option<&str>, count| GenreCount {
            genre: genre.map(Into::into),
            count,
        };
        let (sections, total) = genre_sections(&db, lib, user, &ListQuery::default())
            .await
            .unwrap();
        assert_eq!(total, 5);
        assert_eq!(
            sections,
            [
                section(Some("Comedy"), 1),
                section(Some("Drama"), 2),
                section(Some("Sci-Fi"), 2),
                section(None, 1),
            ],
            "one section per genre whatever its case, spelled capitals first; no genre last"
        );
        // The view's filters apply; its genre and paging don't.
        let unwatched = ListQuery {
            played: Some(false),
            genre: Some(GenreSection::Without),
            limit: 1,
            ..Default::default()
        };
        let (sections, total) = genre_sections(&db, lib, user, &unwatched).await.unwrap();
        assert_eq!(total, 4);
        assert_eq!(sections[1], section(Some("Drama"), 1));

        let in_section = |genre| ListQuery {
            genre: Some(genre),
            ..Default::default()
        };
        assert_eq!(
            titles(
                &db,
                lib,
                user,
                in_section(GenreSection::Named("SCI-FI".into()))
            )
            .await,
            ["A", "B"]
        );
        assert_eq!(
            titles(
                &db,
                lib,
                user,
                in_section(GenreSection::Named("Comedy".into()))
            )
            .await,
            ["C"],
            "a title is listed once even when it names a genre twice"
        );
        assert_eq!(
            titles(&db, lib, user, in_section(GenreSection::Without)).await,
            ["D"]
        );
    }

    #[tokio::test]
    async fn similar_by_shared_genres() {
        let db = test_support::db().await;
        let user = test_support::user(&db, "u", BuiltinRole::Default).await;
        let lib = test_support::library(&db, LibraryKind::Movies).await;
        let mut ids = vec![];
        for (title, genres) in [
            ("Alien", vec!["Horror", "Science Fiction"]),
            ("Aliens", vec!["Action", "Science Fiction", "Horror"]),
            ("Arrival", vec!["Science Fiction", "Drama"]),
            ("Notting Hill", vec!["Romance"]),
        ] {
            let (id, _) = upsert_scanned(&db, &scanned(lib, ItemKind::Movie, title, title))
                .await
                .unwrap();
            set_metadata(
                &db,
                id,
                &ItemMetadata {
                    genres: Some(genres.into_iter().map(Into::into).collect()),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
            ids.push(id);
        }
        let got: Vec<i64> = similar(&db, ids[0], user, None, 10)
            .await
            .unwrap()
            .into_iter()
            .map(|s| s.id)
            .collect();
        assert_eq!(
            got,
            vec![ids[1], ids[2]],
            "two shared genres first; no overlap excluded"
        );
        assert!(
            similar(&db, ids[0], user, Some(&[]), 10)
                .await
                .unwrap()
                .is_empty()
        );
    }

    #[tokio::test]
    async fn upsert_is_idempotent_and_keeps_metadata_titles() {
        let db = test_support::db().await;
        let lib = test_support::library(&db, LibraryKind::Movies).await;
        let item = scanned(lib, ItemKind::Movie, "movie:/m/Alien", "Alien");
        let (id, created) = upsert_scanned(&db, &item).await.unwrap();
        assert!(created);
        let (again, created) = upsert_scanned(&db, &item).await.unwrap();
        assert_eq!((again, created), (id, false));

        set_metadata(
            &db,
            id,
            &ItemMetadata {
                title: Some("Alien (Director's Cut)".into()),
                genres: Some(vec!["Horror".into()]),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        upsert_scanned(&db, &item).await.unwrap();
        let stored = get(&db, id).await.unwrap().unwrap();
        assert_eq!(
            stored.title, "Alien (Director's Cut)",
            "rescan keeps metadata title"
        );
        assert_eq!(stored.genres, vec!["Horror"]);
    }

    #[tokio::test]
    async fn browse_with_watch_state_and_access_filter() {
        let db = test_support::db().await;
        let user = test_support::user(&db, "u", BuiltinRole::Default).await;
        let lib = test_support::library(&db, LibraryKind::Shows).await;

        let (series, _) =
            upsert_scanned(&db, &scanned(lib, ItemKind::Series, "series:s", "The Show"))
                .await
                .unwrap();
        let mut season = scanned(lib, ItemKind::Season, "season:1", "Season 1");
        season.parent_id = Some(series);
        season.index_number = Some(1);
        let (season, _) = upsert_scanned(&db, &season).await.unwrap();
        let mut episodes = vec![];
        for n in [2, 1] {
            let identity = format!("episode:{n}");
            let mut ep = scanned(lib, ItemKind::Episode, &identity, "Ep");
            ep.parent_id = Some(season);
            ep.index_number = Some(n);
            episodes.push(upsert_scanned(&db, &ep).await.unwrap().0);
        }
        set_image(&db, series, ImageKind::Poster, "/p.jpg", "local")
            .await
            .unwrap();

        crate::user_data::set_played(&db, user, episodes[0], true)
            .await
            .unwrap();
        crate::user_data::set_progress(&db, user, episodes[1], 145_000, Some(600_000))
            .await
            .unwrap();

        let (top, total) = list_top_level(
            &db,
            lib,
            user,
            &ListQuery {
                limit: 50,
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert_eq!(total, 1);
        assert_eq!(top[0].title, "The Show");
        assert!(top[0].poster_tag.is_some());
        assert_eq!(top[0].child_count, 1);
        assert_eq!(top[0].unplayed_count, 1);

        let eps = children(&db, season, user).await.unwrap();
        assert_eq!(
            eps.iter()
                .map(|e| e.summary.index_number)
                .collect::<Vec<_>>(),
            vec![Some(1), Some(2)]
        );
        assert!(eps[1].summary.played);
        assert_eq!(eps[0].summary.position_ms, 145_000);

        let resume_all = resume(&db, user, None, None, 10).await.unwrap();
        assert_eq!(resume_all.len(), 1);
        assert!(
            resume(&db, user, Some(&[]), None, 10)
                .await
                .unwrap()
                .is_empty()
        );
        // Only titles played since a time: played two weeks ago, it's out of the last week.
        let two_weeks = 14 * 86_400_000;
        sqlx::query("UPDATE user_item_data SET last_played_at = ? WHERE item_id = ?")
            .bind(now_ms() - two_weeks)
            .bind(episodes[1])
            .execute(db.pool())
            .await
            .unwrap();
        let week_ago = now_ms() - two_weeks / 2;
        assert!(
            resume(&db, user, None, Some(week_ago), 10)
                .await
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            resume(&db, user, None, Some(week_ago - two_weeks), 10)
                .await
                .unwrap()
                .len(),
            1
        );
        assert_eq!(latest(&db, user, Some(&[lib]), 10).await.unwrap().len(), 1);

        let (none, total) = list_top_level(
            &db,
            lib,
            user,
            &ListQuery {
                limit: 50,
                search: Some("100%".into()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert!(none.is_empty() && total == 0, "LIKE wildcards are escaped");

        let chain = ancestors(&db, episodes[0]).await.unwrap();
        assert_eq!(
            chain.iter().map(|i| i.id).collect::<Vec<_>>(),
            vec![season, series]
        );
    }

    /// A title without a file on disk is in no answer to a user, and the scanner still finds
    /// it. What is on disk alone counts for the titles that stay.
    #[tokio::test]
    async fn missing_titles_and_files_are_left_out() {
        let db = test_support::db().await;
        let user = test_support::user(&db, "u", BuiltinRole::Default).await;
        let lib = test_support::library(&db, LibraryKind::Movies).await;
        let uhd = (3840, 2160, "hevc", Some("hdr10"));
        let gone = movie_with_video(&db, lib, "Gone", 500, uhd).await;
        let kept = movie_with_video(&db, lib, "Kept", 100, (1280, 720, "h264", None)).await;
        for id in [gone, kept] {
            let genres = ItemMetadata {
                genres: Some(vec![
                    if id == gone { "Lost" } else { "Found" }.into(),
                    "Both".into(),
                ]),
                ..Default::default()
            };
            set_metadata(&db, id, &genres).await.unwrap();
            set_external_id(&db, id, "tmdb", &id.to_string())
                .await
                .unwrap();
            crate::user_data::set_progress(&db, user, id, 400_000, Some(1_000_000))
                .await
                .unwrap();
        }
        // The kept movie also had a better version, which is gone too.
        let (better, _) = upsert_file(&db, kept, "/m/Kept 4K.mkv", 900, 1)
            .await
            .unwrap();
        add_video(&db, kept, "/m/Kept 1080p.mkv", (1920, 1080)).await;
        let paths = library_file_paths(&db, lib).await.unwrap();
        let id_of = |path: &str| paths.iter().find(|(_, p)| p == path).unwrap().0;
        let vanished = [id_of("/m/Gone.mkv"), better, id_of("/m/Kept 1080p.mkv")];
        clear_library_metadata_refreshed(&db, lib).await.unwrap();

        let ids = |rows: Vec<ItemSummary>| -> Vec<i64> {
            let mut ids: Vec<i64> = rows.iter().map(|r| r.id).collect();
            ids.sort_unstable();
            ids
        };
        // Everything that answers with titles, as `(query, ids)`.
        let answers = async || -> Vec<(&str, Vec<i64>)> {
            let query = ListQuery {
                limit: 50,
                ..Default::default()
            };
            let (page, total) = list_top_level(&db, lib, user, &query).await.unwrap();
            assert_eq!(total, page.len() as i64);
            let wanted = [gone, kept].map(|id| ExternalMatch {
                kind: ItemKind::Movie,
                ids: vec![("tmdb".into(), id.to_string())],
            });
            let mut answers = vec![
                ("list", ids(page)),
                (
                    "ids",
                    list_top_level_ids(&db, lib, user, &query).await.unwrap(),
                ),
                ("latest", ids(latest(&db, user, None, 50).await.unwrap())),
                (
                    "resume",
                    ids(resume(&db, user, None, None, 50).await.unwrap()),
                ),
                (
                    "search",
                    ids(search(&db, user, None, "e", 50).await.unwrap()),
                ),
                (
                    "match",
                    match_external(&db, None, &wanted)
                        .await
                        .unwrap()
                        .into_iter()
                        .flatten()
                        .collect(),
                ),
                (
                    "metadata",
                    needing_metadata(&db, lib)
                        .await
                        .unwrap()
                        .iter()
                        .map(|i| i.id)
                        .collect(),
                ),
            ];
            let (mut summaries, mut watch) = (vec![], vec![]);
            for id in [gone, kept] {
                summaries.extend(summary(&db, id, user).await.unwrap().map(|s| s.id));
                watch.extend(watched(&db, id, user).await.unwrap().map(|_| id));
            }
            answers.push(("summary", summaries));
            answers.push(("watched", watch));
            for (_, ids) in &mut answers {
                ids.sort_unstable();
            }
            answers
        };
        for (query, ids) in answers().await {
            assert_eq!(ids, [gone, kept], "{query}, before");
        }
        assert_eq!(
            ids(similar(&db, kept, user, None, 50).await.unwrap()),
            [gone]
        );
        assert_eq!(missing_count(&db, lib).await.unwrap(), 0);

        let removed = settle_missing(&db, lib, &vanished, 7, 1).await.unwrap();
        assert_eq!(removed, Vec::<i64>::new());
        for (query, ids) in answers().await {
            assert_eq!(ids, [kept], "{query}");
        }
        assert_eq!(
            ids(similar(&db, kept, user, None, 50).await.unwrap()),
            Vec::<i64>::new()
        );
        assert_eq!(missing_count(&db, lib).await.unwrap(), 1);
        assert_eq!(genres(&db, lib).await.unwrap(), ["Both", "Found"]);
        let (sections, total) = genre_sections(&db, lib, user, &ListQuery::default())
            .await
            .unwrap();
        assert_eq!((sections.len(), total), (2, 1));
        assert_eq!(
            filter_options(&db, lib).await.unwrap(),
            (vec!["h264".to_owned()], vec![Resolution::Hd], false)
        );

        // The kept movie is what is left of it.
        let row = summary(&db, kept, user).await.unwrap().unwrap();
        assert_eq!((row.total_size, row.video_height), (100, Some(720)));
        assert_eq!(files_for_item(&db, kept).await.unwrap().len(), 1);
        assert!(file(&db, better).await.unwrap().is_none());
        assert!(files_needing_probe(&db, lib).await.unwrap().is_empty());
        assert_eq!(files_needing_keyframes(&db, lib).await.unwrap().len(), 1);
        assert_eq!(index_progress(&db).await.unwrap().files, 1);

        // The scanner sees everything, and a file that is back brings its title back.
        assert_eq!(library_file_paths(&db, lib).await.unwrap().len(), 4);
        assert_eq!(
            get(&db, gone).await.unwrap().unwrap().missing_since,
            Some(7)
        );
        upsert_file(&db, gone, "/m/Gone.mkv", 500, 1).await.unwrap();
        settle_missing(&db, lib, &[], 9, 1).await.unwrap();
        assert_eq!(get(&db, gone).await.unwrap().unwrap().missing_since, None);
        for (query, ids) in answers().await {
            assert_eq!(ids, [gone, kept], "{query}, after");
        }
    }
}
