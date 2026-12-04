//! `libraries` and `library_paths`.

use sqlx::FromRow;
use truckbed_core::model::LibraryKind;

use crate::{Db, Result, now_ms, parse_enum};

#[derive(Debug, Clone, PartialEq)]
pub struct Library {
    pub id: i64,
    pub name: String,
    pub kind: LibraryKind,
    pub paths: Vec<String>,
    pub created_at: i64,
    pub last_scan_at: Option<i64>,
    /// Files the last scan couldn't read, analyse or look up.
    pub last_scan_failures: u64,
}

#[derive(FromRow)]
struct LibraryRow {
    id: i64,
    name: String,
    kind: String,
    created_at: i64,
    last_scan_at: Option<i64>,
    last_scan_failures: i64,
}

async fn hydrate(db: &Db, row: LibraryRow) -> Result<Library> {
    let paths =
        sqlx::query_scalar("SELECT path FROM library_paths WHERE library_id = ? ORDER BY path")
            .bind(row.id)
            .fetch_all(db.pool())
            .await?;
    Ok(Library {
        id: row.id,
        name: row.name,
        kind: parse_enum(&row.kind)?,
        paths,
        created_at: row.created_at,
        last_scan_at: row.last_scan_at,
        last_scan_failures: row.last_scan_failures.max(0) as u64,
    })
}

pub async fn create(db: &Db, name: &str, kind: LibraryKind, paths: &[String]) -> Result<i64> {
    let now = now_ms();
    let mut tx = db.pool().begin().await?;
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO libraries (name, kind, created_at, updated_at) VALUES (?, ?, ?, ?) RETURNING id",
    )
    .bind(name)
    .bind(kind.as_str())
    .bind(now)
    .bind(now)
    .fetch_one(&mut *tx)
    .await?;
    for path in paths {
        sqlx::query("INSERT OR IGNORE INTO library_paths (library_id, path) VALUES (?, ?)")
            .bind(id)
            .bind(path)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok(id)
}

pub async fn get(db: &Db, id: i64) -> Result<Option<Library>> {
    let row: Option<LibraryRow> = sqlx::query_as(
        "SELECT id, name, kind, created_at, last_scan_at, last_scan_failures FROM libraries WHERE id = ?",
    )
    .bind(id)
    .fetch_optional(db.pool())
    .await?;
    match row {
        Some(row) => Ok(Some(hydrate(db, row).await?)),
        None => Ok(None),
    }
}

pub async fn list(db: &Db) -> Result<Vec<Library>> {
    let rows: Vec<LibraryRow> = sqlx::query_as(
        "SELECT id, name, kind, created_at, last_scan_at, last_scan_failures FROM libraries ORDER BY name COLLATE NOCASE, id",
    )
    .fetch_all(db.pool())
    .await?;
    let mut libraries = Vec::with_capacity(rows.len());
    for row in rows {
        libraries.push(hydrate(db, row).await?);
    }
    Ok(libraries)
}

/// Renames and/or replaces the folder list. The kind can't change: that would invalidate
/// every item in the library.
pub async fn update(
    db: &Db,
    id: i64,
    name: Option<&str>,
    paths: Option<&[String]>,
) -> Result<bool> {
    let mut tx = db.pool().begin().await?;
    let result =
        sqlx::query("UPDATE libraries SET name = COALESCE(?, name), updated_at = ? WHERE id = ?")
            .bind(name)
            .bind(now_ms())
            .bind(id)
            .execute(&mut *tx)
            .await?;
    if result.rows_affected() == 0 {
        return Ok(false);
    }
    if let Some(paths) = paths {
        sqlx::query("DELETE FROM library_paths WHERE library_id = ?")
            .bind(id)
            .execute(&mut *tx)
            .await?;
        for path in paths {
            sqlx::query("INSERT OR IGNORE INTO library_paths (library_id, path) VALUES (?, ?)")
                .bind(id)
                .bind(path)
                .execute(&mut *tx)
                .await?;
        }
    }
    tx.commit().await?;
    Ok(true)
}

/// Records a finished scan and how many files it couldn't handle.
pub async fn set_scanned(db: &Db, id: i64, failures: u64) -> Result<()> {
    sqlx::query("UPDATE libraries SET last_scan_at = ?, last_scan_failures = ? WHERE id = ?")
        .bind(now_ms())
        .bind(i64::try_from(failures).unwrap_or(i64::MAX))
        .bind(id)
        .execute(db.pool())
        .await?;
    Ok(())
}

pub async fn delete(db: &Db, id: i64) -> Result<bool> {
    let result = sqlx::query("DELETE FROM libraries WHERE id = ?")
        .bind(id)
        .execute(db.pool())
        .await?;
    Ok(result.rows_affected() > 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support;

    #[tokio::test]
    async fn crud() {
        let db = test_support::db().await;
        let id = create(
            &db,
            "Movies",
            LibraryKind::Movies,
            &["/b".into(), "/a".into()],
        )
        .await
        .unwrap();
        let lib = get(&db, id).await.unwrap().unwrap();
        assert_eq!(lib.paths, vec!["/a", "/b"]);
        assert_eq!(lib.kind, LibraryKind::Movies);

        assert!(
            update(&db, id, Some("Films"), Some(&["/c".into()]))
                .await
                .unwrap()
        );
        let lib = get(&db, id).await.unwrap().unwrap();
        assert_eq!(
            (lib.name.as_str(), lib.paths),
            ("Films", vec!["/c".to_owned()])
        );

        set_scanned(&db, id, 3).await.unwrap();
        let scanned = get(&db, id).await.unwrap().unwrap();
        assert!(scanned.last_scan_at.is_some());
        assert_eq!(scanned.last_scan_failures, 3);
        assert_eq!(list(&db).await.unwrap().len(), 1);
        assert!(delete(&db, id).await.unwrap());
        assert!(!update(&db, id, Some("x"), None).await.unwrap());
    }
}
