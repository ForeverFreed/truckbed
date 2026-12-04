//! The library worker: one background task that runs scans, probing, metadata refresh and
//! keyframe extraction, fed by a de-duplicated queue. API calls, the file watcher and the
//! periodic timer all just enqueue work.

use std::collections::{HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

use futures::StreamExt;
use tokio::sync::Notify;
use truckbed_core::events::Event;
use truckbed_db::{Db, DbError, items, libraries};
use truckbed_events::EventBus;

use crate::probe::Prober;
use crate::scan::{self, ScanReport};

/// Looks up metadata for items. Implemented by the metadata crate; a trait here so the
/// library crate doesn't depend on providers.
#[async_trait::async_trait]
pub trait MetadataRefresher: Send + Sync + 'static {
    /// Refreshes the given items (parents come before children). Returns how many failed.
    async fn refresh(&self, item_ids: &[i64]) -> u64;
}

/// Does nothing; for tests and for running without metadata providers.
pub struct NoMetadata;

#[async_trait::async_trait]
impl MetadataRefresher for NoMetadata {
    async fn refresh(&self, _item_ids: &[i64]) -> u64 {
        0
    }
}

#[derive(Debug, Clone)]
pub struct ScanOptions {
    pub ffprobe_path: String,
    pub probe_concurrency: usize,
    pub extract_keyframes: bool,
    pub keyframe_timeout: Duration,
    /// Rescan every library this often; `None` disables periodic scans.
    pub scan_interval: Option<Duration>,
}

impl Default for ScanOptions {
    fn default() -> Self {
        Self {
            ffprobe_path: "ffprobe".into(),
            probe_concurrency: 2,
            extract_keyframes: true,
            keyframe_timeout: Duration::from_secs(30 * 60),
            scan_interval: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Scanning,
    Probing,
    Metadata,
    Keyframes,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskStatus {
    pub library_id: i64,
    pub phase: Phase,
    pub done: u64,
    pub total: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum Job {
    Scan { library_id: i64, refresh_all: bool },
    Refresh { item_ids: Vec<i64> },
}

struct Inner {
    db: Db,
    bus: EventBus,
    prober: Prober,
    options: ScanOptions,
    refresher: Arc<dyn MetadataRefresher>,
    queue: Mutex<VecDeque<Job>>,
    wake: Notify,
    status: RwLock<Option<TaskStatus>>,
    /// One scan at a time, whoever calls [`LibraryManager::scan`].
    scan_lock: tokio::sync::Mutex<()>,
}

#[derive(Clone)]
pub struct LibraryManager {
    inner: Arc<Inner>,
}

impl std::fmt::Debug for LibraryManager {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LibraryManager").finish_non_exhaustive()
    }
}

impl LibraryManager {
    /// Creates the manager and spawns its worker (and the periodic scan timer, if enabled).
    pub fn start(
        db: Db,
        bus: EventBus,
        options: ScanOptions,
        refresher: Arc<dyn MetadataRefresher>,
    ) -> Self {
        let manager = Self::new(db, bus, options, refresher);
        let worker = manager.clone();
        tokio::spawn(async move { worker.run().await });
        if let Some(interval) = manager.inner.options.scan_interval {
            let timer = manager.clone();
            tokio::spawn(async move {
                let mut ticker = tokio::time::interval(interval);
                ticker.tick().await; // the first tick fires immediately; skip it
                loop {
                    ticker.tick().await;
                    tracing::info!("periodic library scan");
                    timer.queue_scan_all(false).await;
                }
            });
        }
        manager
    }

    fn new(
        db: Db,
        bus: EventBus,
        options: ScanOptions,
        refresher: Arc<dyn MetadataRefresher>,
    ) -> Self {
        Self {
            inner: Arc::new(Inner {
                db,
                bus,
                prober: Prober::new(options.ffprobe_path.clone()),
                options,
                refresher,
                queue: Mutex::new(VecDeque::new()),
                wake: Notify::new(),
                status: RwLock::new(None),
                scan_lock: tokio::sync::Mutex::new(()),
            }),
        }
    }

    pub fn prober(&self) -> &Prober {
        &self.inner.prober
    }

    fn push(&self, job: Job) {
        let mut queue = self.inner.queue.lock().expect("queue lock");
        // A queued full refresh covers a plain scan of the same library, and vice versa.
        let duplicate = queue.iter().any(|queued| match (&job, queued) {
            (
                Job::Scan {
                    library_id: a,
                    refresh_all: ra,
                },
                Job::Scan {
                    library_id: b,
                    refresh_all: rb,
                },
            ) => a == b && (*rb || !*ra),
            (a, b) => a == b,
        });
        if !duplicate {
            queue.push_back(job);
            self.inner.wake.notify_one();
        }
    }

    /// Queues a scan. `refresh_all` re-fetches metadata for every item, not just new ones.
    pub fn queue_scan(&self, library_id: i64, refresh_all: bool) {
        self.push(Job::Scan {
            library_id,
            refresh_all,
        });
    }

    pub async fn queue_scan_all(&self, refresh_all: bool) {
        match libraries::list(&self.inner.db).await {
            Ok(libs) => {
                for lib in libs {
                    self.queue_scan(lib.id, refresh_all);
                }
            }
            Err(e) => tracing::error!("cannot list libraries: {e}"),
        }
    }

    /// Queues a metadata refresh of specific items.
    pub fn queue_refresh(&self, item_ids: Vec<i64>) {
        self.push(Job::Refresh { item_ids });
    }

    /// What's running now, and the libraries waiting to be scanned.
    pub fn status(&self) -> (Option<TaskStatus>, Vec<i64>) {
        let running = self.inner.status.read().expect("status lock").clone();
        let queued = self
            .inner
            .queue
            .lock()
            .expect("queue lock")
            .iter()
            .filter_map(|j| match j {
                Job::Scan { library_id, .. } => Some(*library_id),
                Job::Refresh { .. } => None,
            })
            .collect();
        (running, queued)
    }

    fn set_status(&self, status: Option<TaskStatus>) {
        *self.inner.status.write().expect("status lock") = status;
    }

    fn queue_is_empty(&self) -> bool {
        self.inner.queue.lock().expect("queue lock").is_empty()
    }

    async fn run(&self) {
        loop {
            let job = self.inner.queue.lock().expect("queue lock").pop_front();
            let Some(job) = job else {
                // Idle: use the time for keyframe extraction, then wait for work.
                if self.inner.options.extract_keyframes {
                    self.extract_keyframes().await;
                }
                if self.queue_is_empty() {
                    self.inner.wake.notified().await;
                }
                continue;
            };
            match job {
                Job::Scan {
                    library_id,
                    refresh_all,
                } => {
                    if let Err(e) = self.scan(library_id, refresh_all).await {
                        tracing::error!(library_id, "library scan failed: {e}");
                    }
                }
                Job::Refresh { item_ids } => {
                    self.inner.refresher.refresh(&item_ids).await;
                }
            }
            self.set_status(None);
        }
    }

    /// Scans a library now (scan → probe → metadata) and returns what changed.
    pub async fn scan(&self, library_id: i64, refresh_all: bool) -> Result<ScanReport, DbError> {
        let _guard = self.inner.scan_lock.lock().await;
        let db = &self.inner.db;
        let bus = &self.inner.bus;
        let Some(library) = libraries::get(db, library_id).await? else {
            return Ok(ScanReport::default());
        };
        tracing::info!(library_id, name = %library.name, "scanning library");
        bus.publish(Event::LibraryScanStarted { library_id });
        self.set_status(Some(TaskStatus {
            library_id,
            phase: Phase::Scanning,
            done: 0,
            total: library.paths.len() as u64,
        }));

        let mut report = ScanReport::default();
        // Folders that are gone are a problem of their own; they're left out of the count
        // stored for the library.
        let mut missing_roots = 0;
        let mut seen = HashSet::new();
        let mut available = Vec::new();
        for (n, root) in library.paths.iter().enumerate() {
            let root = PathBuf::from(root);
            let probe_root = root.clone();
            let exists = tokio::task::spawn_blocking(move || probe_root.is_dir())
                .await
                .unwrap_or(false);
            if !exists {
                tracing::warn!(library_id, root = %root.display(), "library folder unavailable; keeping its items");
                report.failed += 1;
                missing_roots += 1;
                continue;
            }
            let walk_root = root.clone();
            let walk = tokio::task::spawn_blocking(move || scan::walk(&walk_root))
                .await
                .unwrap_or_default();
            for error in &walk.errors {
                tracing::warn!(library_id, "scan: {error}");
            }
            report.failed += walk.errors.len() as u64;
            let plan = scan::plan(library.kind, &root, walk.files);
            scan::apply(db, bus, library_id, &plan, &mut seen, &mut report).await?;
            available.push(root);
            self.set_status(Some(TaskStatus {
                library_id,
                phase: Phase::Scanning,
                done: n as u64 + 1,
                total: library.paths.len() as u64,
            }));
        }
        scan::remove_missing(db, bus, library_id, &available, &seen, &mut report).await?;

        report.failed += self.probe_pending(library_id).await?;

        if refresh_all {
            items::clear_library_metadata_refreshed(db, library_id).await?;
        }
        let pending: Vec<i64> = items::needing_metadata(db, library_id)
            .await?
            .into_iter()
            .map(|i| i.id)
            .collect();
        if !pending.is_empty() {
            self.set_status(Some(TaskStatus {
                library_id,
                phase: Phase::Metadata,
                done: 0,
                total: pending.len() as u64,
            }));
            report.failed += self.inner.refresher.refresh(&pending).await;
        }
        libraries::set_scanned(db, library_id, report.failed - missing_roots).await?;

        tracing::info!(
            library_id,
            added = report.added,
            updated = report.updated,
            removed = report.removed,
            failed = report.failed,
            "library scan finished"
        );
        bus.publish(Event::LibraryScanFinished {
            library_id,
            added: report.added,
            updated: report.updated,
            removed: report.removed,
            failed: report.failed,
        });
        Ok(report)
    }

    /// Probes every file of the library that needs it. Returns the number of failures.
    async fn probe_pending(&self, library_id: i64) -> Result<u64, DbError> {
        let db = &self.inner.db;
        let files = items::files_needing_probe(db, library_id).await?;
        let total = files.len() as u64;
        let mut done = 0;
        let mut failed = 0;
        let mut results = futures::stream::iter(files)
            .map(|file| async move {
                let result = self
                    .inner
                    .prober
                    .probe(std::path::Path::new(&file.path))
                    .await;
                (file, result)
            })
            .buffer_unordered(self.inner.options.probe_concurrency.max(1));
        while let Some((file, result)) = results.next().await {
            match result {
                Ok(probe) => items::set_probe(db, file.id, &probe).await?,
                Err(e) => {
                    tracing::warn!(path = %file.path, "probe failed: {e}");
                    items::set_probe_error(db, file.id, &e.to_string()).await?;
                    failed += 1;
                }
            }
            done += 1;
            self.set_status(Some(TaskStatus {
                library_id,
                phase: Phase::Probing,
                done,
                total,
            }));
        }
        Ok(failed)
    }

    /// Builds keyframe indexes for probed files, one at a time, yielding to queued jobs.
    async fn extract_keyframes(&self) {
        let db = &self.inner.db;
        let Ok(libs) = libraries::list(db).await else {
            return;
        };
        for lib in libs {
            let Ok(files) = items::files_needing_keyframes(db, lib.id).await else {
                continue;
            };
            let total = files.len() as u64;
            for (n, file) in files.into_iter().enumerate() {
                if !self.queue_is_empty() {
                    return; // real work arrived; resume later
                }
                self.set_status(Some(TaskStatus {
                    library_id: lib.id,
                    phase: Phase::Keyframes,
                    done: n as u64,
                    total,
                }));
                let has_video = items::streams(db, file.id)
                    .await
                    .map(|s| {
                        s.iter()
                            .any(|s| s.kind == Some(truckbed_core::model::StreamKind::Video))
                    })
                    .unwrap_or(false);
                let keyframes = if has_video {
                    match self
                        .inner
                        .prober
                        .keyframes(
                            std::path::Path::new(&file.path),
                            self.inner.options.keyframe_timeout,
                        )
                        .await
                    {
                        Ok(k) => k,
                        Err(e) => {
                            tracing::warn!(path = %file.path, "keyframe extraction failed: {e}");
                            vec![] // stored empty: "unknown", not retried until the file changes
                        }
                    }
                } else {
                    vec![]
                };
                if let Err(e) = items::set_keyframes(db, file.id, &keyframes).await {
                    tracing::error!("cannot store keyframes: {e}");
                }
            }
        }
        self.set_status(None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};
    use truckbed_core::model::LibraryKind;

    struct CountingRefresher(AtomicU64);

    #[async_trait::async_trait]
    impl MetadataRefresher for CountingRefresher {
        async fn refresh(&self, item_ids: &[i64]) -> u64 {
            self.0.fetch_add(item_ids.len() as u64, Ordering::SeqCst);
            0
        }
    }

    #[tokio::test]
    async fn queue_dedupes() {
        {
            let db = Db::in_memory().await.unwrap();
            let manager = LibraryManager::new(
                db,
                EventBus::default(),
                ScanOptions::default(),
                Arc::new(NoMetadata),
            );
            manager.queue_scan(1, false);
            manager.queue_scan(1, false);
            manager.queue_scan(2, true);
            manager.queue_scan(2, false); // covered by the queued full refresh
            manager.queue_scan(1, true); // a full refresh is more than the queued plain scan
            assert_eq!(manager.status().1, vec![1, 2, 1]);
        }
    }

    #[tokio::test]
    async fn scan_adds_then_removes_and_keeps_unavailable_roots() {
        let dir = tempfile::tempdir().unwrap();
        let movie_dir = dir.path().join("Alien (1979)");
        std::fs::create_dir_all(&movie_dir).unwrap();
        let movie_file = movie_dir.join("Alien (1979).mkv");
        std::fs::write(&movie_file, b"not really a video").unwrap();

        let db = Db::in_memory().await.unwrap();
        let root = dir.path().to_string_lossy().into_owned();
        let missing_root = "/definitely/not/here".to_owned();
        let lib = libraries::create(&db, "Movies", LibraryKind::Movies, &[root, missing_root])
            .await
            .unwrap();
        let refresher = Arc::new(CountingRefresher(AtomicU64::new(0)));
        let options = ScanOptions {
            ffprobe_path: "/nonexistent/ffprobe".into(),
            ..Default::default()
        };
        let manager =
            LibraryManager::new(db.clone(), EventBus::default(), options, refresher.clone());

        let report = manager.scan(lib, false).await.unwrap();
        assert_eq!(report.added, 1);
        // One unavailable root + one probe failure (no ffprobe here).
        assert_eq!(report.failed, 2);
        let stored = libraries::get(&db, lib).await.unwrap().unwrap();
        assert_eq!(
            stored.last_scan_failures, 1,
            "the missing folder is reported on its own"
        );
        assert!(stored.last_scan_at.is_some());
        assert_eq!(
            refresher.0.load(Ordering::SeqCst),
            1,
            "new item sent for metadata"
        );

        let again = manager.scan(lib, false).await.unwrap();
        assert_eq!((again.added, again.removed), (0, 0), "rescan is a no-op");

        std::fs::remove_file(&movie_file).unwrap();
        let removed = manager.scan(lib, false).await.unwrap();
        assert_eq!(removed.removed, 1);
    }
}
