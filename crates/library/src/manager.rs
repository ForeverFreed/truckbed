//! The library workers.
//!
//! * The scan worker runs scans and metadata refreshes from a de-duplicated queue. API calls,
//!   the file watcher and the periodic timer all just enqueue work. A scan only finds files
//!   and fetches metadata, so a new library shows up with its titles and artwork quickly.
//! * The index worker reads the files themselves, at the same time and for as long as it
//!   takes: first every file's tracks (ffprobe), then every video's keyframes (a read of the
//!   whole file). The owner can pause it; a pause stops the read in flight and survives a
//!   restart. Playback analyzes a file itself when the index hasn't reached it.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock, Weak};
use std::time::Duration;

use futures::StreamExt;
use tokio::io::AsyncReadExt;
use tokio::sync::{Notify, OnceCell, Semaphore, SemaphorePermit, watch};
use truckbed_core::events::Event;
use truckbed_db::media::MediaFile;
use truckbed_db::{Db, DbError, items, libraries, media, meta, now_ms};
use truckbed_events::EventBus;

use crate::probe::{ProbeError, Prober};
use crate::scan::{self, ScanReport};

/// Looks up metadata for items. Implemented by the metadata crate; a trait here so the
/// library crate doesn't depend on providers.
#[async_trait::async_trait]
pub trait MetadataRefresher: Send + Sync + 'static {
    /// Refreshes the given items (parents come before children), calling `progress` with the
    /// number of items done so far after each one. Returns how many failed.
    async fn refresh(&self, item_ids: &[i64], progress: &Progress) -> u64;
}

/// Told how many items are done so far.
pub type Progress = dyn Fn(u64) + Send + Sync;

/// Does nothing; for tests and for running without metadata providers.
pub struct NoMetadata;

#[async_trait::async_trait]
impl MetadataRefresher for NoMetadata {
    async fn refresh(&self, _item_ids: &[i64], _progress: &Progress) -> u64 {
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
    Metadata,
}

/// What the index worker is reading files for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IndexPhase {
    /// Tracks, duration and chapters of each file (ffprobe).
    Analyzing,
    /// The keyframes of each video: a read of the whole file.
    Keyframes,
}

/// Why the index worker reads nothing although files wait: it goes on after the next scan.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IndexStop {
    /// ffprobe couldn't be started.
    FfprobeMissing,
    /// The files that wait couldn't be read for a reason that may pass.
    FilesUnreadable,
}

/// The index worker's state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IndexStatus {
    /// The owner paused it.
    pub paused: bool,
    /// What it's doing now; `None` when paused or when nothing is left to do.
    pub phase: Option<IndexPhase>,
    /// Why it stopped with files left to read; `None` while it runs or is paused.
    pub stopped: Option<IndexStop>,
    /// Whether keyframes are indexed at all (`library.extract_keyframes`).
    pub keyframes: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskStatus {
    pub library_id: i64,
    pub phase: Phase,
    pub done: u64,
    pub total: u64,
}

/// A scan that waits for its turn.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct Job {
    library_id: i64,
    refresh_all: bool,
}

/// An analysis of a file, shared by everyone who asks for it while it runs.
#[derive(Debug, Default)]
struct Analysis {
    /// What ffprobe said. `None`: the file was analyzed after the caller last read its row.
    probed: OnceCell<Option<Result<media::ProbeResult, ProbeError>>>,
    /// Whether that is stored about the file; `false` for a failure that isn't its fault.
    stored: OnceCell<bool>,
}

/// The state of a file that an analysis is of: its id, size and modification time.
type FileState = (i64, i64, i64);

struct Inner {
    db: Db,
    bus: EventBus,
    prober: Prober,
    /// Turns for ffprobe: `probe_concurrency` files are read at once, whoever asks and
    /// whatever for.
    probe_turns: Semaphore,
    /// How many analyses wait for a turn. The keyframe pass, which reads one file at a time but
    /// for minutes, gives its up for them.
    turns_wanted: watch::Sender<usize>,
    analyses: Mutex<HashMap<FileState, Weak<Analysis>>>,
    options: ScanOptions,
    refresher: Arc<dyn MetadataRefresher>,
    queue: Mutex<VecDeque<Job>>,
    wake: Notify,
    /// The items of each refresh somebody asked for. They have a worker of their own, so that
    /// nobody who waits for a title waits for a scan.
    refreshes: Mutex<VecDeque<Vec<i64>>>,
    refresh_wake: Notify,
    status: RwLock<Option<TaskStatus>>,
    /// One scan at a time, whoever calls [`LibraryManager::scan`].
    scan_lock: tokio::sync::Mutex<()>,
    /// Whether the index worker is paused.
    index_paused: watch::Sender<bool>,
    /// What the index worker is doing, or why it stopped early.
    index_state: RwLock<Result<Option<IndexPhase>, IndexStop>>,
    /// Wakes the index worker when there may be new files.
    index_wake: Notify,
    /// Counts those wake-ups, so the slow keyframe pass notices new files to analyze first.
    index_generation: AtomicU64,
    /// Counts each library's scans: each lets the index worker try again what it gave up on
    /// in that library.
    scans: Mutex<HashMap<i64, u64>>,
}

/// What the index worker leaves alone until the next scan: reads that failed for a reason
/// that isn't the file's fault, so nothing is stored about it.
#[derive(Debug, Default)]
struct GivenUp {
    /// The scans ([`Inner::scans`]) these are from.
    scans: HashMap<i64, u64>,
    /// By library.
    files: HashMap<i64, HashSet<i64>>,
    /// ffprobe couldn't be started, so no file can be read until some library is scanned.
    no_ffprobe: bool,
}

impl GivenUp {
    /// Drops what is from before the libraries' latest scans.
    fn renew(&mut self, scans: HashMap<i64, u64>) {
        if self.scans == scans {
            return;
        }
        self.files
            .retain(|library, _| self.scans.get(library) == scans.get(library));
        self.no_ffprobe = false;
        self.scans = scans;
    }

    fn has(&self, library_id: i64, file: &MediaFile) -> bool {
        self.files
            .get(&library_id)
            .is_some_and(|files| files.contains(&file.id))
    }

    /// Why files are left when there is nothing more to do.
    fn reason(&self) -> Option<IndexStop> {
        if self.no_ffprobe {
            Some(IndexStop::FfprobeMissing)
        } else if self.files.values().any(|files| !files.is_empty()) {
            Some(IndexStop::FilesUnreadable)
        } else {
            None
        }
    }

    /// Notes a failed read of a library's file. Logged once per scan: a disk that is away
    /// fails every file on it.
    fn add(&mut self, library_id: i64, file: &MediaFile, error: &ProbeError) {
        if let ProbeError::Spawn { .. } = error {
            tracing::warn!("the library index stops until the next scan: {error}");
            self.no_ffprobe = true;
            return;
        }
        let files = self.files.entry(library_id).or_default();
        if files.is_empty() {
            tracing::warn!(
                library_id,
                path = %file.path,
                "couldn't be read; this file, and others that fail like it (debug log), are tried again after the library's next scan: {error}"
            );
        } else {
            tracing::debug!(path = %file.path, "couldn't be read: {error}");
        }
        files.insert(file.id);
    }
}

/// How long opening a file may take before it counts as one that can't be.
const OPEN_TIMEOUT: Duration = Duration::from_secs(10);

/// Whether a file is there and its first byte can be read.
async fn can_be_opened(path: &str) -> bool {
    let read = async {
        let mut file = tokio::fs::File::open(path).await?;
        file.read(&mut [0; 1]).await
    };
    matches!(tokio::time::timeout(OPEN_TIMEOUT, read).await, Ok(Ok(_)))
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
    /// Creates the manager and spawns its workers (and the periodic scan timer, if enabled).
    pub fn start(
        db: Db,
        bus: EventBus,
        options: ScanOptions,
        refresher: Arc<dyn MetadataRefresher>,
    ) -> Self {
        let manager = Self::new(db, bus, options, refresher);
        let worker = manager.clone();
        tokio::spawn(async move { worker.run().await });
        let refresher = manager.clone();
        tokio::spawn(async move { refresher.run_refreshes().await });
        let indexer = manager.clone();
        tokio::spawn(async move { indexer.run_index().await });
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

    pub(crate) fn new(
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
                probe_turns: Semaphore::new(options.probe_concurrency.max(1)),
                turns_wanted: watch::Sender::new(0),
                analyses: Mutex::default(),
                options,
                refresher,
                queue: Mutex::new(VecDeque::new()),
                wake: Notify::new(),
                refreshes: Mutex::default(),
                refresh_wake: Notify::new(),
                status: RwLock::new(None),
                scan_lock: tokio::sync::Mutex::new(()),
                index_paused: watch::Sender::new(false),
                index_state: RwLock::new(Ok(None)),
                index_wake: Notify::new(),
                index_generation: AtomicU64::new(0),
                scans: Mutex::default(),
            }),
        }
    }

    pub fn prober(&self) -> &Prober {
        &self.inner.prober
    }

    /// Queues a scan. `refresh_all` re-fetches metadata for every item, not just new ones.
    pub fn queue_scan(&self, library_id: i64, refresh_all: bool) {
        let mut queue = self.inner.queue.lock().expect("queue lock");
        // A queued full refresh covers a plain scan of the same library, and vice versa.
        let duplicate = queue
            .iter()
            .any(|queued| queued.library_id == library_id && (queued.refresh_all || !refresh_all));
        if !duplicate {
            queue.push_back(Job {
                library_id,
                refresh_all,
            });
            self.inner.wake.notify_one();
        }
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

    /// Queues a metadata refresh of specific items, which somebody asked for. It runs beside
    /// scans.
    pub fn queue_refresh(&self, item_ids: Vec<i64>) {
        let mut queue = self.inner.refreshes.lock().expect("refresh queue lock");
        if !queue.contains(&item_ids) {
            queue.push_back(item_ids);
            self.inner.refresh_wake.notify_one();
        }
    }

    /// The scan that's running now, and the libraries waiting to be scanned. Refreshes somebody
    /// asked for ([`Self::queue_refresh`]) are in neither.
    pub fn status(&self) -> (Option<TaskStatus>, Vec<i64>) {
        let running = self.inner.status.read().expect("status lock").clone();
        let queued = self
            .inner
            .queue
            .lock()
            .expect("queue lock")
            .iter()
            .map(|job| job.library_id)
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
                if self.queue_is_empty() {
                    self.inner.wake.notified().await;
                }
                continue;
            };
            let library_id = job.library_id;
            if let Err(e) = self.scan(library_id, job.refresh_all).await {
                tracing::error!(library_id, "library scan failed: {e}");
            }
            self.set_status(None);
        }
    }

    /// Runs the refreshes somebody asked for, one at a time.
    async fn run_refreshes(&self) {
        let queue = &self.inner.refreshes;
        loop {
            let next = queue.lock().expect("refresh queue lock").pop_front();
            match next {
                Some(item_ids) => {
                    self.inner.refresher.refresh(&item_ids, &|_| {}).await;
                }
                // One that was queued since is not missed: it left a wake-up behind.
                None => self.inner.refresh_wake.notified().await,
            }
        }
    }

    /// Scans a library now (find files → metadata) and returns what changed. The files
    /// themselves are read by the index worker, which this wakes.
    ///
    /// A scan that stops on an error, or finds some of the library's folders unavailable,
    /// also publishes `library_scan_failed`.
    pub async fn scan(&self, library_id: i64, refresh_all: bool) -> Result<ScanReport, DbError> {
        let _guard = self.inner.scan_lock.lock().await;
        let result = self.scan_locked(library_id, refresh_all).await;
        if let Err(e) = &result {
            self.inner.bus.publish(Event::LibraryScanFailed {
                library_id,
                unavailable_folders: 0,
                error: Some(e.to_string()),
            });
        }
        result
    }

    /// [`Self::scan`], with the scan lock held.
    async fn scan_locked(&self, library_id: i64, refresh_all: bool) -> Result<ScanReport, DbError> {
        let db = &self.inner.db;
        let bus = &self.inner.bus;
        let Some(library) = libraries::get(db, library_id).await? else {
            return Ok(ScanReport::default());
        };
        tracing::info!(library_id, name = %library.name, "scanning library");
        *self
            .inner
            .scans
            .lock()
            .expect("scans lock")
            .entry(library_id)
            .or_default() += 1;
        bus.publish(Event::LibraryScanStarted { library_id });
        self.set_status(Some(TaskStatus {
            library_id,
            phase: Phase::Scanning,
            done: 0,
            total: library.paths.len() as u64,
        }));

        let mut report = ScanReport::default();
        // Unavailable folders are a problem of their own; they're left out of the count
        // stored for the library.
        let mut missing_roots = 0;
        let mut found = scan::Found::default();
        for (n, path) in library.paths.iter().enumerate() {
            let root = PathBuf::from(path);
            let has_files = media::has_files_under(db, library_id, path).await?;
            let walk_root = root.clone();
            let walk = tokio::task::spawn_blocking(move || scan::walk(&walk_root))
                .await
                .unwrap_or_default();
            for error in &walk.errors {
                tracing::warn!(library_id, "scan: {error}");
            }
            if !walk.available(has_files) {
                tracing::warn!(library_id, root = %root.display(), "library folder unavailable; keeping its items");
                report.failed += 1;
                missing_roots += 1;
                found.unavailable.push(root);
                continue;
            }
            report.failed += walk.errors.len() as u64;
            found.unavailable.extend(walk.unread);
            let plan = scan::plan(library.kind, &root, walk.files);
            scan::apply(db, bus, library_id, &plan, &mut found.seen, &mut report).await?;
            self.wake_index();
            self.set_status(Some(TaskStatus {
                library_id,
                phase: Phase::Scanning,
                done: n as u64 + 1,
                total: library.paths.len() as u64,
            }));
        }
        scan::mark_missing(db, bus, library_id, &found, now_ms(), &mut report).await?;

        if refresh_all {
            items::clear_library_metadata_refreshed(db, library_id).await?;
            media::clear_probe_errors(db, library_id).await?;
            self.wake_index();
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
            let total = pending.len() as u64;
            let manager = self.clone();
            let progress = move |done: u64| {
                manager.set_status(Some(TaskStatus {
                    library_id,
                    phase: Phase::Metadata,
                    done,
                    total,
                }));
            };
            report.failed += self.inner.refresher.refresh(&pending, &progress).await;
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
        if missing_roots > 0 {
            bus.publish(Event::LibraryScanFailed {
                library_id,
                unavailable_folders: missing_roots,
                error: None,
            });
        }
        Ok(report)
    }

    /// Tells the index worker there may be new files.
    fn wake_index(&self) {
        self.inner.index_generation.fetch_add(1, Ordering::SeqCst);
        self.inner.index_wake.notify_one();
    }

    /// The index worker's state.
    pub fn index_status(&self) -> IndexStatus {
        let paused = *self.inner.index_paused.borrow();
        let state = *self.inner.index_state.read().expect("status lock");
        IndexStatus {
            paused,
            phase: state.ok().flatten().filter(|_| !paused),
            stopped: state.err().filter(|_| !paused),
            keyframes: self.inner.options.extract_keyframes,
        }
    }

    /// Pauses or resumes the index worker. A pause stops the file being read at once (it is
    /// read again after a resume) and is remembered across restarts.
    pub async fn set_index_paused(&self, paused: bool) -> Result<(), DbError> {
        // The stored flag first: a crash in between leaves the server as the owner asked.
        if paused {
            meta::set(&self.inner.db, meta::LIBRARY_INDEX_PAUSED, "1").await?;
        } else {
            meta::delete(&self.inner.db, meta::LIBRARY_INDEX_PAUSED).await?;
        }
        self.inner.index_paused.send_replace(paused);
        tracing::info!(paused, "library index");
        Ok(())
    }

    async fn run_index(&self) {
        match meta::flag(&self.inner.db, meta::LIBRARY_INDEX_PAUSED).await {
            Ok(paused) => {
                self.inner.index_paused.send_if_modified(|p| {
                    let changed = *p != paused;
                    *p = paused;
                    changed
                });
            }
            Err(e) => tracing::error!("cannot read the library index state: {e}"),
        }
        let mut paused = self.inner.index_paused.subscribe();
        let mut given_up = GivenUp::default();
        loop {
            if paused.wait_for(|p| !*p).await.is_err() {
                return;
            }
            match self.index_pass(&mut given_up).await {
                Ok(true) => {}
                Ok(false) => {
                    self.set_index_state(given_up.reason().map_or(Ok(None), Err));
                    self.inner.index_wake.notified().await;
                }
                Err(e) => {
                    tracing::error!("library index: {e}");
                    self.set_index_state(Ok(None));
                    tokio::time::sleep(Duration::from_secs(30)).await;
                }
            }
        }
    }

    fn set_index_state(&self, state: Result<Option<IndexPhase>, IndexStop>) {
        *self.inner.index_state.write().expect("status lock") = state;
    }

    fn index_is_paused(&self) -> bool {
        *self.inner.index_paused.borrow()
    }

    /// Runs a read of a file, unless the index is paused first: then the read is dropped
    /// (which kills its ffprobe) and this is `None`. Only reads are cut short like this,
    /// never database work.
    async fn unless_paused<T>(&self, read: impl Future<Output = T>) -> Option<T> {
        let mut paused = self.inner.index_paused.subscribe();
        tokio::select! {
            result = read => Some(result),
            _ = paused.wait_for(|p| *p) => None,
        }
    }

    /// Does the next piece of index work: every file waiting to be analyzed, or else the
    /// keyframes of the videos. `false`: nothing is left to do before the next scan. A pause
    /// ends it early. What it can't read for now goes into `given_up`, and what is in there
    /// isn't tried again before its library is scanned.
    async fn index_pass(&self, given_up: &mut GivenUp) -> Result<bool, DbError> {
        let db = &self.inner.db;
        given_up.renew(self.inner.scans.lock().expect("scans lock").clone());
        if given_up.no_ffprobe {
            return Ok(false);
        }
        let generation = self.inner.index_generation.load(Ordering::SeqCst);
        let libs = libraries::list(db).await?;
        let mut analyzed = false;
        for lib in &libs {
            if self.index_is_paused() {
                return Ok(true);
            }
            let mut files = media::files_needing_probe(db, lib.id).await?;
            files.retain(|f| !given_up.has(lib.id, f));
            if !files.is_empty() {
                self.set_index_state(Ok(Some(IndexPhase::Analyzing)));
                self.probe_files(lib.id, files, true, given_up).await?;
                if given_up.no_ffprobe {
                    return Ok(false);
                }
                analyzed = true;
            }
        }
        if analyzed || !self.inner.options.extract_keyframes {
            return Ok(analyzed);
        }
        for lib in &libs {
            for file in media::files_needing_keyframes(db, lib.id).await? {
                if given_up.has(lib.id, &file) {
                    continue;
                }
                // Files a scan just found are analyzed first: that's quick, and titles
                // can't show their tracks before it.
                if self.index_is_paused()
                    || self.inner.index_generation.load(Ordering::SeqCst) != generation
                {
                    return Ok(true);
                }
                self.set_index_state(Ok(Some(IndexPhase::Keyframes)));
                if !self.index_keyframes(lib.id, &file, given_up).await {
                    return Ok(true);
                }
                if given_up.no_ffprobe {
                    return Ok(false);
                }
            }
        }
        Ok(false)
    }

    /// Analyzes a library's files with ffprobe, a few at a time, and stores what it finds, or that
    /// ffprobe refused one. Files that failed for another reason stay waiting and go into
    /// `given_up`; when ffprobe can't be started, the rest isn't tried. `stop_on_pause`: a
    /// pause of the index ends it, leaving the rest waiting.
    async fn probe_files(
        &self,
        library_id: i64,
        files: Vec<MediaFile>,
        stop_on_pause: bool,
        given_up: &mut GivenUp,
    ) -> Result<(), DbError> {
        // Set to end early: what is in flight finishes, and the rest isn't started.
        let stop = AtomicBool::new(false);
        // Each file is analyzed and stored in its own future, and nothing else is awaited
        // between their results: one that isn't polled could hold a database connection the
        // others wait for.
        let mut results = futures::stream::iter(files)
            .map(|file| {
                let stop = &stop;
                async move {
                    if stop.load(Ordering::SeqCst) || (stop_on_pause && self.index_is_paused()) {
                        return Ok(None);
                    }
                    let analysis = self.analysis(&file);
                    let probe = self.probe(&file, &analysis);
                    let done = if stop_on_pause {
                        self.unless_paused(probe).await
                    } else {
                        Some(probe.await)
                    };
                    match done {
                        Some(done) => done?,
                        None => return Ok(None),
                    }
                    let failed = self.store_probe(&file, &analysis).await?.is_some();
                    Ok(failed.then_some((file, analysis)))
                }
            })
            .buffer_unordered(self.inner.options.probe_concurrency.max(1));
        let mut result = Ok(());
        while let Some(failed) = results.next().await {
            match failed {
                Ok(Some((file, analysis))) => {
                    if let Some(Some(Err(error))) = analysis.probed.get() {
                        given_up.add(library_id, &file, error);
                    }
                }
                Ok(None) => {}
                Err(e) => result = Err(e),
            }
            if given_up.no_ffprobe || result.is_err() {
                stop.store(true, Ordering::SeqCst);
            }
        }
        result
    }

    /// The analysis of a file that is running now, or a new one.
    fn analysis(&self, file: &MediaFile) -> Arc<Analysis> {
        let mut running = self.inner.analyses.lock().expect("analyses lock");
        running.retain(|_, analysis| analysis.strong_count() > 0);
        let state = (file.id, file.size, file.mtime_ms);
        if let Some(analysis) = running.get(&state).and_then(Weak::upgrade) {
            return analysis;
        }
        let analysis = Arc::default();
        running.insert(state, Arc::downgrade(&analysis));
        analysis
    }

    /// Runs ffprobe for an analysis when it's its turn, or waits for the run in flight. When
    /// the caller that runs it goes away, another one that waits starts over.
    async fn probe(&self, file: &MediaFile, analysis: &Analysis) -> Result<(), DbError> {
        analysis
            .probed
            .get_or_try_init(|| async {
                let _turn = self.analysis_turn().await;
                let stored = media::file(&self.inner.db, file.id).await?;
                if stored.is_none_or(|f| f.probed_at != file.probed_at) {
                    return Ok(None);
                }
                let path = std::path::Path::new(&file.path);
                Ok(Some(self.inner.prober.probe(path).await))
            })
            .await
            .map(|_| ())
    }

    /// A turn to run ffprobe for an analysis. While none is free, `turns_wanted` counts it.
    async fn analysis_turn(&self) -> SemaphorePermit<'_> {
        /// Ends the wait, also when whoever waits goes away.
        struct Waiting<'a>(&'a watch::Sender<usize>);
        impl Drop for Waiting<'_> {
            fn drop(&mut self) {
                self.0.send_modify(|n| *n -= 1);
            }
        }
        let turns = &self.inner.probe_turns;
        if let Ok(turn) = turns.try_acquire() {
            return turn;
        }
        self.inner.turns_wanted.send_modify(|n| *n += 1);
        let _waiting = Waiting(&self.inner.turns_wanted);
        turns.acquire().await.expect("never closed")
    }

    /// Reads a video's keyframes when it's its turn. `None`: an analysis needed the turn first.
    async fn read_keyframes(&self, path: &std::path::Path) -> Option<Result<Vec<i64>, ProbeError>> {
        let _turn = self
            .inner
            .probe_turns
            .acquire()
            .await
            .expect("never closed");
        let mut wanted = self.inner.turns_wanted.subscribe();
        let timeout = self.inner.options.keyframe_timeout;
        tokio::select! {
            biased;
            _ = wanted.wait_for(|n| *n > 0) => None,
            keyframes = self.inner.prober.keyframes(path, timeout) => Some(keyframes),
        }
    }

    /// Stores what ffprobe found in a file, or that it refused the file. A failure that
    /// isn't the file's fault (ffprobe didn't start or finish, or the file can't be opened)
    /// is returned instead, with nothing stored: the file stays waiting to be analyzed.
    async fn store_probe<'a>(
        &self,
        file: &MediaFile,
        analysis: &'a Analysis,
    ) -> Result<Option<&'a ProbeError>, DbError> {
        let Some(Some(result)) = analysis.probed.get() else {
            return Ok(None);
        };
        let stored = analysis
            .stored
            .get_or_try_init(|| async {
                match result {
                    Ok(probe) => media::set_probe(&self.inner.db, file.id, probe).await?,
                    Err(e) if e.is_refusal() && can_be_opened(&file.path).await => {
                        tracing::warn!(path = %file.path, "probe failed: {e}");
                        media::set_probe_error(&self.inner.db, file.id, &e.to_string()).await?;
                    }
                    Err(_) => return Ok::<_, DbError>(false),
                }
                Ok(true)
            })
            .await?;
        Ok(result.as_ref().err().filter(|_| !stored))
    }

    /// Analyzes one file now, whatever the index worker is doing (or if it's paused): for
    /// playing a file it hasn't reached. Everyone who waits for a file shares one run. The
    /// file's stored state says how it went: still waiting (`probed_at` is `None`) when it
    /// couldn't be analyzed for now.
    pub async fn analyse_now(&self, file: &MediaFile) -> Result<(), DbError> {
        let analysis = self.analysis(file);
        self.probe(file, &analysis).await?;
        if let Some(error) = self.store_probe(file, &analysis).await? {
            tracing::warn!(path = %file.path, "couldn't be analyzed to play it: {error}");
        }
        Ok(())
    }

    /// Analyzes every file that's waiting, in every library, and returns when done; files
    /// that can't be read for now stay waiting. The index worker does the same in the
    /// background; this is for callers that need the result (tests, tools).
    pub async fn analyse_pending(&self) -> Result<(), DbError> {
        let mut given_up = GivenUp::default();
        for lib in libraries::list(&self.inner.db).await? {
            let files = media::files_needing_probe(&self.inner.db, lib.id).await?;
            self.probe_files(lib.id, files, false, &mut given_up)
                .await?;
            if given_up.no_ffprobe {
                break;
            }
        }
        Ok(())
    }

    /// Builds and stores one file's keyframe index. `false`: the index was paused or an analysis
    /// needed the turn meanwhile, and the file is still to be done. A file that can't be opened,
    /// or an ffprobe that can't be started, goes into `given_up`.
    async fn index_keyframes(
        &self,
        library_id: i64,
        file: &MediaFile,
        given_up: &mut GivenUp,
    ) -> bool {
        let db = &self.inner.db;
        let has_video = media::streams(db, file.id)
            .await
            .map(|s| {
                s.iter()
                    .any(|s| s.kind == Some(truckbed_core::model::StreamKind::Video))
            })
            .unwrap_or(false);
        let keyframes = if has_video {
            let read = self.read_keyframes(std::path::Path::new(&file.path));
            match self.unless_paused(read).await.flatten() {
                None => return false,
                Some(Ok(k)) => k,
                Some(Err(e)) => {
                    if matches!(e, ProbeError::Spawn { .. }) || !can_be_opened(&file.path).await {
                        given_up.add(library_id, file, &e);
                        return true;
                    }
                    tracing::warn!(path = %file.path, "keyframe extraction failed: {e}");
                    vec![] // stored empty: "unknown", not retried until the file changes
                }
            }
        } else {
            vec![]
        };
        if let Err(e) = media::set_keyframes(db, file.id, &keyframes).await {
            tracing::error!("cannot store keyframes: {e}");
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    use crate::tests::ffprobe_script;
    use crate::tests::refusing_ffprobe;
    use truckbed_core::model::LibraryKind;

    /// Counts the items it's given, and notes the scan's status after reporting the first.
    #[derive(Default)]
    struct CountingRefresher {
        items: AtomicU64,
        manager: Mutex<Option<LibraryManager>>,
        seen: Mutex<Option<TaskStatus>>,
    }

    #[async_trait::async_trait]
    impl MetadataRefresher for CountingRefresher {
        async fn refresh(&self, item_ids: &[i64], progress: &Progress) -> u64 {
            self.items
                .fetch_add(item_ids.len() as u64, Ordering::SeqCst);
            progress(1);
            if let Some(manager) = self.manager.lock().unwrap().as_ref() {
                *self.seen.lock().unwrap() = manager.status().0;
            }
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

    /// Hands each refresh to the test, and ends it when the test says so.
    struct HeldRefresher {
        started: tokio::sync::mpsc::UnboundedSender<(Vec<i64>, tokio::sync::oneshot::Sender<()>)>,
        /// Refreshes at this moment, and the most there were at once.
        running: Mutex<(usize, usize)>,
    }

    #[async_trait::async_trait]
    impl MetadataRefresher for HeldRefresher {
        async fn refresh(&self, item_ids: &[i64], _progress: &Progress) -> u64 {
            {
                let mut running = self.running.lock().unwrap();
                running.0 += 1;
                running.1 = running.1.max(running.0);
            }
            let (finish, finished) = tokio::sync::oneshot::channel();
            self.started.send((item_ids.to_vec(), finish)).unwrap();
            finished.await.unwrap();
            self.running.lock().unwrap().0 -= 1;
            0
        }
    }

    /// A refresh somebody asked for runs beside a scan that is fetching metadata, one at a
    /// time. What the scan is doing, and which libraries wait, is reported as ever.
    #[tokio::test]
    async fn a_refresh_does_not_wait_for_a_scan() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("Alien (1979).mkv"), b"not a video").unwrap();
        let db = Db::in_memory().await.unwrap();
        let root = [dir.path().to_string_lossy().into_owned()];
        let library = libraries::create(&db, "Movies", LibraryKind::Movies, &root)
            .await
            .unwrap();
        let (started, mut starts) = tokio::sync::mpsc::unbounded_channel();
        let refresher = Arc::new(HeldRefresher {
            started,
            running: Mutex::default(),
        });
        let options = ScanOptions {
            ffprobe_path: refusing_ffprobe(),
            extract_keyframes: false,
            ..Default::default()
        };
        let manager = LibraryManager::start(db, EventBus::default(), options, refresher.clone());
        let mut next = async || {
            tokio::time::timeout(Duration::from_secs(10), starts.recv())
                .await
                .expect("no refresh started")
                .unwrap()
        };

        manager.queue_scan(library, false);
        let (_, finish_scan) = next().await;
        let scan = TaskStatus {
            library_id: library,
            phase: Phase::Metadata,
            done: 0,
            total: 1,
        };
        assert_eq!(manager.status(), (Some(scan.clone()), vec![]));

        manager.queue_refresh(vec![901]);
        let (items, finish) = next().await;
        assert_eq!(items, [901]);
        for items in [902, 902, 903] {
            manager.queue_refresh(vec![items]);
        }
        manager.queue_scan(library, true);
        assert_eq!(manager.status(), (Some(scan.clone()), vec![library]));
        finish.send(()).unwrap();
        for expected in [902, 903] {
            let (items, finish) = next().await;
            assert_eq!(items, [expected]);
            finish.send(()).unwrap();
        }
        assert_eq!(manager.status(), (Some(scan), vec![library]));
        assert_eq!(
            refresher.running.lock().unwrap().1,
            2,
            "one beside the scan"
        );

        // The next scan starts when this one is done, not before.
        finish_scan.send(()).unwrap();
        let (_, finish_scan) = next().await;
        assert_eq!(manager.status().1, Vec::<i64>::new());
        finish_scan.send(()).unwrap();
    }

    /// Every event a receiver has waiting, oldest first.
    fn drain(rx: &mut truckbed_events::Receiver) -> Vec<Event> {
        std::iter::from_fn(|| rx.try_recv().ok())
            .map(|e| (*e).clone())
            .collect()
    }

    #[tokio::test]
    async fn failed_scans_are_published() {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::in_memory().await.unwrap();
        let root = dir.path().to_string_lossy().into_owned();
        let bus = EventBus::default();
        let manager = LibraryManager::new(
            db.clone(),
            bus.clone(),
            ScanOptions::default(),
            Arc::new(NoMetadata),
        );
        let mut rx = bus.subscribe();

        // Every folder there: no failure.
        let fine = libraries::create(
            &db,
            "Fine",
            LibraryKind::Movies,
            std::slice::from_ref(&root),
        )
        .await
        .unwrap();
        manager.scan(fine, false).await.unwrap();
        let events = drain(&mut rx);
        assert!(
            matches!(
                &events[..],
                [
                    Event::LibraryScanStarted { .. },
                    Event::LibraryScanFinished { .. }
                ]
            ),
            "{events:?}"
        );

        // A folder that's gone: the scan finishes, then says what it couldn't read.
        let gone = libraries::create(
            &db,
            "Gone",
            LibraryKind::Movies,
            &[root, "/definitely/not/here".into()],
        )
        .await
        .unwrap();
        manager.scan(gone, false).await.unwrap();
        let events = drain(&mut rx);
        assert_eq!(
            events.last(),
            Some(&Event::LibraryScanFailed {
                library_id: gone,
                unavailable_folders: 1,
                error: None,
            }),
            "{events:?}"
        );
        assert!(matches!(
            events[events.len() - 2],
            Event::LibraryScanFinished { library_id, .. } if library_id == gone
        ));

        // A scan that stops on an error.
        db.close().await;
        assert!(manager.scan(fine, false).await.is_err());
        let events = drain(&mut rx);
        assert!(
            matches!(
                &events[..],
                [Event::LibraryScanFailed { library_id, unavailable_folders: 0, error: Some(_) }]
                    if *library_id == fine
            ),
            "{events:?}"
        );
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
        let refresher = Arc::new(CountingRefresher::default());
        let options = ScanOptions {
            ffprobe_path: refusing_ffprobe(),
            ..Default::default()
        };
        let manager =
            LibraryManager::new(db.clone(), EventBus::default(), options, refresher.clone());
        *refresher.manager.lock().unwrap() = Some(manager.clone());

        let report = manager.scan(lib, false).await.unwrap();
        assert_eq!(report.added, 1);
        // The unavailable root. The scan doesn't read the file itself.
        assert_eq!(report.failed, 1);
        assert_eq!(media::files_needing_probe(&db, lib).await.unwrap().len(), 1);
        let stored = libraries::get(&db, lib).await.unwrap().unwrap();
        assert_eq!(
            stored.last_scan_failures, 0,
            "the missing folder is reported on its own"
        );
        assert!(stored.last_scan_at.is_some());
        assert_eq!(
            refresher.items.load(Ordering::SeqCst),
            1,
            "new item sent for metadata"
        );
        // The scan's status follows the refresher's progress, so the bar moves.
        assert_eq!(
            *refresher.seen.lock().unwrap(),
            Some(TaskStatus {
                library_id: lib,
                phase: Phase::Metadata,
                done: 1,
                total: 1,
            })
        );
        *refresher.manager.lock().unwrap() = None;

        let again = manager.scan(lib, false).await.unwrap();
        assert_eq!((again.added, again.removed), (0, 0), "rescan is a no-op");

        // Analyzing is the index's job; this ffprobe refuses the file, which it records.
        manager.analyse_pending().await.unwrap();
        assert!(
            media::files_needing_probe(&db, lib)
                .await
                .unwrap()
                .is_empty()
        );
        assert_eq!(media::probe_error_count(&db, lib).await.unwrap(), 1);

        // Gone from disk: missing first (another movie keeps the folder from looking
        // unmounted), and removed by a scan more than 30 days later.
        std::fs::write(dir.path().join("Heat (1995).mkv"), b"not a video").unwrap();
        std::fs::remove_file(&movie_file).unwrap();
        let hidden = manager.scan(lib, false).await.unwrap();
        assert_eq!((hidden.added, hidden.removed), (1, 0));
        for sql in [
            "UPDATE media_files SET missing_since = missing_since - 31 * 86400000
             WHERE missing_since IS NOT NULL",
            "UPDATE items SET missing_since = missing_since - 31 * 86400000
             WHERE missing_since IS NOT NULL",
        ] {
            truckbed_db::sqlx::query(sql)
                .execute(db.pool())
                .await
                .unwrap();
        }
        let removed = manager.scan(lib, false).await.unwrap();
        assert_eq!(removed.removed, 1);
    }

    /// The index worker analyzes what a scan found without being asked, stops when paused
    /// (also across a restart) and carries on when resumed.
    #[tokio::test]
    async fn index_runs_beside_scans_and_can_be_paused() {
        let dir = tempfile::tempdir().unwrap();
        let add = |name: &str| {
            let movie_dir = dir.path().join(name);
            std::fs::create_dir_all(&movie_dir).unwrap();
            std::fs::write(movie_dir.join(format!("{name}.mkv")), b"not a video").unwrap();
        };
        add("Alien (1979)");
        let db = Db::in_memory().await.unwrap();
        let root = dir.path().to_string_lossy().into_owned();
        let lib = libraries::create(&db, "Movies", LibraryKind::Movies, &[root])
            .await
            .unwrap();
        let options = ScanOptions {
            ffprobe_path: refusing_ffprobe(),
            ..Default::default()
        };
        let start = || {
            LibraryManager::start(
                db.clone(),
                EventBus::default(),
                options.clone(),
                Arc::new(NoMetadata),
            )
        };
        let pending = || async { media::files_needing_probe(&db, lib).await.unwrap().len() };
        let settled = |want: usize| async move {
            tokio::time::timeout(Duration::from_secs(10), async {
                while pending().await != want {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            })
            .await
            .unwrap_or_else(|_| panic!("files waiting to be analyzed never became {want}"));
        };

        let manager = start();
        manager.scan(lib, false).await.unwrap();
        settled(0).await;
        assert!(!manager.index_status().paused);

        manager.set_index_paused(true).await.unwrap();
        assert!(manager.index_status().paused);
        add("Brazil (1985)");
        manager.scan(lib, false).await.unwrap();
        drop(manager);

        // A new server keeps the pause: files found while paused, before and after the
        // restart, stay unread.
        let manager = start();
        tokio::time::timeout(Duration::from_secs(10), async {
            while !manager.index_status().paused {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("the pause wasn't read back");
        add("Clue (1985)");
        manager.scan(lib, false).await.unwrap();
        assert_eq!(pending().await, 2);

        manager.set_index_paused(false).await.unwrap();
        settled(0).await;
    }

    /// A library over `dir` with one film in it, already analyzed: only its keyframes are left
    /// to read.
    #[cfg(unix)]
    async fn film_without_keyframes(dir: &std::path::Path) -> (Db, i64) {
        std::fs::write(dir.join("Alien (1979).mkv"), b"not a video").unwrap();
        let db = Db::in_memory().await.unwrap();
        let root = dir.to_string_lossy().into_owned();
        let lib = libraries::create(&db, "Movies", LibraryKind::Movies, &[root])
            .await
            .unwrap();
        let manager = LibraryManager::new(
            db.clone(),
            EventBus::default(),
            ScanOptions::default(),
            Arc::new(NoMetadata),
        );
        manager.scan(lib, false).await.unwrap();
        let probe = media::ProbeResult {
            streams: vec![media::MediaStream {
                kind: Some(truckbed_core::model::StreamKind::Video),
                ..Default::default()
            }],
            ..Default::default()
        };
        for file in media::files_needing_probe(&db, lib).await.unwrap() {
            media::set_probe(&db, file.id, &probe).await.unwrap();
        }
        (db, lib)
    }

    /// Waits until `done` says so, for up to 10 s.
    #[cfg(unix)]
    async fn until(what: &str, mut done: impl AsyncFnMut() -> bool) {
        tokio::time::timeout(Duration::from_secs(10), async {
            while !done().await {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("{what}: not within 10 s"));
    }

    /// Stands in for ffprobe where keyframes are read: notes the read and its process in
    /// `ffprobe.log` and `ffprobe.pid`, and gets nowhere until there is a file `ffprobe.go`.
    #[cfg(unix)]
    const KEYFRAME_READ: &str = r#"case "$*" in *flags*)
    echo $$ > "$0.pid"; echo keyframes >> "$0.log"
    [ -e "$0.go" ] || exec sleep 600
    echo packet,0.000000,K__; echo format,0.000000; exit;;
esac
"#;

    /// A pause stops the read of a video's keyframes, and going on starts it again, also when
    /// it was the last thing left to do.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_keyframe_read_stopped_by_a_pause_is_done_afterwards() {
        let dir = tempfile::tempdir().unwrap();
        let (db, lib) = film_without_keyframes(dir.path()).await;
        let bin = tempfile::tempdir().unwrap();
        let options = ScanOptions {
            ffprobe_path: ffprobe_script(bin.path(), KEYFRAME_READ),
            ..Default::default()
        };
        let manager = LibraryManager::start(
            db.clone(),
            EventBus::default(),
            options,
            Arc::new(NoMetadata),
        );
        let log = bin.path().join("ffprobe.log");
        until("the read starts", async || log.exists()).await;
        std::fs::write(bin.path().join("ffprobe.go"), "").unwrap();
        manager.set_index_paused(true).await.unwrap();
        until("the read stops", async || {
            let pid = std::fs::read_to_string(bin.path().join("ffprobe.pid")).unwrap();
            !runs(&pid)
        })
        .await;
        manager.set_index_paused(false).await.unwrap();
        until("the keyframes are stored", async || {
            let waiting = media::files_needing_keyframes(&db, lib).await.unwrap();
            waiting.is_empty()
        })
        .await;
    }

    /// The read of a video's keyframes, which takes minutes, is one of the `probe_concurrency`
    /// runs of ffprobe. Whoever wants to play a file that isn't analyzed yet doesn't wait for
    /// it: without a free turn it gives its up, and starts over afterwards.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_keyframe_read_takes_a_turn_and_gives_it_up_for_a_viewer() {
        // An analysis waits up to 2 s for the keyframe read to be gone and notes if it isn't.
        const ANALYSIS: &str = r#"n=0
while state=$(ps -o stat= -p "$(cat "$0.pid")") && [ "${state#Z}" = "$state" ]; do
    n=$((n + 1)); [ $n -lt 20 ] || { echo both >> "$0.log"; break; }
    sleep 0.1
done
echo '{"streams":[],"format":{"format_name":"matroska","duration":"60.0"}}'"#;
        for (turns, expected) in [
            (1, vec!["keyframes", "keyframes"]),
            (2, vec!["keyframes", "both"]),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let (db, lib) = film_without_keyframes(dir.path()).await;
            let bin = tempfile::tempdir().unwrap();
            let options = ScanOptions {
                ffprobe_path: ffprobe_script(bin.path(), &format!("{KEYFRAME_READ}{ANALYSIS}")),
                probe_concurrency: turns,
                ..Default::default()
            };
            let manager = LibraryManager::start(
                db.clone(),
                EventBus::default(),
                options,
                Arc::new(NoMetadata),
            );
            let log = bin.path().join("ffprobe.log");
            until("the read starts", async || log.exists()).await;

            std::fs::write(dir.path().join("Brazil (1985).mkv"), b"not a video").unwrap();
            manager.scan(lib, false).await.unwrap();
            let new = media::files_needing_probe(&db, lib).await.unwrap();
            assert_eq!(new.len(), 1);
            std::fs::write(bin.path().join("ffprobe.go"), "").unwrap();
            tokio::time::timeout(Duration::from_secs(10), manager.analyse_now(&new[0]))
                .await
                .expect("the viewer doesn't wait for the keyframes")
                .unwrap();
            assert_eq!(media::files_needing_probe(&db, lib).await.unwrap().len(), 0);
            if turns == 1 {
                let log = std::fs::read_to_string(&log).unwrap();
                assert!(!log.contains("both"), "two runs of ffprobe with one turn");
                until("the keyframes are stored", async || {
                    let waiting = media::files_needing_keyframes(&db, lib).await.unwrap();
                    waiting.is_empty()
                })
                .await;
            }
            let log = std::fs::read_to_string(&log).unwrap();
            assert_eq!(log.lines().collect::<Vec<_>>(), expected, "{turns} turns");
        }
    }

    /// Whether a process is there, and not only waiting to be cleaned up after.
    #[cfg(unix)]
    fn runs(pid: &str) -> bool {
        let state = std::process::Command::new("ps")
            .args(["-o", "stat=", "-p", pid.trim()])
            .output()
            .unwrap();
        let state = String::from_utf8_lossy(&state.stdout).trim().to_owned();
        !state.is_empty() && !state.starts_with('Z')
    }

    /// Without an ffprobe to run, the index worker stops until the next scan and stores
    /// nothing, about a file's tracks or its keyframes.
    #[tokio::test]
    async fn the_index_stops_when_ffprobe_cannot_be_started() {
        let dir = tempfile::tempdir().unwrap();
        for name in ["Alien (1979)", "Brazil (1985)"] {
            std::fs::write(dir.path().join(format!("{name}.mkv")), b"not a video").unwrap();
        }
        let db = Db::in_memory().await.unwrap();
        let root = dir.path().to_string_lossy().into_owned();
        let lib = libraries::create(&db, "Movies", LibraryKind::Movies, &[root])
            .await
            .unwrap();
        let options = ScanOptions {
            ffprobe_path: "/nonexistent/ffprobe".into(),
            ..Default::default()
        };
        let manager = LibraryManager::new(
            db.clone(),
            EventBus::default(),
            options,
            Arc::new(NoMetadata),
        );
        manager.scan(lib, false).await.unwrap();
        let mut given_up = GivenUp::default();
        assert!(!manager.index_pass(&mut given_up).await.unwrap());
        assert!(given_up.no_ffprobe && given_up.files.is_empty());
        let waiting = media::files_needing_probe(&db, lib).await.unwrap();
        assert_eq!(waiting.len(), 2);

        // The same with only keyframes left to read.
        let probe = media::ProbeResult {
            streams: vec![media::MediaStream {
                kind: Some(truckbed_core::model::StreamKind::Video),
                ..Default::default()
            }],
            ..Default::default()
        };
        for file in waiting {
            media::set_probe(&db, file.id, &probe).await.unwrap();
        }
        manager.scan(lib, false).await.unwrap();
        assert!(!manager.index_pass(&mut given_up).await.unwrap());
        assert!(given_up.no_ffprobe);
        assert_eq!(
            media::files_needing_keyframes(&db, lib)
                .await
                .unwrap()
                .len(),
            2
        );
    }
}
