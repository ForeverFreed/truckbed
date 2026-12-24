//! The database file on disk: who may read it, and the copies made of it before an upgrade.

use std::io::Result;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// How many copies stay, the newest first.
const COPIES: usize = 3;

/// `path` with `suffix` added to its file name: `truckbed.db` to `truckbed.db-wal`.
fn beside(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    name.into()
}

/// Makes the database at `path` its owner's alone before SQLite opens it: it holds password
/// hashes, sign-in secrets and tokens. A new file is created with mode 0600, which SQLite
/// gives its `-wal` and `-shm` files too, and files that everybody can read (SQLite's own
/// default) are narrowed to it. A mode that only lets a group in is the owner's choice and
/// stays. On Windows the file takes the access list of its folder. Blocks.
#[cfg(unix)]
pub(crate) fn make_private(path: &Path) -> Result<()> {
    use std::io::ErrorKind;
    use std::os::unix::fs::PermissionsExt;
    match create_private(path) {
        Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
        created => return created,
    }
    for file in [path.to_owned(), beside(path, "-wal"), beside(path, "-shm")] {
        let mode = match std::fs::metadata(&file) {
            Ok(meta) => meta.permissions().mode(),
            Err(e) if e.kind() == ErrorKind::NotFound => continue,
            Err(e) => return Err(e),
        };
        if mode & 0o007 == 0 {
            continue;
        }
        // Some file systems have no modes to change, and a file can belong to someone else.
        match std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)) {
            Ok(()) => tracing::info!(
                file = %file.display(),
                "every user of this machine could read the database: only its owner can now"
            ),
            Err(e) => tracing::warn!(
                file = %file.display(),
                "every user of this machine can read the database, and its mode can't be changed: {e}"
            ),
        }
    }
    Ok(())
}

#[cfg(not(unix))]
pub(crate) fn make_private(_path: &Path) -> Result<()> {
    Ok(())
}

/// Creates an empty file only its owner can read. Fails when there is one.
fn create_private(path: &Path) -> Result<()> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(path).map(|_| ())
}

/// Where the copy of the database at `path` goes when it is at schema `version`.
pub(crate) fn copy_path(path: &Path, version: i64) -> PathBuf {
    beside(path, &format!(".schema-{version}"))
}

/// The files beside the database at `path` whose names go on with `.schema-`, and the rest
/// of each name.
fn copies(path: &Path) -> Result<Vec<(PathBuf, String)>> {
    let prefix = beside(path, ".schema-");
    let prefix = prefix.file_name().unwrap_or_default().to_string_lossy();
    let dir = match path.parent() {
        Some(dir) if !dir.as_os_str().is_empty() => dir,
        _ => Path::new("."),
    };
    let mut found = Vec::new();
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        if let Some(rest) = entry.file_name().to_string_lossy().strip_prefix(&*prefix) {
            found.push((entry.path(), rest.to_owned()));
        }
    }
    Ok(found)
}

/// A copy that is being made, under a name of its own: only a whole one gets the name an
/// owner looks for. Deleted when dropped.
pub(crate) struct Unfinished(PathBuf);

impl Unfinished {
    /// Creates the file, empty, and deletes the ones a server that was killed while copying
    /// left behind. Blocks.
    pub(crate) fn create(path: &Path, version: i64) -> Result<Self> {
        use std::sync::atomic::{AtomicU64, Ordering};
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        for (file, name) in copies(path)? {
            if name.ends_with(".tmp") {
                std::fs::remove_file(file)?;
            }
        }
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let suffix = format!(".schema-{version}.{}-{n}.tmp", std::process::id());
        let file = Self(beside(path, &suffix));
        create_private(&file.0)?;
        Ok(file)
    }

    pub(crate) fn path(&self) -> &Path {
        &self.0
    }

    /// Gives the written copy its name, replacing one of the same version, and deletes the
    /// oldest ones. Returns its size. Blocks.
    pub(crate) fn finish(self, path: &Path, version: i64) -> Result<u64> {
        let copy = copy_path(path, version);
        // On the disk before the upgrade starts.
        let file = std::fs::OpenOptions::new().write(true).open(&self.0)?;
        file.sync_all()?;
        let bytes = file.metadata()?.len();
        drop(file);
        std::fs::rename(&self.0, &copy)?;
        #[cfg(unix)]
        if let Some(dir) = path.parent().filter(|dir| !dir.as_os_str().is_empty()) {
            std::fs::File::open(dir)?.sync_all()?;
        }
        if let Err(e) = delete_old_copies(path, &copy) {
            tracing::warn!("cannot delete old copies of the database: {e}");
        }
        Ok(bytes)
    }
}

impl Drop for Unfinished {
    fn drop(&mut self) {
        // Gone already when the copy was finished.
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Keeps `newest` and the ones made last before it, [`COPIES`] in all. By age, because an
/// owner who put an old database back upgrades from a lower version again.
fn delete_old_copies(path: &Path, newest: &Path) -> Result<()> {
    let mut older: Vec<(SystemTime, PathBuf)> = Vec::new();
    for (file, name) in copies(path)? {
        if file.file_name() != newest.file_name() && name.parse::<i64>().is_ok() {
            older.push((file.metadata()?.modified()?, file));
        }
    }
    older.sort();
    older.reverse();
    for (_, file) in older.into_iter().skip(COPIES - 1) {
        std::fs::remove_file(&file)?;
        tracing::info!(copy = %file.display(), "deleted an old copy of the database");
    }
    Ok(())
}
