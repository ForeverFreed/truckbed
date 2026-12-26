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

use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use sqlx::SqlitePool;
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions, SqliteSynchronous};

pub mod accounts;
pub mod audit;
mod file;
pub mod filter;
pub mod history;
pub mod images;
pub mod items;
pub mod libraries;
pub mod matches;
pub mod media;
pub mod meta;
pub mod metrics;
pub mod notifications;
pub mod playlists;
pub mod plugins;
pub mod roles;
pub mod series;
pub mod sessions;
pub mod themes;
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
    #[error("cannot prepare the database file: {0}")]
    File(#[from] std::io::Error),
    #[error(
        "the database has to be copied before it is upgraded, and that failed, so nothing was \
         upgraded: {reason}. The copy goes to {} and takes about as much space as the database \
         ({} MB)",
        copy.display(),
        bytes.div_ceil(1_000_000)
    )]
    Copy {
        copy: PathBuf,
        /// The size of the database.
        bytes: u64,
        reason: String,
    },
    #[error("corrupt row: {0}")]
    Corrupt(String),
    #[error("already exists: {0}")]
    Conflict(String),
    #[error("{0}")]
    Refused(#[from] Refusal),
}

/// A write the stored state doesn't allow. Nothing was changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Refusal {
    /// The role named for an account or an invite doesn't exist.
    #[error("there is no such role")]
    RoleNotFound,
    /// Usernames and email addresses are one account's each, in any case.
    #[error("another account has this username")]
    UsernameTaken,
    #[error("another account has this email address")]
    EmailTaken,
    #[error("there is no library {0}")]
    UnknownLibrary(i64),
    /// It would leave no enabled account in the built-in Admin role.
    #[error("can't remove the last admin")]
    LastAdmin,
    /// It needs a permission the person asking doesn't hold. The text says which rule.
    #[error("{0}")]
    Escalation(&'static str),
    #[error("a built-in role can't be deleted")]
    BuiltinRole,
    #[error("the built-in Admin role always has full access: only its name can change")]
    AdminRoleFixed,
    #[error("accounts or invites still use this role: move them to another role first")]
    RoleInUse,
    /// The role sees every library (the built-in Admin role, or one that manages libraries),
    /// so its accounts can't carry a library list of their own.
    #[error(
        "accounts in this role always see every library: they can't have libraries of their own"
    )]
    FullAccessRole,
    #[error("there is no theme `{0}`")]
    UnknownTheme(truckbed_core::theme::ThemeId),
    #[error(
        "a server keeps at most {max} custom themes: delete one first",
        max = themes::MAX_CUSTOM_THEMES
    )]
    TooManyThemes,
    #[error(
        "you can keep at most {max} playlists: delete one first",
        max = playlists::MAX_PLAYLISTS
    )]
    TooManyPlaylists,
    #[error(
        "a playlist holds at most {max} titles: remove some or start another playlist",
        max = playlists::MAX_ENTRIES
    )]
    PlaylistFull,
    #[error(
        "a server keeps at most {max} notification destinations: delete one first",
        max = notifications::MAX_DESTINATIONS
    )]
    TooManyDestinations,
    /// The invite followed for a sign-up is used up, expired or deleted.
    #[error("this invite link doesn't work any more: ask for a new one")]
    InviteUnusable,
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
    /// Opens (creating if needed) the database file and runs pending migrations. An existing
    /// database is copied first, to `<file>.schema-<version>` beside it; when that fails,
    /// nothing is migrated.
    pub async fn open(path: &Path) -> Result<Self> {
        let file = path.to_owned();
        blocking(move || file::make_private(&file)).await?;
        let options = SqliteConnectOptions::new()
            .filename(path)
            .create_if_missing(true);
        let pool = Self::connect(options, 8).await?;
        if let Some(version) = schema_to_upgrade(&pool).await? {
            copy_database(&pool, path, version).await?;
        }
        Self::migrated(pool).await
    }

    /// A private in-memory database, for tests.
    pub async fn in_memory() -> Result<Self> {
        let options = SqliteConnectOptions::from_str("sqlite::memory:")?;
        // One connection: every in-memory connection would otherwise be its own database.
        Self::migrated(Self::connect(options, 1).await?).await
    }

    async fn connect(options: SqliteConnectOptions, max: u32) -> Result<SqlitePool> {
        let options = options
            .journal_mode(SqliteJournalMode::Wal)
            .synchronous(SqliteSynchronous::Normal)
            .foreign_keys(true)
            .busy_timeout(Duration::from_secs(10))
            .pragma("temp_store", "memory");
        Ok(SqlitePoolOptions::new()
            .max_connections(max)
            .min_connections(1)
            .connect_with(options)
            .await?)
    }

    async fn migrated(pool: SqlitePool) -> Result<Self> {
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

/// The schema version of an existing database that migrations are waiting for. `None` for a
/// new one, and for one a newer server upgraded, which the migrator refuses.
async fn schema_to_upgrade(pool: &SqlitePool) -> Result<Option<i64>> {
    let exists: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = '_sqlx_migrations')",
    )
    .fetch_one(pool)
    .await?;
    if !exists {
        return Ok(None);
    }
    let applied: Vec<i64> =
        sqlx::query_scalar("SELECT version FROM _sqlx_migrations ORDER BY version")
            .fetch_all(pool)
            .await?;
    let known = applied.iter().all(|v| MIGRATOR.version_exists(*v));
    let pending = MIGRATOR.iter().any(|m| !applied.contains(&m.version));
    Ok(applied.last().copied().filter(|_| known && pending))
}

/// Copies the database at `path`, at schema `version`, with SQLite's own `VACUUM INTO`: one
/// consistent file, what is only in the `-wal` file included.
async fn copy_database(pool: &SqlitePool, path: &Path, version: i64) -> Result<()> {
    let started = std::time::Instant::now();
    let file = path.to_owned();
    let bytes = blocking(move || Ok(std::fs::metadata(file)?.len())).await?;
    let copy = file::copy_path(path, version);
    tracing::info!(
        from = version,
        to = MIGRATOR.iter().map(|m| m.version).max(),
        copy = %copy.display(),
        bytes,
        "upgrading the database: copying it first"
    );
    let made: Result<u64> = async {
        let file = path.to_owned();
        let unfinished = blocking(move || file::Unfinished::create(&file, version)).await?;
        let target = unfinished
            .path()
            .to_str()
            .ok_or_else(|| std::io::Error::other("the path of the database isn't valid Unicode"))?;
        sqlx::query("VACUUM INTO ?")
            .bind(target)
            .execute(pool)
            .await?;
        let file = path.to_owned();
        blocking(move || unfinished.finish(&file, version)).await
    }
    .await;
    match made {
        Ok(bytes) => {
            tracing::info!(copy = %copy.display(), bytes, took = ?started.elapsed(), "database copied");
            Ok(())
        }
        Err(e) => Err(DbError::Copy {
            copy,
            bytes,
            reason: match e {
                DbError::File(e) => e.to_string(),
                e => e.to_string(),
            },
        }),
    }
}

/// Runs file work off the async threads.
async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> std::io::Result<T> + Send + 'static,
) -> Result<T> {
    let done = tokio::task::spawn_blocking(work).await;
    Ok(done.map_err(std::io::Error::other).flatten()?)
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
    use crate::filter::ListQuery;
    use crate::items::{ScannedItem, list_top_level, upsert_scanned};
    use crate::media::{MediaStream, ProbeResult, set_probe, upsert_file};
    use truckbed_core::model::{BuiltinRole, ItemKind, LibraryAccess, LibraryKind, StreamKind};

    pub async fn db() -> Db {
        Db::in_memory().await.unwrap()
    }

    /// An account in the default role, seeing what the role sees.
    pub fn new_user(name: &str) -> users::NewUser {
        users::NewUser {
            username: name.into(),
            display_name: name.into(),
            password_hash: "x".into(),
            role: BuiltinRole::Default.into(),
            library_access: LibraryAccess::Role,
            library_ids: vec![],
            email: None,
            email_verified: false,
        }
    }

    /// An account in one of the built-in roles, seeing what the role sees.
    pub async fn user(db: &Db, name: &str, role: BuiltinRole) -> i64 {
        users::create(
            db,
            &users::NewUser {
                role: role.into(),
                ..new_user(name)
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

    pub fn scanned<'a>(
        lib: i64,
        kind: ItemKind,
        identity: &'a str,
        title: &'a str,
    ) -> ScannedItem<'a> {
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

    pub async fn movie_with_video(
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

    /// Adds a file with one video stream of this size to an item.
    pub async fn add_video(db: &Db, item: i64, path: &str, (width, height): (i32, i32)) {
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
    pub async fn titles(db: &Db, lib: i64, user: i64, q: ListQuery) -> Vec<String> {
        let (rows, total) = list_top_level(db, lib, user, &ListQuery { limit: 50, ..q })
            .await
            .unwrap();
        assert_eq!(rows.len() as i64, total);
        rows.into_iter().map(|r| r.title).collect()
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

    /// The database holds password hashes, sign-in secrets and tokens.
    #[cfg(unix)]
    #[tokio::test]
    async fn the_database_is_private_to_its_owner() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("truckbed.db");
        let files = ["truckbed.db", "truckbed.db-wal", "truckbed.db-shm"];
        let modes = |dir: &Path| {
            files.map(|name| {
                let meta =
                    std::fs::metadata(dir.join(name)).unwrap_or_else(|e| panic!("{name}: {e}"));
                meta.permissions().mode() & 0o777
            })
        };
        let chmod = |file: &Path, mode: u32| {
            std::fs::set_permissions(file, std::fs::Permissions::from_mode(mode)).unwrap();
        };
        let db = Db::open(&path).await.unwrap();
        assert_eq!(modes(dir.path()), [0o600; 3], "a new database");

        // What a server that was killed leaves behind, as SQLite creates it by default.
        let killed = tempfile::tempdir().unwrap();
        for name in files {
            std::fs::copy(dir.path().join(name), killed.path().join(name)).unwrap();
            chmod(&killed.path().join(name), 0o644);
        }
        db.close().await;
        let db = Db::open(&killed.path().join("truckbed.db")).await.unwrap();
        assert_eq!(modes(killed.path()), [0o600; 3], "one everybody could read");
        db.close().await;

        chmod(&path, 0o640);
        let db = Db::open(&path).await.unwrap();
        assert_eq!(modes(dir.path()), [0o640; 3], "a group the owner let in");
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
        let file = media::file(&db, 1).await.unwrap().unwrap();
        assert_eq!(file.size, 100);
        let streams = media::streams(&db, 1).await.unwrap();
        assert_eq!(streams.len(), 1);
        assert!(!streams[0].is_commentary);
        assert_eq!(media::external_subtitles(&db, 1).await.unwrap().len(), 1);
        let (position, played): (i64, bool) = sqlx::query_as(
            "SELECT position_ms, played FROM user_item_data WHERE user_id = 1 AND item_id = 1",
        )
        .fetch_one(db.pool())
        .await
        .unwrap();
        assert_eq!((position, played), (5000, true));
        db.close().await;
    }

    /// Creates the database file with the migrations before `version` applied.
    async fn create_before(path: &Path, version: i64) -> SqlitePool {
        let migrations: Vec<_> = MIGRATOR
            .iter()
            .filter(|m| m.version < version)
            .cloned()
            .collect();
        assert!(!migrations.is_empty() && migrations.len() < MIGRATOR.iter().count());
        let migrator = Migrator {
            migrations: Cow::Owned(migrations),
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

    /// The version a database file's schema is at, and the names of its libraries.
    async fn schema_and_libraries(path: &Path) -> (i64, Vec<String>) {
        let options = SqliteConnectOptions::new().filename(path).read_only(true);
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(options)
            .await
            .unwrap();
        let version = sqlx::query_scalar("SELECT MAX(version) FROM _sqlx_migrations")
            .fetch_one(&pool)
            .await
            .unwrap();
        let names = sqlx::query_scalar("SELECT name FROM libraries ORDER BY id")
            .fetch_all(&pool)
            .await
            .unwrap();
        pool.close().await;
        (version, names)
    }

    /// The names in `dir` that start with the database's, without the `-wal` and `-shm`
    /// files, sorted.
    fn database_files(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .filter(|n| {
                n.starts_with("truckbed.db") && !n.ends_with("-wal") && !n.ends_with("-shm")
            })
            .collect();
        names.sort();
        names
    }

    const LIBRARY: &str = "INSERT INTO libraries (id, name, kind, created_at, updated_at) VALUES (1, 'Films', 'movies', 1, 1)";

    fn versions() -> Vec<i64> {
        MIGRATOR.iter().map(|m| m.version).collect()
    }

    #[tokio::test]
    async fn an_upgrade_keeps_a_copy_of_the_old_database() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("truckbed.db");
        let versions = versions();
        let [.., old_version, new_version] = versions[..] else {
            panic!("two migrations");
        };
        let old = create_before(&path, new_version).await;
        // The row is only in the -wal file: a plain copy of the database would miss it.
        for statement in [
            "PRAGMA journal_mode = WAL",
            "PRAGMA wal_autocheckpoint = 0",
            LIBRARY,
        ] {
            sqlx::query(statement).execute(&old).await.unwrap();
        }
        // What a server that was killed while it copied leaves behind.
        std::fs::write(dir.path().join("truckbed.db.schema-3.1-0.tmp"), "half").unwrap();

        let db = Db::open(&path).await.unwrap();
        db.close().await;
        old.close().await;
        let copy = format!("truckbed.db.schema-{old_version}");
        assert_eq!(database_files(dir.path()), ["truckbed.db", &copy]);
        let films = vec!["Films".to_owned()];
        assert_eq!(
            schema_and_libraries(&dir.path().join(&copy)).await,
            (old_version, films.clone())
        );
        assert_eq!(
            schema_and_libraries(&path).await,
            (new_version, films.clone())
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(dir.path().join(&copy))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o600, "as private as the database");
        }

        // Going back: the copy takes the database's place, and can be upgraded again.
        std::fs::rename(dir.path().join(&copy), &path).unwrap();
        let db = Db::open(&path).await.unwrap();
        db.close().await;
        assert_eq!(schema_and_libraries(&path).await, (new_version, films));
        assert_eq!(database_files(dir.path()), ["truckbed.db", &copy]);
    }

    #[tokio::test]
    async fn only_an_upgrade_makes_a_copy() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("truckbed.db");
        for _ in 0..2 {
            Db::open(&path).await.unwrap().close().await;
            assert_eq!(database_files(dir.path()), ["truckbed.db"]);
        }
    }

    #[tokio::test]
    async fn the_newest_copies_are_kept() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("truckbed.db");
        // By age, not by version: these were made after a newer database was put back.
        let hour = |n: u64| UNIX_EPOCH + Duration::from_secs(n * 3600);
        for (version, made) in [(900, 1), (3, 4), (901, 2), (2, 3)] {
            let copy =
                std::fs::File::create(dir.path().join(format!("truckbed.db.schema-{version}")));
            copy.unwrap().set_modified(hour(made)).unwrap();
        }
        std::fs::write(dir.path().join("truckbed.db.schema-mine"), "").unwrap();
        create_at_first_schema(&path).await.close().await;
        Db::open(&path).await.unwrap().close().await;
        assert_eq!(
            database_files(dir.path()),
            [
                "truckbed.db",
                "truckbed.db.schema-1",
                "truckbed.db.schema-2",
                "truckbed.db.schema-3",
                "truckbed.db.schema-mine",
            ]
        );
    }

    /// Opens a database that needs an upgrade and can't be copied: nothing is upgraded.
    async fn refuses_to_upgrade(path: &Path, old_version: i64) {
        let error = Db::open(path).await.unwrap_err().to_string();
        assert!(error.contains("nothing was upgraded"), "{error}");
        assert!(
            error.contains(&format!("truckbed.db.schema-{old_version}")),
            "{error}"
        );
        assert_eq!(
            schema_and_libraries(path).await,
            (old_version, vec!["Films".to_owned()])
        );
    }

    #[tokio::test]
    async fn without_a_copy_there_is_no_upgrade() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("truckbed.db");
        let versions = versions();
        let old_version = versions[versions.len() - 2];
        let old = create_before(&path, old_version + 1).await;
        sqlx::query(LIBRARY).execute(&old).await.unwrap();
        old.close().await;
        // A folder where the copy goes.
        let blocker = dir.path().join(format!("truckbed.db.schema-{old_version}"));
        std::fs::create_dir(&blocker).unwrap();
        refuses_to_upgrade(&path, old_version).await;
        let left = blocker.file_name().unwrap().to_str().unwrap();
        assert_eq!(
            database_files(dir.path()),
            ["truckbed.db", left],
            "no half copy stays"
        );

        std::fs::remove_dir(&blocker).unwrap();
        Db::open(&path).await.unwrap().close().await;
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_folder_that_cant_be_written_ends_the_upgrade() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("truckbed.db");
        let versions = versions();
        let old_version = versions[versions.len() - 2];
        // Open meanwhile, so the -wal and -shm files SQLite needs are there.
        let old = create_before(&path, old_version + 1).await;
        for statement in ["PRAGMA journal_mode = WAL", LIBRARY] {
            sqlx::query(statement).execute(&old).await.unwrap();
        }
        let chmod = |mode| {
            std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(mode)).unwrap();
        };
        chmod(0o555);
        // Root writes anywhere, so there the upgrade works.
        if std::fs::write(dir.path().join("probe"), "").is_ok() {
            Db::open(&path).await.unwrap().close().await;
        } else {
            refuses_to_upgrade(&path, old_version).await;
        }
        chmod(0o755);
        old.close().await;
    }

    /// The roles migration (0013) turns the fixed `admin`/`user` roles and the per-user
    /// `all_libraries` flag into roles and library modes, and nobody sees more or less.
    #[tokio::test]
    async fn accounts_from_before_roles_keep_their_access() {
        use truckbed_core::model::{BuiltinRole, LibraryAccess, Permissions};

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("truckbed.db");
        let old = create_before(&path, 13).await;
        for statement in [
            "INSERT INTO libraries (id, name, kind, created_at, updated_at) VALUES
                (1, 'Films', 'movies', 1, 1), (2, 'Shows', 'shows', 1, 1), (3, 'Kids', 'movies', 1, 1)",
            "INSERT INTO users (id, username, display_name, password_hash, role, all_libraries, created_at, updated_at) VALUES
                (1, 'ada', 'Ada', 'hash', 'admin', 1, 1, 1),
                (2, 'bob', 'Bob', 'hash', 'user', 1, 1, 1),
                (3, 'kid', 'Kid', 'hash', 'user', 0, 1, 1),
                (4, 'none', 'None', 'hash', 'user', 0, 1, 1),
                (5, 'root', 'Root', 'hash', 'admin', 0, 1, 1)",
            "INSERT INTO user_library_access (user_id, library_id) VALUES (3, 3), (3, 1), (5, 2)",
            "INSERT INTO sessions (user_id, token_hash, device_name, client, created_at, last_seen_at, expires_at)
             VALUES (3, x'01', 'TV', 'web', 1, 1, 9999999999999)",
            "INSERT INTO invites (id, token_hash, created_by, all_libraries, library_ids, created_at, expires_at) VALUES
                (1, x'0a', 1, 1, '[]', 1, 9999999999999),
                (2, x'0b', 1, 0, '[2,3]', 1, 9999999999999)",
        ] {
            sqlx::query(statement).execute(&old).await.unwrap();
        }
        old.close().await;

        let db = Db::open(&path).await.unwrap();
        let admin_role = roles::builtin(&db, BuiltinRole::Admin).await.unwrap();
        let default_role = roles::builtin(&db, BuiltinRole::Default).await.unwrap();
        assert_eq!(admin_role.user_count, 2);
        assert_eq!(default_role.user_count, 3);
        assert_eq!(roles::list(&db).await.unwrap().len(), 2);

        let ada = users::get(&db, 1).await.unwrap().unwrap();
        assert!(ada.is_admin());
        assert_eq!(ada.role_id, admin_role.id);
        assert_eq!(ada.permissions, Permissions::ALL);
        assert_eq!(ada.library_access, LibraryAccess::Role);
        assert!(ada.all_libraries);

        let bob = users::get(&db, 2).await.unwrap().unwrap();
        assert!(!bob.is_admin());
        assert_eq!(bob.role_id, default_role.id);
        assert_eq!(bob.role_name, "User");
        assert_eq!(bob.permissions, Permissions::NONE);
        assert!(bob.file_details);
        assert_eq!(bob.library_access, LibraryAccess::Role);
        assert!(
            bob.all_libraries,
            "an all-libraries user still sees everything"
        );
        assert!(bob.can_access_library(1) && bob.can_access_library(99));

        let kid = users::get(&db, 3).await.unwrap().unwrap();
        assert_eq!(kid.role_id, default_role.id);
        assert_eq!(kid.library_access, LibraryAccess::Own);
        assert!(!kid.all_libraries);
        assert_eq!(
            kid.library_ids,
            [1, 3],
            "a restricted user keeps their list"
        );
        assert_eq!(kid.own_library_ids, [1, 3]);
        assert!(!kid.can_access_library(2));

        let none = users::get(&db, 4).await.unwrap().unwrap();
        assert_eq!(none.library_access, LibraryAccess::Own);
        assert!(!none.all_libraries && none.library_ids.is_empty());

        // An admin saw everything whatever the flag said.
        let root = users::get(&db, 5).await.unwrap().unwrap();
        assert!(root.is_admin() && root.all_libraries);
        assert_eq!(root.library_access, LibraryAccess::Role);

        // Rows that hang off `users` are still there.
        let sessions: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM sessions WHERE user_id = 3")
            .fetch_one(db.pool())
            .await
            .unwrap();
        assert_eq!(sessions, 1);

        let open = accounts::get_invite(&db, 1).await.unwrap().unwrap();
        assert_eq!(open.role_id, default_role.id);
        assert_eq!(open.library_access, LibraryAccess::Role);
        let listed = accounts::get_invite(&db, 2).await.unwrap().unwrap();
        assert_eq!(listed.role_id, default_role.id);
        assert_eq!(listed.library_access, LibraryAccess::Own);
        assert_eq!(listed.library_ids, [2, 3]);

        // The old columns are gone: the role and the mode are the only source.
        for (table, column) in [
            ("users", "role"),
            ("users", "all_libraries"),
            ("invites", "all_libraries"),
        ] {
            let columns: Vec<String> = sqlx::query_scalar(AssertSqlSafe(format!(
                "SELECT name FROM pragma_table_info('{table}')"
            )))
            .fetch_all(db.pool())
            .await
            .unwrap();
            assert!(!columns.iter().any(|c| c == column), "{table}: {columns:?}");
        }
        // And an account can't be stored without a role.
        let e = sqlx::query(
            "INSERT INTO users (username, display_name, password_hash, created_at, updated_at)
             VALUES ('x', 'x', 'x', 1, 1)",
        )
        .execute(db.pool())
        .await
        .unwrap_err();
        assert!(e.to_string().contains("role_id must be set"), "{e}");
        db.close().await;
    }

    /// The default languages migration (0016) leaves every role without defaults.
    #[tokio::test]
    async fn roles_from_before_default_languages_have_none() {
        use truckbed_core::language::LanguageDefaults;

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("truckbed.db");
        let old = create_before(&path, 16).await;
        sqlx::query(
            "INSERT INTO roles (name, all_libraries, file_details, manage_users, manage_libraries,
                 manage_settings, manage_plugins, choose_theme, all_themes, created_at, updated_at)
             VALUES ('Kids', 0, 0, 0, 0, 0, 0, 0, 1, 1, 1)",
        )
        .execute(&old)
        .await
        .unwrap();
        old.close().await;

        let db = Db::open(&path).await.unwrap();
        let all = roles::list(&db).await.unwrap();
        assert_eq!(all.len(), 3, "{all:?}");
        for role in &all {
            assert_eq!(role.languages, LanguageDefaults::default(), "{}", role.name);
        }
        let kids = all.iter().find(|r| r.name == "Kids").unwrap();
        assert!(
            !kids.themes.choose && !kids.file_details,
            "the rest of the row stays"
        );
        db.close().await;
    }

    /// The playlists migration (0017) gives every existing role playlists.
    #[tokio::test]
    async fn roles_from_before_playlists_have_them() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("truckbed.db");
        let old = create_before(&path, 17).await;
        sqlx::query(
            "INSERT INTO roles (name, all_libraries, file_details, manage_users, manage_libraries,
                 manage_settings, manage_plugins, choose_theme, all_themes, created_at, updated_at)
             VALUES ('Kids', 0, 0, 0, 0, 0, 0, 0, 1, 1, 1)",
        )
        .execute(&old)
        .await
        .unwrap();
        old.close().await;

        let db = Db::open(&path).await.unwrap();
        let all = roles::list(&db).await.unwrap();
        assert_eq!(all.len(), 3, "{all:?}");
        assert!(all.iter().all(|r| r.playlists), "{all:?}");
        db.close().await;
    }

    /// The release-date migration (0020) turns every stored sort by year into sort by release
    /// date, in smart views and in each user's remembered library views, and leaves the rest
    /// of those documents as they were.
    #[tokio::test]
    async fn views_sorted_by_year_sort_by_release_date() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("truckbed.db");
        let old = create_before(&path, 20).await;
        for statement in [
            "INSERT INTO libraries (id, name, kind, created_at, updated_at) VALUES (1, 'Films', 'movies', 1, 1)",
            "INSERT INTO roles (id, name, created_at, updated_at) VALUES (100, 'Viewers', 1, 1)",
            "INSERT INTO users (id, username, display_name, password_hash, role_id, created_at, updated_at) VALUES
                (1, 'ada', 'Ada', 'hash', 100, 1, 1), (2, 'bob', 'Bob', 'hash', 100, 1, 1),
                (3, 'cy', 'Cy', 'hash', 100, 1, 1)",
            r#"INSERT INTO smart_views (id, user_id, library_id, name, query, position, created_at, updated_at) VALUES
                (1, 1, 1, 'Old first', '{"sort":"year","order":"asc","search":"x"}', 0, 1, 1),
                (2, 1, 1, 'Big', '{"sort":"size","order":"desc"}', 1, 1, 1),
                (3, 1, 1, 'Broken', 'not json', 2, 1, 1)"#,
            r#"INSERT INTO user_preferences (user_id, data, updated_at) VALUES
                (1, '{"density":"compact","libraries":{"1":{"view":"list","sort":"year","order":"desc","columns":["title"]},"2":{"sort":"title"}}}', 1),
                (2, '{"libraries":{"1":"odd"}}', 1),
                (3, '{"libraries":{}}', 1)"#,
        ] {
            sqlx::query(statement).execute(&old).await.unwrap();
        }
        old.close().await;

        let db = Db::open(&path).await.unwrap();
        let query = |id: i64| {
            let db = db.clone();
            async move {
                sqlx::query_scalar::<_, String>("SELECT query FROM smart_views WHERE id = ?")
                    .bind(id)
                    .fetch_one(db.pool())
                    .await
                    .unwrap()
            }
        };
        let json = |s: &str| serde_json::from_str::<serde_json::Value>(s).unwrap();
        assert_eq!(
            json(&query(1).await),
            serde_json::json!({"sort": "release_date", "order": "asc", "search": "x"})
        );
        assert_eq!(json(&query(2).await)["sort"], "size");
        assert_eq!(query(3).await, "not json");
        let prefs = |user: i64| {
            let db = db.clone();
            async move {
                user_data::preferences(&db, user)
                    .await
                    .unwrap()
                    .unwrap_or_default()
            }
        };
        assert_eq!(
            json(&prefs(1).await),
            serde_json::json!({"density": "compact", "libraries": {
                "1": {"view": "list", "sort": "release_date", "order": "desc", "columns": ["title"]},
                "2": {"sort": "title"},
            }})
        );
        assert_eq!(prefs(2).await, r#"{"libraries":{"1":"odd"}}"#);
        assert_eq!(prefs(3).await, r#"{"libraries":{}}"#);
        db.close().await;
    }

    /// The last-active migration (0022) takes each account's time from its most recently used
    /// device, and leaves an account without devices never active.
    #[tokio::test]
    async fn accounts_from_before_last_active_take_it_from_their_devices() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("truckbed.db");
        let old = create_before(&path, 22).await;
        for statement in [
            "INSERT INTO roles (id, name, created_at, updated_at) VALUES (100, 'Viewers', 1, 1)",
            "INSERT INTO users (id, username, display_name, password_hash, role_id, created_at, updated_at) VALUES
                (1, 'ada', 'Ada', 'hash', 100, 1, 1), (2, 'bob', 'Bob', 'hash', 100, 1, 1)",
            "INSERT INTO sessions (user_id, token_hash, device_name, client, created_at, last_seen_at, expires_at) VALUES
                (1, x'01', 'TV', 'web', 10, 500, 9000000000000),
                (1, x'02', 'Phone', 'web', 10, 700, 9000000000000),
                (1, x'03', 'Laptop', 'web', 10, 600, 9000000000000)",
        ] {
            sqlx::query(statement).execute(&old).await.unwrap();
        }
        old.close().await;

        let db = Db::open(&path).await.unwrap();
        let ada = users::get(&db, 1).await.unwrap().unwrap();
        assert_eq!(ada.last_active_at, Some(700));
        let bob = users::get(&db, 2).await.unwrap().unwrap();
        assert_eq!(bob.last_active_at, None);
        db.close().await;
    }

    /// The accent text migration (0024) gives every custom theme its accent as the accent
    /// text, and leaves its other colors as they were.
    #[tokio::test]
    async fn themes_from_before_accent_text_take_it_from_their_accent() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("truckbed.db");
        let old = create_before(&path, 24).await;
        let stored = serde_json::json!({
            "bg": "#0e0f11", "surface1": "#16181b", "surface2": "#1e2024", "surface3": "#272a2f",
            "border": "#2e3137", "text1": "#ecedee", "text2": "#a1a4aa", "text3": "#6b6f76",
            "accent": "#5fb3e8", "accentHover": "#82c5f0", "onAccent": "#06131f",
            "success": "#4caf7a", "warning": "#d9a441", "danger": "#e05a4f",
            "dangerText": "#ec6e64", "info": "#5b9bd5",
        });
        sqlx::query(
            "INSERT INTO themes (id, name, colors, created_at, updated_at) VALUES (7, 'Night', ?, 1, 1)",
        )
        .bind(stored.to_string())
        .execute(&old)
        .await
        .unwrap();
        old.close().await;

        let db = Db::open(&path).await.unwrap();
        let night = themes::get(&db, 7).await.unwrap().unwrap();
        assert_eq!(night.name, "Night");
        assert_eq!(night.colors.accent_text, "#5fb3e8");
        let mut expected = stored;
        expected["accentText"] = "#5fb3e8".into();
        assert_eq!(serde_json::to_value(&night.colors).unwrap(), expected);
        db.close().await;
    }

    /// The probe error migration (0025) makes every file with a stored error wait to be
    /// analyzed again, and leaves the analyzed ones as they are.
    #[tokio::test]
    async fn files_with_a_stored_probe_error_wait_again() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("truckbed.db");
        let old = create_before(&path, 25).await;
        for statement in [
            "INSERT INTO libraries (id, name, kind, created_at, updated_at) VALUES (1, 'Films', 'movies', 1, 1)",
            "INSERT INTO items (id, library_id, kind, identity, title, sort_title, created_at, updated_at)
             VALUES (1, 1, 'movie', 'a', 'A', 'a', 1, 1)",
            "INSERT INTO media_files (id, item_id, path, size, mtime_ms, probed_at, probe_error,
                 probe_metadata_at, created_at, updated_at) VALUES
                (1, 1, '/a.mkv', 1, 1, 5, NULL, 5, 1, 1),
                (2, 1, '/b.mkv', 1, 1, 6, 'cannot run ffprobe', NULL, 1, 1),
                (3, 1, '/c.mkv', 1, 1, 7, 'ffprobe timed out', 3, 1, 1)",
        ] {
            sqlx::query(statement).execute(&old).await.unwrap();
        }
        old.close().await;

        let db = Db::open(&path).await.unwrap();
        type Row = (i64, Option<i64>, Option<String>, Option<i64>);
        let rows: Vec<Row> = sqlx::query_as(
            "SELECT id, probed_at, probe_error, probe_metadata_at FROM media_files ORDER BY id",
        )
        .fetch_all(db.pool())
        .await
        .unwrap();
        assert_eq!(
            rows,
            [
                (1, Some(5), None, Some(5)),
                (2, None, None, None),
                (3, None, None, None)
            ]
        );
        let waiting = media::files_needing_probe(&db, 1).await.unwrap();
        assert_eq!(waiting.iter().map(|f| f.id).collect::<Vec<_>>(), [2, 3]);
        db.close().await;
    }

    /// The matches migration gives no title another match: each keeps its texts and its ids,
    /// where those came from isn't known, and its title stands in for the name on disk.
    #[tokio::test]
    async fn the_matches_migration_keeps_every_match() {
        let migration = MIGRATOR.iter().find(|m| m.description == "matches");
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("truckbed.db");
        let old = create_before(&path, migration.expect("there is one").version).await;
        for statement in [
            LIBRARY,
            "INSERT INTO items (id, library_id, parent_id, kind, identity, title, sort_title, year,
                 overview, metadata_refreshed_at, created_at, updated_at) VALUES
                (1, 1, NULL, 'movie', 'm', 'Heat', 'heat', 1995, 'Robbers.', 7, 1, 1),
                (2, 1, NULL, 'movie', 'n', 'Waiting', 'waiting', NULL, NULL, NULL, 1, 1),
                (3, 1, NULL, 'series', 's', 'Show', 'show', 2015, 'Space.', 7, 1, 1),
                (4, 1, 3, 'season', 's1', 'Season 1', 'season 1', NULL, NULL, 7, 1, 1)",
            "INSERT INTO item_external_ids (item_id, provider, value) VALUES
                (1, 'tmdb', '949'), (1, 'imdb', 'tt0113277'), (3, 'tvdb', '280619')",
        ] {
            sqlx::query(statement).execute(&old).await.unwrap();
        }
        old.close().await;

        let db = Db::open(&path).await.unwrap();
        type Expected<'a> = (i64, &'a str, Option<i32>, &'a [(&'a str, &'a str)]);
        let expected: [Expected; 4] = [
            (
                1,
                "Heat",
                Some(1995),
                &[("imdb", "tt0113277"), ("tmdb", "949")],
            ),
            (2, "Waiting", None, &[]),
            (3, "Show", Some(2015), &[("tvdb", "280619")]),
            (4, "Season 1", None, &[]),
        ];
        for (id, title, year, ids) in expected {
            let ids = ids.iter().map(|(p, v)| ((*p).into(), (*v).into()));
            let kept = matches::Match {
                pick: None,
                name_ids: matches::Ids::new(),
                ids: ids.collect(),
                source: None,
                scan_title: title.into(),
                scan_year: year,
            };
            assert_eq!(matches::get(&db, id).await.unwrap(), Some(kept));
            assert_eq!(items::get(&db, id).await.unwrap().unwrap().title, title);
        }
        let heat = items::get(&db, 1).await.unwrap().unwrap();
        assert_eq!(heat.overview.as_deref(), Some("Robbers."));
        assert_eq!(heat.metadata_refreshed_at, Some(7));
        db.close().await;
    }

    /// The built-in themes the removed themes migration (0030) takes out of every stored row.
    const REMOVED_THEMES: [&str; 7] = [
        "graphite",
        "paper",
        "fjord",
        "forest",
        "amber",
        "ember",
        "starfield",
    ];

    /// The removed themes migration (0030) gives a server whose theme, or either half of its
    /// pair, was a removed one the default in its place, and leaves every other name.
    #[tokio::test]
    async fn a_server_with_a_removed_theme_gets_the_default() {
        let cases = [
            // Custom themes and the themes that stay are left as they are.
            (
                ["custom-4", "aurora", "custom-5"],
                ["custom-4", "aurora", "custom-5"],
            ),
            // Each slot is looked at on its own.
            (
                ["fjord", "midnight", "paper"],
                ["dark", "midnight", "light"],
            ),
            (
                ["midnight", "ember", "custom-5"],
                ["midnight", "dark", "custom-5"],
            ),
        ];
        for ([theme, dark, light], expected) in cases {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("truckbed.db");
            let old = create_before(&path, 30).await;
            sqlx::query(
                "UPDATE appearance SET match_device = 1, theme = ?, dark_theme = ?, light_theme = ?",
            )
            .bind(theme)
            .bind(dark)
            .bind(light)
            .execute(&old)
            .await
            .unwrap();
            old.close().await;

            let db = Db::open(&path).await.unwrap();
            let stored: (bool, String, String, String) = sqlx::query_as(
                "SELECT match_device, theme, dark_theme, light_theme FROM appearance",
            )
            .fetch_one(db.pool())
            .await
            .unwrap();
            let [theme, dark, light] = expected.map(String::from);
            assert_eq!(stored, (true, theme, dark, light));
            db.close().await;
        }
    }

    /// The removed themes migration (0030) takes removed themes off every role's list. A role
    /// left with an empty list keeps its rule: its accounts choose, from nothing.
    #[tokio::test]
    async fn removed_themes_leave_every_roles_list() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("truckbed.db");
        let old = create_before(&path, 30).await;
        sqlx::query(
            "INSERT INTO roles (id, name, choose_theme, all_themes, created_at, updated_at) VALUES
                (100, 'Some', 1, 0, 1, 1), (101, 'None left', 1, 0, 1, 1)",
        )
        .execute(&old)
        .await
        .unwrap();
        for (role, themes) in [
            (
                100,
                [&REMOVED_THEMES[..], &["light", "midnight", "custom-3"]].concat(),
            ),
            (101, REMOVED_THEMES.to_vec()),
        ] {
            for theme in themes {
                sqlx::query("INSERT INTO role_themes (role_id, theme) VALUES (?, ?)")
                    .bind(role)
                    .bind(theme)
                    .execute(&old)
                    .await
                    .unwrap();
            }
        }
        old.close().await;

        let db = Db::open(&path).await.unwrap();
        let stored: Vec<(i64, String)> =
            sqlx::query_as("SELECT role_id, theme FROM role_themes ORDER BY role_id, theme")
                .fetch_all(db.pool())
                .await
                .unwrap();
        let kept = ["custom-3", "light", "midnight"].map(|theme| (100, theme.to_owned()));
        assert_eq!(stored, kept);
        let none_left = roles::theme_policy(&db, 101).await.unwrap().unwrap();
        assert!(none_left.choose && !none_left.all && none_left.ids.is_empty());
        db.close().await;
    }

    /// The removed themes migration (0030) clears an account's own choice that shows a removed
    /// theme, gives an unused half that names one its default, and leaves the rest of the
    /// document, and every other document, as it was.
    #[tokio::test]
    async fn an_accounts_choice_of_a_removed_theme_is_cleared() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("truckbed.db");
        let old = create_before(&path, 30).await;
        let choice = |pair: bool, theme: &str, dark: &str, light: &str| {
            serde_json::json!({"density": "compact", "theme": {
                "matchDevice": pair, "theme": theme, "darkTheme": dark, "lightTheme": light,
            }})
            .to_string()
        };
        let cleared = r#"{"density":"compact","theme":null}"#.to_owned();
        let mut cases: Vec<(String, String)> = Vec::new();
        for gone in REMOVED_THEMES {
            cases.push((choice(false, gone, "dark", "light"), cleared.clone()));
            cases.push((choice(true, "dark", gone, "light"), cleared.clone()));
            cases.push((choice(true, "dark", "dark", gone), cleared.clone()));
            // Named where the choice doesn't show it.
            cases.push((
                choice(false, "aurora", gone, gone),
                choice(false, "aurora", "dark", "light"),
            ));
            cases.push((
                choice(true, gone, "midnight", "custom-4"),
                choice(true, "dark", "midnight", "custom-4"),
            ));
        }
        cases.push((
            r#"{"theme":{"theme":"paper"}}"#.into(),
            r#"{"theme":null}"#.into(),
        ));
        for kept in [
            &choice(false, "custom-4", "custom-5", "custom-6"),
            &choice(true, "dark", "aurora", "light"),
            &cleared,
            r#"{"density":"compact"}"#,
            r#"{ "theme": "fjord" }"#,
            "[]",
            "not json: fjord",
        ] {
            cases.push((kept.to_owned(), kept.to_owned()));
        }
        sqlx::query(
            "INSERT INTO roles (id, name, created_at, updated_at) VALUES (100, 'Viewers', 1, 1)",
        )
        .execute(&old)
        .await
        .unwrap();
        for (id, (before, _)) in (1_i64..).zip(&cases) {
            sqlx::query(
                "INSERT INTO users (id, username, display_name, password_hash, role_id, created_at, updated_at)
                 VALUES (?, ?, 'User', 'hash', 100, 1, 1)",
            )
            .bind(id)
            .bind(format!("user{id}"))
            .execute(&old)
            .await
            .unwrap();
            sqlx::query(
                "INSERT INTO user_preferences (user_id, data, updated_at) VALUES (?, ?, 1)",
            )
            .bind(id)
            .bind(before)
            .execute(&old)
            .await
            .unwrap();
        }
        old.close().await;

        let db = Db::open(&path).await.unwrap();
        for (id, (before, after)) in (1_i64..).zip(&cases) {
            let stored = user_data::preferences(&db, id).await.unwrap().unwrap();
            assert_eq!(&stored, after, "from {before}");
        }
        db.close().await;
    }

    /// The settings areas migration (0029) gives a role that could manage the settings every
    /// area and any other role none, and takes the old switch away. Accounts keep their roles
    /// and passwords, and the built-in roles their rules.
    #[tokio::test]
    async fn roles_from_before_settings_areas_hold_all_or_none() {
        use truckbed_core::model::{
            BuiltinRole, LibraryAccess, Permission, Permissions, SettingsArea, SettingsAreas,
        };

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("truckbed.db");
        let old = create_before(&path, 29).await;
        for statement in [
            "INSERT INTO libraries (id, name, kind, created_at, updated_at) VALUES (1, 'Films', 'movies', 1, 1)",
            "INSERT INTO roles (id, name, all_libraries, file_details, manage_users, manage_libraries,
                 manage_settings, manage_plugins, remote_streams, created_at, updated_at) VALUES
                (100, 'Ops', 0, 1, 1, 0, 1, 0, 2, 1, 1), (101, 'Helpers', 1, 0, 1, 0, 0, 1, 0, 1, 1)",
            "INSERT INTO role_library_access (role_id, library_id) VALUES (100, 1)",
            "INSERT INTO users (id, username, display_name, password_hash, role_id, created_at, updated_at)
             SELECT 1, 'ada', 'Ada', 'hash of ada', id, 1, 1 FROM roles WHERE builtin = 'admin'
             UNION ALL
             SELECT 2, 'bob', 'Bob', 'hash of bob', id, 1, 1 FROM roles WHERE builtin = 'default'",
            "INSERT INTO users (id, username, display_name, password_hash, role_id, created_at, updated_at) VALUES
                (3, 'op', 'Op', 'hash of op', 100, 1, 1), (4, 'helper', 'Helper', 'hash of helper', 101, 1, 1)",
            "INSERT INTO invites (id, token_hash, created_by, role_id, created_at, expires_at)
             VALUES (1, x'0a', 1, 100, 1, 9999999999999)",
        ] {
            sqlx::query(statement).execute(&old).await.unwrap();
        }
        old.close().await;

        let db = Db::open(&path).await.unwrap();
        let ops = Permissions {
            settings: SettingsAreas::ALL,
            ..Permissions::from_list(&[Permission::ManageUsers])
        };
        let helpers = Permissions::from_list(&[Permission::ManageUsers, Permission::ManagePlugins]);
        let wanted = [
            (1, "ada", Permissions::ALL),
            (2, "bob", Permissions::NONE),
            (3, "op", ops),
            (4, "helper", helpers),
        ];
        for (id, name, permissions) in wanted {
            let (user, hash) = users::get_for_login(&db, name).await.unwrap().unwrap();
            assert_eq!((user.id, hash), (id, format!("hash of {name}")));
            assert_eq!(user.permissions, permissions, "{name}");
            let role = roles::get(&db, user.role_id).await.unwrap().unwrap();
            assert_eq!(role.permissions, permissions, "{name}'s role");
            assert_eq!(role.user_count, 1);
        }
        let role = roles::get(&db, 100).await.unwrap().unwrap();
        assert_eq!((role.library_ids, role.remote_streams), (vec![1], 2));
        let invite = accounts::get_invite(&db, 1).await.unwrap().unwrap();
        assert_eq!(invite.library_access, LibraryAccess::Role);
        assert_eq!(invite.role_id, 100);

        // The Admin role's areas are a rule: none is stored, and none can be taken away.
        let admin = roles::builtin(&db, BuiltinRole::Admin).await.unwrap();
        let stored: Vec<(i64, i64)> = sqlx::query_as(
            "SELECT role_id, COUNT(*) FROM role_settings_areas GROUP BY role_id ORDER BY role_id",
        )
        .fetch_all(db.pool())
        .await
        .unwrap();
        assert_eq!(stored, [(100, SettingsArea::ALL.len() as i64)]);
        let fewer = roles::RoleUpdate {
            settings_areas: Some(SettingsAreas::NONE),
            ..Default::default()
        };
        let e = roles::update(&db, admin.id, &fewer, Permissions::ALL)
            .await
            .unwrap_err();
        assert!(matches!(e, DbError::Refused(Refusal::AdminRoleFixed)));
        // The default role can be given one.
        let default = roles::builtin(&db, BuiltinRole::Default).await.unwrap();
        let one = SettingsAreas::from_list(&[SettingsArea::Metrics]);
        let change = roles::RoleUpdate {
            settings_areas: Some(one),
            ..Default::default()
        };
        assert!(
            roles::update(&db, default.id, &change, Permissions::ALL)
                .await
                .unwrap()
        );
        let bob = users::get(&db, 2).await.unwrap().unwrap();
        assert_eq!(bob.permissions.settings, one);

        // The switch is gone: the list is the only source.
        let columns: Vec<String> =
            sqlx::query_scalar("SELECT name FROM pragma_table_info('roles')")
                .fetch_all(db.pool())
                .await
                .unwrap();
        assert!(
            !columns.iter().any(|c| c == "manage_settings"),
            "{columns:?}"
        );
        // A role's areas go with it.
        sqlx::query("DELETE FROM users WHERE role_id = 100")
            .execute(db.pool())
            .await
            .unwrap();
        assert!(accounts::delete_invite(&db, 1).await.unwrap());
        assert!(roles::delete(&db, 100, Permissions::ALL).await.unwrap());
        let left: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM role_settings_areas WHERE role_id = 100")
                .fetch_one(db.pool())
                .await
                .unwrap();
        assert_eq!(left, 0);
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
