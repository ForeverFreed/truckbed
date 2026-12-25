//! `items` and everything hanging off them: external ids, images, media files, streams and
//! external subtitles.

use std::collections::HashSet;

use sqlx::{AssertSqlSafe, FromRow, QueryBuilder, Sqlite, SqliteConnection, Transaction};
use truckbed_core::model::{ImageKind, ItemKind, StreamKind};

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

/// Sort key derived from a title (DESIGN.md §6):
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
/// Returns `(id, created)`. Titles from metadata are never overwritten by a rescan.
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
            year, index_number, index_number_end, path, created_at, updated_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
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
            forget_metadata_on(conn, id).await?;
        }
    }
    let id: i64 = sqlx::query_scalar(
        "UPDATE items SET
            parent_id = ?, path = ?, index_number = ?, index_number_end = ?, missing_since = NULL,
            title      = CASE WHEN metadata_refreshed_at IS NULL THEN ? ELSE title END,
            sort_title = CASE WHEN metadata_refreshed_at IS NULL THEN ? ELSE sort_title END,
            search_title = CASE WHEN metadata_refreshed_at IS NULL THEN ? ELSE search_title END,
            year       = CASE WHEN metadata_refreshed_at IS NULL THEN ? ELSE year END,
            updated_at = ?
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
    .bind(now)
    .bind(item.library_id)
    .bind(item.identity)
    .fetch_one(&mut *conn)
    .await?;
    Ok((id, false))
}

/// Drops what was fetched for an item, so that the scan's title counts and the next refresh
/// looks the item up afresh. Its files, local artwork and watch state stay.
async fn forget_metadata_on(conn: &mut SqliteConnection, id: i64) -> Result<()> {
    sqlx::query(
        "UPDATE items SET original_title = NULL, overview = NULL, tagline = NULL,
            premiere_date = NULL, runtime_ms = NULL, community_rating = NULL,
            official_rating = NULL, genres = '[]', studios = '[]', metadata_refreshed_at = NULL
         WHERE id = ?",
    )
    .bind(id)
    .execute(&mut *conn)
    .await?;
    for sql in [
        "DELETE FROM item_external_ids WHERE item_id = ?",
        "DELETE FROM item_images WHERE item_id = ? AND source != 'local'",
    ] {
        sqlx::query(sql).bind(id).execute(&mut *conn).await?;
    }
    Ok(())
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

pub async fn set_metadata(db: &Db, id: i64, m: &ItemMetadata) -> Result<()> {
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
    .execute(db.pool())
    .await?;
    Ok(())
}

/// Ids as a JSON array, for `IN (SELECT value FROM json_each(?))`.
fn json_ids(ids: &[i64]) -> Result<String> {
    serde_json::to_string(ids).map_err(|e| crate::DbError::Corrupt(e.to_string()))
}

/// Has an item's metadata, and with `descendants` that of everything below it, fetched again:
/// now by the caller, or else by the next scan. Until that succeeds the items keep what they
/// have, their titles included. Returns the ids to refresh, parents before
/// children (the item first); empty when there is no such item. Missing ones aren't among
/// them: they are refreshed when they are back.
pub async fn clear_metadata_refreshed(db: &Db, id: i64, descendants: bool) -> Result<Vec<i64>> {
    let mut tx = db.pool().begin_with("BEGIN IMMEDIATE").await?;
    let subtree: Vec<(i64, bool)> = sqlx::query_as(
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
    .fetch_all(&mut *tx)
    .await?;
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SortBy {
    #[default]
    Title,
    DateAdded,
    /// The premiere date; a title with only a year counts as that year's 1 January.
    ReleaseDate,
    Rating,
    Runtime,
    Size,
    /// The picture size: the resolution class (as the filter chips and badges count it), then
    /// the width, then the height, of the largest video among the title's files (a series:
    /// among its episodes'). Ascending puts the smallest first.
    Resolution,
}

/// Which titles of a library view a genre section shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GenreSection {
    /// Titles with this genre, compared case-insensitively (ASCII letters, as SQLite's
    /// `NOCASE` does).
    Named(String),
    /// Titles without any genre.
    Without,
}

/// Resolution classes for filtering. Width counts too, so a 1920×800 scope film is 1080p.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Resolution {
    Sd,
    Hd,
    FullHd,
    Uhd,
}

impl Resolution {
    /// SQL condition on `q.video_width`/`q.video_height` (the summary columns).
    fn condition(self) -> &'static str {
        match self {
            Resolution::Uhd => "(q.video_width >= 3200 OR q.video_height >= 2000)",
            Resolution::FullHd => {
                "((q.video_width >= 1800 OR q.video_height >= 1000) AND NOT (q.video_width >= 3200 OR q.video_height >= 2000))"
            }
            Resolution::Hd => {
                "((q.video_width >= 1200 OR q.video_height >= 700) AND NOT (q.video_width >= 1800 OR q.video_height >= 1000))"
            }
            Resolution::Sd => {
                "(q.video_height IS NOT NULL AND q.video_width < 1200 AND q.video_height < 700)"
            }
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct ListQuery {
    pub sort: SortBy,
    pub descending: bool,
    pub search: Option<String>,
    /// Watched (`true`) or not yet watched (`false`); series count as watched when every
    /// episode is.
    pub played: Option<bool>,
    /// Any of these classes.
    pub resolutions: Vec<Resolution>,
    /// Any of these video codecs (ffprobe names, e.g. `hevc`).
    pub video_codecs: Vec<String>,
    pub hdr: Option<bool>,
    pub added_within_days: Option<i64>,
    pub min_size: Option<i64>,
    pub max_size: Option<i64>,
    pub missing_metadata: Option<bool>,
    /// The "More filters" builder's rules (DESIGN.md §10), on top of the chips above.
    pub expr: Option<FilterExpr>,
    /// Only one genre section's titles (grouping by genre).
    pub genre: Option<GenreSection>,
    pub limit: i64,
    pub offset: i64,
}

/// Advanced filters (DESIGN.md §10): rules joined by AND or OR, groups nested inside groups.
#[derive(Debug, Clone, PartialEq)]
pub enum FilterExpr {
    /// Every part matches (an empty list matches everything).
    All(Vec<FilterExpr>),
    /// At least one part matches (an empty list matches everything too: no rule, no limit).
    Any(Vec<FilterExpr>),
    Rule(FilterRule),
}

/// Comparison of a number: equal, not equal, greater than, less than.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cmp {
    Eq,
    Ne,
    Gt,
    Lt,
}

impl Cmp {
    fn sql(self) -> &'static str {
        match self {
            Cmp::Eq => " = ",
            Cmp::Ne => " != ",
            Cmp::Gt => " > ",
            Cmp::Lt => " < ",
        }
    }
}

/// One rule of the filter builder. `bool`s on text rules mean "doesn't" (negated); a negated
/// rule also matches items with no value at all (no codec, no year...).
#[derive(Debug, Clone, PartialEq)]
pub enum FilterRule {
    /// Title contains, without regard to case and accents.
    Title(String, bool),
    Year(Cmp, i64),
    Rating(Cmp, f64),
    RuntimeMinutes(Cmp, i64),
    Resolution(Resolution, bool),
    /// Video codec (ffprobe name).
    Codec(String, bool),
    Genre(String, bool),
    Hdr(bool),
    /// `Lt`: added less than N days ago; `Gt`: more than N days ago.
    AddedDays(Cmp, i64),
    SizeBytes(Cmp, i64),
    Played(bool),
    MissingMetadata(bool),
}

/// The time `days` days ago in epoch ms; negative counts as zero, and a huge count stops at the
/// smallest time instead of overflowing.
fn days_ago_ms(days: i64) -> i64 {
    now_ms().saturating_sub(days.max(0).saturating_mul(86_400_000))
}

/// Watched (`true`) or not, on the summary columns: a series is watched when every episode is.
fn played_condition(played: bool) -> &'static str {
    if played {
        "((q.kind IN ('series', 'season') AND q.child_count > 0 AND q.unplayed_count = 0)
          OR (q.kind NOT IN ('series', 'season') AND q.played = 1))"
    } else {
        "((q.kind IN ('series', 'season') AND (q.unplayed_count > 0 OR q.child_count = 0))
          OR (q.kind NOT IN ('series', 'season') AND q.played = 0))"
    }
}

impl FilterExpr {
    /// Pushes the expression as one parenthesized SQL condition on the summary columns.
    fn push(&self, qb: &mut QueryBuilder<Sqlite>) {
        match self {
            FilterExpr::All(parts) | FilterExpr::Any(parts) if parts.is_empty() => {
                qb.push("1 = 1");
            }
            FilterExpr::All(parts) | FilterExpr::Any(parts) => {
                let join = if matches!(self, FilterExpr::All(_)) {
                    " AND "
                } else {
                    " OR "
                };
                qb.push("(");
                for (i, p) in parts.iter().enumerate() {
                    if i > 0 {
                        qb.push(join);
                    }
                    p.push(qb);
                }
                qb.push(")");
            }
            FilterExpr::Rule(rule) => rule.push(qb),
        }
    }
}

impl FilterRule {
    fn push(&self, qb: &mut QueryBuilder<Sqlite>) {
        // A number column compared; `!=` also matches items without a value.
        fn number<'a, T>(qb: &mut QueryBuilder<Sqlite>, column: &str, cmp: Cmp, value: T)
        where
            T: 'a + Send + sqlx::Encode<'a, Sqlite> + sqlx::Type<Sqlite>,
        {
            if cmp == Cmp::Ne {
                qb.push(format!("({column} IS NULL OR {column} != "))
                    .push_bind(value)
                    .push(")");
            } else {
                qb.push(format!("({column}{}", cmp.sql()))
                    .push_bind(value)
                    .push(")");
            }
        }
        // A text column equal (or, negated, not equal or missing).
        fn text(qb: &mut QueryBuilder<Sqlite>, column: &str, value: &str, not: bool) {
            if not {
                qb.push(format!("({column} IS NULL OR {column} != "))
                    .push_bind(value.to_owned())
                    .push(")");
            } else {
                qb.push(format!("({column} = "))
                    .push_bind(value.to_owned())
                    .push(")");
            }
        }
        match self {
            FilterRule::Title(t, not) => {
                qb.push(if *not {
                    "(q.search_key NOT LIKE "
                } else {
                    "(q.search_key LIKE "
                })
                .push_bind(format!("%{}%", like_escape(&search_title(t))))
                .push(" ESCAPE '\\')");
            }
            FilterRule::Year(cmp, y) => number(qb, "q.year", *cmp, *y),
            FilterRule::Rating(cmp, r) => number(qb, "q.community_rating", *cmp, *r),
            FilterRule::RuntimeMinutes(cmp, m) => {
                number(qb, "q.runtime_ms", *cmp, m.saturating_mul(60_000))
            }
            FilterRule::Resolution(r, not) => {
                // Items without video have no class: they never match "is", always "is not".
                qb.push(format!(
                    "(COALESCE({}, 0) = {})",
                    r.condition(),
                    if *not { 0 } else { 1 }
                ));
            }
            FilterRule::Codec(c, not) => text(qb, "q.video_codec", c, *not),
            FilterRule::Genre(g, not) => {
                qb.push(if *not { "(NOT EXISTS" } else { "(EXISTS" })
                    .push(" (SELECT 1 FROM items gi, json_each(gi.genres) g WHERE gi.id = q.id AND g.value = ")
                    .push_bind(g.clone())
                    .push(" COLLATE NOCASE))");
            }
            FilterRule::Hdr(hdr) => {
                qb.push(if *hdr {
                    "(q.hdr IS NOT NULL)"
                } else {
                    "(q.hdr IS NULL)"
                });
            }
            FilterRule::AddedDays(cmp, days) => {
                let since = days_ago_ms(*days);
                // Less than N days ago = added after the cut-off.
                let cmp = match cmp {
                    Cmp::Lt => Cmp::Gt,
                    Cmp::Gt => Cmp::Lt,
                    other => *other,
                };
                number(qb, "q.created_at", cmp, since);
            }
            FilterRule::SizeBytes(cmp, bytes) => number(qb, "q.total_size", *cmp, *bytes),
            FilterRule::Played(played) => {
                qb.push(played_condition(*played));
            }
            FilterRule::MissingMetadata(missing) => {
                qb.push("(q.missing_metadata = ")
                    .push_bind(*missing)
                    .push(")");
            }
        }
    }
}

impl ListQuery {
    /// Appends ` AND ...` conditions on the summary columns (aliased `q`).
    fn push_filters(&self, qb: &mut QueryBuilder<Sqlite>) {
        if let Some(played) = self.played {
            qb.push(" AND ").push(played_condition(played));
        }
        if !self.resolutions.is_empty() {
            let any: Vec<&str> = self.resolutions.iter().map(|r| r.condition()).collect();
            qb.push(format!(" AND ({})", any.join(" OR ")));
        }
        if !self.video_codecs.is_empty() {
            qb.push(" AND q.video_codec IN (");
            let mut sep = qb.separated(", ");
            for c in &self.video_codecs {
                sep.push_bind(c.clone());
            }
            qb.push(")");
        }
        if let Some(hdr) = self.hdr {
            qb.push(if hdr {
                " AND q.hdr IS NOT NULL"
            } else {
                " AND q.hdr IS NULL"
            });
        }
        if let Some(days) = self.added_within_days {
            qb.push(" AND q.created_at >= ")
                .push_bind(days_ago_ms(days));
        }
        if let Some(min) = self.min_size {
            qb.push(" AND q.total_size >= ").push_bind(min);
        }
        if let Some(max) = self.max_size {
            qb.push(" AND q.total_size <= ").push_bind(max);
        }
        if let Some(missing) = self.missing_metadata {
            qb.push(" AND q.missing_metadata = ").push_bind(missing);
        }
        if let Some(expr) = &self.expr {
            qb.push(" AND ");
            expr.push(qb);
        }
    }

    /// `ORDER BY` for the sort; missing values sort last in either direction.
    fn order_by(&self) -> String {
        let dir = if self.descending { "DESC" } else { "ASC" };
        let order = match self.sort {
            SortBy::Title => format!("q.sort_key {dir}"),
            SortBy::DateAdded => format!("q.created_at {dir}"),
            SortBy::ReleaseDate => {
                let date = "COALESCE(NULLIF(q.premiere_date, ''),
                    CASE WHEN q.year IS NOT NULL THEN printf('%04d-01-01', q.year) END)";
                format!("{date} IS NULL, {date} {dir}")
            }
            SortBy::Rating => format!("q.community_rating IS NULL, q.community_rating {dir}"),
            SortBy::Runtime => format!("q.runtime_ms IS NULL, q.runtime_ms {dir}"),
            SortBy::Size => format!("q.total_size {dir}"),
            SortBy::Resolution => {
                // The class, 0 (SD) to 3 (4K), from the same thresholds as `Resolution`.
                let (w, h) = ("COALESCE(q.video_width, 0)", "COALESCE(q.video_height, 0)");
                let class = format!(
                    "(({w} >= 3200 OR {h} >= 2000) + ({w} >= 1800 OR {h} >= 1000)
                      + ({w} >= 1200 OR {h} >= 700))"
                );
                format!(
                    "COALESCE(q.video_width, q.video_height) IS NULL, {class} {dir}, {w} {dir}, {h} {dir}"
                )
            }
        };
        format!(" ORDER BY {order}, q.sort_key, q.id")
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
fn like_escape(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_")
}

// ---- external ids -------------------------------------------------------------------------

pub async fn set_external_id(db: &Db, item_id: i64, provider: &str, value: &str) -> Result<()> {
    set_external_id_on(&mut *db.pool().acquire().await?, item_id, provider, value).await
}

/// [`set_external_id`] on the caller's connection (a [`ScanBatch`]'s transaction).
async fn set_external_id_on(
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

// ---- images -------------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub struct Image {
    pub kind: ImageKind,
    pub path: String,
    pub source: String,
    pub updated_at: i64,
    /// `#rrggbb` placeholder color, once computed.
    pub color: Option<String>,
}

pub async fn set_image(
    db: &Db,
    item_id: i64,
    kind: ImageKind,
    path: &str,
    source: &str,
) -> Result<()> {
    sqlx::query(
        "INSERT INTO item_images (item_id, kind, path, source, updated_at) VALUES (?, ?, ?, ?, ?)
         ON CONFLICT (item_id, kind) DO UPDATE
         SET path = excluded.path, source = excluded.source, updated_at = excluded.updated_at,
             color = NULL",
    )
    .bind(item_id)
    .bind(kind.as_str())
    .bind(path)
    .bind(source)
    .bind(now_ms())
    .execute(db.pool())
    .await?;
    Ok(())
}

pub async fn images(db: &Db, item_id: i64) -> Result<Vec<Image>> {
    let rows: Vec<(String, String, String, i64, Option<String>)> = sqlx::query_as(
        "SELECT kind, path, source, updated_at, color FROM item_images WHERE item_id = ? ORDER BY kind",
    )
    .bind(item_id)
    .fetch_all(db.pool())
    .await?;
    rows.into_iter()
        .map(|(kind, path, source, updated_at, color)| {
            Ok(Image {
                kind: parse_enum(&kind)?,
                path,
                source,
                updated_at,
                color,
            })
        })
        .collect()
}

/// Images whose placeholder color hasn't been computed yet: `(item_id, kind, path)`.
pub async fn images_without_color(db: &Db, limit: i64) -> Result<Vec<(i64, ImageKind, String)>> {
    let rows: Vec<(i64, String, String)> = sqlx::query_as(
        "SELECT item_id, kind, path FROM item_images WHERE color IS NULL ORDER BY item_id LIMIT ?",
    )
    .bind(limit)
    .fetch_all(db.pool())
    .await?;
    rows.into_iter()
        .map(|(id, kind, path)| Ok((id, parse_enum(&kind)?, path)))
        .collect()
}

/// Stores an image's placeholder color. An empty string marks an image that couldn't be
/// read, so it isn't retried on every pass.
pub async fn set_image_color(db: &Db, item_id: i64, kind: ImageKind, color: &str) -> Result<()> {
    sqlx::query("UPDATE item_images SET color = ? WHERE item_id = ? AND kind = ?")
        .bind(color)
        .bind(item_id)
        .bind(kind.as_str())
        .execute(db.pool())
        .await?;
    Ok(())
}

pub async fn image(db: &Db, item_id: i64, kind: ImageKind) -> Result<Option<Image>> {
    Ok(images(db, item_id)
        .await?
        .into_iter()
        .find(|i| i.kind == kind))
}

// ---- media files --------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, FromRow)]
pub struct MediaFile {
    pub id: i64,
    pub item_id: i64,
    pub path: String,
    pub size: i64,
    pub mtime_ms: i64,
    pub container: Option<String>,
    pub duration_ms: Option<i64>,
    pub bitrate: Option<i64>,
    pub probed_at: Option<i64>,
    pub probe_error: Option<String>,
    pub keyframes_at: Option<i64>,
}

const FILE_COLUMNS: &str = "id, item_id, path, size, mtime_ms, container, duration_ms, bitrate,
    probed_at, probe_error, keyframes_at";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileChange {
    /// New file: probe it.
    Added,
    /// Size or mtime changed: probe it again.
    Modified,
    /// Same as last scan (it may have moved to another item).
    Unchanged,
}

/// Records a file seen by the scanner. A file may move between items (renamed folder).
pub async fn upsert_file(
    db: &Db,
    item_id: i64,
    path: &str,
    size: i64,
    mtime_ms: i64,
) -> Result<(i64, FileChange)> {
    let mut tx = db.pool().begin_with("BEGIN IMMEDIATE").await?;
    let result = upsert_file_on(&mut tx, item_id, path, size, mtime_ms).await?;
    tx.commit().await?;
    Ok(result)
}

/// [`upsert_file`] in the caller's transaction, which holds the write lock: it reads the
/// file's row, then writes it.
async fn upsert_file_on(
    tx: &mut Transaction<'_, Sqlite>,
    item_id: i64,
    path: &str,
    size: i64,
    mtime_ms: i64,
) -> Result<(i64, FileChange)> {
    let now = now_ms();
    let existing: Option<(i64, i64, i64)> =
        sqlx::query_as("SELECT id, size, mtime_ms FROM media_files WHERE path = ?")
            .bind(path)
            .fetch_optional(&mut **tx)
            .await?;
    match existing {
        Some((id, old_size, old_mtime)) => {
            let changed = old_size != size || old_mtime != mtime_ms;
            sqlx::query(
                "UPDATE media_files SET item_id = ?, size = ?, mtime_ms = ?, missing_since = NULL,
                    probed_at    = CASE WHEN ? THEN NULL ELSE probed_at END,
                    probe_error  = CASE WHEN ? THEN NULL ELSE probe_error END,
                    keyframes    = CASE WHEN ? THEN NULL ELSE keyframes END,
                    keyframes_at = CASE WHEN ? THEN NULL ELSE keyframes_at END,
                    updated_at = ?
                 WHERE id = ?",
            )
            .bind(item_id)
            .bind(size)
            .bind(mtime_ms)
            .bind(changed)
            .bind(changed)
            .bind(changed)
            .bind(changed)
            .bind(now)
            .bind(id)
            .execute(&mut **tx)
            .await?;
            let change = if changed {
                FileChange::Modified
            } else {
                FileChange::Unchanged
            };
            Ok((id, change))
        }
        None => {
            let id = sqlx::query_scalar(
                "INSERT INTO media_files (item_id, path, size, mtime_ms, created_at, updated_at)
                 VALUES (?, ?, ?, ?, ?, ?) RETURNING id",
            )
            .bind(item_id)
            .bind(path)
            .bind(size)
            .bind(mtime_ms)
            .bind(now)
            .bind(now)
            .fetch_one(&mut **tx)
            .await?;
            Ok((id, FileChange::Added))
        }
    }
}

/// A file by id; `None` for one that is missing from disk.
pub async fn file(db: &Db, id: i64) -> Result<Option<MediaFile>> {
    Ok(sqlx::query_as(AssertSqlSafe(format!(
        "SELECT {FILE_COLUMNS} FROM media_files WHERE id = ? AND missing_since IS NULL"
    )))
    .bind(id)
    .fetch_optional(db.pool())
    .await?)
}

/// An item's files that are on disk.
pub async fn files_for_item(db: &Db, item_id: i64) -> Result<Vec<MediaFile>> {
    Ok(sqlx::query_as(AssertSqlSafe(format!(
        "SELECT {FILE_COLUMNS} FROM media_files
         WHERE item_id = ? AND missing_since IS NULL ORDER BY path"
    )))
    .bind(item_id)
    .fetch_all(db.pool())
    .await?)
}

/// `(id, path)` of every file in a library, missing ones included, for spotting files that
/// are gone from disk.
pub async fn library_file_paths(db: &Db, library_id: i64) -> Result<Vec<(i64, String)>> {
    Ok(sqlx::query_as(
        "SELECT f.id, f.path FROM media_files f JOIN items i ON i.id = f.item_id WHERE i.library_id = ?",
    )
    .bind(library_id)
    .fetch_all(db.pool())
    .await?)
}

/// Whether a library has files stored under `folder`, missing ones included.
pub async fn has_files_under(db: &Db, library_id: i64, folder: &str) -> Result<bool> {
    let mut prefix = folder.to_owned();
    if !prefix.ends_with(std::path::is_separator) {
        prefix.push(std::path::MAIN_SEPARATOR);
    }
    // A range over the index on `path`: U+10FFFF sorts after everything a path goes on with.
    Ok(sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM media_files f JOIN items i ON i.id = f.item_id
         WHERE f.path > ?1 AND f.path < ?1 || char(1114111) AND i.library_id = ?2)",
    )
    .bind(prefix)
    .bind(library_id)
    .fetch_one(db.pool())
    .await?)
}

/// Files on disk that were never probed, changed, or were probed before chapters and track details were stored.
pub async fn files_needing_probe(db: &Db, library_id: i64) -> Result<Vec<MediaFile>> {
    Ok(sqlx::query_as(AssertSqlSafe(format!(
        "SELECT {FILE_COLUMNS} FROM media_files
         WHERE missing_since IS NULL
           AND (probed_at IS NULL OR (probe_metadata_at IS NULL AND probe_error IS NULL))
           AND item_id IN (SELECT id FROM items WHERE library_id = ?)
         ORDER BY id"
    )))
    .bind(library_id)
    .fetch_all(db.pool())
    .await?)
}

/// Probed files on disk without a keyframe index.
pub async fn files_needing_keyframes(db: &Db, library_id: i64) -> Result<Vec<MediaFile>> {
    Ok(sqlx::query_as(AssertSqlSafe(format!(
        "SELECT {FILE_COLUMNS} FROM media_files
         WHERE missing_since IS NULL
           AND probed_at IS NOT NULL AND probe_error IS NULL AND keyframes_at IS NULL
           AND item_id IN (SELECT id FROM items WHERE library_id = ?)
         ORDER BY id"
    )))
    .bind(library_id)
    .fetch_all(db.pool())
    .await?)
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct MediaStream {
    pub index: i32,
    pub kind: Option<StreamKind>,
    pub codec: Option<String>,
    pub profile: Option<String>,
    pub language: Option<String>,
    pub title: Option<String>,
    pub is_default: bool,
    pub is_forced: bool,
    pub is_hearing_impaired: bool,
    pub is_commentary: bool,
    pub width: Option<i32>,
    pub height: Option<i32>,
    pub frame_rate: Option<f64>,
    pub pix_fmt: Option<String>,
    pub bit_depth: Option<i32>,
    pub color_primaries: Option<String>,
    pub color_transfer: Option<String>,
    pub hdr: Option<String>,
    pub channels: Option<i32>,
    pub channel_layout: Option<String>,
    pub sample_rate: Option<i32>,
    pub bitrate: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chapter {
    pub start_ms: i64,
    pub end_ms: i64,
    pub title: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ProbeResult {
    pub container: Option<String>,
    pub duration_ms: Option<i64>,
    pub bitrate: Option<i64>,
    pub streams: Vec<MediaStream>,
    pub chapters: Vec<Chapter>,
}

/// Stores a successful probe atomically, replacing streams and chapters.
pub async fn set_probe(db: &Db, file_id: i64, probe: &ProbeResult) -> Result<()> {
    let mut tx = db.pool().begin().await?;
    sqlx::query(
        "UPDATE media_files SET container = ?, duration_ms = ?, bitrate = ?, probed_at = ?,
            probe_error = NULL, updated_at = ?, probe_metadata_at = ? WHERE id = ?",
    )
    .bind(&probe.container)
    .bind(probe.duration_ms)
    .bind(probe.bitrate)
    .bind(now_ms())
    .bind(now_ms())
    .bind(now_ms())
    .bind(file_id)
    .execute(&mut *tx)
    .await?;
    sqlx::query("DELETE FROM media_streams WHERE file_id = ?")
        .bind(file_id)
        .execute(&mut *tx)
        .await?;
    for s in &probe.streams {
        sqlx::query(
            "INSERT INTO media_streams (file_id, stream_index, kind, codec, profile, language, title,
                is_default, is_forced, is_hearing_impaired, width, height, frame_rate, pix_fmt,
                bit_depth, color_primaries, color_transfer, hdr, channels, channel_layout,
                sample_rate, bitrate, is_commentary)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(file_id)
        .bind(s.index)
        .bind(s.kind.unwrap_or(StreamKind::Data).as_str())
        .bind(&s.codec)
        .bind(&s.profile)
        .bind(&s.language)
        .bind(&s.title)
        .bind(s.is_default)
        .bind(s.is_forced)
        .bind(s.is_hearing_impaired)
        .bind(s.width)
        .bind(s.height)
        .bind(s.frame_rate)
        .bind(&s.pix_fmt)
        .bind(s.bit_depth)
        .bind(&s.color_primaries)
        .bind(&s.color_transfer)
        .bind(&s.hdr)
        .bind(s.channels)
        .bind(&s.channel_layout)
        .bind(s.sample_rate)
        .bind(s.bitrate)
        .bind(s.is_commentary)
        .execute(&mut *tx)
        .await?;
    }
    sqlx::query("DELETE FROM media_chapters WHERE file_id = ?")
        .bind(file_id)
        .execute(&mut *tx)
        .await?;
    for (order, chapter) in probe.chapters.iter().enumerate() {
        sqlx::query("INSERT INTO media_chapters (file_id, chapter_order, start_ms, end_ms, title) VALUES (?, ?, ?, ?, ?)")
            .bind(file_id).bind(order as i64).bind(chapter.start_ms).bind(chapter.end_ms)
            .bind(&chapter.title).execute(&mut *tx).await?;
    }
    tx.commit().await?;
    Ok(())
}

/// How far the library index is: files on disk in all, files analyzed (or that couldn't be), and
/// files whose keyframes are indexed (or never will be: the analysis failed).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct IndexProgress {
    pub files: u64,
    pub analyzed: u64,
    pub keyframes: u64,
}

/// Counts for [`IndexProgress`], matching [`files_needing_probe`] and
/// [`files_needing_keyframes`].
pub async fn index_progress(db: &Db) -> Result<IndexProgress> {
    let (files, analyzed, keyframes): (i64, i64, i64) = sqlx::query_as(
        "SELECT COUNT(*),
                COALESCE(SUM(NOT (probed_at IS NULL
                                  OR (probe_metadata_at IS NULL AND probe_error IS NULL))), 0),
                COALESCE(SUM(probed_at IS NOT NULL
                             AND (probe_error IS NOT NULL OR keyframes_at IS NOT NULL)), 0)
         FROM media_files WHERE missing_since IS NULL",
    )
    .fetch_one(db.pool())
    .await?;
    Ok(IndexProgress {
        files: files.max(0) as u64,
        analyzed: analyzed.max(0) as u64,
        keyframes: keyframes.max(0) as u64,
    })
}

/// Files of a library that are on disk but couldn't be analyzed.
pub async fn probe_error_count(db: &Db, library_id: i64) -> Result<u64> {
    let count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM media_files
         WHERE probe_error IS NOT NULL AND missing_since IS NULL
           AND item_id IN (SELECT id FROM items WHERE library_id = ?)",
    )
    .bind(library_id)
    .fetch_one(db.pool())
    .await?;
    Ok(count.max(0) as u64)
}

/// Records that ffprobe refused the file, so it isn't retried until it changes or
/// [`clear_probe_errors`] is called.
pub async fn set_probe_error(db: &Db, file_id: i64, error: &str) -> Result<()> {
    sqlx::query(
        "UPDATE media_files SET probed_at = ?, probe_error = ?, updated_at = ? WHERE id = ?",
    )
    .bind(now_ms())
    .bind(error)
    .bind(now_ms())
    .bind(file_id)
    .execute(db.pool())
    .await?;
    Ok(())
}

/// Makes the files of a library that ffprobe refused wait to be analyzed again.
pub async fn clear_probe_errors(db: &Db, library_id: i64) -> Result<()> {
    sqlx::query(
        "UPDATE media_files SET probed_at = NULL, probe_error = NULL, probe_metadata_at = NULL
         WHERE probe_error IS NOT NULL
           AND item_id IN (SELECT id FROM items WHERE library_id = ?)",
    )
    .bind(library_id)
    .execute(db.pool())
    .await?;
    Ok(())
}

#[derive(FromRow)]
struct StreamRow {
    stream_index: i32,
    kind: String,
    codec: Option<String>,
    profile: Option<String>,
    language: Option<String>,
    title: Option<String>,
    is_default: bool,
    is_forced: bool,
    is_hearing_impaired: bool,
    is_commentary: bool,
    width: Option<i32>,
    height: Option<i32>,
    frame_rate: Option<f64>,
    pix_fmt: Option<String>,
    bit_depth: Option<i32>,
    color_primaries: Option<String>,
    color_transfer: Option<String>,
    hdr: Option<String>,
    channels: Option<i32>,
    channel_layout: Option<String>,
    sample_rate: Option<i32>,
    bitrate: Option<i64>,
}

pub async fn streams(db: &Db, file_id: i64) -> Result<Vec<MediaStream>> {
    let rows: Vec<StreamRow> = sqlx::query_as(
        "SELECT stream_index, kind, codec, profile, language, title, is_default, is_forced,
            is_hearing_impaired, is_commentary, width, height, frame_rate, pix_fmt, bit_depth, color_primaries,
            color_transfer, hdr, channels, channel_layout, sample_rate, bitrate
         FROM media_streams WHERE file_id = ? ORDER BY stream_index",
    )
    .bind(file_id)
    .fetch_all(db.pool())
    .await?;
    rows.into_iter()
        .map(|r| {
            Ok(MediaStream {
                index: r.stream_index,
                kind: Some(parse_enum(&r.kind)?),
                codec: r.codec,
                profile: r.profile,
                language: r.language,
                title: r.title,
                is_default: r.is_default,
                is_forced: r.is_forced,
                is_hearing_impaired: r.is_hearing_impaired,
                is_commentary: r.is_commentary,
                width: r.width,
                height: r.height,
                frame_rate: r.frame_rate,
                pix_fmt: r.pix_fmt,
                bit_depth: r.bit_depth,
                color_primaries: r.color_primaries,
                color_transfer: r.color_transfer,
                hdr: r.hdr,
                channels: r.channels,
                channel_layout: r.channel_layout,
                sample_rate: r.sample_rate,
                bitrate: r.bitrate,
            })
        })
        .collect()
}

/// Chapters of a file, in playback order.
pub async fn chapters(db: &Db, file_id: i64) -> Result<Vec<Chapter>> {
    let rows: Vec<(i64, i64, Option<String>)> = sqlx::query_as(
        "SELECT start_ms, end_ms, title FROM media_chapters WHERE file_id = ? ORDER BY chapter_order",
    )
    .bind(file_id)
    .fetch_all(db.pool())
    .await?;
    Ok(rows
        .into_iter()
        .map(|(start_ms, end_ms, title)| Chapter {
            start_ms,
            end_ms,
            title,
        })
        .collect())
}

/// Stores a keyframe index (presentation times in ms, ascending).
pub async fn set_keyframes(db: &Db, file_id: i64, keyframes_ms: &[i64]) -> Result<()> {
    let blob: Vec<u8> = keyframes_ms.iter().flat_map(|k| k.to_le_bytes()).collect();
    sqlx::query("UPDATE media_files SET keyframes = ?, keyframes_at = ? WHERE id = ?")
        .bind(blob)
        .bind(now_ms())
        .bind(file_id)
        .execute(db.pool())
        .await?;
    Ok(())
}

pub async fn keyframes(db: &Db, file_id: i64) -> Result<Option<Vec<i64>>> {
    let blob: Option<Option<Vec<u8>>> =
        sqlx::query_scalar("SELECT keyframes FROM media_files WHERE id = ?")
            .bind(file_id)
            .fetch_optional(db.pool())
            .await?;
    Ok(blob.flatten().map(|b| {
        let (chunks, _) = b.as_chunks::<8>();
        chunks.iter().map(|c| i64::from_le_bytes(*c)).collect()
    }))
}

// ---- external subtitles -------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, FromRow)]
pub struct ExternalSubtitle {
    pub id: i64,
    pub file_id: i64,
    pub path: String,
    pub codec: String,
    pub language: Option<String>,
    pub is_forced: bool,
    pub is_hearing_impaired: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct NewExternalSubtitle {
    pub path: String,
    pub codec: String,
    pub language: Option<String>,
    pub is_forced: bool,
    pub is_hearing_impaired: bool,
}

impl NewExternalSubtitle {
    fn matches(&self, stored: &ExternalSubtitle) -> bool {
        self.path == stored.path
            && self.codec == stored.codec
            && self.language == stored.language
            && self.is_forced == stored.is_forced
            && self.is_hearing_impaired == stored.is_hearing_impaired
    }
}

/// Replaces the set of sidecar subtitles of a file, keeping ids of ones that still exist.
///
/// A rescan mostly finds the set it stored, so an unchanged set returns without writing or
/// waiting for the write lock. A changed one takes the write lock before it reads: a
/// transaction that reads first fails with `SQLITE_BUSY` when another connection commits
/// between its read and its first write.
pub async fn set_external_subtitles(
    db: &Db,
    file_id: i64,
    subs: &[NewExternalSubtitle],
) -> Result<()> {
    let stored = external_subtitles(db, file_id).await?;
    if same_subtitles(&stored, subs) {
        return Ok(());
    }
    let mut tx = db.pool().begin_with("BEGIN IMMEDIATE").await?;
    set_external_subtitles_on(&mut tx, file_id, subs).await?;
    tx.commit().await?;
    Ok(())
}

/// Whether `subs` is the set `stored` holds already.
fn same_subtitles(stored: &[ExternalSubtitle], subs: &[NewExternalSubtitle]) -> bool {
    stored.len() == subs.len() && subs.iter().all(|s| stored.iter().any(|e| s.matches(e)))
}

/// [`set_external_subtitles`] in the caller's transaction, which holds the write lock.
async fn set_external_subtitles_on(
    tx: &mut Transaction<'_, Sqlite>,
    file_id: i64,
    subs: &[NewExternalSubtitle],
) -> Result<()> {
    let existing: Vec<ExternalSubtitle> = sqlx::query_as(
        "SELECT id, file_id, path, codec, language, is_forced, is_hearing_impaired
         FROM external_subtitles WHERE file_id = ?",
    )
    .bind(file_id)
    .fetch_all(&mut **tx)
    .await?;
    if same_subtitles(&existing, subs) {
        return Ok(());
    }
    for e in &existing {
        if !subs.iter().any(|s| s.path == e.path) {
            sqlx::query("DELETE FROM external_subtitles WHERE id = ?")
                .bind(e.id)
                .execute(&mut **tx)
                .await?;
        }
    }
    for s in subs {
        if existing.iter().any(|e| s.matches(e)) {
            continue;
        }
        sqlx::query(
            "INSERT INTO external_subtitles (file_id, path, codec, language, is_forced, is_hearing_impaired)
             VALUES (?, ?, ?, ?, ?, ?)
             ON CONFLICT (path) DO UPDATE SET file_id = excluded.file_id, codec = excluded.codec,
                language = excluded.language, is_forced = excluded.is_forced,
                is_hearing_impaired = excluded.is_hearing_impaired",
        )
        .bind(file_id)
        .bind(&s.path)
        .bind(&s.codec)
        .bind(&s.language)
        .bind(s.is_forced)
        .bind(s.is_hearing_impaired)
        .execute(&mut **tx)
        .await?;
    }
    Ok(())
}

/// The scanner's writes for one title (a movie, or a series with its seasons and
/// episodes): items, their external ids, files and sidecar subtitle sets, in one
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
        forget_metadata_on(&mut self.tx, id).await
    }

    /// [`set_external_id`] in the batch.
    pub async fn set_external_id(
        &mut self,
        item_id: i64,
        provider: &str,
        value: &str,
    ) -> Result<()> {
        set_external_id_on(&mut self.tx, item_id, provider, value).await
    }

    /// [`upsert_file`] in the batch.
    pub async fn upsert_file(
        &mut self,
        item_id: i64,
        path: &str,
        size: i64,
        mtime_ms: i64,
    ) -> Result<(i64, FileChange)> {
        upsert_file_on(&mut self.tx, item_id, path, size, mtime_ms).await
    }

    /// [`set_external_subtitles`] in the batch.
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

pub async fn external_subtitles(db: &Db, file_id: i64) -> Result<Vec<ExternalSubtitle>> {
    Ok(sqlx::query_as(
        "SELECT id, file_id, path, codec, language, is_forced, is_hearing_impaired
         FROM external_subtitles WHERE file_id = ? ORDER BY path",
    )
    .bind(file_id)
    .fetch_all(db.pool())
    .await?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support;
    use truckbed_core::model::{BuiltinRole, LibraryKind};

    fn scanned<'a>(lib: i64, kind: ItemKind, identity: &'a str, title: &'a str) -> ScannedItem<'a> {
        ScannedItem {
            library_id: lib,
            parent_id: None,
            kind,
            identity,
            title,
            year: None,
            index_number: None,
            index_number_end: None,
            path: None,
        }
    }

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

    async fn movie_with_video(
        db: &Db,
        lib: i64,
        title: &str,
        size: i64,
        (width, height, codec, hdr): (i64, i64, &str, Option<&str>),
    ) -> i64 {
        let identity = format!("movie:{title}");
        let (id, _) = upsert_scanned(db, &scanned(lib, ItemKind::Movie, &identity, title))
            .await
            .unwrap();
        let (file, _) = upsert_file(db, id, &format!("/m/{title}.mkv"), size, 1)
            .await
            .unwrap();
        set_probe(
            db,
            file,
            &ProbeResult {
                container: Some("matroska".into()),
                duration_ms: Some(60_000),
                bitrate: None,
                streams: vec![MediaStream {
                    index: 0,
                    kind: Some(StreamKind::Video),
                    codec: Some(codec.into()),
                    width: Some(width as i32),
                    height: Some(height as i32),
                    hdr: hdr.map(Into::into),
                    ..Default::default()
                }],
                chapters: vec![],
            },
        )
        .await
        .unwrap();
        id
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
    async fn library_filters_and_options() {
        let db = test_support::db().await;
        let user = test_support::user(&db, "u", BuiltinRole::Default).await;
        let lib = test_support::library(&db, LibraryKind::Movies).await;
        let scope = movie_with_video(&db, lib, "Scope", 4_000, (1920, 800, "h264", None)).await;
        let uhd =
            movie_with_video(&db, lib, "Uhd", 9_000, (3840, 2160, "hevc", Some("hdr10"))).await;
        let sd = movie_with_video(&db, lib, "Sd", 1_000, (720, 480, "mpeg4", None)).await;
        crate::user_data::set_played(&db, user, sd, true)
            .await
            .unwrap();

        let ids = |q: ListQuery| {
            let db = db.clone();
            async move {
                let (rows, total) = list_top_level(&db, lib, user, &ListQuery { limit: 50, ..q })
                    .await
                    .unwrap();
                assert_eq!(rows.len() as i64, total);
                rows.into_iter().map(|r| r.id).collect::<Vec<_>>()
            }
        };
        assert_eq!(
            ids(ListQuery {
                resolutions: vec![Resolution::FullHd],
                ..Default::default()
            })
            .await,
            vec![scope],
            "scope film is 1080p"
        );
        assert_eq!(
            ids(ListQuery {
                resolutions: vec![Resolution::Uhd, Resolution::Sd],
                ..Default::default()
            })
            .await,
            vec![sd, uhd]
        );
        assert_eq!(
            ids(ListQuery {
                video_codecs: vec!["hevc".into()],
                ..Default::default()
            })
            .await,
            vec![uhd]
        );
        assert_eq!(
            ids(ListQuery {
                hdr: Some(true),
                ..Default::default()
            })
            .await,
            vec![uhd]
        );
        assert_eq!(
            ids(ListQuery {
                played: Some(true),
                ..Default::default()
            })
            .await,
            vec![sd]
        );
        assert_eq!(
            ids(ListQuery {
                played: Some(false),
                ..Default::default()
            })
            .await,
            vec![scope, uhd]
        );
        assert_eq!(
            ids(ListQuery {
                min_size: Some(2_000),
                max_size: Some(5_000),
                ..Default::default()
            })
            .await,
            vec![scope]
        );
        assert_eq!(
            ids(ListQuery {
                missing_metadata: Some(true),
                ..Default::default()
            })
            .await
            .len(),
            3
        );
        assert_eq!(
            ids(ListQuery {
                added_within_days: Some(1),
                ..Default::default()
            })
            .await
            .len(),
            3
        );
        assert_eq!(
            ids(ListQuery {
                sort: SortBy::Size,
                descending: true,
                ..Default::default()
            })
            .await,
            vec![uhd, scope, sd]
        );

        // The "More filters" builder: AND/OR groups of rules, on top of the chips.
        set_metadata(
            &db,
            scope,
            &ItemMetadata {
                year: Some(1999),
                community_rating: Some(8.1),
                genres: Some(vec!["Drama".into(), "Sci-Fi".into()]),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        set_metadata(
            &db,
            uhd,
            &ItemMetadata {
                year: Some(2021),
                genres: Some(vec!["Sci-Fi".into()]),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        let expr = |e: FilterExpr| ListQuery {
            expr: Some(e),
            ..Default::default()
        };
        use FilterRule as R;
        let rule = FilterExpr::Rule;
        assert_eq!(
            ids(expr(rule(R::Genre("sci-fi".into(), false)))).await,
            vec![scope, uhd],
            "genre matches case-insensitively"
        );
        assert_eq!(
            ids(expr(rule(R::Genre("Drama".into(), true)))).await,
            vec![sd, uhd]
        );
        assert_eq!(
            ids(expr(FilterExpr::All(vec![
                rule(R::Genre("Sci-Fi".into(), false)),
                rule(R::Year(Cmp::Lt, 2000)),
            ])))
            .await,
            vec![scope]
        );
        assert_eq!(
            ids(expr(FilterExpr::Any(vec![
                rule(R::Resolution(Resolution::Sd, false)),
                FilterExpr::All(vec![
                    rule(R::Codec("hevc".into(), false)),
                    rule(R::Hdr(true))
                ]),
            ])))
            .await,
            vec![sd, uhd]
        );
        assert_eq!(
            ids(expr(rule(R::Year(Cmp::Ne, 1999)))).await,
            vec![sd, uhd],
            "not equal also matches items without a year"
        );
        assert_eq!(
            ids(expr(rule(R::Resolution(Resolution::Uhd, true)))).await,
            vec![scope, sd]
        );
        assert_eq!(ids(expr(rule(R::Rating(Cmp::Gt, 8.0)))).await, vec![scope]);
        assert_eq!(
            ids(expr(rule(R::Title("c%pe".into(), false)))).await,
            Vec::<i64>::new(),
            "LIKE wildcards in a title rule are literal"
        );
        assert_eq!(
            ids(expr(rule(R::Title("cop".into(), false)))).await,
            vec![scope]
        );
        assert_eq!(
            ids(expr(FilterExpr::All(vec![
                rule(R::Played(false)),
                rule(R::SizeBytes(Cmp::Gt, 5_000)),
                rule(R::AddedDays(Cmp::Lt, 1)),
            ])))
            .await,
            vec![uhd]
        );
        assert_eq!(
            ids(expr(rule(R::AddedDays(Cmp::Gt, 1)))).await,
            Vec::<i64>::new(),
            "nothing was added more than a day ago"
        );
        assert_eq!(ids(expr(FilterExpr::Any(vec![]))).await.len(), 3);
        // Huge client values saturate instead of overflowing.
        assert_eq!(
            ids(expr(rule(R::AddedDays(Cmp::Lt, i64::MAX)))).await.len(),
            3,
            "everything was added less than i64::MAX days ago"
        );
        assert_eq!(
            ids(expr(rule(R::RuntimeMinutes(Cmp::Lt, i64::MAX))))
                .await
                .len(),
            3,
            "every runtime is shorter than i64::MAX minutes"
        );
        assert_eq!(
            ids(ListQuery {
                added_within_days: Some(i64::MAX),
                ..Default::default()
            })
            .await
            .len(),
            3
        );
        // Ids of every match, in the view's order (select all).
        let all = list_top_level_ids(
            &db,
            lib,
            user,
            &ListQuery {
                sort: SortBy::Size,
                descending: true,
                limit: 1,
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert_eq!(all, vec![uhd, scope, sd]);
        assert_eq!(genres(&db, lib).await.unwrap(), ["Drama", "Sci-Fi"]);

        let summary = summary(&db, uhd, user).await.unwrap().unwrap();
        assert_eq!(
            (summary.video_width, summary.video_height),
            (Some(3840), Some(2160))
        );
        assert_eq!(summary.hdr.as_deref(), Some("hdr10"));
        assert_eq!(summary.total_size, 9_000);

        let (codecs, classes, hdr) = filter_options(&db, lib).await.unwrap();
        assert_eq!(codecs, vec!["h264", "hevc", "mpeg4"]);
        assert_eq!(
            classes,
            vec![Resolution::Sd, Resolution::FullHd, Resolution::Uhd]
        );
        assert!(hdr);
    }

    /// Adds a file with one video stream of this size to an item.
    async fn add_video(db: &Db, item: i64, path: &str, (width, height): (i32, i32)) {
        let (file, _) = upsert_file(db, item, path, 1_000, 1).await.unwrap();
        set_probe(
            db,
            file,
            &ProbeResult {
                container: Some("matroska".into()),
                duration_ms: Some(60_000),
                bitrate: None,
                streams: vec![MediaStream {
                    index: 0,
                    kind: Some(StreamKind::Video),
                    codec: Some("h264".into()),
                    width: Some(width),
                    height: Some(height),
                    ..Default::default()
                }],
                chapters: vec![],
            },
        )
        .await
        .unwrap();
    }

    /// Titles of a library view, in its order.
    async fn titles(db: &Db, lib: i64, user: i64, q: ListQuery) -> Vec<String> {
        let (rows, total) = list_top_level(db, lib, user, &ListQuery { limit: 50, ..q })
            .await
            .unwrap();
        assert_eq!(rows.len() as i64, total);
        rows.into_iter().map(|r| r.title).collect()
    }

    #[tokio::test]
    async fn sort_by_resolution_takes_the_best_file_and_puts_titles_without_one_last() {
        let db = test_support::db().await;
        let user = test_support::user(&db, "u", BuiltinRole::Default).await;
        let lib = test_support::library(&db, LibraryKind::Movies).await;
        for (title, size) in [
            ("Scope", (1920, 800)),
            ("Wide", (1920, 1080)),
            ("Hd", (1280, 720)),
            ("Uhd", (3840, 2160)),
            // 1080p by its height, narrower than the scope film.
            ("Old", (1440, 1080)),
        ] {
            movie_with_video(&db, lib, title, 1_000, (size.0, size.1, "h264", None)).await;
        }
        // Two versions: the better one counts.
        let versions =
            movie_with_video(&db, lib, "Versions", 1_000, (1280, 720, "h264", None)).await;
        add_video(&db, versions, "/m/Versions 1080p.mkv", (1920, 1080)).await;
        upsert_scanned(
            &db,
            &scanned(lib, ItemKind::Movie, "movie:missing", "Missing"),
        )
        .await
        .unwrap();
        let sorted = |descending| ListQuery {
            sort: SortBy::Resolution,
            descending,
            ..Default::default()
        };
        assert_eq!(
            titles(&db, lib, user, sorted(false)).await,
            ["Hd", "Old", "Scope", "Versions", "Wide", "Uhd", "Missing"],
            "class, then width, then height; equal sizes by title; no file last"
        );
        assert_eq!(
            titles(&db, lib, user, sorted(true)).await,
            ["Uhd", "Versions", "Wide", "Scope", "Old", "Hd", "Missing"],
            "a title without a file is last in both directions"
        );

        // A series sorts by its largest episode.
        let shows = test_support::library(&db, LibraryKind::Shows).await;
        let episode_of = |series: &str, n: i32| {
            let db = db.clone();
            let series = series.to_owned();
            async move {
                let (s, _) = upsert_scanned(
                    &db,
                    &scanned(
                        shows,
                        ItemKind::Series,
                        &format!("series:{series}"),
                        &series,
                    ),
                )
                .await
                .unwrap();
                let identity = format!("season:{series}");
                let mut season = scanned(shows, ItemKind::Season, &identity, "Season 1");
                season.parent_id = Some(s);
                let (season, _) = upsert_scanned(&db, &season).await.unwrap();
                let identity = format!("episode:{series}:{n}");
                let mut ep = scanned(shows, ItemKind::Episode, &identity, "Ep");
                ep.parent_id = Some(season);
                ep.index_number = Some(n);
                upsert_scanned(&db, &ep).await.unwrap().0
            }
        };
        let a1 = episode_of("A", 1).await;
        let a2 = episode_of("A", 2).await;
        let b1 = episode_of("B", 1).await;
        episode_of("C", 1).await;
        add_video(&db, a1, "/tv/a1.mkv", (1280, 720)).await;
        add_video(&db, a2, "/tv/a2.mkv", (3840, 1600)).await;
        add_video(&db, b1, "/tv/b1.mkv", (1920, 1080)).await;
        let sorted = |descending| ListQuery {
            sort: SortBy::Resolution,
            descending,
            ..Default::default()
        };
        assert_eq!(
            titles(&db, shows, user, sorted(true)).await,
            ["A", "B", "C"]
        );
        assert_eq!(
            titles(&db, shows, user, sorted(false)).await,
            ["B", "A", "C"]
        );
    }

    #[tokio::test]
    async fn sort_by_release_date_counts_a_bare_year_as_its_first_of_january() {
        let db = test_support::db().await;
        let user = test_support::user(&db, "u", BuiltinRole::Default).await;
        let lib = test_support::library(&db, LibraryKind::Movies).await;
        for (title, year, date) in [
            ("Dated", Some(1999), Some("1999-05-01")),
            ("Year only", Some(1999), None),
            ("Later", Some(2001), Some("2001-01-01")),
            ("Nothing", None, None),
            ("Early", Some(1999), Some("1999-01-01")),
        ] {
            let identity = format!("movie:{title}");
            let (id, _) = upsert_scanned(&db, &scanned(lib, ItemKind::Movie, &identity, title))
                .await
                .unwrap();
            set_metadata(
                &db,
                id,
                &ItemMetadata {
                    year,
                    premiere_date: date.map(Into::into),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        }
        let sorted = |descending| ListQuery {
            sort: SortBy::ReleaseDate,
            descending,
            ..Default::default()
        };
        assert_eq!(
            titles(&db, lib, user, sorted(false)).await,
            ["Early", "Year only", "Dated", "Later", "Nothing"],
            "the same day sorts by title; no date and no year last"
        );
        assert_eq!(
            titles(&db, lib, user, sorted(true)).await,
            ["Later", "Dated", "Early", "Year only", "Nothing"]
        );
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
    async fn image_colors_reset_when_the_image_changes() {
        let db = test_support::db().await;
        let lib = test_support::library(&db, LibraryKind::Movies).await;
        let (id, _) = upsert_scanned(&db, &scanned(lib, ItemKind::Movie, "m", "M"))
            .await
            .unwrap();
        set_image(&db, id, ImageKind::Poster, "/p.jpg", "local")
            .await
            .unwrap();
        assert_eq!(images_without_color(&db, 10).await.unwrap().len(), 1);
        set_image_color(&db, id, ImageKind::Poster, "#102030")
            .await
            .unwrap();
        assert!(images_without_color(&db, 10).await.unwrap().is_empty());
        assert_eq!(
            image(&db, id, ImageKind::Poster)
                .await
                .unwrap()
                .unwrap()
                .color
                .as_deref(),
            Some("#102030")
        );
        set_image(&db, id, ImageKind::Poster, "/p.jpg", "tmdb")
            .await
            .unwrap();
        assert_eq!(
            images_without_color(&db, 10).await.unwrap().len(),
            1,
            "re-set image is recomputed"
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
    async fn files_probe_streams_keyframes_and_cleanup() {
        let db = test_support::db().await;
        let lib = test_support::library(&db, LibraryKind::Movies).await;
        let (item, _) = upsert_scanned(&db, &scanned(lib, ItemKind::Movie, "movie:a", "A"))
            .await
            .unwrap();

        let (file, change) = upsert_file(&db, item, "/m/a.mkv", 100, 1).await.unwrap();
        assert_eq!(change, FileChange::Added);
        assert_eq!(files_needing_probe(&db, lib).await.unwrap().len(), 1);

        set_probe(
            &db,
            file,
            &ProbeResult {
                container: Some("matroska".into()),
                duration_ms: Some(20_000),
                bitrate: None,
                streams: vec![
                    MediaStream {
                        index: 0,
                        kind: Some(StreamKind::Video),
                        codec: Some("h264".into()),
                        width: Some(1920),
                        ..Default::default()
                    },
                    MediaStream {
                        index: 1,
                        kind: Some(StreamKind::Audio),
                        language: Some("eng".into()),
                        channels: Some(2),
                        is_commentary: true,
                        ..Default::default()
                    },
                ],
                chapters: vec![Chapter {
                    start_ms: 1000,
                    end_ms: 5000,
                    title: Some("Opening".into()),
                }],
            },
        )
        .await
        .unwrap();
        assert!(files_needing_probe(&db, lib).await.unwrap().is_empty());
        let saved = streams(&db, file).await.unwrap();
        assert_eq!(saved.len(), 2);
        assert!(saved[1].is_commentary);
        assert_eq!(
            chapters(&db, file).await.unwrap(),
            vec![Chapter {
                start_ms: 1000,
                end_ms: 5000,
                title: Some("Opening".into()),
            }]
        );
        // Probes without chapters and track details (`probe_metadata_at IS NULL`) queue for one refresh.
        sqlx::query("UPDATE media_files SET probe_metadata_at = NULL WHERE id = ?")
            .bind(file)
            .execute(db.pool())
            .await
            .unwrap();
        assert_eq!(files_needing_probe(&db, lib).await.unwrap().len(), 1);

        set_keyframes(&db, file, &[0, 2002, 4004]).await.unwrap();
        assert_eq!(
            keyframes(&db, file).await.unwrap().unwrap(),
            vec![0, 2002, 4004]
        );
        assert!(files_needing_keyframes(&db, lib).await.unwrap().is_empty());

        let (_, change) = upsert_file(&db, item, "/m/a.mkv", 100, 1).await.unwrap();
        assert_eq!(change, FileChange::Unchanged);
        set_probe_error(&db, file, "refused").await.unwrap();
        assert_eq!(probe_error_count(&db, lib).await.unwrap(), 1);
        let (_, change) = upsert_file(&db, item, "/m/a.mkv", 101, 2).await.unwrap();
        assert_eq!(change, FileChange::Modified);
        let changed = super::file(&db, file).await.unwrap().unwrap();
        assert_eq!((changed.probed_at, changed.probe_error), (None, None));
        assert!(
            keyframes(&db, file).await.unwrap().is_none(),
            "change resets keyframes"
        );

        set_external_subtitles(
            &db,
            file,
            &[NewExternalSubtitle {
                path: "/m/a.en.srt".into(),
                codec: "srt".into(),
                language: Some("eng".into()),
                is_forced: false,
                is_hearing_impaired: false,
            }],
        )
        .await
        .unwrap();
        assert_eq!(external_subtitles(&db, file).await.unwrap().len(), 1);

        // Missing at 5, then still missing more than the grace period (10) later.
        let settle = async |now| settle_missing(&db, lib, &[file], now, 10).await.unwrap();
        assert_eq!(settle(5).await, Vec::<i64>::new());
        assert_eq!(settle(15).await, Vec::<i64>::new());
        assert_eq!(settle(16).await, vec![item]);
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

    fn sidecar(path: &str, language: &str) -> NewExternalSubtitle {
        NewExternalSubtitle {
            path: path.into(),
            codec: "srt".into(),
            language: Some(language.into()),
            is_forced: false,
            is_hearing_impaired: false,
        }
    }

    /// A database file with several connections, and `count` media files in it.
    async fn files_on_disk(count: usize) -> (tempfile::TempDir, Db, Vec<i64>) {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("truckbed.db")).await.unwrap();
        let lib = test_support::library(&db, LibraryKind::Movies).await;
        let mut files = Vec::new();
        for n in 0..count {
            let identity = format!("movie:{n}");
            let (item, _) = upsert_scanned(&db, &scanned(lib, ItemKind::Movie, &identity, "M"))
                .await
                .unwrap();
            let (file, _) = upsert_file(&db, item, &format!("/m/{n}.mkv"), 100, 1)
                .await
                .unwrap();
            files.push(file);
        }
        (dir, db, files)
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn external_subtitles_survive_concurrent_writers() {
        const ROUNDS: usize = 25;
        let (_dir, db, files) = files_on_disk(8).await;
        let mut writers = tokio::task::JoinSet::new();
        for &file in &files {
            let db = db.clone();
            writers.spawn(async move {
                // A new path each round, so every call writes.
                for round in 0..ROUNDS {
                    let subs = [sidecar(&format!("/m/{file}.{round}.srt"), "eng")];
                    set_external_subtitles(&db, file, &subs).await.unwrap();
                }
            });
        }
        while let Some(writer) = writers.join_next().await {
            writer.unwrap();
        }
        for &file in &files {
            let stored = external_subtitles(&db, file).await.unwrap();
            assert_eq!(stored.len(), 1);
            assert_eq!(stored[0].path, format!("/m/{file}.{}.srt", ROUNDS - 1));
        }
        db.close().await;
    }

    #[tokio::test]
    async fn external_subtitles_write_only_what_changed() {
        let (_dir, db, files) = files_on_disk(1).await;
        let file = files[0];
        let both = [sidecar("/m/a.en.srt", "eng"), sidecar("/m/a.de.srt", "deu")];
        set_external_subtitles(&db, file, &both).await.unwrap();
        let before = external_subtitles(&db, file).await.unwrap();
        assert_eq!(before.len(), 2);

        // While another connection holds the write lock, storing the same set returns.
        let lock = db.pool().begin_with("BEGIN IMMEDIATE").await.unwrap();
        tokio::time::timeout(
            std::time::Duration::from_secs(5),
            set_external_subtitles(&db, file, &both),
        )
        .await
        .expect("an unchanged set waited for the write lock")
        .unwrap();
        lock.rollback().await.unwrap();
        assert_eq!(external_subtitles(&db, file).await.unwrap(), before);

        // A changed row keeps its id; one that is gone from the set is deleted.
        set_external_subtitles(&db, file, &[sidecar("/m/a.en.srt", "fra")])
            .await
            .unwrap();
        let after = external_subtitles(&db, file).await.unwrap();
        assert_eq!(after.len(), 1);
        assert_eq!(after[0].language.as_deref(), Some("fra"));
        let kept = before.iter().find(|s| s.path == "/m/a.en.srt").unwrap();
        assert_eq!(after[0].id, kept.id);
        db.close().await;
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

    #[tokio::test]
    async fn files_are_found_under_their_folder_only() {
        let db = test_support::db().await;
        let lib = test_support::library(&db, LibraryKind::Movies).await;
        let other = test_support::library(&db, LibraryKind::Movies).await;
        let (item, _) = upsert_scanned(&db, &scanned(lib, ItemKind::Movie, "movie:a", "A"))
            .await
            .unwrap();
        let folder = |parts: &[&str]| -> String {
            let path: std::path::PathBuf = [std::path::MAIN_SEPARATOR_STR]
                .iter()
                .chain(parts)
                .collect();
            path.to_string_lossy().into_owned()
        };
        upsert_file(
            &db,
            item,
            &folder(&["media", "films", "\u{10FFFD}.mkv"]),
            1,
            1,
        )
        .await
        .unwrap();
        let under =
            async |lib, parts: &[&str]| has_files_under(&db, lib, &folder(parts)).await.unwrap();
        assert!(under(lib, &["media", "films"]).await);
        assert!(under(lib, &["media"]).await && under(lib, &[]).await);
        assert!(!under(lib, &["media", "film"]).await, "a longer name");
        assert!(!under(lib, &["media", "shows"]).await);
        assert!(!under(other, &["media", "films"]).await);
    }
}
