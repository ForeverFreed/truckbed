//! `libraries` and `library_paths`.

use std::path::{Component, Path};

use sqlx::{FromRow, Sqlite, Transaction};
use truckbed_core::model::LibraryKind;

use crate::{Db, DbError, Result, now_ms, parse_enum};

#[derive(Debug, Clone, PartialEq)]
pub struct Library {
    pub id: i64,
    pub name: String,
    pub kind: LibraryKind,
    pub paths: Vec<String>,
    pub created_at: i64,
    pub last_scan_at: Option<i64>,
    /// Files the last scan couldn't read, analyze or look up.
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

/// Two library folders one of which is, contains or lies inside the other. A file belongs to
/// one library, so their scans would take each other's files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderOverlap {
    pub folder: LibraryFolder,
    pub other: LibraryFolder,
}

/// A folder with the library it belongs to.
#[derive(Debug, Clone, PartialEq, Eq, FromRow)]
pub struct LibraryFolder {
    pub library_id: i64,
    pub library: String,
    pub path: String,
}

impl std::fmt::Display for FolderOverlap {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (folder, other) = (&self.folder.path, &self.other.path);
        let (a, b) = (components(folder), components(other));
        let how = if a == b {
            "is the same folder as"
        } else if a.starts_with(&b) {
            "is inside"
        } else {
            "contains"
        };
        write!(f, "`{folder}` {how} `{other}`, a folder of ")?;
        if self.folder.library_id == self.other.library_id {
            f.write_str("the same library")
        } else {
            write!(f, "the library \"{}\"", self.other.library)
        }
    }
}

/// Why a library wasn't saved. Nothing was changed.
#[derive(Debug, thiserror::Error)]
pub enum SaveError {
    #[error("{0}")]
    Overlap(FolderOverlap),
    #[error(transparent)]
    Db(#[from] DbError),
}

impl From<sqlx::Error> for SaveError {
    fn from(e: sqlx::Error) -> Self {
        Self::Db(e.into())
    }
}

/// A folder's path as the names on the way to it, for comparing: without `.`, `..` and
/// repeated or trailing separators, and in lower case on Windows, where names differ in more
/// than case.
fn components(path: &str) -> Vec<String> {
    let mut parts: Vec<String> = Vec::new();
    // Names below the root, which is its own parent.
    let mut below = 0;
    for part in Path::new(path).components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                if below > 0 {
                    parts.pop();
                    below -= 1;
                }
            }
            part => {
                below += usize::from(matches!(part, Component::Normal(_)));
                let name = part.as_os_str().to_string_lossy();
                parts.push(if cfg!(windows) {
                    name.to_lowercase()
                } else {
                    name.into_owned()
                });
            }
        }
    }
    parts
}

fn overlap(a: &str, b: &str) -> bool {
    let (a, b) = (components(a), components(b));
    a.starts_with(&b) || b.starts_with(&a)
}

/// Every two folders of the libraries that overlap. Saving a library refuses new ones, so
/// these were stored before that rule.
pub fn overlaps(libraries: &[Library]) -> Vec<FolderOverlap> {
    let folders: Vec<LibraryFolder> = libraries
        .iter()
        .flat_map(|l| {
            l.paths.iter().map(|path| LibraryFolder {
                library_id: l.id,
                library: l.name.clone(),
                path: path.clone(),
            })
        })
        .collect();
    let mut found = Vec::new();
    for (n, folder) in folders.iter().enumerate() {
        for other in &folders[n + 1..] {
            if overlap(&folder.path, &other.path) {
                found.push(FolderOverlap {
                    folder: folder.clone(),
                    other: other.clone(),
                });
            }
        }
    }
    found
}

/// Stores a new library with its folders as they are given. What someone adds goes through
/// [`add`], which refuses folders that overlap.
pub async fn create(db: &Db, name: &str, kind: LibraryKind, paths: &[String]) -> Result<i64> {
    let mut tx = db.pool().begin_with("BEGIN IMMEDIATE").await?;
    let id = insert(&mut tx, name, kind).await?;
    store_paths(&mut tx, id, paths).await?;
    tx.commit().await?;
    Ok(id)
}

/// Adds a library, unless one of its folders overlaps another or a folder of any library.
pub async fn add(
    db: &Db,
    name: &str,
    kind: LibraryKind,
    paths: &[String],
) -> Result<i64, SaveError> {
    let mut tx = db.pool().begin_with("BEGIN IMMEDIATE").await?;
    let id = insert(&mut tx, name, kind).await?;
    check_folders(&mut tx, id, name, paths).await?;
    store_paths(&mut tx, id, paths).await?;
    tx.commit().await?;
    Ok(id)
}

async fn insert(tx: &mut Transaction<'_, Sqlite>, name: &str, kind: LibraryKind) -> Result<i64> {
    let now = now_ms();
    Ok(sqlx::query_scalar(
        "INSERT INTO libraries (name, kind, created_at, updated_at) VALUES (?, ?, ?, ?) RETURNING id",
    )
    .bind(name)
    .bind(kind.as_str())
    .bind(now)
    .bind(now)
    .fetch_one(&mut **tx)
    .await?)
}

async fn store_paths(tx: &mut Transaction<'_, Sqlite>, id: i64, paths: &[String]) -> Result<()> {
    for path in paths {
        sqlx::query("INSERT OR IGNORE INTO library_paths (library_id, path) VALUES (?, ?)")
            .bind(id)
            .bind(path)
            .execute(&mut **tx)
            .await?;
    }
    Ok(())
}

/// Refuses `paths` as the folders of library `id` when one that it doesn't have yet overlaps
/// another of them or a folder of another library. The caller's transaction holds the write
/// lock and stores them. A folder the library has already passes, so a library that overlaps
/// from before can still be renamed and can give up its folders one at a time.
async fn check_folders(
    tx: &mut Transaction<'_, Sqlite>,
    id: i64,
    name: &str,
    paths: &[String],
) -> Result<(), SaveError> {
    let stored: Vec<LibraryFolder> = sqlx::query_as(
        "SELECT p.library_id, l.name AS library, p.path
         FROM library_paths p JOIN libraries l ON l.id = p.library_id
         ORDER BY p.library_id, p.path",
    )
    .fetch_all(&mut **tx)
    .await?;
    let (own, others): (Vec<_>, Vec<_>) = stored.into_iter().partition(|f| f.library_id == id);
    let folder = |path: &String| LibraryFolder {
        library_id: id,
        library: name.to_owned(),
        path: path.clone(),
    };
    for (n, path) in paths.iter().enumerate() {
        let known = components(path);
        if own.iter().any(|f| components(&f.path) == known) {
            continue;
        }
        let siblings = paths.iter().enumerate().filter(|(m, _)| *m != n);
        let other = others
            .iter()
            .find(|f| overlap(path, &f.path))
            .cloned()
            .or_else(|| {
                siblings
                    .map(|(_, p)| p)
                    .find(|p| overlap(path, p))
                    .map(folder)
            });
        if let Some(other) = other {
            return Err(SaveError::Overlap(FolderOverlap {
                folder: folder(path),
                other,
            }));
        }
    }
    Ok(())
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

/// Renames and/or replaces the folder list, unless a new folder in it overlaps another or a
/// folder of any other library. The kind can't change: that would invalidate every item in
/// the library. `false` when there is no such library.
pub async fn update(
    db: &Db,
    id: i64,
    name: Option<&str>,
    paths: Option<&[String]>,
) -> Result<bool, SaveError> {
    let mut tx = db.pool().begin_with("BEGIN IMMEDIATE").await?;
    let stored: Option<String> = sqlx::query_scalar(
        "UPDATE libraries SET name = COALESCE(?, name), updated_at = ? WHERE id = ?
         RETURNING name",
    )
    .bind(name)
    .bind(now_ms())
    .bind(id)
    .fetch_optional(&mut *tx)
    .await?;
    let Some(name) = stored else {
        return Ok(false);
    };
    if let Some(paths) = paths {
        check_folders(&mut tx, id, &name, paths).await?;
        sqlx::query("DELETE FROM library_paths WHERE library_id = ?")
            .bind(id)
            .execute(&mut *tx)
            .await?;
        store_paths(&mut tx, id, paths).await?;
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

    #[test]
    fn folders_are_compared_by_name_not_as_text() {
        let root = Path::new("/").join("media").join("Movies");
        let movies = root.to_string_lossy().into_owned();
        let sep = std::path::MAIN_SEPARATOR;
        for other in [
            format!("{movies}{sep}"),
            format!("{movies}{sep}Kids"),
            format!("{movies}2{sep}..{sep}Movies{sep}.{sep}Kids{sep}"),
            format!("{sep}media"),
            format!("{sep}"),
        ] {
            assert!(
                overlap(&movies, &other) && overlap(&other, &movies),
                "{other}"
            );
        }
        for other in [
            format!("{movies}2"),
            format!("{sep}media{sep}Mov"),
            format!("{sep}Movies"),
            format!("{sep}..{sep}Movies"),
        ] {
            assert!(!overlap(&movies, &other), "{other}");
        }
        assert_eq!(
            overlap("/media/movies", "/media/Movies"),
            cfg!(windows),
            "case counts, except on Windows"
        );
    }

    /// Of libraries added at the same moment over one folder, one is stored.
    #[tokio::test]
    async fn a_folder_added_twice_at_once_is_stored_once() {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("truckbed.db")).await.unwrap();
        let mut adds = tokio::task::JoinSet::new();
        for n in 0..8 {
            let db = db.clone();
            adds.spawn(async move {
                let name = format!("L{n}");
                add(&db, &name, LibraryKind::Movies, &["/media".into()]).await
            });
        }
        let mut stored = 0;
        for result in adds.join_all().await {
            match result {
                Ok(_) => stored += 1,
                Err(SaveError::Overlap(o)) => assert_eq!(o.other.path, "/media"),
                Err(e) => panic!("{e}"),
            }
        }
        assert_eq!(stored, 1);
        assert_eq!(list(&db).await.unwrap().len(), 1);
        db.close().await;
    }
}
