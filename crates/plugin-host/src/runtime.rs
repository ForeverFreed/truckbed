//! The sandbox: wasmtime with the component model, WASI 0.2 without files, sockets or
//! environment, and the `host` interface from `plugin-api/wit`.
//!
//! Every plugin instance gets its own store with a memory cap, and every call into it a
//! time budget (epoch interruption), so a plugin that loops or allocates forever traps
//! instead of taking the server down. A trapped instance is thrown away; the next call
//! starts a fresh one.

use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;

use nitrate_db::{Db, plugins as db};
use serde_json::Value;
use wasmtime::component::{Component, HasSelf, Linker, ResourceTable};
use wasmtime::{Config, Engine, Store, StoreLimits, StoreLimitsBuilder};
use wasmtime_wasi::cli::{IsTerminal, StdoutStream};
use wasmtime_wasi::{WasiCtx, WasiCtxBuilder, WasiCtxView, WasiView};

use crate::manifest::Capabilities;

mod bindings {
    wasmtime::component::bindgen!({
        world: "nitrate-plugin",
        path: "../../plugin-api/wit",
        imports: { default: async },
        exports: { default: async },
    });
}

pub use bindings::exports::nitrate::plugin::metadata::{
    Image, ImageKind, ItemMetadata, LookupQuery, MediaKind,
};
use bindings::nitrate::plugin::host::{self, HttpRequest, HttpResponse, LogLevel};

/// How often the epoch advances; call budgets are counted in these.
const TICK: Duration = Duration::from_millis(10);
/// Storage limits (also in the WIT docs).
pub const MAX_KEY_BYTES: usize = 256;
pub const MAX_VALUE_BYTES: usize = 1 << 20;
pub const MAX_KEYS: i64 = 10_000;
/// HTTP limits.
const HTTP_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_RESPONSE_BYTES: usize = 16 << 20;
const MAX_REDIRECTS: usize = 5;

#[derive(Debug, Clone)]
pub struct Limits {
    /// Linear memory per plugin instance.
    pub memory_bytes: usize,
    /// Time budget per call: reading the manifest, an event, a metadata lookup, a task.
    pub manifest: Duration,
    pub event: Duration,
    pub lookup: Duration,
    pub task: Duration,
    /// Hosts every plugin may reach besides its own. For tests against a local mock server;
    /// always empty on a real server.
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
        bindings::NitratePlugin::add_to_linker::<State, HasSelf<State>>(&mut linker, |s| s)?;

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

    /// Compiles a component (CPU-heavy: call it off the async threads).
    pub fn compile(&self, bytes: &[u8]) -> Result<Component, String> {
        Component::from_binary(&self.engine, bytes).map_err(|e| format!("not a plugin: {e:#}"))
    }

    /// Starts an instance. `ctx` decides what it may do.
    pub async fn instantiate(
        self: &Arc<Self>,
        component: &Component,
        ctx: Arc<PluginContext>,
    ) -> Result<Sandbox, CallError> {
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
            limits: StoreLimitsBuilder::new()
                .memory_size(self.limits.memory_bytes)
                .instances(100)
                .tables(100)
                .memories(10)
                .trap_on_grow_failure(true)
                .build(),
            ctx,
        };
        let mut store = Store::new(&self.engine, state);
        store.limiter(|s| &mut s.limits);
        store.set_epoch_deadline(ticks(self.limits.manifest));
        store.epoch_deadline_trap();
        let plugin =
            bindings::NitratePlugin::instantiate_async(&mut store, component, &self.linker)
                .await
                .map_err(|e| CallError::Trap(format!("{e:#}")))?;
        Ok(Sandbox {
            store,
            plugin,
            runtime: self.clone(),
        })
    }
}

fn ticks(budget: Duration) -> u64 {
    (budget.as_millis() / TICK.as_millis()).max(1) as u64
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
    http: reqwest::Client,
}

impl PluginContext {
    pub fn new(id: String, db: Db, capabilities: Capabilities, settings: Value) -> Self {
        let allowed = capabilities.clone();
        let http = reqwest::Client::builder()
            .user_agent(concat!(
                "Nitrate/",
                env!("CARGO_PKG_VERSION"),
                " (https://github.com/ForeverFreed/nitrate; plugin)"
            ))
            .timeout(HTTP_TIMEOUT)
            .redirect(reqwest::redirect::Policy::custom(move |attempt| {
                // Redirects stay within the approved hosts, too.
                if attempt.previous().len() >= MAX_REDIRECTS {
                    attempt.error("too many redirects")
                } else if attempt
                    .url()
                    .host_str()
                    .is_some_and(|h| allowed.allows_host(h))
                {
                    attempt.follow()
                } else {
                    attempt.error("redirect to a host the plugin may not reach")
                }
            }))
            .build()
            .expect("HTTP client builds");
        Self {
            id,
            db,
            capabilities,
            settings,
            http,
        }
    }

    /// Checks a URL against the plugin's `network` capability.
    pub fn check_url(&self, url: &str) -> Result<reqwest::Url, String> {
        let url = reqwest::Url::parse(url).map_err(|e| format!("bad URL `{url}`: {e}"))?;
        if !matches!(url.scheme(), "http" | "https") {
            return Err(format!("only http and https URLs are allowed, not `{url}`"));
        }
        let host = url.host_str().unwrap_or_default();
        let host = host.trim_start_matches('[').trim_end_matches(']');
        if !self.capabilities.allows_host(host) {
            return Err(format!(
                "`{host}` isn't among the hosts this plugin was allowed to reach"
            ));
        }
        Ok(url)
    }

    /// Downloads `url` within the plugin's network capability (for artwork it suggests).
    pub async fn download(&self, url: &str, max_bytes: usize) -> Result<Vec<u8>, String> {
        let url = self.check_url(url)?;
        let response = self.http.get(url).send().await.map_err(|e| e.to_string())?;
        if !response.status().is_success() {
            return Err(format!("HTTP {}", response.status().as_u16()));
        }
        read_body(response, max_bytes).await
    }

    async fn fetch(&self, request: HttpRequest) -> Result<HttpResponse, String> {
        let url = self.check_url(&request.url)?;
        let method = match request.method.to_ascii_uppercase().as_str() {
            m @ ("GET" | "POST" | "PUT" | "PATCH" | "DELETE" | "HEAD") => {
                reqwest::Method::from_bytes(m.as_bytes()).expect("valid method")
            }
            other => return Err(format!("method `{other}` isn't allowed")),
        };
        let mut builder = self.http.request(method, url);
        for (name, value) in &request.headers {
            builder = builder.header(name, value);
        }
        if let Some(body) = request.body {
            builder = builder.body(body);
        }
        let response = builder.send().await.map_err(|e| {
            if e.is_timeout() {
                "the request timed out".to_owned()
            } else {
                format!("request failed: {e}")
            }
        })?;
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
    while let Some(chunk) = response.chunk().await.map_err(|e| e.to_string())? {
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
    limits: StoreLimits,
    ctx: Arc<PluginContext>,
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
        self.ctx.fetch(request).await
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
    plugin: bindings::NitratePlugin,
    runtime: Arc<Runtime>,
}

impl Sandbox {
    fn budget(&mut self, budget: Duration) {
        self.store.set_epoch_deadline(ticks(budget));
    }

    pub async fn manifest(&mut self) -> Result<String, CallError> {
        self.budget(self.runtime.limits.manifest);
        self.plugin
            .nitrate_plugin_plugin()
            .call_manifest(&mut self.store)
            .await
            .map_err(trap)
    }

    pub async fn on_event(&mut self, kind: &str, payload: &str) -> Result<(), CallError> {
        self.budget(self.runtime.limits.event);
        self.plugin
            .nitrate_plugin_plugin()
            .call_on_event(&mut self.store, kind, payload)
            .await
            .map_err(trap)?
            .map_err(CallError::Plugin)
    }

    pub async fn run_task(&mut self, name: &str) -> Result<(), CallError> {
        self.budget(self.runtime.limits.task);
        self.plugin
            .nitrate_plugin_plugin()
            .call_run_task(&mut self.store, name)
            .await
            .map_err(trap)?
            .map_err(CallError::Plugin)
    }

    pub async fn lookup(&mut self, query: &LookupQuery) -> Result<Option<ItemMetadata>, CallError> {
        self.budget(self.runtime.limits.lookup);
        self.plugin
            .nitrate_plugin_metadata()
            .call_lookup(&mut self.store, query)
            .await
            .map_err(trap)?
            .map_err(CallError::Plugin)
    }
}

fn trap(error: wasmtime::Error) -> CallError {
    let message = match error.downcast_ref::<wasmtime::Trap>() {
        Some(wasmtime::Trap::Interrupt) => "it ran out of time".to_owned(),
        Some(wasmtime::Trap::UnreachableCodeReached) => {
            "it stopped with an error (a panic); see the server log".to_owned()
        }
        _ if format!("{error:#}").contains("memory") => {
            format!("it ran out of memory ({error:#})")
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
