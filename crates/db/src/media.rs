//! Media files and what belongs to a file: probe results (streams and chapters), keyframe
//! indexes and external subtitles.

use sqlx::{AssertSqlSafe, FromRow, Sqlite, Transaction};
use truckbed_core::model::StreamKind;

use crate::{Db, Result, now_ms, parse_enum};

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
pub(crate) async fn upsert_file_on(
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
pub(crate) async fn set_external_subtitles_on(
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
    use crate::items::{settle_missing, upsert_scanned};
    use crate::test_support::{self, scanned};
    use truckbed_core::model::{ItemKind, LibraryKind};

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
