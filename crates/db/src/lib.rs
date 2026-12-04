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
    use super::*;

    #[tokio::test]
    async fn migrations_apply_on_disk_and_reopen() {
        let dir = std::env::temp_dir().join(format!("truckbed-db-test-{}", now_ms()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("truckbed.db");
        let db = Db::open(&path).await.unwrap();
        db.close().await;
        // Reopening runs the migrator again; it must be a no-op.
        let db = Db::open(&path).await.unwrap();
        db.close().await;
        std::fs::remove_dir_all(dir).unwrap();
    }
}
