//! The TruckBed database.
//!
//! SQLite (WAL) only for v1; docs/architecture.md, "Server stack". All SQL lives in this crate,
//! behind repository functions grouped by table, so another backend would change this crate
//! and not its callers. The SQL itself is SQLite's dialect, not a portable subset.
//!
//! Queries are runtime-checked (`sqlx::query_as`), not compile-time macros: no database is
//! needed to build, and every repository function is covered by the tests in this crate.
//!
//! Query text built with `format!` is wrapped in `AssertSqlSafe`. The rule that makes that
//! true: only this crate's own constants (column lists) go into the text, and every value
//! is bound.

use std::path::Path;
use std::str::FromStr;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use sqlx::SqlitePool;
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions, SqliteSynchronous};

pub mod accounts;
pub mod audit;
pub mod items;
pub mod libraries;
pub mod meta;
pub mod plugins;
pub mod series;
pub mod sessions;
pub mod user_data;
pub mod users;
pub mod views;

pub use sqlx;

static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!("./migrations");

#[derive(Debug, thiserror::Error)]
pub enum DbError {
    #[error("database error: {0}")]
    Sqlx(#[from] sqlx::Error),
    #[error("migration failed: {0}")]
    Migrate(#[from] sqlx::migrate::MigrateError),
    #[error("corrupt row: {0}")]
    Corrupt(String),
    #[error("already exists: {0}")]
    Conflict(String),
}

impl DbError {
    /// `true` for UNIQUE constraint violations.
    pub fn is_unique_violation(&self) -> bool {
        matches!(self, DbError::Sqlx(sqlx::Error::Database(e)) if e.is_unique_violation())
            || matches!(self, DbError::Conflict(_))
    }
}

pub type Result<T, E = DbError> = std::result::Result<T, E>;

/// Handle to the database. Cheap to clone.
#[derive(Debug, Clone)]
pub struct Db {
    pool: SqlitePool,
}

impl Db {
    /// Opens (creating if needed) the database file and runs pending migrations.
    pub async fn open(path: &Path) -> Result<Self> {
        let options = SqliteConnectOptions::new()
            .filename(path)
            .create_if_missing(true);
        Self::connect(options, 8).await
    }

    /// A private in-memory database, for tests.
    pub async fn in_memory() -> Result<Self> {
        let options = SqliteConnectOptions::from_str("sqlite::memory:")?;
        // One connection: every in-memory connection would otherwise be its own database.
        Self::connect(options, 1).await
    }

    async fn connect(options: SqliteConnectOptions, max: u32) -> Result<Self> {
        let options = options
            .journal_mode(SqliteJournalMode::Wal)
            .synchronous(SqliteSynchronous::Normal)
            .foreign_keys(true)
            .busy_timeout(Duration::from_secs(10))
            .pragma("temp_store", "memory");
        let pool = SqlitePoolOptions::new()
            .max_connections(max)
            .min_connections(1)
            .connect_with(options)
            .await?;
        MIGRATOR.run(&pool).await?;
        Ok(Self { pool })
    }

    pub fn pool(&self) -> &SqlitePool {
        &self.pool
    }

    /// Checkpoints the WAL and closes the pool. Call on shutdown.
    pub async fn close(&self) {
        if let Err(e) = sqlx::query("PRAGMA wal_checkpoint(TRUNCATE)")
            .execute(&self.pool)
            .await
        {
            tracing::warn!("WAL checkpoint on shutdown failed: {e}");
        }
        self.pool.close().await;
    }
}

/// Current time in unix milliseconds.
pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
        .unwrap_or(0)
}

fn parse_enum<T: FromStr>(value: &str) -> Result<T>
where
    T::Err: std::fmt::Display,
{
    value
        .parse()
        .map_err(|e: T::Err| DbError::Corrupt(e.to_string()))
}

fn json_list(value: &str) -> Vec<String> {
    serde_json::from_str(value).unwrap_or_default()
}

fn to_json_list(values: &[String]) -> String {
    serde_json::to_string(values).unwrap_or_else(|_| "[]".into())
}

#[cfg(test)]
pub(crate) mod test_support {
    use super::*;
    use truckbed_core::model::{LibraryKind, Role};

    pub async fn db() -> Db {
        Db::in_memory().await.unwrap()
    }

    pub async fn user(db: &Db, name: &str, role: Role) -> i64 {
        users::create(
            db,
            &users::NewUser {
                username: name.into(),
                display_name: name.into(),
                password_hash: "x".into(),
                role,
                all_libraries: true,
                library_ids: vec![],
                email: None,
                email_verified: false,
            },
        )
        .await
        .unwrap()
    }

    pub async fn library(db: &Db, kind: LibraryKind) -> i64 {
        libraries::create(db, "Lib", kind, &["/media".into()])
            .await
            .unwrap()
    }
}

#[cfg(test)]
mod tests {
    use std::borrow::Cow;

    use sqlx::migrate::Migrator;
    use sqlx::{AssertSqlSafe, Row};

    use super::*;

    #[tokio::test]
    async fn migrations_apply_on_disk_and_reopen() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("truckbed.db");
        let db = Db::open(&path).await.unwrap();
        db.close().await;
        // Reopening runs the migrator again; it must be a no-op.
        let db = Db::open(&path).await.unwrap();
        db.close().await;
    }

    /// Creates the database file with only the first migration applied: the schema of the
    /// oldest server.
    async fn create_at_first_schema(path: &Path) -> SqlitePool {
        let first = MIGRATOR.iter().next().unwrap().clone();
        let migrator = Migrator {
            migrations: Cow::Owned(vec![first]),
            ..Migrator::DEFAULT
        };
        let options = SqliteConnectOptions::new()
            .filename(path)
            .create_if_missing(true)
            .foreign_keys(true);
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(options)
            .await
            .unwrap();
        migrator.run(&pool).await.unwrap();
        pool
    }

    #[tokio::test]
    async fn a_database_from_the_first_schema_upgrades_with_its_rows() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("truckbed.db");
        let old = create_at_first_schema(&path).await;
        for statement in [
            "INSERT INTO users (id, username, display_name, password_hash, role, created_at, updated_at)
             VALUES (1, 'ada', 'Ada', 'hash', 'admin', 1, 1)",
            "INSERT INTO libraries (id, name, kind, created_at, updated_at) VALUES (1, 'Films', 'movies', 1, 1)",
            "INSERT INTO library_paths (library_id, path) VALUES (1, '/media/films')",
            "INSERT INTO user_library_access (user_id, library_id) VALUES (1, 1)",
            "INSERT INTO items (id, library_id, kind, identity, title, sort_title, created_at, updated_at)
             VALUES (1, 1, 'movie', 'movie:/media/films/Alien (1979)', 'Alien', 'alien', 1, 1)",
            "INSERT INTO item_images (item_id, kind, path, source, updated_at)
             VALUES (1, 'poster', '/media/films/Alien (1979)/poster.jpg', 'local', 1)",
            "INSERT INTO media_files (id, item_id, path, size, mtime_ms, probed_at, created_at, updated_at)
             VALUES (1, 1, '/media/films/Alien (1979)/Alien.mkv', 100, 1, 1, 1, 1)",
            "INSERT INTO media_streams (file_id, stream_index, kind, codec) VALUES (1, 0, 'video', 'h264')",
            "INSERT INTO external_subtitles (file_id, path, codec) VALUES (1, '/media/films/Alien (1979)/Alien.en.srt', 'srt')",
            "INSERT INTO user_item_data (user_id, item_id, position_ms, played, updated_at) VALUES (1, 1, 5000, 1, 1)",
        ] {
            sqlx::query(statement).execute(&old).await.unwrap();
        }
        old.close().await;

        let db = Db::open(&path).await.unwrap();
        let applied: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM _sqlx_migrations WHERE success")
                .fetch_one(db.pool())
                .await
                .unwrap();
        assert_eq!(applied as usize, MIGRATOR.iter().count());

        // The old rows read back through the current repositories, with the columns that
        // later migrations added at their defaults.
        let user = users::get(&db, 1).await.unwrap().unwrap();
        assert_eq!(user.username, "ada");
        assert_eq!(user.email, None);
        assert!(!user.email_verified);
        let library = libraries::get(&db, 1).await.unwrap().unwrap();
        assert_eq!(library.paths, vec!["/media/films".to_owned()]);
        assert_eq!(items::get(&db, 1).await.unwrap().unwrap().title, "Alien");
        let file = items::file(&db, 1).await.unwrap().unwrap();
        assert_eq!(file.size, 100);
        let streams = items::streams(&db, 1).await.unwrap();
        assert_eq!(streams.len(), 1);
        assert!(!streams[0].is_commentary);
        assert_eq!(items::external_subtitles(&db, 1).await.unwrap().len(), 1);
        let (position, played): (i64, bool) = sqlx::query_as(
            "SELECT position_ms, played FROM user_item_data WHERE user_id = 1 AND item_id = 1",
        )
        .fetch_one(db.pool())
        .await
        .unwrap();
        assert_eq!((position, played), (5000, true));
        db.close().await;
    }

    /// Deleting a parent row makes SQLite look up its child rows by the foreign-key column,
    /// which scans the whole child table unless an index starts with that column.
    #[tokio::test]
    async fn every_foreign_key_column_leads_an_index() {
        let db = Db::in_memory().await.unwrap();
        let tables: Vec<String> = sqlx::query_scalar(
            "SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%'",
        )
        .fetch_all(db.pool())
        .await
        .unwrap();
        assert!(tables.len() > 10, "the schema's tables: {tables:?}");
        let mut unindexed = Vec::new();
        for table in &tables {
            // Columns that start an index, or are the rowid (`INTEGER PRIMARY KEY`).
            let mut leading: Vec<String> = sqlx::query_scalar(AssertSqlSafe(format!(
                "SELECT i.name FROM pragma_index_list('{table}') AS l, pragma_index_info(l.name) AS i
                 WHERE i.seqno = 0"
            )))
            .fetch_all(db.pool())
            .await
            .unwrap();
            let columns = sqlx::query(AssertSqlSafe(format!(
                "SELECT name, type, pk FROM pragma_table_info('{table}')"
            )))
            .fetch_all(db.pool())
            .await
            .unwrap();
            let key: Vec<_> = columns
                .iter()
                .filter(|c| c.get::<i64, _>("pk") > 0)
                .collect();
            if let [only] = key.as_slice()
                && only
                    .get::<String, _>("type")
                    .eq_ignore_ascii_case("INTEGER")
            {
                leading.push(only.get("name"));
            }
            let foreign: Vec<String> = sqlx::query_scalar(AssertSqlSafe(format!(
                "SELECT \"from\" FROM pragma_foreign_key_list('{table}')"
            )))
            .fetch_all(db.pool())
            .await
            .unwrap();
            for column in foreign {
                if !leading.contains(&column) {
                    unindexed.push(format!("{table}.{column}"));
                }
            }
        }
        assert!(
            unindexed.is_empty(),
            "foreign-key columns without an index that starts with them: {unindexed:?}"
        );
    }
}
