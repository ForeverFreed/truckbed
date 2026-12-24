//! Rescans libraries when their folders change.
//!
//! Uses inotify (Linux) / ReadDirectoryChangesW (Windows) through `notify`. Network file
//! systems (NFS, SMB) usually don't deliver change events for changes made by other hosts,
//! so the periodic scan (`library.scan_interval_minutes`) remains the safety net.
//!
//! Setting the watches up walks every library folder, which takes minutes on a large
//! library on a network share. That runs on a thread of its own: [`LibraryWatcher::sync`]
//! only hands it the folders and returns, so the server answers requests meanwhile.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, mpsc as std_mpsc};
use std::time::Duration;

use notify::{EventKind, RecursiveMode, Watcher};
use tokio::sync::mpsc;
use tokio::time::Instant;

use crate::manager::LibraryManager;

/// Quiet period after the last change before a scan starts, so copying a season of
/// episodes triggers one scan, not hundreds.
const DEBOUNCE: Duration = Duration::from_secs(15);

/// How long after the first change a scan starts at the latest, so a folder that something
/// writes into without a pause is scanned meanwhile.
const MAX_WAIT: Duration = Duration::from_secs(5 * 60);

/// The changes in a library that no scan has started for.
#[derive(Debug, Clone, Copy)]
struct Changes {
    first: Instant,
    last: Instant,
}

impl Changes {
    /// Notes a change at `now` in the library `id`.
    fn note(pending: &mut HashMap<i64, Changes>, id: i64, now: Instant) {
        pending
            .entry(id)
            .and_modify(|changes| changes.last = now)
            .or_insert(Changes {
                first: now,
                last: now,
            });
    }

    /// When the scan starts.
    fn due(&self) -> Instant {
        (self.last + DEBOUNCE).min(self.first + MAX_WAIT)
    }
}

/// Each library's id and folders.
type Libraries = Vec<(i64, Vec<String>)>;

/// The folders being watched, each with its library's id.
type Roots = Vec<(PathBuf, i64)>;

/// What a setup returns: the watcher (watching stops when it's dropped) and the folders it
/// watches.
type Watches = (Box<dyn Send>, Roots);

/// Sets watches on the libraries' folders, sending the paths that change; `None` when
/// watching isn't available at all.
type Setup = Box<dyn Fn(&Libraries, &mpsc::UnboundedSender<PathBuf>) -> Option<Watches> + Send>;

pub struct LibraryWatcher {
    /// Folder lists for the setup thread, which applies the newest one it has.
    wanted: std_mpsc::Sender<Libraries>,
    roots: Arc<Mutex<Roots>>,
}

impl LibraryWatcher {
    pub fn start(manager: LibraryManager) -> Self {
        Self::start_with(manager, Box::new(watch_folders))
    }

    fn start_with(manager: LibraryManager, setup: Setup) -> Self {
        let (tx, mut rx) = mpsc::unbounded_channel::<PathBuf>();
        let roots: Arc<Mutex<Roots>> = Default::default();
        let lookup = roots.clone();
        tokio::spawn(async move {
            let mut pending: HashMap<i64, Changes> = HashMap::new();
            loop {
                let next_due = pending.values().map(Changes::due).min();
                tokio::select! {
                    changed = rx.recv() => {
                        let Some(path) = changed else { break };
                        let library = lookup
                            .lock()
                            .expect("roots lock")
                            .iter()
                            .filter(|(root, _)| path.starts_with(root))
                            .max_by_key(|(root, _)| root.as_os_str().len())
                            .map(|(_, id)| *id);
                        if let Some(id) = library {
                            Changes::note(&mut pending, id, Instant::now());
                        }
                    }
                    () = async {
                        match next_due {
                            Some(due) => tokio::time::sleep_until(due).await,
                            None => std::future::pending().await,
                        }
                    } => {
                        let now = Instant::now();
                        let due: Vec<i64> = pending.iter().filter(|(_, c)| c.due() <= now).map(|(id, _)| *id).collect();
                        for id in due {
                            pending.remove(&id);
                            tracing::info!(library_id = id, "files changed; scanning");
                            manager.queue_scan(id, false);
                        }
                    }
                }
            }
        });

        let (wanted, requests) = std_mpsc::channel::<Libraries>();
        let installed = roots.clone();
        // A thread of its own rather than the blocking pool: a walk still running when the
        // server stops doesn't hold up the runtime's shutdown. The thread ends when the
        // watcher is dropped.
        let spawned = std::thread::Builder::new()
            .name("library-watch".into())
            .spawn(move || {
                // Keeps the current watches alive until the next set replaces them.
                let mut _current: Option<Box<dyn Send>> = None;
                while let Ok(mut libraries) = requests.recv() {
                    // Libraries changed again while the last walk ran: only the newest
                    // list matters.
                    while let Ok(newer) = requests.try_recv() {
                        libraries = newer;
                    }
                    if let Some((watcher, watched)) = setup(&libraries, &tx) {
                        *installed.lock().expect("roots lock") = watched;
                        _current = Some(watcher);
                    }
                }
            });
        if let Err(e) = spawned {
            tracing::warn!("file watching unavailable ({e}); relying on periodic scans");
        }
        Self { wanted, roots }
    }

    /// Replaces the watched folders. Call after libraries are added, changed or removed.
    /// Returns at once: the watches are set up in the background, and the previous ones
    /// stay in place until then.
    pub fn sync(&self, libraries: &[(i64, Vec<String>)]) {
        // Fails only when the setup thread couldn't start, which was logged then.
        let _ = self.wanted.send(libraries.to_vec());
    }

    /// The folders watched now, each with its library's id.
    pub fn watched(&self) -> Roots {
        self.roots.lock().expect("roots lock").clone()
    }
}

/// Watches every library folder through `notify`. Blocking: walks the folders.
fn watch_folders(libraries: &Libraries, tx: &mpsc::UnboundedSender<PathBuf>) -> Option<Watches> {
    let tx = tx.clone();
    let watcher = notify::recommended_watcher(move |result: notify::Result<notify::Event>| {
        let Ok(event) = result else { return };
        if matches!(event.kind, EventKind::Access(_)) {
            return;
        }
        for path in event.paths {
            let _ = tx.send(path);
        }
    });
    let mut watcher = match watcher {
        Ok(w) => w,
        Err(e) => {
            tracing::warn!("file watching unavailable ({e}); relying on periodic scans");
            return None;
        }
    };
    let mut roots = Vec::new();
    for (id, paths) in libraries {
        for path in paths {
            let path = PathBuf::from(path);
            match watcher.watch(&path, RecursiveMode::Recursive) {
                Ok(()) => roots.push((path, *id)),
                Err(e) => tracing::warn!(
                    path = %path.display(),
                    "cannot watch folder ({e}); it will only be picked up by periodic scans"
                ),
            }
        }
    }
    Some((Box::new(watcher), roots))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{NoMetadata, ScanOptions};
    use truckbed_db::Db;
    use truckbed_events::EventBus;

    async fn manager() -> LibraryManager {
        LibraryManager::new(
            Db::in_memory().await.unwrap(),
            EventBus::default(),
            ScanOptions::default(),
            Arc::new(NoMetadata),
        )
    }

    /// Waits until `watcher` watches `expected`, failing after 10 s.
    async fn until_watched(watcher: &LibraryWatcher, expected: &[(PathBuf, i64)]) {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        while watcher.watched() != expected {
            assert!(
                tokio::time::Instant::now() < deadline,
                "still watching {:?}, expected {expected:?}",
                watcher.watched()
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    #[tokio::test]
    async fn watches_are_set_up_in_the_background_and_the_newest_list_wins() {
        // A setup that waits for the test before each walk, like a slow network share.
        let (release, gate) = std_mpsc::channel::<()>();
        let gate = Mutex::new(gate);
        let (entered, mut walking) = mpsc::unbounded_channel::<Libraries>();
        let walked: Arc<Mutex<Vec<Libraries>>> = Default::default();
        let record = walked.clone();
        let setup: Setup = Box::new(move |libraries, _| {
            entered.send(libraries.clone()).ok()?;
            gate.lock().unwrap().recv().ok()?;
            record.lock().unwrap().push(libraries.clone());
            let roots = libraries
                .iter()
                .flat_map(|(id, paths)| paths.iter().map(|p| (PathBuf::from(p), *id)))
                .collect();
            Some((Box::new(()), roots))
        });
        let watcher = LibraryWatcher::start_with(manager().await, setup);

        // Returns while the walk is held.
        watcher.sync(&[(1, vec!["/a".into()])]);
        assert_eq!(walking.recv().await.unwrap(), [(1, vec!["/a".to_owned()])]);
        assert!(watcher.watched().is_empty());
        // Changed twice during that walk: only the last list is walked next.
        watcher.sync(&[(1, vec!["/a".into()]), (2, vec!["/b".into()])]);
        watcher.sync(&[(2, vec!["/b".into()])]);
        release.send(()).unwrap();
        until_watched(&watcher, &[("/a".into(), 1)]).await;
        release.send(()).unwrap();
        until_watched(&watcher, &[("/b".into(), 2)]).await;
        assert_eq!(
            *walked.lock().unwrap(),
            vec![
                vec![(1, vec!["/a".to_owned()])],
                vec![(2, vec!["/b".to_owned()])]
            ]
        );
    }

    #[test]
    fn a_scan_waits_for_quiet_but_not_forever() {
        let start = Instant::now();
        let at = |seconds| start + Duration::from_secs(seconds);
        let mut pending = HashMap::new();
        Changes::note(&mut pending, 1, at(0));
        assert_eq!(pending[&1].due(), at(15));
        // A season being copied: the scan waits for the last episode.
        for second in 1..=60 {
            Changes::note(&mut pending, 1, at(second));
        }
        assert_eq!(pending[&1].due(), at(75));
        // Something that never stops writing.
        for second in 61..=400 {
            Changes::note(&mut pending, 1, at(second));
        }
        assert_eq!(pending[&1].due(), at(300));
        // Another library has a wait of its own, and so does this one after its scan.
        Changes::note(&mut pending, 2, at(290));
        assert_eq!(pending[&2].due(), at(305));
        pending.remove(&1);
        Changes::note(&mut pending, 1, at(401));
        assert_eq!(pending[&1].due(), at(416));
    }

    #[tokio::test]
    async fn existing_folders_are_watched() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_path_buf();
        let missing = dir.path().join("missing");
        let watcher = LibraryWatcher::start(manager().await);
        watcher.sync(&[(
            7,
            vec![
                root.to_string_lossy().into_owned(),
                missing.to_string_lossy().into_owned(),
            ],
        )]);
        until_watched(&watcher, &[(root, 7)]).await;
    }
}
