//! The sandbox: wasmtime with the component model, WASI 0.2 without files, sockets or
//! environment, and the `host` interface from `plugin-api/wit`.
//!
//! A plugin has every export of the interface's one world, whatever its manifest says it
//! provides; a component that lacks one isn't a plugin. Wasmtime matches imports and exports
//! by semver-compatible version, so a plugin built for another 1.x links when each side has
//! what the other asks for.
//!
//! Every plugin instance gets its own store with a memory cap, and every call into it a
//! time budget, so a plugin that loops, waits or allocates forever traps instead of taking
//! the server down. Epoch interruption ends wasm that runs past the budget; a plugin that
//! waits in the host (a timer, a request) is ended by a timer around the call ([`until`]). Running wasm yields to the async runtime at every
//! epoch tick, so a plugin that computes for a long time doesn't hold one of the server's
//! threads (and the tasks queued on it) for the whole budget. A trapped instance is thrown
//! away; the next call starts a fresh one.

use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

use serde_json::Value;
use truckbed_db::{Db, plugins as db};
use wasmtime::component::{Component, HasSelf, Linker, ResourceTable};
use wasmtime::{Config, Engine, ResourceLimiter, Store, UpdateDeadline};
use wasmtime_wasi::cli::{IsTerminal, StdoutStream};
use wasmtime_wasi::{WasiCtx, WasiCtxBuilder, WasiCtxView, WasiView};

use crate::manifest::Capabilities;

mod bindings {
    wasmtime::component::bindgen!({
        world: "truckbed-plugin",
        path: "../../plugin-api/wit",
        imports: { default: async },
        exports: { default: async },
    });
}

pub use bindings::exports::truckbed::plugin::metadata::{
    Image, ImageKind, ItemMetadata, LookupQuery, MediaKind,
};
pub use bindings::exports::truckbed::plugin::routes::{
    Caller as RouteCaller, Request as RouteRequest, Response as RouteResponse,
};
use bindings::truckbed::plugin::host::{self, HttpRequest, HttpResponse, LogLevel};

/// A compiled plugin, linked to the host's functions and known to have the world's exports.
pub(crate) type Linked = bindings::TruckbedPluginPre<State>;

/// How often the epoch advances: running wasm yields (and checks its call's budget) this
/// often.
const TICK: Duration = Duration::from_millis(10);
/// Storage limits (also in the WIT docs).
pub const MAX_KEY_BYTES: usize = 256;
pub const MAX_VALUE_BYTES: usize = 1 << 20;
pub const MAX_KEYS: i64 = 10_000;
/// HTTP limits. A plugin's request gets this long, but always ends [`ANSWER_TIME`] before the
/// call that makes it.
const HTTP_TIMEOUT: Duration = Duration::from_secs(30);
/// What a call keeps of its budget after its last request (at most an eighth of it), so a
/// plugin whose upstream is slow gets that request's error and can still answer, instead of
/// running out of time, which counts as a crash.
const ANSWER_TIME: Duration = Duration::from_secs(5);
const MAX_RESPONSE_BYTES: usize = 16 << 20;
const MAX_REDIRECTS: usize = 5;

#[derive(Debug, Clone)]
pub struct Limits {
    /// What one plugin instance may allocate: all of its linear memories and tables
    /// together.
    pub memory_bytes: usize,
    /// Time budget per call, on the clock (waiting counts): reading the manifest, an event, a
    /// metadata lookup, a task.
    pub manifest: Duration,
    pub event: Duration,
    pub lookup: Duration,
    pub task: Duration,
    /// An HTTP route call.
    pub route: Duration,
    /// How long an HTTP route call waits for a plugin that is busy with another call
    /// before the caller is told it's busy.
    pub route_wait: Duration,
    /// How long a plugin whose metadata lookups do nothing but fail has titles kept for
    /// another try (`Lookup::retry`).
    pub lookup_retry: Duration,
    /// Hosts every plugin may reach besides its own, for tests against a local mock server.
    /// Only the `test-hosts` feature has it, which only this crate's own tests turn on, so
    /// a server can't give plugins hosts an admin didn't approve.
    #[cfg(feature = "test-hosts")]
    pub extra_hosts: Vec<String>,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            memory_bytes: 128 << 20,
            manifest: Duration::from_secs(5),
            event: Duration::from_secs(60),
            lookup: Duration::from_secs(60),
            task: Duration::from_secs(10 * 60),
            // Like the others above `HTTP_TIMEOUT` and `ANSWER_TIME` together, so one request
            // gets all of its time.
            route: Duration::from_secs(45),
            route_wait: Duration::from_secs(10),
            lookup_retry: Duration::from_secs(24 * 3600),
            #[cfg(feature = "test-hosts")]
            extra_hosts: Vec::new(),
        }
    }
}

/// Why a call failed.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum CallError {
    /// The plugin returned an error. The instance is fine.
    #[error("{0}")]
    Plugin(String),
    /// The instance trapped (panic, out of time or memory, bad host call) or couldn't start.
    /// It has been thrown away.
    #[error("the plugin crashed: {0}")]
    Trap(String),
    /// The plugin was turned off, restarted (new settings), updated or removed before the call
    /// was over. Not a failure of the plugin.
    #[error("the plugin was turned off or restarted before it finished")]
    Stopped,
}

/// The compiler and the host functions, shared by every plugin.
pub struct Runtime {
    engine: Engine,
    linker: Linker<State>,
    limits: Limits,
}

impl Runtime {
    pub fn new(limits: Limits) -> wasmtime::Result<Arc<Self>> {
        let mut config = Config::new();
        config.epoch_interruption(true);
        config.max_wasm_stack(1 << 20);
        let engine = Engine::new(&config)?;
        let mut linker = Linker::new(&engine);
        wasmtime_wasi::p2::add_to_linker_async(&mut linker)?;
        bindings::TruckbedPlugin::add_to_linker::<State, HasSelf<State>>(&mut linker, |s| s)?;

        // Advances the epoch until the engine is dropped.
        let weak = engine.weak();
        std::thread::Builder::new()
            .name("plugin-epoch".into())
            .spawn(move || {
                while let Some(engine) = weak.upgrade() {
                    engine.increment_epoch();
                    drop(engine);
                    std::thread::sleep(TICK);
                }
            })?;
        Ok(Arc::new(Self {
            engine,
            linker,
            limits,
        }))
    }

    pub fn limits(&self) -> &Limits {
        &self.limits
    }

    /// Compiles and links a plugin file (CPU-heavy: call it off the async threads). Fails for
    /// anything but a component with the world's exports that asks for nothing the host lacks.
    pub(crate) fn compile(&self, bytes: &[u8]) -> Result<Linked, String> {
        Component::from_binary(&self.engine, bytes)
            .and_then(|component| self.linker.instantiate_pre(&component))
            .and_then(Linked::new)
            .map_err(|e| format!("not a plugin: {e:#}"))
    }

    /// Starts an instance. `ctx` decides what it may do.
    pub(crate) async fn instantiate(
        self: &Arc<Self>,
        plugin: &Linked,
        ctx: Arc<PluginContext>,
    ) -> Result<Sandbox, CallError> {
        let deadline = Instant::now() + self.limits.manifest;
        let mut store = self.store(ctx, deadline);
        let exports = match until(deadline, plugin.instantiate_async(&mut store)).await {
            Ok(exports) => exports,
            Err(e) => return Err(trap(e, &store.data().limits)),
        };
        Ok(Sandbox {
            store,
            exports,
            runtime: self.clone(),
        })
    }

    /// An empty sandbox, whose first call (starting an instance in it) ends at `deadline`.
    fn store(&self, ctx: Arc<PluginContext>, deadline: Instant) -> Store<State> {
        let wasi = WasiCtxBuilder::new()
            .stdout(LogStream {
                plugin: ctx.id.clone(),
                stream: "stdout",
            })
            .stderr(LogStream {
                plugin: ctx.id.clone(),
                stream: "stderr",
            })
            .allow_tcp(false)
            .allow_udp(false)
            .allow_ip_name_lookup(false)
            .build();
        let state = State {
            wasi,
            table: ResourceTable::new(),
            limits: InstanceLimiter::new(self.limits.memory_bytes),
            ctx,
            deadline,
            // Nothing is asked while it starts.
            requests_until: deadline,
        };
        let mut store = Store::new(&self.engine, state);
        store.limiter(|s| &mut s.limits);
        // At every tick: out of time traps, anything else lets the runtime's other tasks run.
        store.epoch_deadline_callback(|store| {
            Ok(if Instant::now() >= store.data().deadline {
                UpdateDeadline::Interrupt
            } else {
                UpdateDeadline::YieldCustom(1, Box::pin(tokio::task::yield_now()))
            })
        });
        store.set_epoch_deadline(1);
        store
    }
}

/// What one plugin instance may do, and where its host calls go.
pub struct PluginContext {
    pub id: String,
    pub db: Db,
    /// What it may do: its manifest's capabilities, once an admin approved them. Nothing
    /// while the manifest is being read.
    pub capabilities: Capabilities,
    /// Its settings, defaults filled in (JSON object).
    pub settings: Value,
    /// Its HTTP client (from [`http_client`] for `capabilities`), shared by every context of
    /// the plugin so connections are reused. `None`: it may not use the network.
    http: Option<reqwest::Client>,
}

/// The HTTP client for a plugin that may reach the hosts in `allowed`: redirects stay
/// within them, and every request has a time limit. Build one per plugin and reuse it.
pub fn http_client(allowed: Capabilities) -> reqwest::Result<reqwest::Client> {
    reqwest::Client::builder()
        .user_agent(concat!(
            "TruckBed/",
            env!("CARGO_PKG_VERSION"),
            " (https://github.com/ForeverFreed/truckbed; plugin)"
        ))
        .timeout(HTTP_TIMEOUT)
        .redirect(reqwest::redirect::Policy::custom(move |attempt| {
            // Redirects stay within the approved hosts, too.
            if attempt.previous().len() >= MAX_REDIRECTS {
                return attempt.error("too many redirects");
            }
            match check_host(&allowed, attempt.url()) {
                Ok(()) => attempt.follow(),
                Err(refusal) => attempt.error(refusal),
            }
        }))
        .build()
}

/// The host a URL names, as a manifest lists it: an IPv6 address without its brackets.
fn host_of(url: &reqwest::Url) -> &str {
    let host = url.host_str().unwrap_or_default();
    host.trim_start_matches('[').trim_end_matches(']')
}

/// Refuses a URL whose host isn't among the `allowed` ones. The refusal names the host only.
fn check_host(allowed: &Capabilities, url: &reqwest::Url) -> Result<(), String> {
    let host = host_of(url);
    if allowed.allows_host(host) {
        Ok(())
    } else {
        Err(format!(
            "`{host}` isn't among the hosts this plugin was allowed to reach"
        ))
    }
}

/// Why a request got no whole answer: the host it went to and the causes. The rest of the URL
/// stays out, since its path, query and credentials can hold a key and what a plugin is told
/// comes back in its own errors, which the log, the dashboard and its routes' callers get.
fn request_error(e: reqwest::Error) -> String {
    if e.is_timeout() {
        return "the request timed out".into();
    }
    let host = e.url().map(|url| format!(" ({})", host_of(url)));
    let e = e.without_url();
    let causes = std::iter::successors(Some(&e as &dyn std::error::Error), |e| e.source());
    let causes: Vec<String> = causes.map(ToString::to_string).collect();
    format!(
        "request failed{}: {}",
        host.unwrap_or_default(),
        causes.join(": ")
    )
}

impl PluginContext {
    /// `http` is the plugin's client from [`http_client`] for the same `capabilities`.
    pub fn new(
        id: String,
        db: Db,
        capabilities: Capabilities,
        settings: Value,
        http: Option<reqwest::Client>,
    ) -> Self {
        Self {
            id,
            db,
            capabilities,
            settings,
            http,
        }
    }

    fn http(&self) -> Result<&reqwest::Client, String> {
        self.http
            .as_ref()
            .ok_or_else(|| "this plugin may not use the network".to_owned())
    }

    /// Checks a URL against the plugin's `network` capability. A refusal doesn't repeat the URL
    /// (see [`request_error`]), nor its scheme: in `user:password@host` that is the user name.
    pub fn check_url(&self, url: &str) -> Result<reqwest::Url, String> {
        let url = reqwest::Url::parse(url).map_err(|e| format!("bad URL: {e}"))?;
        if !matches!(url.scheme(), "http" | "https") {
            return Err("only http and https URLs are allowed".into());
        }
        check_host(&self.capabilities, &url)?;
        Ok(url)
    }

    /// Downloads `url` within the plugin's network capability (for artwork it suggests).
    pub async fn download(&self, url: &str, max_bytes: usize) -> Result<Vec<u8>, String> {
        let url = self.check_url(url)?;
        let response = self.http()?.get(url).send().await.map_err(request_error)?;
        if !response.status().is_success() {
            return Err(format!("HTTP {}", response.status().as_u16()));
        }
        read_body(response, max_bytes).await
    }

    async fn fetch(&self, request: HttpRequest, timeout: Duration) -> Result<HttpResponse, String> {
        let url = self.check_url(&request.url)?;
        let method = match request.method.to_ascii_uppercase().as_str() {
            m @ ("GET" | "POST" | "PUT" | "PATCH" | "DELETE" | "HEAD") => {
                reqwest::Method::from_bytes(m.as_bytes()).expect("valid method")
            }
            other => return Err(format!("method `{other}` isn't allowed")),
        };
        let mut builder = self.http()?.request(method, url).timeout(timeout);
        for (name, value) in &request.headers {
            builder = builder.header(name, value);
        }
        if let Some(body) = request.body {
            builder = builder.body(body);
        }
        let response = builder.send().await.map_err(request_error)?;
        let status = response.status().as_u16();
        let headers = response
            .headers()
            .iter()
            .filter_map(|(k, v)| Some((k.as_str().to_owned(), v.to_str().ok()?.to_owned())))
            .collect();
        let body = read_body(response, MAX_RESPONSE_BYTES).await?;
        Ok(HttpResponse {
            status,
            headers,
            body,
        })
    }
}

async fn read_body(mut response: reqwest::Response, max: usize) -> Result<Vec<u8>, String> {
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(request_error)? {
        if body.len() + chunk.len() > max {
            return Err(format!("the response is larger than {} MiB", max >> 20));
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

pub(crate) struct State {
    wasi: WasiCtx,
    table: ResourceTable,
    limits: InstanceLimiter,
    ctx: Arc<PluginContext>,
    /// When the current call runs out of time.
    deadline: Instant,
    /// When the current call's HTTP requests do.
    requests_until: Instant,
}

/// Holds one plugin instance to its memory budget. A component can have several linear
/// memories and tables (one set per core module in it), so they're counted together; a
/// growth past the budget, or one the engine can't satisfy, traps and ends the instance.
struct InstanceLimiter {
    budget: usize,
    used: usize,
    /// A growth was refused or failed: the trap that follows is the plugin running out of
    /// memory.
    out_of_memory: bool,
}

/// What a table element is counted as: a reference.
const TABLE_ELEMENT_BYTES: usize = size_of::<usize>();

impl InstanceLimiter {
    fn new(budget: usize) -> Self {
        Self {
            budget,
            used: 0,
            out_of_memory: false,
        }
    }

    fn grow(&mut self, bytes: usize) -> wasmtime::Result<bool> {
        match self.used.checked_add(bytes) {
            Some(total) if total <= self.budget => {
                self.used = total;
                Ok(true)
            }
            _ => {
                self.out_of_memory = true;
                wasmtime::bail!(
                    "the plugin asked for more than its {} MiB",
                    self.budget >> 20
                )
            }
        }
    }
}

impl ResourceLimiter for InstanceLimiter {
    fn memory_growing(
        &mut self,
        current: usize,
        desired: usize,
        _maximum: Option<usize>,
    ) -> wasmtime::Result<bool> {
        self.grow(desired.saturating_sub(current))
    }

    fn memory_grow_failed(&mut self, error: wasmtime::Error) -> wasmtime::Result<()> {
        self.out_of_memory = true;
        Err(error)
    }

    fn table_growing(
        &mut self,
        current: usize,
        desired: usize,
        _maximum: Option<usize>,
    ) -> wasmtime::Result<bool> {
        self.grow(
            desired
                .saturating_sub(current)
                .saturating_mul(TABLE_ELEMENT_BYTES),
        )
    }

    fn table_grow_failed(&mut self, error: wasmtime::Error) -> wasmtime::Result<()> {
        self.out_of_memory = true;
        Err(error)
    }

    fn instances(&self) -> usize {
        100
    }

    fn tables(&self) -> usize {
        100
    }

    fn memories(&self) -> usize {
        10
    }
}

impl WasiView for State {
    fn ctx(&mut self) -> WasiCtxView<'_> {
        WasiCtxView {
            ctx: &mut self.wasi,
            table: &mut self.table,
        }
    }
}

impl host::Host for State {
    async fn log(&mut self, level: LogLevel, message: String) {
        let plugin = self.ctx.id.as_str();
        let message = truncate(&message, 4096);
        match level {
            LogLevel::Trace => tracing::trace!(plugin, "{message}"),
            LogLevel::Debug => tracing::debug!(plugin, "{message}"),
            LogLevel::Info => tracing::info!(plugin, "{message}"),
            LogLevel::Warn => tracing::warn!(plugin, "{message}"),
            LogLevel::Error => tracing::error!(plugin, "{message}"),
        }
    }

    async fn settings(&mut self) -> String {
        self.ctx.settings.to_string()
    }

    async fn http_fetch(&mut self, request: HttpRequest) -> Result<HttpResponse, String> {
        if self.ctx.capabilities.network.is_empty() {
            return Err("this plugin may not use the network".into());
        }
        let left = self
            .requests_until
            .saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err("this call has no time left for a request".into());
        }
        self.ctx.fetch(request, left.min(HTTP_TIMEOUT)).await
    }

    async fn storage_get(&mut self, key: String) -> Option<Vec<u8>> {
        if !self.ctx.capabilities.storage {
            return None;
        }
        db::storage_get(&self.ctx.db, &self.ctx.id, &key)
            .await
            .unwrap_or_else(|e| {
                tracing::warn!(plugin = self.ctx.id, "plugin storage: {e}");
                None
            })
    }

    async fn storage_set(&mut self, key: String, value: Vec<u8>) -> Result<(), String> {
        if !self.ctx.capabilities.storage {
            return Err("this plugin may not store data".into());
        }
        if key.is_empty() || key.len() > MAX_KEY_BYTES {
            return Err(format!("keys must be 1-{MAX_KEY_BYTES} bytes"));
        }
        if value.len() > MAX_VALUE_BYTES {
            return Err(format!(
                "values must be at most {} MiB",
                MAX_VALUE_BYTES >> 20
            ));
        }
        match db::storage_set(&self.ctx.db, &self.ctx.id, &key, &value, MAX_KEYS).await {
            Ok(true) => Ok(()),
            Ok(false) => Err(format!("storage is full ({MAX_KEYS} keys)")),
            Err(e) => Err(format!("storage failed: {e}")),
        }
    }

    async fn storage_delete(&mut self, key: String) -> Result<(), String> {
        if !self.ctx.capabilities.storage {
            return Err("this plugin may not store data".into());
        }
        db::storage_delete(&self.ctx.db, &self.ctx.id, &key)
            .await
            .map_err(|e| format!("storage failed: {e}"))
    }
}

fn truncate(s: &str, max: usize) -> &str {
    if s.len() <= max {
        return s;
    }
    let mut end = max;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

/// A running plugin instance.
pub struct Sandbox {
    store: Store<State>,
    exports: bindings::TruckbedPlugin,
    runtime: Arc<Runtime>,
}

impl Sandbox {
    /// Starts a call's time budget. Returns when it's over.
    fn budget(&mut self, budget: Duration) -> Instant {
        let deadline = Instant::now() + budget;
        let state = self.store.data_mut();
        state.deadline = deadline;
        state.requests_until = deadline - ANSWER_TIME.min(budget / 8);
        state.limits.out_of_memory = false;
        self.store.set_epoch_deadline(1);
        deadline
    }

    fn trap(&self, error: wasmtime::Error) -> CallError {
        trap(error, &self.store.data().limits)
    }

    pub async fn manifest(&mut self) -> Result<String, CallError> {
        let deadline = self.budget(self.runtime.limits.manifest);
        let plugin = self.exports.truckbed_plugin_plugin();
        until(deadline, plugin.call_manifest(&mut self.store))
            .await
            .map_err(|e| self.trap(e))
    }

    pub async fn on_event(&mut self, kind: &str, payload: &str) -> Result<(), CallError> {
        let deadline = self.budget(self.runtime.limits.event);
        let plugin = self.exports.truckbed_plugin_plugin();
        until(
            deadline,
            plugin.call_on_event(&mut self.store, kind, payload),
        )
        .await
        .map_err(|e| self.trap(e))?
        .map_err(CallError::Plugin)
    }

    pub async fn run_task(&mut self, name: &str) -> Result<(), CallError> {
        let deadline = self.budget(self.runtime.limits.task);
        let plugin = self.exports.truckbed_plugin_plugin();
        until(deadline, plugin.call_run_task(&mut self.store, name))
            .await
            .map_err(|e| self.trap(e))?
            .map_err(CallError::Plugin)
    }

    pub async fn lookup(&mut self, query: &LookupQuery) -> Result<Option<ItemMetadata>, CallError> {
        let deadline = self.budget(self.runtime.limits.lookup);
        let metadata = self.exports.truckbed_plugin_metadata();
        until(deadline, metadata.call_lookup(&mut self.store, query))
            .await
            .map_err(|e| self.trap(e))?
            .map_err(CallError::Plugin)
    }

    /// Answers an HTTP request.
    pub async fn handle(&mut self, request: &RouteRequest) -> Result<RouteResponse, CallError> {
        let deadline = self.budget(self.runtime.limits.route);
        let routes = self.exports.truckbed_plugin_routes();
        until(deadline, routes.call_handle(&mut self.store, request))
            .await
            .map_err(|e| self.trap(e))?
            .map_err(CallError::Plugin)
    }
}

/// Waits for a call into an instance, at most until `deadline`: then it fails like wasm that
/// is interrupted. The epoch can't do that for a plugin that waits in the host, since no wasm
/// runs then. The instance can't be entered again afterwards.
async fn until<T>(
    deadline: Instant,
    call: impl Future<Output = wasmtime::Result<T>>,
) -> wasmtime::Result<T> {
    tokio::time::timeout_at(deadline.into(), call)
        .await
        .unwrap_or_else(|_| Err(wasmtime::Trap::Interrupt.into()))
}

/// What a failed call into the instance means, for the admin.
fn trap(error: wasmtime::Error, limits: &InstanceLimiter) -> CallError {
    let message = match error.downcast_ref::<wasmtime::Trap>() {
        _ if limits.out_of_memory => format!("it ran out of memory ({error:#})"),
        Some(wasmtime::Trap::Interrupt) => "it ran out of time".to_owned(),
        Some(wasmtime::Trap::UnreachableCodeReached) => {
            "it stopped with an error (a panic); see the server log".to_owned()
        }
        _ => format!("{error:#}"),
    };
    CallError::Trap(message)
}

/// A plugin's stdout/stderr, written to the server log line by line.
struct LogStream {
    plugin: String,
    stream: &'static str,
}

impl IsTerminal for LogStream {
    fn is_terminal(&self) -> bool {
        false
    }
}

impl StdoutStream for LogStream {
    fn async_stream(&self) -> Box<dyn tokio::io::AsyncWrite + Send + Sync> {
        Box::new(LogWriter {
            plugin: self.plugin.clone(),
            stream: self.stream,
            line: Vec::new(),
        })
    }
}

struct LogWriter {
    plugin: String,
    stream: &'static str,
    line: Vec<u8>,
}

impl LogWriter {
    fn emit(&mut self) {
        let text = String::from_utf8_lossy(&self.line);
        let text = text.trim_end();
        if !text.is_empty() {
            tracing::info!(
                plugin = self.plugin,
                stream = self.stream,
                "{}",
                truncate(text, 4096)
            );
        }
        self.line.clear();
    }
}

impl tokio::io::AsyncWrite for LogWriter {
    fn poll_write(
        mut self: Pin<&mut Self>,
        _: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        for &b in buf {
            if b == b'\n' || self.line.len() >= 4096 {
                self.emit();
            }
            if b != b'\n' {
                self.line.push(b);
            }
        }
        Poll::Ready(Ok(buf.len()))
    }

    fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Poll::Ready(Ok(()))
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        self.emit();
        Poll::Ready(Ok(()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_memory_budget_covers_every_memory_and_table() {
        const MIB: usize = 1 << 20;
        let mut limiter = InstanceLimiter::new(64 * MIB);
        // Two memories of 30 MiB fit together; a third doesn't, though it's under the
        // budget by itself.
        assert!(limiter.memory_growing(0, 30 * MIB, None).unwrap());
        assert!(limiter.memory_growing(0, 30 * MIB, None).unwrap());
        assert!(limiter.memory_growing(0, 30 * MIB, None).is_err());
        // Growing counts only what's added.
        assert!(limiter.memory_growing(30 * MIB, 33 * MIB, None).unwrap());
        // Tables share the budget.
        let fits = MIB / TABLE_ELEMENT_BYTES;
        assert!(limiter.table_growing(0, fits, None).unwrap());
        assert!(limiter.table_growing(fits, 2 * fits, None).is_err());
        assert!(limiter.table_growing(0, usize::MAX, None).is_err());
    }

    #[test]
    fn every_budget_has_room_for_a_whole_request() {
        let limits = Limits::default();
        // Reading the manifest isn't listed: it may not use the network.
        for budget in [limits.event, limits.lookup, limits.task, limits.route] {
            let for_requests = budget - ANSWER_TIME.min(budget / 8);
            assert!(for_requests >= HTTP_TIMEOUT, "{budget:?}");
        }
    }

    /// What a plugin's address may hold that nobody but its server should see: a user name and a
    /// password, and a key in the path, in the query or in the fragment.
    const KEY: &str = "s3cret";

    /// The address of an HTTP server that answers every request with `answer` and hangs up.
    async fn answering(answer: String) -> String {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap().to_string();
        tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                let mut received = Vec::new();
                while !received.ends_with(b"\r\n\r\n") {
                    if socket.read_buf(&mut received).await.unwrap_or(0) == 0 {
                        break;
                    }
                }
                let _ = socket.write_all(answer.as_bytes()).await;
            }
        });
        address
    }

    fn redirect_to(location: &str) -> String {
        format!(
            "HTTP/1.1 302 Found\r\nlocation: {location}\r\ncontent-length: 0\r\nconnection: close\r\n\r\n"
        )
    }

    /// A context for a plugin that may reach `hosts`.
    async fn context(hosts: &[&str]) -> PluginContext {
        let allowed = Capabilities {
            network: hosts.iter().map(|h| (*h).to_owned()).collect(),
            ..Capabilities::default()
        };
        let http = http_client(allowed.clone()).unwrap();
        let db = Db::in_memory().await.unwrap();
        PluginContext::new("test".into(), db, allowed, Value::Null, Some(http))
    }

    /// An address on this computer nobody listens on.
    const NOBODY: &str = "127.0.0.1:1";

    /// Whatever goes wrong with a request, its error says why and which host it was about, and
    /// nothing else of an address: errors end in the log, on the dashboard and in the answers of
    /// the plugin's routes.
    #[tokio::test]
    async fn a_failed_request_does_not_tell_its_address() {
        let context = context(&["127.0.0.1"]).await;
        let secret = format!("/{KEY}/x?key={KEY}#{KEY}");
        let at = |address: &str| format!("http://{KEY}:{KEY}@{address}{secret}");
        let elsewhere = answering(redirect_to(&format!("http://elsewhere.test{secret}"))).await;
        let other_scheme = answering(redirect_to(&format!("ftp://127.0.0.1{secret}"))).await;
        let in_circles = answering(redirect_to(&secret)).await;
        let cut_off = answering("HTTP/1.1 200 OK\r\ncontent-length: 10\r\n\r\nok".to_owned()).await;

        let mut wrong = Vec::new();
        for (url, says) in [
            (format!("http://{KEY}:{KEY}@[{secret}"), vec!["URL"]),
            (format!("{KEY}{secret}"), vec!["URL"]),
            (
                format!("{KEY}:{KEY}@127.0.0.1{secret}"),
                vec!["http and https"],
            ),
            (
                format!("ftp://{KEY}@127.0.0.1{secret}"),
                vec!["http and https"],
            ),
            (
                format!("http://{KEY}:{KEY}@elsewhere.test{secret}"),
                vec!["`elsewhere.test`", "allowed to reach"],
            ),
            (at(&elsewhere), vec!["`elsewhere.test`", "allowed to reach"]),
            (at(&other_scheme), vec!["127.0.0.1"]),
            (at(&in_circles), vec!["127.0.0.1", "too many redirects"]),
            (at(&cut_off), vec!["request failed", "body"]),
            (at(NOBODY), vec!["127.0.0.1", "onnect"]),
        ] {
            let request = HttpRequest {
                method: "GET".into(),
                url: url.clone(),
                headers: vec![],
                body: None,
            };
            let fetched = context.fetch(request, HTTP_TIMEOUT).await.map(|r| r.status);
            let downloaded = context.download(&url, 1024).await.map(|_| 200);
            for error in [fetched.unwrap_err(), downloaded.unwrap_err()] {
                let missing: Vec<&str> = (says.iter().copied())
                    .filter(|part| !error.contains(part))
                    .collect();
                if error.to_lowercase().contains(KEY) || !missing.is_empty() {
                    wrong.push(format!("{error} (lacks {missing:?})"));
                }
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    /// A manifest lists an IPv6 address without the brackets it has in a URL, and a redirect is
    /// compared with the list the way a request is.
    #[tokio::test]
    async fn a_redirect_to_an_approved_ipv6_address_is_followed() {
        let target = "http://[::1]:1/";
        let server = answering(redirect_to(target)).await;
        let context = context(&["127.0.0.1", "::1"]).await;
        assert_eq!(context.check_url(target).map(|_| ()), Ok(()));
        // Nobody answers there: the error is about that address, not about the redirect.
        let error = context.download(&format!("http://{server}/"), 1024).await;
        let error = error.unwrap_err();
        assert!(!error.contains("redirect"), "{error}");
        assert!(error.contains("onnect"), "{error}");
    }

    /// What the sandbox tests give a plugin: small enough that running into it is quick.
    fn tight() -> Limits {
        Limits {
            memory_bytes: 8 << 20,
            manifest: Duration::from_millis(250),
            ..Limits::default()
        }
    }

    /// A number as WebAssembly writes it (unsigned LEB128).
    fn leb(mut n: usize) -> Vec<u8> {
        let mut bytes = Vec::new();
        while n >= 0x80 {
            bytes.push((n & 0x7f) as u8 | 0x80);
            n >>= 7;
        }
        bytes.push(n as u8);
        bytes
    }

    /// A section of a module or a component: which one it is, its size, what's in it.
    fn section(id: u8, contents: &[u8]) -> Vec<u8> {
        [&[id][..], &leb(contents.len()), contents].concat()
    }

    /// A core module with a memory of each of these sizes (in pages of 64 KiB) and a table of
    /// each of these lengths, that runs `code` when it's started.
    fn module(memories: &[usize], tables: &[usize], code: &[u8]) -> Vec<u8> {
        const FUNCREF: u8 = 0x70;
        const NO_MAXIMUM: u8 = 0;
        let list = |sizes: &[usize], kind: &[u8]| {
            let items = sizes
                .iter()
                .flat_map(|n| [kind, &[NO_MAXIMUM], &leb(*n)].concat());
            [leb(sizes.len()), items.collect()].concat()
        };
        // One function without locals, which takes and returns nothing.
        let function = [&[0], code, &[0x0b]].concat();
        [
            b"\0asm\x01\0\0\0".to_vec(),
            section(1, &[1, 0x60, 0, 0]),
            section(3, &[1, 0]),
            section(4, &list(tables, &[FUNCREF])),
            section(5, &list(memories, &[])),
            section(8, &[0]),
            section(10, &[&[1][..], &leb(function.len()), &function].concat()),
        ]
        .concat()
    }

    /// Starts a component made of these core modules in a plugin's sandbox with the limits of
    /// [`tight`]. When it fails: what the admin is told.
    async fn start(modules: &[Vec<u8>]) -> Result<(), String> {
        let instances = (0..modules.len()).flat_map(|n| [&[0][..], &leb(n), &[0]].concat());
        let instances = [leb(modules.len()), instances.collect()].concat();
        let modules = modules.iter().flat_map(|m| section(1, m));
        let component = [
            b"\0asm\x0d\0\x01\0".to_vec(),
            modules.collect(),
            section(2, &instances),
        ]
        .concat();

        let runtime = Runtime::new(tight()).unwrap();
        let component = Component::from_binary(&runtime.engine, &component).unwrap();
        let ctx = Arc::new(context(&[]).await);
        let mut store = runtime.store(ctx, Instant::now() + runtime.limits.manifest);
        // The timer around a plugin's calls ([`until`]) isn't here: what ends one that computes
        // is the engine.
        let started = runtime.linker.instantiate_async(&mut store, &component);
        let started = tokio::time::timeout(Duration::from_secs(60), started).await;
        match started.expect("the engine stops it") {
            Ok(_) => Ok(()),
            Err(e) => match trap(e, &store.data().limits) {
                CallError::Trap(message) => Err(message),
                other => panic!("not a trap: {other:?}"),
            },
        }
    }

    /// The memory cap as the engine applies it, to what a component has from the start and to
    /// what it asks for later.
    #[tokio::test]
    async fn a_component_gets_no_more_than_its_memory() {
        const NOTHING: &[u8] = &[];
        // 3 MiB. Of the 8 there are, two of them fit.
        const PAGES: usize = 48;
        // `memory.grow` by 80 pages (5 MiB) and `table.grow` by 1 Mi elements (8 MiB).
        const GROW_MEMORY: &[u8] = &[0x41, 0xd0, 0x00, 0x40, 0x00, 0x1a];
        const GROW_TABLE: &[u8] = &[
            0xd0, 0x70, 0x41, 0x80, 0x80, 0xc0, 0x00, 0xfc, 0x0f, 0x00, 0x1a,
        ];
        let one = module(&[PAGES], &[1], NOTHING);
        for (what, modules) in [
            ("one memory", vec![one.clone()]),
            ("a memory in each of two modules", vec![one.clone(); 2]),
            (
                "two memories in a module",
                vec![module(&[PAGES; 2], &[], NOTHING)],
            ),
            (
                "a memory that grows",
                vec![module(&[PAGES], &[], GROW_MEMORY)],
            ),
        ] {
            assert_eq!(start(&modules).await, Ok(()), "{what}");
        }
        for (what, modules) in [
            ("a memory in each of three modules", vec![one.clone(); 3]),
            (
                "three memories in a module",
                vec![module(&[PAGES; 3], &[], NOTHING)],
            ),
            ("a table", vec![module(&[], &[(1 << 20) + 1], NOTHING)]),
            (
                "a memory and a table",
                vec![module(&[PAGES], &[700_000], NOTHING)],
            ),
            (
                "a memory that grows",
                vec![one.clone(), module(&[PAGES], &[], GROW_MEMORY)],
            ),
            ("a table that grows", vec![module(&[], &[1], GROW_TABLE)]),
        ] {
            let error = start(&modules).await.expect_err(what);
            assert!(error.contains("out of memory"), "{what}: {error}");
        }
        // Empty ones cost the server something, too.
        for (what, modules) in [
            ("memories", vec![module(&[0; 11], &[], NOTHING)]),
            ("instances", vec![module(&[], &[], NOTHING); 101]),
        ] {
            let error = start(&modules).await.expect_err(what);
            assert!(error.contains("count too high"), "{what}: {error}");
        }
    }

    #[tokio::test]
    async fn a_component_that_never_ends_is_stopped() {
        // `loop br 0 end`
        let spins = module(&[], &[], &[0x03, 0x40, 0x0c, 0x00, 0x0b]);
        assert_eq!(start(&[spins]).await.unwrap_err(), "it ran out of time");
        // `call 0`: itself.
        let recurses = module(&[], &[], &[0x10, 0x00]);
        let error = start(&[recurses]).await.unwrap_err();
        assert!(error.contains("call stack exhausted"), "{error}");
    }

    /// The state of a sandbox for a plugin that was granted `capabilities`.
    async fn sandbox(capabilities: Capabilities) -> Store<State> {
        let http = Some(http_client(capabilities.clone()).unwrap());
        let db = Db::in_memory().await.unwrap();
        // Only a plugin the server knows has storage.
        db::upsert(&db, "test", "1.0.0", "{}").await.unwrap();
        let ctx = PluginContext::new("test".into(), db, capabilities, Value::Null, http);
        let runtime = Runtime::new(tight()).unwrap();
        runtime.store(Arc::new(ctx), Instant::now() + Duration::from_secs(60))
    }

    /// Programs built for WASI ask for all of it, so it's there, with nothing of the server's
    /// computer behind it.
    #[tokio::test]
    async fn wasi_gives_a_plugin_no_environment_files_or_sockets() {
        use wasmtime_wasi::cli::WasiCliView;
        use wasmtime_wasi::filesystem::WasiFilesystemView;
        use wasmtime_wasi::p2::bindings::cli::environment::Host as _;
        use wasmtime_wasi::p2::bindings::filesystem::preopens::Host as _;
        use wasmtime_wasi::p2::bindings::sockets::instance_network::Host as _;
        use wasmtime_wasi::p2::bindings::sockets::ip_name_lookup::Host as _;
        use wasmtime_wasi::p2::bindings::sockets::network::{ErrorCode, IpAddressFamily};
        use wasmtime_wasi::p2::bindings::sockets::tcp_create_socket::Host as _;
        use wasmtime_wasi::p2::bindings::sockets::udp_create_socket::Host as _;
        use wasmtime_wasi::sockets::WasiSocketsView;

        // Whatever the plugin was granted: the network it may use is `http-fetch`.
        let mut store = sandbox(Capabilities {
            network: ["*".to_owned()].into(),
            storage: true,
            ..Capabilities::default()
        })
        .await;
        let state = store.data_mut();

        assert!(std::env::vars().next().is_some(), "the server has some");
        assert_eq!(state.cli().get_environment().unwrap(), []);
        assert_eq!(state.cli().get_arguments().unwrap(), Vec::<String>::new());
        assert_eq!(state.cli().initial_cwd().unwrap(), None);
        // Every path a program opens starts at one of these.
        assert!(state.filesystem().get_directories().unwrap().is_empty());

        for family in [IpAddressFamily::Ipv4, IpAddressFamily::Ipv6] {
            let tcp = state.sockets().create_tcp_socket(family).unwrap_err();
            let udp = state.sockets().create_udp_socket(family).await.unwrap_err();
            for refused in [tcp, udp] {
                assert_eq!(refused.downcast_ref(), Some(&ErrorCode::AccessDenied));
            }
        }
        let network = state.sockets().instance_network().unwrap();
        // An address needs no server to be asked for it.
        let lookup = state
            .sockets()
            .resolve_addresses(network, "127.0.0.1".into());
        assert_eq!(
            lookup.unwrap_err().downcast_ref(),
            Some(&ErrorCode::PermanentResolverFailure)
        );
    }

    /// What the host's own functions answer a plugin that was granted nothing.
    #[tokio::test]
    async fn a_plugin_without_capabilities_has_no_network_and_no_storage() {
        use host::Host as _;

        let server = answering("HTTP/1.1 200 OK\r\ncontent-length: 0\r\n\r\n".to_owned()).await;
        let mut store = sandbox(Capabilities::default()).await;
        let state = store.data_mut();
        db::storage_set(&state.ctx.db, "test", "kept", b"1", MAX_KEYS)
            .await
            .unwrap();
        let request = HttpRequest {
            method: "GET".into(),
            url: format!("http://{server}/"),
            headers: vec![],
            body: None,
        };
        assert_eq!(
            state.http_fetch(request).await.map(|r| r.status),
            Err("this plugin may not use the network".to_owned())
        );
        let refused = Err("this plugin may not store data".to_owned());
        assert_eq!(state.storage_get("kept".into()).await, None);
        assert_eq!(state.storage_set("a".into(), vec![1]).await, refused);
        assert_eq!(state.storage_delete("kept".into()).await, refused);
        let kept = db::storage_get(&state.ctx.db, "test", "kept").await;
        assert_eq!(kept.unwrap().as_deref(), Some(&b"1"[..]));
    }

    #[tokio::test]
    async fn stored_keys_and_values_have_a_largest_size() {
        use host::Host as _;

        let mut store = sandbox(Capabilities {
            storage: true,
            ..Capabilities::default()
        })
        .await;
        let state = store.data_mut();
        let mut set = async |key: usize, value: usize| {
            let set = state.storage_set("k".repeat(key), vec![0; value]);
            set.await
                .map_err(|e| e.split_once(" must be").unwrap().0.to_owned())
        };
        assert_eq!(set(MAX_KEY_BYTES, MAX_VALUE_BYTES).await, Ok(()));
        assert_eq!(set(0, 1).await, Err("keys".to_owned()));
        assert_eq!(set(MAX_KEY_BYTES + 1, 1).await, Err("keys".to_owned()));
        assert_eq!(set(1, MAX_VALUE_BYTES + 1).await, Err("values".to_owned()));
    }

    #[tokio::test]
    async fn an_answer_that_is_too_large_is_an_error() {
        let context = context(&["127.0.0.1"]).await;
        let mut sizes = Vec::new();
        for size in [MAX_RESPONSE_BYTES, MAX_RESPONSE_BYTES + 1] {
            let head = format!("HTTP/1.1 200 OK\r\ncontent-length: {size}\r\n\r\n");
            let server = answering(head + &"x".repeat(size)).await;
            let request = HttpRequest {
                method: "GET".into(),
                url: format!("http://{server}/"),
                headers: vec![],
                body: None,
            };
            let answer = context.fetch(request, HTTP_TIMEOUT).await;
            sizes.push(answer.map(|r| r.body.len()));
        }
        let refused = "the response is larger than 16 MiB".to_owned();
        assert_eq!(sizes, [Ok(MAX_RESPONSE_BYTES), Err(refused)]);
    }

    /// A plugin that prints without ever ending the line doesn't fill the server's memory.
    #[tokio::test]
    async fn a_printed_line_is_kept_up_to_a_length() {
        use tokio::io::AsyncWriteExt;

        let mut writer = LogWriter {
            plugin: "test".into(),
            stream: "stdout",
            line: Vec::new(),
        };
        writer.write_all(&[b'x'; 10_000]).await.unwrap();
        assert_eq!(writer.line.len(), 10_000 - 2 * 4096);
        assert_eq!(truncate(&"é".repeat(4096), 4095).len(), 4094);
    }

    #[test]
    fn only_a_refused_growth_is_out_of_memory() {
        let mut limiter = InstanceLimiter::new(1 << 20);
        let guest_bug = wasmtime::Error::from(wasmtime::Trap::MemoryOutOfBounds);
        let CallError::Trap(message) = trap(guest_bug, &limiter) else {
            panic!("not a trap");
        };
        assert!(!message.contains("out of memory"), "{message}");

        let refused = limiter.memory_growing(0, 2 << 20, None).unwrap_err();
        let CallError::Trap(message) = trap(refused, &limiter) else {
            panic!("not a trap");
        };
        assert!(message.contains("out of memory"), "{message}");
    }
}
