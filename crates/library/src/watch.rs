//! Rescans libraries when their folders change.
//!
//! Uses inotify (Linux) / ReadDirectoryChangesW (Windows) through `notify`. Network file
//! systems (NFS, SMB) usually don't deliver change events for changes made by other hosts,
//! so the periodic scan (`library.scan_interval_minutes`) remains the safety net.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Duration;

use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use tokio::sync::mpsc;

use crate::manager::LibraryManager;

/// Quiet period after the last change before a scan starts, so copying a season of
/// episodes triggers one scan, not hundreds.
const DEBOUNCE: Duration = Duration::from_secs(15);

pub struct LibraryWatcher {
    watcher: Mutex<Option<RecommendedWatcher>>,
    roots: std::sync::Arc<Mutex<Vec<(PathBuf, i64)>>>,
    tx: mpsc::UnboundedSender<PathBuf>,
}

impl LibraryWatcher {
    pub fn start(manager: LibraryManager) -> Self {
        let (tx, mut rx) = mpsc::unbounded_channel::<PathBuf>();
        let roots: std::sync::Arc<Mutex<Vec<(PathBuf, i64)>>> = Default::default();
        let lookup = roots.clone();
        tokio::spawn(async move {
            let mut pending: HashMap<i64, tokio::time::Instant> = HashMap::new();
            loop {
                let next_due = pending.values().min().copied();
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
                            pending.insert(id, tokio::time::Instant::now() + DEBOUNCE);
                        }
                    }
                    () = async {
                        match next_due {
                            Some(due) => tokio::time::sleep_until(due).await,
                            None => std::future::pending().await,
                        }
                    } => {
                        let now = tokio::time::Instant::now();
                        let due: Vec<i64> = pending.iter().filter(|(_, t)| **t <= now).map(|(id, _)| *id).collect();
                        for id in due {
                            pending.remove(&id);
                            tracing::info!(library_id = id, "files changed; scanning");
                            manager.queue_scan(id, false);
                        }
                    }
                }
            }
        });
        Self {
            watcher: Mutex::new(None),
            roots,
            tx,
        }
    }

    /// Replaces the watched folders. Call after libraries are added, changed or removed.
    pub fn sync(&self, libraries: &[(i64, Vec<String>)]) {
        let tx = self.tx.clone();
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
                return;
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
        *self.roots.lock().expect("roots lock") = roots;
        *self.watcher.lock().expect("watcher lock") = Some(watcher);
    }
}
