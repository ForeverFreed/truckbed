//! The TruckBed plugin host (`docs/plugins.md`).
//!
//! Plugins are WebAssembly components built against `plugin-api/wit` (the
//! `truckbed:plugin@1` world). They live as `.wasm` files in the plugins folder, either
//! dropped there or uploaded from the dashboard. A plugin runs only once an admin has
//! enabled it and approved the capabilities its manifest asks for; when an update asks for
//! more, it stops until they're approved again.
//!
//! What plugins can do: receive server events, answer metadata lookups, run scheduled
//! tasks, answer HTTP requests from signed-in accounts, and add slots, pages and scripts to
//! the app through those requests. What they can reach: the hosts,
//! storage and events they were allowed, nothing else (no files, no sockets, no
//! environment).

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock, Weak};
use std::time::{Duration, Instant};

use serde_json::{Map, Value, json};
use tokio::sync::{mpsc, watch};
use truckbed_db::{Db, items, libraries, meta, plugins as db, users};
use truckbed_events::{Event, EventBus};

pub mod manifest;
pub mod runtime;
pub mod settings;

pub use manifest::{Capabilities, Manifest, RouteSpec, TaskSpec, UiPage, UiScript, UiSlot, UiSpec};
pub use runtime::{
    CallError, Image, ImageKind, ItemMetadata, Limits, LookupQuery, MediaKind, PluginContext,
    RouteCaller, RouteRequest, RouteResponse, Runtime,
};
use runtime::{Linked, Sandbox};

/// Largest plugin file accepted.
pub const MAX_PLUGIN_BYTES: usize = 64 << 20;
/// A plugin that crashes this many times in a row is turned off.
const MAX_CONSECUTIVE_TRAPS: u32 = 3;
/// Events waiting for one plugin; beyond this they're dropped (with a warning).
const EVENT_QUEUE: usize = 256;
/// How often a rescan reads the files that changed since it last read them, before it reports
/// those as broken.
const SCAN_PASSES: u32 = 3;

/// A plugin's settings as the server stores them (before defaults and checks). It may block
/// (the server's reads its config file): the host calls it through [`read_settings`].
pub type SettingsSource = Arc<dyn Fn(&str) -> Map<String, Value> + Send + Sync>;

/// Asks `source` for plugin `id`'s settings on a blocking thread, so a slow read doesn't
/// hold up the async workers. A panic in `source` is passed on to the caller; the only
/// error is the runtime shutting down mid-read.
pub async fn read_settings(
    source: &SettingsSource,
    id: &str,
) -> Result<Map<String, Value>, String> {
    let source = source.clone();
    let id = id.to_owned();
    match tokio::task::spawn_blocking(move || source(&id)).await {
        Ok(settings) => Ok(settings),
        Err(e) if e.is_panic() => std::panic::resume_unwind(e.into_panic()),
        Err(e) => Err(format!("cannot read its settings: {e}")),
    }
}

#[derive(Debug, thiserror::Error)]
pub enum PluginError {
    #[error("{0}")]
    Invalid(String),
    #[error("no plugin `{0}`")]
    NotFound(String),
    #[error("plugin `{0}` asks for capabilities that weren't approved")]
    NotApproved(String),
    #[error(transparent)]
    Call(#[from] CallError),
    #[error(transparent)]
    Db(#[from] truckbed_db::DbError),
    #[error("cannot write the plugin file: {0}")]
    Io(#[from] std::io::Error),
}

/// Where a plugin stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PluginState {
    /// Off; an admin can enable it (approving its capabilities).
    Disabled,
    /// Running.
    Enabled,
    /// Enabled, but this version asks for capabilities beyond the approved ones.
    NeedsApproval,
    /// Enabled, but its settings are invalid (see `error`).
    Misconfigured,
}

/// One installed plugin, for the dashboard.
#[derive(Debug, Clone)]
pub struct PluginInfo {
    pub manifest: Manifest,
    pub state: PluginState,
    /// What an admin approved last.
    pub granted: Capabilities,
    /// The last failure (a crash, an error from a task or event, invalid settings).
    pub error: Option<String>,
    /// File name in the plugins folder.
    pub file: String,
    pub size: u64,
    pub installed_at: i64,
    pub updated_at: i64,
    /// Last run of each task (ms since the epoch).
    pub task_runs: BTreeMap<String, i64>,
}

/// What the metadata plugins answered ([`PluginHost::lookup`]). Iterating over it gives what
/// was found.
#[derive(Debug, Clone, Default)]
pub struct Lookup {
    /// What each plugin that knows the title found, in id order.
    pub found: Vec<(String, ItemMetadata)>,
    /// Plugins whose lookup failed, which means "try again later": the title should be looked
    /// up again. One that has done nothing but fail for [`Limits::lookup_retry`] isn't among
    /// them, so a plugin that never works doesn't have every title refreshed with each scan.
    pub retry: Vec<String>,
}

impl IntoIterator for Lookup {
    type Item = (String, ItemMetadata);
    type IntoIter = std::vec::IntoIter<Self::Item>;

    fn into_iter(self) -> Self::IntoIter {
        self.found.into_iter()
    }
}

/// Why an HTTP route call got no answer from the plugin.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum RouteError {
    /// No such plugin, or it doesn't provide routes.
    #[error("no plugin `{0}` with routes")]
    NotFound(String),
    /// Installed, but not running (off, waiting for approval, invalid settings). With
    /// [`PluginState::Enabled`]: it was restarted before it answered.
    #[error("the plugin isn't running")]
    Unavailable(PluginState),
    /// Busy with other calls for longer than [`Limits::route_wait`].
    #[error("the plugin is busy")]
    Busy,
    /// It returned an error, or crashed (which counts towards turning it off).
    #[error(transparent)]
    Failed(CallError),
}

/// A plugin file that couldn't be loaded.
#[derive(Debug, Clone, PartialEq)]
pub struct BrokenPlugin {
    pub file: String,
    /// The plugin's id, when the file is a plugin (e.g. a second copy of one).
    pub id: Option<String>,
    pub error: String,
}

pub struct PluginHost {
    inner: Arc<Inner>,
}

/// The host's locks, in the order they are taken. A path that needs two takes the earlier one
/// first; none takes them the other way round.
///
/// 1. `changes` (async): which plugins there are and whether each one is on, in the database
///    and in memory together. Held by everything that changes either (install, remove, the
///    end of a rescan, enable, disable, new settings, turning a plugin off after crashes), so
///    those happen one after another. Held only for short database and file operations: files
///    are read and compiled before it's taken, and no plugin is called under it.
/// 2. [`Loaded::sandbox`] (async): one plugin's instance. Whoever holds it is the plugin's
///    one call at a time, so it's the one lock that is held for as long as a call takes. Who
///    waits for it with `changes` held has ended the plugin's [`Run`] first
///    ([`Loaded::stop`]), so the wait is over in moments. A call lets go of it before it takes
///    `changes` to record a failure. An update holds the new version's while it stops the old
///    one ([`Inner::replace_plugins`]); nothing takes those two the other way round.
/// 3. `plugins`, then [`Loaded::status`], and `broken` (sync): the values themselves. Held for
///    a read or a write, never across an await.
struct Inner {
    runtime: Arc<Runtime>,
    db: Db,
    /// Where a plugin turned off after crashing is announced.
    bus: EventBus,
    dir: PathBuf,
    settings: SettingsSource,
    plugins: RwLock<BTreeMap<String, Arc<Loaded>>>,
    broken: Mutex<Vec<BrokenPlugin>>,
    /// Shared with every [`Loaded`], whose calls record their failures under it.
    changes: Arc<tokio::sync::Mutex<()>>,
}

/// Tells one state of a plugin file from another without reading it.
#[derive(Debug, Clone, PartialEq)]
struct Stamp {
    size: u64,
    modified: Option<std::time::SystemTime>,
    /// When the file's inode last changed: a copy that keeps the size and the modification
    /// time still shows here.
    #[cfg(unix)]
    changed: (i64, i64),
}

impl Stamp {
    fn of(meta: &std::fs::Metadata) -> Self {
        #[cfg(unix)]
        use std::os::unix::fs::MetadataExt;
        Self {
            size: meta.len(),
            modified: meta.modified().ok(),
            #[cfg(unix)]
            changed: (meta.ctime(), meta.ctime_nsec()),
        }
    }
}

/// An event waiting for a plugin: its kind and its payload (JSON).
type Queued = (String, Arc<String>);

/// A plugin file that was read and compiled.
struct Checked {
    /// The file's stamp from before it was read.
    stamp: Stamp,
    plugin: Result<(Manifest, Linked), PluginError>,
}

struct Loaded {
    manifest: Manifest,
    component: Linked,
    /// What its sandboxes may reach: the manifest's capabilities (plus the runtime's extra
    /// hosts in this crate's tests).
    capabilities: Capabilities,
    /// One HTTP client for all its requests and downloads, built for `capabilities`.
    http: reqwest::Client,
    file: PathBuf,
    /// The file's stamp when it was read: the plugin is loaded again only when it differs.
    stamp: Stamp,
    status: Mutex<Status>,
    /// Its instance between calls. Empty before the first call, during one and after a crash.
    sandbox: tokio::sync::Mutex<Option<Instance>>,
    /// Its event queue, when it provides `events`. An update takes the queue over.
    events: Option<mpsc::Sender<Queued>>,
    bus: EventBus,
    /// [`Inner::changes`].
    changes: Arc<tokio::sync::Mutex<()>>,
}

/// One stretch of a plugin running with the same settings and approval. Everything that ends
/// it (turning the plugin off, a restart, an update, removal) stops the call that is under
/// way; the next call gets a new sandbox.
#[derive(Debug)]
struct Run(watch::Sender<bool>);

impl Run {
    fn new() -> Arc<Self> {
        Arc::new(Self(watch::Sender::new(false)))
    }

    /// Waits until the run has ended.
    async fn stopped(&self) {
        // The sender lives as long as `self`, so this can't fail.
        let _ = self.0.subscribe().wait_for(|ended| *ended).await;
    }
}

/// A sandbox, and the run it was started in.
struct Instance {
    run: Arc<Run>,
    sandbox: Sandbox,
}

#[derive(Debug, Clone)]
struct Status {
    run: Arc<Run>,
    enabled: bool,
    granted: Capabilities,
    settings: Result<Value, String>,
    error: Option<String>,
    traps: u32,
    /// Since when its metadata lookups have done nothing but fail.
    lookups_failing_since: Option<Instant>,
}

/// What an admin approved, from the plugin's row.
fn granted(row: &db::PluginRow) -> Capabilities {
    serde_json::from_str(&row.granted).unwrap_or_default()
}

impl Status {
    fn new(row: &db::PluginRow, settings: Result<Value, String>) -> Self {
        Self {
            run: Run::new(),
            enabled: row.enabled,
            granted: granted(row),
            settings,
            error: row.last_error.clone(),
            traps: 0,
            lookups_failing_since: None,
        }
    }

    /// Ends the current run: its call stops, and the next one starts a new sandbox.
    fn end_run(&mut self) {
        let ended = std::mem::replace(&mut self.run, Run::new());
        ended.0.send_replace(true);
    }
}

impl Loaded {
    fn state(&self) -> PluginState {
        let status = self.status.lock().expect("status lock");
        if !status.enabled {
            PluginState::Disabled
        } else if !self.manifest.capabilities.within(&status.granted) {
            PluginState::NeedsApproval
        } else if status.settings.is_err() {
            PluginState::Misconfigured
        } else {
            PluginState::Enabled
        }
    }

    fn running(&self) -> bool {
        self.state() == PluginState::Enabled
    }

    /// The run a call belongs to that starts now; `None` when the plugin isn't running.
    fn current_run(&self) -> Option<Arc<Run>> {
        let run = self.status.lock().expect("status lock").run.clone();
        // A change after this ends `run`.
        self.running().then_some(run)
    }

    /// Frees the sandbox of a run that has ended, unless a call has it (which then does).
    fn free_sandbox(&self) {
        if let Ok(mut sandbox) = self.sandbox.try_lock() {
            let status = self.status.lock().expect("status lock");
            sandbox.take_if(|i| !Arc::ptr_eq(&i.run, &status.run));
        }
    }

    /// Turns it off in memory and stops its call. Returns once that is over, which is at the
    /// call's next await or epoch tick. Callers hold `changes`, so nobody turns it on again
    /// meanwhile and the calls that wait for the sandbox end at once.
    async fn stop(&self) {
        {
            let mut status = self.status.lock().expect("status lock");
            status.enabled = false;
            status.error = None;
            status.end_run();
        }
        *self.sandbox.lock().await = None;
    }

    /// Whether it runs and subscribed to events of this kind.
    fn gets(&self, kind: &str) -> bool {
        self.manifest.capabilities.events.contains(kind) && self.running()
    }

    /// What a new sandbox for this plugin may do: its manifest's capabilities (it only
    /// runs once they're approved) and its current settings.
    fn context(&self, db: &Db) -> Result<Arc<PluginContext>, String> {
        let settings = self.status.lock().expect("status lock").settings.clone()?;
        Ok(Arc::new(PluginContext::new(
            self.manifest.id.clone(),
            db.clone(),
            self.capabilities.clone(),
            settings,
            Some(self.http.clone()),
        )))
    }
}

impl PluginHost {
    /// Starts the host and loads every plugin in `dir`. Events from `bus` go to the plugins
    /// that subscribed; scheduled tasks start running.
    pub async fn start(
        db: Db,
        bus: &EventBus,
        dir: PathBuf,
        limits: Limits,
        settings: SettingsSource,
    ) -> Result<Self, PluginError> {
        let runtime = Runtime::new(limits).map_err(|e| PluginError::Invalid(format!("{e:#}")))?;
        tokio::fs::create_dir_all(&dir).await?;
        let host = Self {
            inner: Arc::new(Inner {
                runtime,
                db,
                bus: bus.clone(),
                dir,
                settings,
                plugins: RwLock::new(BTreeMap::new()),
                broken: Mutex::new(Vec::new()),
                changes: Arc::default(),
            }),
        };
        host.rescan().await?;
        tokio::spawn(dispatch_events(
            Arc::downgrade(&host.inner),
            bus.subscribe(),
        ));
        tokio::spawn(schedule_tasks(Arc::downgrade(&host.inner)));
        Ok(host)
    }

    pub fn dir(&self) -> &Path {
        &self.inner.dir
    }

    /// Loads the plugins folder again (new, changed and removed files). A plugin whose file is
    /// the same keeps running; it restarts only when its settings or what the database says
    /// about it changed.
    pub async fn rescan(&self) -> Result<(), PluginError> {
        self.whole(|host| async move { host.inner.rescan().await })
            .await
    }

    /// Installs (or updates) a plugin from an uploaded file. It starts disabled when new; an
    /// update keeps running if it asks for nothing new. Other plugins aren't touched.
    pub async fn install(&self, bytes: Vec<u8>) -> Result<PluginInfo, PluginError> {
        if bytes.len() > MAX_PLUGIN_BYTES {
            return Err(too_large());
        }
        self.whole(|host| async move {
            let inner = &host.inner;
            let (manifest, component) = inner.inspect(&bytes).await?;
            let (id, version) = (manifest.id.clone(), manifest.version.clone());
            let target = inner.dir.join(format!("{id}.wasm"));
            let tmp = inner.write_temporary(&id, &bytes).await?;
            {
                let _changes = inner.changes.lock().await;
                if let Err(e) = tokio::fs::rename(&tmp, &target).await {
                    let _ = tokio::fs::remove_file(&tmp).await;
                    return Err(e.into());
                }
                let stamp = Stamp::of(&tokio::fs::metadata(&target).await?);
                // The same plugin under other file names (e.g. dropped into the folder).
                let mut old: Vec<PathBuf> = host
                    .loaded(&id)
                    .map(|p| p.file.clone())
                    .into_iter()
                    .collect();
                old.extend(
                    host.broken()
                        .into_iter()
                        .filter(|b| b.id.as_deref() == Some(id.as_str()))
                        .map(|b| inner.dir.join(b.file)),
                );
                for file in old.into_iter().filter(|f| *f != target) {
                    let _ = tokio::fs::remove_file(file).await;
                }
                let plugin = inner.load(&target, stamp, manifest, component).await?;
                let file = file_name(&target);
                (inner.broken.lock().expect("broken lock"))
                    .retain(|b| b.id.as_ref() != Some(&id) && b.file != file);
                let mut plugins = inner.plugins.read().expect("plugins lock").clone();
                // The file may have held another plugin, which is gone with it.
                plugins.retain(|_, p| p.file != target);
                plugins.insert(id.clone(), plugin);
                inner.replace_plugins(plugins).await;
            }
            tracing::info!(plugin = id, version, "plugin installed");
            host.info(&id).await
        })
        .await
    }

    /// Enables a plugin. `approved` must cover everything its manifest asks for: it's what
    /// the admin was shown.
    pub async fn enable(
        &self,
        id: &str,
        approved: Capabilities,
    ) -> Result<PluginInfo, PluginError> {
        let id = id.to_owned();
        self.whole(|host| async move {
            let changes = host.inner.changes.lock().await;
            let plugin = host.require(&id)?;
            if !plugin.manifest.capabilities.within(&approved) {
                return Err(PluginError::NotApproved(id));
            }
            let granted = serde_json::to_string(&approved).expect("capabilities serialize");
            db::set_enabled(&host.inner.db, &id, true, Some(&granted)).await?;
            {
                let mut status = plugin.status.lock().expect("status lock");
                status.enabled = true;
                status.granted = approved;
                status.error = None;
                status.traps = 0;
                status.lookups_failing_since = None;
                // Restart it, so it runs with what was just approved.
                status.end_run();
            }
            plugin.free_sandbox();
            drop(changes);
            tracing::info!(plugin = id, "plugin enabled");
            host.info(&id).await
        })
        .await
    }

    /// Turns a plugin off. A call that is under way is stopped, not waited for.
    pub async fn disable(&self, id: &str) -> Result<PluginInfo, PluginError> {
        let id = id.to_owned();
        self.whole(|host| async move {
            let changes = host.inner.changes.lock().await;
            let plugin = host.require(&id)?;
            db::set_enabled(&host.inner.db, &id, false, None).await?;
            plugin.stop().await;
            drop(changes);
            tracing::info!(plugin = id, "plugin disabled");
            host.info(&id).await
        })
        .await
    }

    /// Removes the plugin's file, its storage and what was approved for it. Other plugins
    /// aren't touched.
    pub async fn remove(&self, id: &str) -> Result<(), PluginError> {
        let id = id.to_owned();
        self.whole(|host| async move {
            let (inner, id) = (&host.inner, id.as_str());
            let changes = inner.changes.lock().await;
            let plugin = host.require(id)?;
            match tokio::fs::remove_file(&plugin.file).await {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(e.into()),
            }
            // Before its storage goes, so it can't write there anymore.
            plugin.stop().await;
            db::delete(&inner.db, id).await?;
            for task in &plugin.manifest.tasks {
                meta::delete(&inner.db, &task_key(id, &task.name)).await?;
            }
            (inner.plugins.write().expect("plugins lock")).remove(id);
            // A second file with the same id takes its place, as a new plugin.
            let second = host.broken().iter().any(|b| b.id.as_deref() == Some(id));
            drop(changes);
            if second {
                inner.rescan().await?;
            }
            tracing::info!(plugin = id, "plugin removed");
            Ok(())
        })
        .await
    }

    /// The plugin's settings changed: they're checked again and it restarts with them. A call
    /// that is under way is stopped, not waited for.
    pub async fn reload_settings(&self, id: &str) {
        let changes = self.inner.changes.lock().await;
        let Some(plugin) = self.loaded(id) else {
            return;
        };
        let resolved = self.inner.resolve_settings(&plugin.manifest).await;
        {
            let mut status = plugin.status.lock().expect("status lock");
            status.settings = resolved;
            status.lookups_failing_since = None;
            status.end_run();
        }
        plugin.free_sandbox();
        drop(changes);
    }

    pub async fn list(&self) -> Vec<PluginInfo> {
        let ids: Vec<String> = self
            .inner
            .plugins
            .read()
            .expect("plugins lock")
            .keys()
            .cloned()
            .collect();
        let mut out = Vec::new();
        for id in ids {
            if let Ok(info) = self.info(&id).await {
                out.push(info);
            }
        }
        out
    }

    /// Files in the plugins folder that couldn't be loaded.
    pub fn broken(&self) -> Vec<BrokenPlugin> {
        self.inner.broken.lock().expect("broken lock").clone()
    }

    pub async fn info(&self, id: &str) -> Result<PluginInfo, PluginError> {
        let plugin = self.require(id)?;
        let row = db::get(&self.inner.db, id)
            .await?
            .ok_or_else(|| PluginError::NotFound(id.to_owned()))?;
        let mut task_runs = BTreeMap::new();
        for task in &plugin.manifest.tasks {
            if let Some(at) = meta::get(&self.inner.db, &task_key(id, &task.name))
                .await?
                .and_then(|v| v.parse().ok())
            {
                task_runs.insert(task.name.clone(), at);
            }
        }
        let status = plugin.status.lock().expect("status lock").clone();
        let state = plugin.state();
        let error = match (&status.settings, state) {
            (Err(e), PluginState::Misconfigured) => Some(e.clone()),
            _ => status.error.clone(),
        };
        Ok(PluginInfo {
            manifest: plugin.manifest.clone(),
            state,
            granted: status.granted,
            error,
            file: file_name(&plugin.file),
            size: plugin.stamp.size,
            installed_at: row.installed_at,
            updated_at: row.updated_at,
            task_runs,
        })
    }

    /// The manifest's settings schema, for a plugin that's loaded.
    pub fn settings_schema(&self, id: &str) -> Option<Option<Value>> {
        self.loaded(id).map(|p| p.manifest.settings.clone())
    }

    /// Ids and settings schemas of every loaded plugin.
    pub fn settings_schemas(&self) -> Vec<(String, Option<Value>)> {
        self.inner
            .plugins
            .read()
            .expect("plugins lock")
            .values()
            .map(|p| (p.manifest.id.clone(), p.manifest.settings.clone()))
            .collect()
    }

    /// Runs one of a plugin's tasks now.
    pub async fn run_task(&self, id: &str, task: &str) -> Result<(), PluginError> {
        let plugin = self.require(id)?;
        if !plugin.manifest.tasks.iter().any(|t| t.name == task) {
            return Err(PluginError::NotFound(format!("{id}/{task}")));
        }
        if !plugin.running() {
            return Err(PluginError::Invalid(format!("plugin `{id}` isn't running")));
        }
        self.inner.run_task(&plugin, task).await.map_err(Into::into)
    }

    /// Asks every running metadata plugin, in id order. A failure is logged and reported in
    /// [`Lookup::retry`]; the other plugins are still asked.
    pub async fn lookup(&self, query: &LookupQuery) -> Lookup {
        let plugins: Vec<Arc<Loaded>> = self
            .inner
            .plugins
            .read()
            .expect("plugins lock")
            .values()
            .filter(|p| p.manifest.provides("metadata") && p.running())
            .cloned()
            .collect();
        let mut lookup = Lookup::default();
        for plugin in plugins {
            let result = call(&self.inner.runtime, &self.inner.db, &plugin, async |s| {
                s.lookup(query).await
            })
            .await;
            let id = plugin.manifest.id.clone();
            let failing_since = {
                let mut status = plugin.status.lock().expect("status lock");
                match &result {
                    Ok(_) => status.lookups_failing_since = None,
                    Err(CallError::Stopped) => {}
                    Err(_) => {
                        status
                            .lookups_failing_since
                            .get_or_insert_with(Instant::now);
                    }
                }
                status.lookups_failing_since
            };
            match result {
                Ok(Some(metadata)) => lookup.found.push((id, metadata)),
                Ok(None) => {}
                Err(e) => {
                    tracing::warn!(
                        plugin = id,
                        title = query.title,
                        "metadata lookup failed: {e}"
                    );
                    let limit = self.inner.runtime.limits().lookup_retry;
                    if failing_since.is_none_or(|since| since.elapsed() < limit) {
                        lookup.retry.push(id);
                    }
                }
            }
        }
        lookup
    }

    /// Whether any running plugin provides metadata.
    pub fn has_metadata_providers(&self) -> bool {
        self.inner
            .plugins
            .read()
            .expect("plugins lock")
            .values()
            .any(|p| p.manifest.provides("metadata") && p.running())
    }

    /// The routes a plugin's manifest lists, and the state it's in.
    pub fn routes(&self, id: &str) -> Option<(Vec<RouteSpec>, PluginState)> {
        let plugin = self.loaded(id)?;
        Some((plugin.manifest.routes.clone(), plugin.state()))
    }

    /// The manifests of the running plugins that add to the app (`provides: ["ui"]`), with
    /// what was approved for each, in id order.
    pub fn running_ui(&self) -> Vec<(Manifest, Capabilities)> {
        self.inner
            .plugins
            .read()
            .expect("plugins lock")
            .values()
            .filter(|p| p.manifest.provides("ui") && p.running())
            .map(|p| {
                let granted = p.status.lock().expect("status lock").granted.clone();
                (p.manifest.clone(), granted)
            })
            .collect()
    }

    /// Calls a plugin's `routes` export. The caller has already checked that the manifest
    /// lists the route and that the caller may use it. The call runs in a task of its own,
    /// so it finishes (and the sandbox stays consistent) even when the client goes away; it
    /// waits at most [`Limits::route_wait`] for the plugin to be free.
    pub async fn handle_http(
        &self,
        id: &str,
        request: RouteRequest,
    ) -> Result<RouteResponse, RouteError> {
        let plugin = self
            .loaded(id)
            .ok_or_else(|| RouteError::NotFound(id.to_owned()))?;
        if !plugin.manifest.provides("routes") {
            return Err(RouteError::NotFound(id.to_owned()));
        }
        let state = plugin.state();
        if state != PluginState::Enabled {
            return Err(RouteError::Unavailable(state));
        }
        let (runtime, db) = (self.inner.runtime.clone(), self.inner.db.clone());
        let answer = tokio::spawn(async move {
            let wait = runtime.limits().route_wait;
            let guard = tokio::time::timeout(wait, plugin.sandbox.lock())
                .await
                .map_err(|_| RouteError::Busy)?;
            // An error the plugin returns is its answer, not a failure of the plugin: it
            // isn't recorded as the plugin's last error, and the sandbox stays.
            let answer = call_locked(&runtime, &db, &plugin, guard, async |s| {
                match s.handle(&request).await {
                    Err(CallError::Plugin(message)) => Ok(Err(message)),
                    other => other.map(Ok),
                }
            })
            .await
            .map_err(RouteError::Failed)?;
            answer.map_err(|message| RouteError::Failed(CallError::Plugin(message)))
        })
        .await
        .map_err(|e| RouteError::Failed(CallError::Trap(e.to_string())))?;
        match answer {
            Err(RouteError::Failed(CallError::Stopped)) => Err(match self.loaded(id) {
                Some(plugin) => RouteError::Unavailable(plugin.state()),
                None => RouteError::NotFound(id.to_owned()),
            }),
            answer => answer,
        }
    }

    /// Downloads a URL a plugin suggested (artwork), within its network capability.
    pub async fn download(&self, id: &str, url: &str, max_bytes: usize) -> Result<Vec<u8>, String> {
        let plugin = self.loaded(id).ok_or_else(|| format!("no plugin `{id}`"))?;
        if !plugin.running() {
            return Err(format!("plugin `{id}` isn't running"));
        }
        plugin
            .context(&self.inner.db)?
            .download(url, max_bytes)
            .await
    }

    /// Makes a change in a task of its own and waits for it. A change has several parts (the
    /// file, the database, what runs), and whoever asks for it can go away between two of them:
    /// a request handler is dropped when its client does. The task still makes all of them.
    async fn whole<T, F>(&self, change: impl FnOnce(Self) -> F) -> Result<T, PluginError>
    where
        T: Send + 'static,
        F: Future<Output = Result<T, PluginError>> + Send + 'static,
    {
        let inner = self.inner.clone();
        match tokio::spawn(change(Self { inner })).await {
            Ok(done) => done,
            Err(e) if e.is_panic() => std::panic::resume_unwind(e.into_panic()),
            Err(e) => Err(PluginError::Invalid(format!("the server is stopping: {e}"))),
        }
    }

    fn loaded(&self, id: &str) -> Option<Arc<Loaded>> {
        self.inner.loaded(id)
    }

    fn require(&self, id: &str) -> Result<Arc<Loaded>, PluginError> {
        self.loaded(id)
            .ok_or_else(|| PluginError::NotFound(id.to_owned()))
    }
}

fn too_large() -> PluginError {
    PluginError::Invalid(format!(
        "the file is larger than {} MiB",
        MAX_PLUGIN_BYTES >> 20
    ))
}

impl Inner {
    fn loaded(&self, id: &str) -> Option<Arc<Loaded>> {
        (self.plugins.read().expect("plugins lock"))
            .get(id)
            .cloned()
    }

    /// Writes an uploaded plugin into the folder, under a name no other upload has and no
    /// rescan looks at.
    async fn write_temporary(&self, id: &str, bytes: &[u8]) -> std::io::Result<PathBuf> {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let name = format!(".{id}.wasm.{}.{n}.tmp", std::process::id());
        let tmp = self.dir.join(name);
        if let Err(e) = tokio::fs::write(&tmp, bytes).await {
            let _ = tokio::fs::remove_file(&tmp).await;
            return Err(e);
        }
        Ok(tmp)
    }

    /// Loads every `.wasm` in the folder. Reading and compiling take a while, so they happen
    /// without `changes`; what an admin switches meanwhile is in the database by the time the
    /// plugins are put in place. A file that changed after it was read is read again; one
    /// whose plugin is loaded already isn't read at all.
    async fn rescan(self: &Arc<Self>) -> Result<(), PluginError> {
        let mut checked: HashMap<PathBuf, Checked> = HashMap::new();
        let mut passes = 0;
        loop {
            let changes = self.changes.lock().await;
            let files = self.files().await?;
            let unread: Vec<(PathBuf, Stamp)> = files
                .iter()
                .filter(|(path, stamp)| {
                    self.unchanged(path, stamp).is_none()
                        && checked.get(path).is_none_or(|c| c.stamp != *stamp)
                })
                .cloned()
                .collect();
            if unread.is_empty() || passes == SCAN_PASSES {
                return self.put_in_place(files, checked).await;
            }
            drop(changes);
            passes += 1;
            for (path, stamp) in unread {
                let plugin = self.check(&path).await;
                checked.insert(path, Checked { stamp, plugin });
            }
        }
    }

    /// The plugin files in the folder, in name order.
    async fn files(&self) -> Result<Vec<(PathBuf, Stamp)>, PluginError> {
        let mut files = Vec::new();
        let mut entries = tokio::fs::read_dir(&self.dir).await?;
        while let Some(entry) = entries.next_entry().await? {
            let path = entry.path();
            if path.extension().is_none_or(|e| e != "wasm") {
                continue;
            }
            match entry.metadata().await {
                Ok(meta) if meta.is_file() => files.push((path, Stamp::of(&meta))),
                Ok(_) => {}
                // Deleted since the folder was listed.
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(e.into()),
            }
        }
        files.sort_by(|(a, _), (b, _)| a.cmp(b));
        Ok(files)
    }

    /// The plugin loaded from `path`, if the file is still the one it was loaded from.
    fn unchanged(&self, path: &Path, stamp: &Stamp) -> Option<Arc<Loaded>> {
        (self.plugins.read().expect("plugins lock"))
            .values()
            .find(|p| p.file == path && p.stamp == *stamp)
            .cloned()
    }

    /// Makes the plugins in `files` the loaded ones, each with what the database says about
    /// it. One whose file didn't change stays as it is, with its state in memory and its
    /// events. Callers hold `changes`.
    async fn put_in_place(
        self: &Arc<Self>,
        files: Vec<(PathBuf, Stamp)>,
        mut checked: HashMap<PathBuf, Checked>,
    ) -> Result<(), PluginError> {
        enum Found {
            Loaded(Arc<Loaded>),
            Read(Box<Manifest>, Linked),
        }
        let mut loaded: BTreeMap<String, Arc<Loaded>> = BTreeMap::new();
        let mut broken = Vec::new();
        for (path, stamp) in files {
            let file = file_name(&path);
            let found = match (self.unchanged(&path, &stamp), checked.remove(&path)) {
                (Some(plugin), _) => Ok(Found::Loaded(plugin)),
                (None, Some(c)) if c.stamp == stamp => c
                    .plugin
                    .map(|(manifest, component)| Found::Read(manifest.into(), component)),
                _ => Err(PluginError::Invalid(
                    "the file kept changing while it was read".into(),
                )),
            };
            let id = match &found {
                Ok(Found::Loaded(plugin)) => Some(&plugin.manifest.id),
                Ok(Found::Read(manifest, _)) => Some(&manifest.id),
                Err(_) => None,
            };
            if let Some(id) = id
                && let Some(first) = loaded.get(id)
            {
                broken.push(BrokenPlugin {
                    file,
                    id: Some(id.clone()),
                    error: format!(
                        "another file ({}) already has the plugin id `{id}`",
                        file_name(&first.file)
                    ),
                });
                continue;
            }
            let plugin = match found {
                Ok(Found::Loaded(plugin)) => {
                    self.refresh(&plugin).await?;
                    Ok(plugin)
                }
                Ok(Found::Read(manifest, component)) => {
                    self.load(&path, stamp, *manifest, component).await
                }
                Err(e) => Err(e),
            };
            match plugin {
                Ok(plugin) => {
                    loaded.insert(plugin.manifest.id.clone(), plugin);
                }
                Err(e) => {
                    tracing::warn!(file, "plugin not loaded: {e}");
                    broken.push(BrokenPlugin {
                        file,
                        id: None,
                        error: e.to_string(),
                    });
                }
            }
        }
        *self.broken.lock().expect("broken lock") = broken;
        self.replace_plugins(loaded).await;
        Ok(())
    }

    /// Makes `plugins` the loaded ones and stops those that aren't among them. A plugin's new
    /// version takes no call before the old one's last call is over. Callers hold `changes`.
    async fn replace_plugins(&self, plugins: BTreeMap<String, Arc<Loaded>>) {
        let gone: Vec<Arc<Loaded>> = (self.plugins.read().expect("plugins lock"))
            .values()
            .filter(|old| {
                plugins
                    .get(&old.manifest.id)
                    .is_none_or(|new| !Arc::ptr_eq(old, new))
            })
            .cloned()
            .collect();
        let successors: Vec<Arc<Loaded>> = gone
            .iter()
            .filter_map(|old| plugins.get(&old.manifest.id).cloned())
            .collect();
        let mut held = Vec::new();
        for new in &successors {
            held.push(new.sandbox.lock().await);
        }
        *self.plugins.write().expect("plugins lock") = plugins;
        for old in gone {
            old.stop().await;
        }
    }

    /// Brings a loaded plugin up to what the database and its settings say, and restarts it
    /// if that changed anything. Callers hold `changes`.
    async fn refresh(&self, plugin: &Loaded) -> Result<(), PluginError> {
        let row = self.row(&plugin.manifest).await?;
        let settings = self.resolve_settings(&plugin.manifest).await;
        let granted = granted(&row);
        let mut status = plugin.status.lock().expect("status lock");
        if (status.enabled, &status.granted, &status.settings) == (row.enabled, &granted, &settings)
        {
            return Ok(());
        }
        status.end_run();
        *status = Status::new(&row, settings);
        drop(status);
        plugin.free_sandbox();
        Ok(())
    }

    async fn row(&self, manifest: &Manifest) -> Result<db::PluginRow, PluginError> {
        let json = serde_json::to_string(manifest).expect("manifest serializes");
        Ok(db::upsert(&self.db, &manifest.id, &manifest.version, &json).await?)
    }

    /// Reads a plugin file and compiles it.
    async fn check(&self, path: &Path) -> Result<(Manifest, Linked), PluginError> {
        let bytes = tokio::fs::read(path).await?;
        if bytes.len() > MAX_PLUGIN_BYTES {
            return Err(too_large());
        }
        self.inspect(&bytes).await
    }

    /// Compiles a file and reads its manifest in a sandbox that may do nothing.
    async fn inspect(&self, bytes: &[u8]) -> Result<(Manifest, Linked), PluginError> {
        let runtime = self.runtime.clone();
        let owned = bytes.to_vec();
        let component = tokio::task::spawn_blocking(move || runtime.compile(&owned))
            .await
            .map_err(|e| PluginError::Invalid(e.to_string()))?
            .map_err(PluginError::Invalid)?;
        let ctx = Arc::new(PluginContext::new(
            "(new plugin)".into(),
            self.db.clone(),
            Capabilities::default(),
            json!({}),
            None,
        ));
        let mut sandbox = self.runtime.instantiate(&component, ctx).await?;
        let json = sandbox.manifest().await?;
        let manifest = Manifest::parse(&json).map_err(PluginError::Invalid)?;
        Ok((manifest, component))
    }

    /// The plugin from the file at `path`, switched on or off as the database says. It takes
    /// over the event queue of the version that is loaded. Callers hold `changes`.
    async fn load(
        self: &Arc<Self>,
        path: &Path,
        stamp: Stamp,
        manifest: Manifest,
        component: Linked,
    ) -> Result<Arc<Loaded>, PluginError> {
        let row = self.row(&manifest).await?;
        let settings = self.resolve_settings(&manifest).await;
        let capabilities = manifest.capabilities.clone();
        #[cfg(feature = "test-hosts")]
        let capabilities = Capabilities {
            network: (capabilities.network.iter())
                .chain(&self.runtime.limits().extra_hosts)
                .cloned()
                .collect(),
            ..capabilities
        };
        let http = runtime::http_client(capabilities.clone())
            .map_err(|e| PluginError::Invalid(format!("cannot set up its HTTP client: {e}")))?;
        let events = manifest.provides("events").then(|| {
            self.loaded(&manifest.id)
                .and_then(|old| old.events.clone())
                .unwrap_or_else(|| {
                    let (tx, rx) = mpsc::channel(EVENT_QUEUE);
                    let host = Arc::downgrade(self);
                    tokio::spawn(event_worker(host, manifest.id.clone(), rx));
                    tx
                })
        });
        let loaded = Arc::new(Loaded {
            manifest,
            component,
            capabilities,
            http,
            file: path.to_owned(),
            stamp,
            status: Mutex::new(Status::new(&row, settings)),
            sandbox: tokio::sync::Mutex::new(None),
            events,
            bus: self.bus.clone(),
            changes: self.changes.clone(),
        });
        tracing::info!(
            plugin = loaded.manifest.id,
            version = loaded.manifest.version,
            state = ?loaded.state(),
            "plugin loaded"
        );
        Ok(loaded)
    }

    async fn resolve_settings(&self, manifest: &Manifest) -> Result<Value, String> {
        let raw = read_settings(&self.settings, &manifest.id).await?;
        settings::resolve(manifest.settings.as_ref(), &raw)
            .map_err(|e| format!("invalid settings: {e}"))
    }

    async fn run_task(&self, plugin: &Loaded, task: &str) -> Result<(), CallError> {
        let id = plugin.manifest.id.as_str();
        let started = truckbed_db::now_ms();
        let _ = meta::set(&self.db, &task_key(id, task), &started.to_string()).await;
        tracing::info!(plugin = id, task, "plugin task started");
        let result = call(&self.runtime, &self.db, plugin, async |s| {
            s.run_task(task).await
        })
        .await;
        match &result {
            Ok(()) => tracing::info!(plugin = id, task, "plugin task finished"),
            Err(e) => tracing::warn!(plugin = id, task, "plugin task failed: {e}"),
        }
        result
    }
}

/// Runs `f` in the plugin's sandbox, starting one if needed. A trap throws the sandbox away
/// and counts towards turning the plugin off; any failure is remembered for the dashboard.
/// The call ends with [`CallError::Stopped`] as soon as the plugin is turned off, restarted,
/// updated or removed.
async fn call<R>(
    runtime: &Arc<Runtime>,
    db: &Db,
    plugin: &Loaded,
    f: impl AsyncFnOnce(&mut Sandbox) -> Result<R, CallError>,
) -> Result<R, CallError> {
    let guard = plugin.sandbox.lock().await;
    call_locked(runtime, db, plugin, guard, f).await
}

/// [`call`], for a caller that already holds the sandbox.
async fn call_locked<R>(
    runtime: &Arc<Runtime>,
    db: &Db,
    plugin: &Loaded,
    mut guard: tokio::sync::MutexGuard<'_, Option<Instance>>,
    f: impl AsyncFnOnce(&mut Sandbox) -> Result<R, CallError>,
) -> Result<R, CallError> {
    // It may have been turned off while this call waited.
    let Some(run) = plugin.current_run() else {
        return Err(CallError::Stopped);
    };
    // The instance is out of its place during the call, and only put back once that is over:
    // a call that is stopped, or whose caller goes away, leaves an instance that can't be
    // entered again.
    let instance = guard.take().filter(|i| Arc::ptr_eq(&i.run, &run));
    let work = async {
        let mut sandbox = match instance {
            Some(instance) => instance.sandbox,
            None => {
                let ctx = plugin.context(db).map_err(CallError::Plugin)?;
                runtime.instantiate(&plugin.component, ctx).await?
            }
        };
        let result = f(&mut sandbox).await;
        Ok((sandbox, result))
    };
    let done = tokio::select! {
        biased;
        () = run.stopped() => Err(CallError::Stopped),
        done = work => done,
    };
    let result = match done {
        Ok((_, Err(e @ CallError::Trap(_)))) | Err(e) => Err(e),
        Ok((sandbox, result)) => {
            let run = run.clone();
            *guard = Some(Instance { run, sandbox });
            result
        }
    };
    drop(guard);
    match &result {
        Ok(_) => {
            let mut status = plugin.status.lock().expect("status lock");
            if Arc::ptr_eq(&status.run, &run) {
                status.traps = 0;
            }
        }
        // Not the plugin's failure: whoever stopped it knows.
        Err(CallError::Stopped) => {}
        Err(e) => {
            if matches!(e, CallError::Trap(_)) {
                tracing::warn!(plugin = plugin.manifest.id, "plugin crashed: {e}");
            }
            record_failure(db, plugin, &run, e).await;
        }
    }
    result
}

/// Records why a call in `run` failed, and turns the plugin off after too many crashes.
/// Callers have let go of the plugin's sandbox (see [`Inner`] for the order of the locks).
async fn record_failure(db: &Db, plugin: &Loaded, run: &Arc<Run>, error: &CallError) {
    let id = plugin.manifest.id.as_str();
    let _changes = plugin.changes.lock().await;
    let (message, stop) = {
        let mut status = plugin.status.lock().expect("status lock");
        if !Arc::ptr_eq(&status.run, run) {
            // Turned off, restarted or replaced since: the failure is about what was.
            return;
        }
        if matches!(error, CallError::Trap(_)) {
            status.traps += 1;
        }
        let stop = status.traps >= MAX_CONSECUTIVE_TRAPS;
        let message = if stop {
            status.enabled = false;
            // Another call may have started since the crash.
            status.end_run();
            format!(
                "Turned off after crashing {MAX_CONSECUTIVE_TRAPS} times in a row. Last time: {error}"
            )
        } else {
            error.to_string()
        };
        status.error = Some(message.clone());
        (message, stop)
    };
    if stop {
        tracing::error!(plugin = id, "{message}");
        let _ = db::set_enabled(db, id, false, None).await;
    }
    let _ = db::set_error(db, id, Some(&message)).await;
    if stop {
        plugin.bus.publish(Event::PluginStopped {
            plugin_id: id.to_owned(),
            error: error.to_string(),
        });
    }
}

/// Delivers one plugin's events, one at a time, in order, to the version that is loaded when
/// an event's turn comes. Ends when the plugin is removed.
async fn event_worker(host: Weak<Inner>, id: String, mut rx: mpsc::Receiver<Queued>) {
    while let Some((kind, payload)) = rx.recv().await {
        loop {
            let Some((runtime, db, plugin)) =
                (host.upgrade()).map(|h| (h.runtime.clone(), h.db.clone(), h.loaded(&id)))
            else {
                return;
            };
            let Some(plugin) = plugin.filter(|p| p.gets(&kind)) else {
                tracing::warn!(
                    plugin = id,
                    event = kind,
                    "the plugin isn't running; event dropped"
                );
                break;
            };
            let mut delivered = false;
            let result = call(&runtime, &db, &plugin, async |s| {
                delivered = true;
                s.on_event(&kind, &payload).await
            })
            .await;
            match result {
                Ok(()) => {}
                // Restarted or updated before the event reached it: the next run gets it. One
                // that was in the middle of it may have acted on it already.
                Err(CallError::Stopped) if !delivered => continue,
                Err(e) => tracing::warn!(plugin = id, event = kind, "plugin event failed: {e}"),
            }
            break;
        }
    }
}

/// Fans bus events out to the plugins that subscribed (and were allowed to).
async fn dispatch_events(host: Weak<Inner>, mut rx: truckbed_events::Receiver) {
    loop {
        let event = match rx.recv().await {
            Ok(event) => event,
            Err(tokio::sync::broadcast::error::RecvError::Lagged(n)) => {
                tracing::warn!("plugins missed {n} events (the server was busy)");
                continue;
            }
            Err(tokio::sync::broadcast::error::RecvError::Closed) => return,
        };
        let Some(host) = host.upgrade() else {
            return;
        };
        let kind = event_kind(&event);
        let targets: Vec<Arc<Loaded>> = host
            .plugins
            .read()
            .expect("plugins lock")
            .values()
            .filter(|p| p.gets(&kind))
            .cloned()
            .collect();
        if targets.is_empty() {
            continue;
        }
        let payload = Arc::new(event_payload(&host.db, &event).await.to_string());
        for plugin in targets {
            let Some(events) = &plugin.events else {
                continue;
            };
            if events.try_send((kind.clone(), payload.clone())).is_err() {
                tracing::warn!(
                    plugin = plugin.manifest.id,
                    event = kind,
                    "plugin is behind; event dropped"
                );
            }
        }
    }
}

/// Starts tasks whose interval has passed. Last runs survive restarts (in `meta`).
async fn schedule_tasks(host: Weak<Inner>) {
    let mut tick = tokio::time::interval(Duration::from_secs(30));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut running: HashMap<(String, String), tokio::task::JoinHandle<()>> = HashMap::new();
    loop {
        tick.tick().await;
        let Some(host) = host.upgrade() else {
            return;
        };
        running.retain(|_, handle| !handle.is_finished());
        let plugins: Vec<Arc<Loaded>> = host
            .plugins
            .read()
            .expect("plugins lock")
            .values()
            .filter(|p| p.running())
            .cloned()
            .collect();
        let now = truckbed_db::now_ms();
        for plugin in plugins {
            for task in &plugin.manifest.tasks {
                let Some(minutes) = task.interval_minutes else {
                    continue;
                };
                let key = (plugin.manifest.id.clone(), task.name.clone());
                if running.contains_key(&key) {
                    continue;
                }
                let meta_key = task_key(&key.0, &key.1);
                let last = match meta::get(&host.db, &meta_key).await {
                    Ok(Some(v)) => v.parse::<i64>().unwrap_or(0),
                    Ok(None) => {
                        // First seen: the first run is one interval from now.
                        let _ = meta::set(&host.db, &meta_key, &now.to_string()).await;
                        continue;
                    }
                    Err(_) => continue,
                };
                if now - last < i64::from(minutes) * 60_000 {
                    continue;
                }
                let (host, plugin, name) = (host.clone(), plugin.clone(), task.name.clone());
                running.insert(
                    key,
                    tokio::spawn(async move {
                        let _ = host.run_task(&plugin, &name).await;
                    }),
                );
            }
        }
    }
}

fn task_key(plugin: &str, task: &str) -> String {
    format!("plugin_task:{plugin}:{task}")
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// The event's name (`Event`'s serde tag).
pub fn event_kind(event: &Event) -> String {
    serde_json::to_value(event)
        .ok()
        .and_then(|v| v.get("type").and_then(Value::as_str).map(str::to_owned))
        .unwrap_or_default()
}

/// The event as plugins see it: its own fields, plus the item, user and library it's about.
pub async fn event_payload(db: &Db, event: &Event) -> Value {
    let mut payload = match serde_json::to_value(event) {
        Ok(Value::Object(map)) => map,
        _ => Map::new(),
    };
    payload.remove("type");
    if let Some(id) = payload.get("itemId").and_then(Value::as_i64)
        && let Ok(Some(item)) = items::get(db, id).await
    {
        let ids: Map<String, Value> = items::external_ids(db, id)
            .await
            .unwrap_or_default()
            .into_iter()
            .map(|(k, v)| (k, Value::String(v)))
            .collect();
        payload.insert(
            "item".into(),
            json!({
                "id": item.id,
                "kind": item.kind,
                "title": item.title,
                "year": item.year,
                "libraryId": item.library_id,
                "parentId": item.parent_id,
                "indexNumber": item.index_number,
                "ids": ids,
            }),
        );
    }
    if let Some(id) = payload.get("userId").and_then(Value::as_i64)
        && let Ok(Some(user)) = users::get(db, id).await
    {
        payload.insert(
            "user".into(),
            json!({ "id": user.id, "username": user.username, "displayName": user.display_name }),
        );
    }
    if let Some(id) = payload.get("libraryId").and_then(Value::as_i64)
        && let Ok(Some(library)) = libraries::get(db, id).await
    {
        payload.insert(
            "library".into(),
            json!({ "id": library.id, "name": library.name, "kind": library.kind }),
        );
    }
    Value::Object(payload)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The `type` of every `Event` variant, in declaration order, read from the schema
    /// derived from the enum itself, so a new variant shows up here without being listed.
    fn every_event_type() -> Vec<String> {
        let schema = serde_json::to_value(<Event as utoipa::PartialSchema>::schema())
            .expect("the event schema serializes");
        let variants = schema["oneOf"]
            .as_array()
            .expect("the event schema is a oneOf over the variants");
        variants
            .iter()
            .map(|variant| {
                let tag = &variant["properties"]["type"]["enum"];
                match tag.as_array().map(Vec::as_slice) {
                    Some([Value::String(kind)]) => kind.clone(),
                    _ => panic!("event variant without a single type tag: {variant}"),
                }
            })
            .collect()
    }

    #[test]
    fn every_event_kind_is_subscribable() {
        // The one event plugins never get: it only goes out on the live feeds.
        let not_for_plugins = "server_stopping";
        let mut kinds = every_event_type();
        let before = kinds.len();
        kinds.retain(|kind| kind != not_for_plugins);
        assert_eq!(kinds.len(), before - 1, "no `{not_for_plugins}` event");
        assert_eq!(
            kinds,
            manifest::EVENT_KINDS,
            "manifest::EVENT_KINDS lists every event plugins get, in declaration order"
        );
    }

    #[test]
    fn event_kind_is_the_type_tag() {
        assert_eq!(event_kind(&Event::AppearanceChanged), "appearance_changed");
        let stopped = Event::PluginStopped {
            plugin_id: "p".into(),
            error: String::new(),
        };
        assert_eq!(event_kind(&stopped), "plugin_stopped");
    }

    /// A source that blocks until a task on the same runtime has run: called on the
    /// runtime's only thread it would wait out its timeout instead.
    #[tokio::test]
    async fn settings_are_read_off_the_async_thread() {
        let (tx, rx) = std::sync::mpsc::channel::<()>();
        let rx = Mutex::new(rx);
        let source: SettingsSource = Arc::new(move |id| {
            let ran = rx
                .lock()
                .expect("receiver lock")
                .recv_timeout(Duration::from_secs(10))
                .is_ok();
            let mut settings = Map::new();
            settings.insert("id".into(), id.into());
            settings.insert("other_tasks_ran".into(), ran.into());
            settings
        });
        tokio::spawn(async move { tx.send(()) });
        let settings = read_settings(&source, "probe").await.expect("read");
        assert_eq!(settings["id"], "probe");
        assert_eq!(
            settings["other_tasks_ran"], true,
            "the runtime kept running other tasks while the source read"
        );
    }

    #[tokio::test]
    #[should_panic(expected = "the source failed")]
    async fn a_panic_in_the_settings_source_reaches_the_caller() {
        let source: SettingsSource = Arc::new(|_| panic!("the source failed"));
        let _ = read_settings(&source, "probe").await;
    }
}
