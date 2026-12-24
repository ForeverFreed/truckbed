//! The database file on disk: who may read it.

use std::io::Result;
use std::path::Path;
#[cfg(unix)]
use std::path::PathBuf;

/// `path` with `suffix` added to its file name: `truckbed.db` to `truckbed.db-wal`.
#[cfg(unix)]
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
#[cfg(unix)]
fn create_private(path: &Path) -> Result<()> {
    use std::os::unix::fs::OpenOptionsExt;
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .map(|_| ())
}
