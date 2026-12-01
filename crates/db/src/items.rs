//! `items` and everything hanging off them: external ids, images, media files, streams and
//! external subtitles.

use nitrate_core::model::{ImageKind, ItemKind, StreamKind};
use sqlx::{FromRow, QueryBuilder, Sqlite};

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
            created_at: r.created_at,
        })
    }
}

const ITEM_COLUMNS: &str =
    "id, library_id, parent_id, kind, title, sort_title, original_title, year,
    index_number, index_number_end, overview, tagline, premiere_date, runtime_ms, community_rating,
    official_rating, genres, studios, path, metadata_refreshed_at, created_at";

/// Sort key derived from a title: case-folded, leading English articles dropped
/// ("The Matrix" sorts under M).
pub fn sort_title(title: &str) -> String {
    let lower = title.trim().to_lowercase();
    for article in ["the ", "a ", "an "] {
        if let Some(rest) = lower.strip_prefix(article)
            && !rest.is_empty()
        {
            return rest.to_owned();
        }
    }
    lower
}

/// Inserts an item, or updates its file-system facts if `identity` already exists.
/// Returns `(id, created)`. Titles from metadata are never overwritten by a rescan.
pub async fn upsert_scanned(db: &Db, item: &ScannedItem<'_>) -> Result<(i64, bool)> {
    let now = now_ms();
    // Insert first and fall back to updating, so concurrent scans can't both insert.
    let inserted: Option<i64> = sqlx::query_scalar(
        "INSERT INTO items (library_id, parent_id, kind, identity, title, sort_title, year,
            index_number, index_number_end, path, created_at, updated_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT (library_id, identity) DO NOTHING
         RETURNING id",
    )
    .bind(item.library_id)
    .bind(item.parent_id)
    .bind(item.kind.as_str())
    .bind(item.identity)
    .bind(item.title)
    .bind(sort_title(item.title))
    .bind(item.year)
    .bind(item.index_number)
    .bind(item.index_number_end)
    .bind(item.path)
    .bind(now)
    .bind(now)
    .fetch_optional(db.pool())
    .await?;
    if let Some(id) = inserted {
        return Ok((id, true));
    }
    let id: i64 = sqlx::query_scalar(
        "UPDATE items SET
            parent_id = ?, path = ?, index_number = ?, index_number_end = ?, missing_since = NULL,
            title      = CASE WHEN metadata_refreshed_at IS NULL THEN ? ELSE title END,
            sort_title = CASE WHEN metadata_refreshed_at IS NULL THEN ? ELSE sort_title END,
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
    .bind(item.year)
    .bind(now)
    .bind(item.library_id)
    .bind(item.identity)
    .fetch_one(db.pool())
    .await?;
    Ok((id, false))
}

pub async fn get(db: &Db, id: i64) -> Result<Option<Item>> {
    let row: Option<ItemRow> =
        sqlx::query_as(&format!("SELECT {ITEM_COLUMNS} FROM items WHERE id = ?"))
            .bind(id)
            .fetch_optional(db.pool())
            .await?;
    row.map(Item::try_from).transpose()
}

/// Every item of a library of one kind (for metadata refresh jobs).
pub async fn list_by_kind(db: &Db, library_id: i64, kind: ItemKind) -> Result<Vec<Item>> {
    let rows: Vec<ItemRow> = sqlx::query_as(&format!(
        "SELECT {ITEM_COLUMNS} FROM items WHERE library_id = ? AND kind = ? ORDER BY id"
    ))
    .bind(library_id)
    .bind(kind.as_str())
    .fetch_all(db.pool())
    .await?;
    rows.into_iter().map(Item::try_from).collect()
}

/// Items whose metadata was never refreshed, oldest first.
pub async fn needing_metadata(db: &Db, library_id: i64) -> Result<Vec<Item>> {
    let rows: Vec<ItemRow> = sqlx::query_as(&format!(
        "SELECT {ITEM_COLUMNS} FROM items
         WHERE library_id = ? AND metadata_refreshed_at IS NULL
         ORDER BY CASE kind WHEN 'series' THEN 0 WHEN 'movie' THEN 1 WHEN 'season' THEN 2 ELSE 3 END, id"
    ))
    .bind(library_id)
    .fetch_all(db.pool())
    .await?;
    rows.into_iter().map(Item::try_from).collect()
}

pub async fn set_metadata(db: &Db, id: i64, m: &ItemMetadata) -> Result<()> {
    let sort = m
        .sort_title
        .clone()
        .or_else(|| m.title.as_deref().map(sort_title));
    sqlx::query(
        "UPDATE items SET
            title            = COALESCE(?, title),
            original_title   = COALESCE(?, original_title),
            sort_title       = COALESCE(?, sort_title),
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
            updated_at       = ?
         WHERE id = ?",
    )
    .bind(&m.title)
    .bind(&m.original_title)
    .bind(sort)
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

/// Forget that metadata was fetched, so the next refresh redoes it.
pub async fn clear_metadata_refreshed(db: &Db, id: i64) -> Result<()> {
    sqlx::query("UPDATE items SET metadata_refreshed_at = NULL WHERE id = ?")
        .bind(id)
        .execute(db.pool())
        .await?;
    Ok(())
}

/// Marks every item of a library for metadata refresh.
pub async fn clear_library_metadata_refreshed(db: &Db, library_id: i64) -> Result<()> {
    sqlx::query("UPDATE items SET metadata_refreshed_at = NULL WHERE library_id = ?")
        .bind(library_id)
        .execute(db.pool())
        .await?;
    Ok(())
}

pub async fn delete(db: &Db, id: i64) -> Result<()> {
    sqlx::query("DELETE FROM items WHERE id = ?")
        .bind(id)
        .execute(db.pool())
        .await?;
    Ok(())
}

/// Removes items left empty after files were deleted: movies/episodes without files,
/// then seasons without episodes, then series without seasons. Returns removed ids.
pub async fn delete_empty(db: &Db, library_id: i64) -> Result<Vec<i64>> {
    let mut removed = Vec::new();
    let steps = [
        "SELECT id FROM items i WHERE library_id = ? AND kind IN ('movie', 'episode')
           AND NOT EXISTS (SELECT 1 FROM media_files f WHERE f.item_id = i.id)",
        "SELECT id FROM items i WHERE library_id = ? AND kind = 'season'
           AND NOT EXISTS (SELECT 1 FROM items c WHERE c.parent_id = i.id)",
        "SELECT id FROM items i WHERE library_id = ? AND kind = 'series'
           AND NOT EXISTS (SELECT 1 FROM items c WHERE c.parent_id = i.id)",
    ];
    for sql in steps {
        let ids: Vec<i64> = sqlx::query_scalar(sql)
            .bind(library_id)
            .fetch_all(db.pool())
            .await?;
        for id in &ids {
            delete(db, *id).await?;
        }
        removed.extend(ids);
    }
    Ok(removed)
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
    type Error = nitrate_core::model::UnknownVariant;

    fn try_from(value: String) -> std::result::Result<Self, Self::Error> {
        value.parse().map(KindColumn)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SortBy {
    #[default]
    Title,
    DateAdded,
    Year,
    Rating,
}

#[derive(Debug, Clone, Default)]
pub struct ListQuery {
    pub sort: SortBy,
    pub descending: bool,
    pub search: Option<String>,
    pub limit: i64,
    pub offset: i64,
}

fn push_summary_select(qb: &mut QueryBuilder<'_, Sqlite>, user_id: i64) {
    qb.push(
        "SELECT i.id, i.library_id, i.parent_id, i.kind, i.title, i.year, i.index_number,
            i.index_number_end, i.premiere_date,
            COALESCE(i.runtime_ms, (SELECT MAX(f.duration_ms) FROM media_files f WHERE f.item_id = i.id)) AS runtime_ms,
            i.community_rating,
            (SELECT m.updated_at FROM item_images m WHERE m.item_id = i.id AND m.kind = 'poster') AS poster_tag,
            (SELECT m.updated_at FROM item_images m WHERE m.item_id = i.id AND m.kind = 'backdrop') AS backdrop_tag,
            (SELECT m.updated_at FROM item_images m WHERE m.item_id = i.id AND m.kind = 'thumb') AS thumb_tag,
            (SELECT m.updated_at FROM item_images m WHERE m.item_id = i.id AND m.kind = 'logo') AS logo_tag,
            (SELECT COUNT(*) FROM items c WHERE c.parent_id = i.id) AS child_count,
            CASE WHEN i.kind IN ('series', 'season') THEN (
                SELECT COUNT(*) FROM items e
                WHERE e.kind = 'episode'
                  AND (e.parent_id = i.id OR e.parent_id IN (SELECT s.id FROM items s WHERE s.parent_id = i.id))
                  AND NOT EXISTS (SELECT 1 FROM user_item_data d
                                  WHERE d.item_id = e.id AND d.played = 1 AND d.user_id = ",
    );
    qb.push_bind(user_id);
    qb.push(
        "))
            ELSE 0 END AS unplayed_count,
            COALESCE(u.position_ms, 0) AS position_ms,
            COALESCE(u.played, 0) AS played,
            i.created_at
         FROM items i
         LEFT JOIN user_item_data u ON u.item_id = i.id AND u.user_id = ",
    );
    qb.push_bind(user_id);
}

fn push_library_filter(qb: &mut QueryBuilder<'_, Sqlite>, libraries: Option<&[i64]>) {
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

/// Top-level items (movies, series) of a library, sorted and paged. Returns the page
/// and the total number of matches.
pub async fn list_top_level(
    db: &Db,
    library_id: i64,
    user_id: i64,
    query: &ListQuery,
) -> Result<(Vec<ItemSummary>, i64)> {
    let pattern = query
        .search
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| format!("%{}%", like_escape(s)));

    let mut count = QueryBuilder::<Sqlite>::new(
        "SELECT COUNT(*) FROM items i WHERE i.parent_id IS NULL AND i.library_id = ",
    );
    count.push_bind(library_id);
    if let Some(p) = &pattern {
        count
            .push(" AND i.title LIKE ")
            .push_bind(p.clone())
            .push(" ESCAPE '\\'");
    }
    let total: i64 = count.build_query_scalar().fetch_one(db.pool()).await?;

    let mut qb = QueryBuilder::<Sqlite>::new("");
    push_summary_select(&mut qb, user_id);
    qb.push(" WHERE i.parent_id IS NULL AND i.library_id = ");
    qb.push_bind(library_id);
    if let Some(p) = pattern {
        qb.push(" AND i.title LIKE ")
            .push_bind(p)
            .push(" ESCAPE '\\'");
    }
    let dir = if query.descending { "DESC" } else { "ASC" };
    let order = match query.sort {
        SortBy::Title => format!("i.sort_title COLLATE NOCASE {dir}"),
        SortBy::DateAdded => format!("i.created_at {dir}"),
        SortBy::Year => format!("i.year {dir}, i.premiere_date {dir}"),
        SortBy::Rating => format!("i.community_rating {dir}"),
    };
    qb.push(format!(
        " ORDER BY {order}, i.sort_title COLLATE NOCASE, i.id LIMIT "
    ));
    qb.push_bind(query.limit.clamp(1, 500));
    qb.push(" OFFSET ");
    qb.push_bind(query.offset.max(0));
    let items = qb.build_query_as().fetch_all(db.pool()).await?;
    Ok((items, total))
}

/// Direct children (seasons of a series, episodes of a season), in order.
pub async fn children(db: &Db, parent_id: i64, user_id: i64) -> Result<Vec<ItemSummary>> {
    let mut qb = QueryBuilder::<Sqlite>::new("");
    push_summary_select(&mut qb, user_id);
    qb.push(" WHERE i.parent_id = ");
    qb.push_bind(parent_id);
    qb.push(" ORDER BY i.index_number IS NULL, i.index_number, i.sort_title COLLATE NOCASE, i.id");
    Ok(qb.build_query_as().fetch_all(db.pool()).await?)
}

pub async fn summary(db: &Db, id: i64, user_id: i64) -> Result<Option<ItemSummary>> {
    let mut qb = QueryBuilder::<Sqlite>::new("");
    push_summary_select(&mut qb, user_id);
    qb.push(" WHERE i.id = ");
    qb.push_bind(id);
    Ok(qb.build_query_as().fetch_optional(db.pool()).await?)
}

/// Partially watched movies/episodes, most recently watched first.
pub async fn resume(
    db: &Db,
    user_id: i64,
    libraries: Option<&[i64]>,
    limit: i64,
) -> Result<Vec<ItemSummary>> {
    let mut qb = QueryBuilder::<Sqlite>::new("");
    push_summary_select(&mut qb, user_id);
    qb.push(" WHERE u.position_ms > 0 AND u.played = 0 AND i.kind IN ('movie', 'episode')");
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
    qb.push(" WHERE i.parent_id IS NULL");
    push_library_filter(&mut qb, libraries);
    qb.push(" ORDER BY i.created_at DESC, i.id DESC LIMIT ");
    qb.push_bind(limit.clamp(1, 100));
    Ok(qb.build_query_as().fetch_all(db.pool()).await?)
}

/// Movies, series and episodes whose title contains `query` (case-insensitive), best
/// matches first: titles starting with the query, then movies/series before episodes, then
/// by sort title.
pub async fn search(
    db: &Db,
    user_id: i64,
    libraries: Option<&[i64]>,
    query: &str,
    limit: i64,
) -> Result<Vec<ItemSummary>> {
    let query = query.trim();
    if query.is_empty() {
        return Ok(Vec::new());
    }
    let escaped = like_escape(query);
    let mut qb = QueryBuilder::<Sqlite>::new("");
    push_summary_select(&mut qb, user_id);
    qb.push(" WHERE i.kind IN ('movie', 'series', 'episode') AND i.title LIKE ")
        .push_bind(format!("%{escaped}%"))
        .push(" ESCAPE '\\'");
    push_library_filter(&mut qb, libraries);
    qb.push(" ORDER BY (i.title LIKE ")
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
    sqlx::query(
        "INSERT INTO item_external_ids (item_id, provider, value) VALUES (?, ?, ?)
         ON CONFLICT (item_id, provider) DO UPDATE SET value = excluded.value",
    )
    .bind(item_id)
    .bind(provider)
    .bind(value)
    .execute(db.pool())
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

// ---- images -------------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub struct Image {
    pub kind: ImageKind,
    pub path: String,
    pub source: String,
    pub updated_at: i64,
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
         SET path = excluded.path, source = excluded.source, updated_at = excluded.updated_at",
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
    let rows: Vec<(String, String, String, i64)> = sqlx::query_as(
        "SELECT kind, path, source, updated_at FROM item_images WHERE item_id = ? ORDER BY kind",
    )
    .bind(item_id)
    .fetch_all(db.pool())
    .await?;
    rows.into_iter()
        .map(|(kind, path, source, updated_at)| {
            Ok(Image {
                kind: parse_enum(&kind)?,
                path,
                source,
                updated_at,
            })
        })
        .collect()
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
    let now = now_ms();
    let existing: Option<(i64, i64, i64)> =
        sqlx::query_as("SELECT id, size, mtime_ms FROM media_files WHERE path = ?")
            .bind(path)
            .fetch_optional(db.pool())
            .await?;
    match existing {
        Some((id, old_size, old_mtime)) => {
            let changed = old_size != size || old_mtime != mtime_ms;
            sqlx::query(
                "UPDATE media_files SET item_id = ?, size = ?, mtime_ms = ?, missing_since = NULL,
                    probed_at    = CASE WHEN ? THEN NULL ELSE probed_at END,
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
            .bind(now)
            .bind(id)
            .execute(db.pool())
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
            .fetch_one(db.pool())
            .await?;
            Ok((id, FileChange::Added))
        }
    }
}

pub async fn file(db: &Db, id: i64) -> Result<Option<MediaFile>> {
    Ok(sqlx::query_as(&format!(
        "SELECT {FILE_COLUMNS} FROM media_files WHERE id = ?"
    ))
    .bind(id)
    .fetch_optional(db.pool())
    .await?)
}

pub async fn files_for_item(db: &Db, item_id: i64) -> Result<Vec<MediaFile>> {
    Ok(sqlx::query_as(&format!(
        "SELECT {FILE_COLUMNS} FROM media_files WHERE item_id = ? ORDER BY path"
    ))
    .bind(item_id)
    .fetch_all(db.pool())
    .await?)
}

/// `(id, path)` of every file in a library, for spotting deleted files.
pub async fn library_file_paths(db: &Db, library_id: i64) -> Result<Vec<(i64, String)>> {
    Ok(sqlx::query_as(
        "SELECT f.id, f.path FROM media_files f JOIN items i ON i.id = f.item_id WHERE i.library_id = ?",
    )
    .bind(library_id)
    .fetch_all(db.pool())
    .await?)
}

pub async fn delete_file(db: &Db, id: i64) -> Result<()> {
    sqlx::query("DELETE FROM media_files WHERE id = ?")
        .bind(id)
        .execute(db.pool())
        .await?;
    Ok(())
}

/// Files that were never probed (or changed since), oldest first.
pub async fn files_needing_probe(db: &Db, library_id: i64) -> Result<Vec<MediaFile>> {
    Ok(sqlx::query_as(&format!(
        "SELECT {FILE_COLUMNS} FROM media_files
         WHERE probed_at IS NULL AND item_id IN (SELECT id FROM items WHERE library_id = ?)
         ORDER BY id"
    ))
    .bind(library_id)
    .fetch_all(db.pool())
    .await?)
}

/// Probed files without a keyframe index.
pub async fn files_needing_keyframes(db: &Db, library_id: i64) -> Result<Vec<MediaFile>> {
    Ok(sqlx::query_as(&format!(
        "SELECT {FILE_COLUMNS} FROM media_files
         WHERE probed_at IS NOT NULL AND probe_error IS NULL AND keyframes_at IS NULL
           AND item_id IN (SELECT id FROM items WHERE library_id = ?)
         ORDER BY id"
    ))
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

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ProbeResult {
    pub container: Option<String>,
    pub duration_ms: Option<i64>,
    pub bitrate: Option<i64>,
    pub streams: Vec<MediaStream>,
}

/// Stores a successful probe, replacing any previous streams.
pub async fn set_probe(db: &Db, file_id: i64, probe: &ProbeResult) -> Result<()> {
    let mut tx = db.pool().begin().await?;
    sqlx::query(
        "UPDATE media_files SET container = ?, duration_ms = ?, bitrate = ?, probed_at = ?,
            probe_error = NULL, updated_at = ? WHERE id = ?",
    )
    .bind(&probe.container)
    .bind(probe.duration_ms)
    .bind(probe.bitrate)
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
                sample_rate, bitrate)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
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
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(())
}

/// Records that probing failed, so the file isn't retried until it changes.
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
            is_hearing_impaired, width, height, frame_rate, pix_fmt, bit_depth, color_primaries,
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

/// Replaces the set of sidecar subtitles of a file, keeping ids of ones that still exist.
pub async fn set_external_subtitles(
    db: &Db,
    file_id: i64,
    subs: &[NewExternalSubtitle],
) -> Result<()> {
    let mut tx = db.pool().begin().await?;
    let existing: Vec<(i64, String)> =
        sqlx::query_as("SELECT id, path FROM external_subtitles WHERE file_id = ?")
            .bind(file_id)
            .fetch_all(&mut *tx)
            .await?;
    for (id, path) in &existing {
        if !subs.iter().any(|s| &s.path == path) {
            sqlx::query("DELETE FROM external_subtitles WHERE id = ?")
                .bind(id)
                .execute(&mut *tx)
                .await?;
        }
    }
    for s in subs {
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
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(())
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
    use nitrate_core::model::{LibraryKind, Role};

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
                        ..Default::default()
                    },
                ],
            },
        )
        .await
        .unwrap();
        assert!(files_needing_probe(&db, lib).await.unwrap().is_empty());
        assert_eq!(streams(&db, file).await.unwrap().len(), 2);

        set_keyframes(&db, file, &[0, 2002, 4004]).await.unwrap();
        assert_eq!(
            keyframes(&db, file).await.unwrap().unwrap(),
            vec![0, 2002, 4004]
        );
        assert!(files_needing_keyframes(&db, lib).await.unwrap().is_empty());

        let (_, change) = upsert_file(&db, item, "/m/a.mkv", 100, 1).await.unwrap();
        assert_eq!(change, FileChange::Unchanged);
        let (_, change) = upsert_file(&db, item, "/m/a.mkv", 101, 2).await.unwrap();
        assert_eq!(change, FileChange::Modified);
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

        delete_file(&db, file).await.unwrap();
        assert_eq!(delete_empty(&db, lib).await.unwrap(), vec![item]);
    }

    #[tokio::test]
    async fn browse_with_watch_state_and_access_filter() {
        let db = test_support::db().await;
        let user = test_support::user(&db, "u", Role::User).await;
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
        crate::user_data::set_progress(&db, user, episodes[1], 45_000, Some(600_000))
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
            eps.iter().map(|e| e.index_number).collect::<Vec<_>>(),
            vec![Some(1), Some(2)]
        );
        assert!(eps[1].played);
        assert_eq!(eps[0].position_ms, 45_000);

        let resume_all = resume(&db, user, None, 10).await.unwrap();
        assert_eq!(resume_all.len(), 1);
        assert!(resume(&db, user, Some(&[]), 10).await.unwrap().is_empty());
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
}
