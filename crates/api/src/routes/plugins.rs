//! Plugins (the `manage_plugins` permission): install, approve and enable, settings, tasks. See `docs/plugins.md`.

use std::collections::BTreeMap;
use std::sync::Arc;

use axum::Json;
use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode, header};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use truckbed_core::model::Permission;
use truckbed_plugin_host::{
    BrokenPlugin, Capabilities, PluginError, PluginHost, PluginInfo, PluginState, RouteSpec,
    settings,
};
use utoipa::ToSchema;

use crate::error::{ApiError, ApiResult};
use crate::state::{AppState, ManagePlugins};

/// Where a plugin stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum PluginStateDto {
    /// Installed, not running.
    Disabled,
    /// Running.
    Enabled,
    /// On, but this version asks for capabilities beyond the approved ones.
    NeedsApproval,
    /// On, but its settings are invalid (`error` says which).
    Misconfigured,
}

/// What a plugin may do beyond computing.
#[derive(Debug, Clone, Default, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CapabilitiesDto {
    /// Hosts it may send requests to (any port); `*` means any host.
    #[serde(default)]
    pub network: Vec<String>,
    /// A private key-value store.
    #[serde(default)]
    pub storage: bool,
    /// Server events it receives (`item_added`, ...).
    #[serde(default)]
    pub events: Vec<String>,
    /// It answers HTTP requests from signed-in accounts (the plugin's `routes`).
    #[serde(default)]
    pub routes: bool,
}

impl From<&Capabilities> for CapabilitiesDto {
    fn from(c: &Capabilities) -> Self {
        Self {
            network: c.network.iter().cloned().collect(),
            storage: c.storage,
            events: c.events.iter().cloned().collect(),
            routes: c.routes,
        }
    }
}

impl From<CapabilitiesDto> for Capabilities {
    fn from(c: CapabilitiesDto) -> Self {
        Self {
            network: c.network.into_iter().collect(),
            storage: c.storage,
            events: c.events.into_iter().collect(),
            routes: c.routes,
        }
    }
}

/// An HTTP route a plugin answers, at `/api/v1/plugins/{id}/http{path}`.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PluginRouteDto {
    /// `/search` (exactly that path), or `/items/*` (`/items` and every path below it).
    pub path: String,
    /// `GET`, `POST`, `PUT`, `PATCH`, `DELETE`.
    pub methods: Vec<String>,
    /// The permission a caller needs; `null`: every signed-in account.
    pub permission: Option<Permission>,
}

impl From<&RouteSpec> for PluginRouteDto {
    fn from(r: &RouteSpec) -> Self {
        Self {
            path: r.path.clone(),
            // In the usual order (GET, POST, ...), not sorted.
            methods: truckbed_plugin_host::manifest::ROUTE_METHODS
                .iter()
                .filter(|m| r.methods.contains(**m))
                .map(|m| (*m).to_owned())
                .collect(),
            // The manifest was checked against the same list when the plugin loaded.
            permission: r.permission.as_deref().and_then(|p| p.parse().ok()),
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PluginTaskDto {
    pub name: String,
    pub title: String,
    /// Runs this often; `null`: only when started by hand.
    pub interval_minutes: Option<u32>,
    /// When it last started (ms since the epoch).
    pub last_run_at: Option<i64>,
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PluginDto {
    pub id: String,
    pub name: String,
    pub version: String,
    pub description: String,
    pub author: Option<String>,
    pub homepage: Option<String>,
    /// Extension points: `events`, `metadata`, `routes`, `tasks`.
    pub provides: Vec<String>,
    pub state: PluginStateDto,
    /// What this version asks for: approve exactly this to enable it.
    pub capabilities: CapabilitiesDto,
    /// What an admin approved last.
    pub granted: CapabilitiesDto,
    /// The last failure: a crash, an error from a task or event, invalid settings.
    pub error: Option<String>,
    /// File name in the plugins folder.
    pub file: String,
    pub size: u64,
    pub installed_at: i64,
    pub updated_at: i64,
    pub tasks: Vec<PluginTaskDto>,
    /// The HTTP routes it answers (when it provides `routes`).
    pub routes: Vec<PluginRouteDto>,
    /// It has settings (`GET /plugins/{id}/settings`).
    pub has_settings: bool,
}

impl From<PluginInfo> for PluginDto {
    fn from(info: PluginInfo) -> Self {
        let m = info.manifest;
        let has_settings = m
            .settings
            .as_ref()
            .and_then(|s| s.get("properties"))
            .and_then(Value::as_object)
            .is_some_and(|p| !p.is_empty());
        Self {
            tasks: m
                .tasks
                .iter()
                .map(|t| PluginTaskDto {
                    name: t.name.clone(),
                    title: t.title.clone(),
                    interval_minutes: t.interval_minutes,
                    last_run_at: info.task_runs.get(&t.name).copied(),
                })
                .collect(),
            routes: m.routes.iter().map(Into::into).collect(),
            capabilities: (&m.capabilities).into(),
            id: m.id,
            name: m.name,
            version: m.version,
            description: m.description,
            author: m.author,
            homepage: m.homepage,
            provides: m.provides.into_iter().collect(),
            state: match info.state {
                PluginState::Disabled => PluginStateDto::Disabled,
                PluginState::Enabled => PluginStateDto::Enabled,
                PluginState::NeedsApproval => PluginStateDto::NeedsApproval,
                PluginState::Misconfigured => PluginStateDto::Misconfigured,
            },
            granted: (&info.granted).into(),
            error: info.error,
            file: info.file,
            size: info.size,
            installed_at: info.installed_at,
            updated_at: info.updated_at,
            has_settings,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct BrokenPluginDto {
    pub file: String,
    pub error: String,
}

impl From<BrokenPlugin> for BrokenPluginDto {
    fn from(b: BrokenPlugin) -> Self {
        Self {
            file: b.file,
            error: b.error,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PluginsView {
    /// Plugins run on this server (`plugins.enabled`). When `false`, the list is empty.
    pub enabled: bool,
    /// The plugins folder.
    pub directory: Option<String>,
    pub plugins: Vec<PluginDto>,
    /// Files in the folder that couldn't be loaded.
    pub broken: Vec<BrokenPluginDto>,
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct EnablePluginRequest {
    /// The capabilities shown to the admin; they must cover what the plugin asks for.
    pub capabilities: CapabilitiesDto,
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PluginSettingsView {
    /// JSON Schema of the plugin's settings (flat properties with `title`, `description`,
    /// `default`, `enum`, `minimum`/`maximum`, `x-secret`, `x-advanced`, and `x-env`).
    #[schema(value_type = Object)]
    pub schema: Value,
    /// Saved values (config file and environment). Secrets read `"********"`.
    #[schema(value_type = Object)]
    pub values: Value,
    /// Settings set by environment variables: they can't be changed here.
    pub env_overrides: Vec<String>,
    /// Send as `If-Match` when saving.
    pub version: String,
    /// The saved values are invalid (the plugin won't start until they're fixed).
    pub error: Option<String>,
}

fn host(state: &AppState) -> ApiResult<&Arc<PluginHost>> {
    state.plugins.as_ref().ok_or_else(|| {
        ApiError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "plugins_disabled",
            "plugins are turned off on this server (plugins.enabled)",
        )
    })
}

fn plugin_error(e: PluginError) -> ApiError {
    match e {
        PluginError::NotFound(_) => ApiError::not_found("plugin"),
        PluginError::Invalid(m) => ApiError::new(StatusCode::BAD_REQUEST, "invalid_plugin", m),
        PluginError::NotApproved(_) => ApiError::new(
            StatusCode::CONFLICT,
            "capabilities_changed",
            "the plugin asks for capabilities that weren't approved; review them again",
        ),
        PluginError::Call(e) => {
            ApiError::new(StatusCode::BAD_REQUEST, "invalid_plugin", e.to_string())
        }
        e => ApiError::internal(e),
    }
}

async fn view(state: &AppState) -> ApiResult<PluginsView> {
    let Some(host) = &state.plugins else {
        return Ok(PluginsView {
            enabled: false,
            directory: None,
            plugins: vec![],
            broken: vec![],
        });
    };
    Ok(PluginsView {
        enabled: true,
        directory: Some(host.dir().display().to_string()),
        plugins: host.list().await.into_iter().map(Into::into).collect(),
        broken: host.broken().into_iter().map(Into::into).collect(),
    })
}

/// Installed plugins, and files in the plugins folder that couldn't be loaded.
#[utoipa::path(get, path = "/plugins", tag = "plugins",
    responses((status = 200, body = PluginsView), (status = 403, body = truckbed_core::ApiErrorBody)))]
pub async fn list_plugins(
    State(state): State<AppState>,
    _manager: ManagePlugins,
) -> ApiResult<Json<PluginsView>> {
    Ok(Json(view(&state).await?))
}

/// Installs or updates a plugin: send the `.wasm` file as the body (up to 64 MiB). A new
/// plugin starts off; an update keeps running unless it asks for new capabilities.
#[utoipa::path(post, path = "/plugins", tag = "plugins",
    request_body(content = crate::dto::BinaryBody, content_type = "application/wasm", description = "The plugin file"),
    responses(
        (status = 201, body = PluginDto),
        (status = 400, description = "Not a plugin, or an invalid manifest", body = truckbed_core::ApiErrorBody),
        (status = 503, description = "Plugins are turned off", body = truckbed_core::ApiErrorBody),
    ))]
pub async fn install_plugin(
    State(state): State<AppState>,
    ManagePlugins(user): ManagePlugins,
    body: Bytes,
) -> ApiResult<(StatusCode, Json<PluginDto>)> {
    let host = host(&state)?;
    let info = host.install(body.to_vec()).await.map_err(plugin_error)?;
    tracing::info!(user = %user.user.username, plugin = info.manifest.id, "plugin installed from the dashboard");
    Ok((StatusCode::CREATED, Json(info.into())))
}

/// Loads the plugins folder again: new, changed and removed files.
#[utoipa::path(post, path = "/plugins/rescan", tag = "plugins",
    responses((status = 200, body = PluginsView), (status = 503, body = truckbed_core::ApiErrorBody)))]
pub async fn rescan_plugins(
    State(state): State<AppState>,
    _manager: ManagePlugins,
) -> ApiResult<Json<PluginsView>> {
    host(&state)?.rescan().await.map_err(plugin_error)?;
    Ok(Json(view(&state).await?))
}

#[utoipa::path(get, path = "/plugins/{id}", tag = "plugins",
    params(("id" = String, Path, description = "Plugin id")),
    responses((status = 200, body = PluginDto), (status = 404, body = truckbed_core::ApiErrorBody)))]
pub async fn get_plugin(
    State(state): State<AppState>,
    _manager: ManagePlugins,
    Path(id): Path<String>,
) -> ApiResult<Json<PluginDto>> {
    let info = host(&state)?.info(&id).await.map_err(plugin_error)?;
    Ok(Json(info.into()))
}

/// Removes a plugin: its file, its stored data and its approval. Its settings stay in the
/// config file.
#[utoipa::path(delete, path = "/plugins/{id}", tag = "plugins",
    params(("id" = String, Path, description = "Plugin id")),
    responses((status = 204), (status = 404, body = truckbed_core::ApiErrorBody)))]
pub async fn remove_plugin(
    State(state): State<AppState>,
    ManagePlugins(user): ManagePlugins,
    Path(id): Path<String>,
) -> ApiResult<StatusCode> {
    host(&state)?.remove(&id).await.map_err(plugin_error)?;
    tracing::info!(user = %user.user.username, plugin = id, "plugin removed from the dashboard");
    Ok(StatusCode::NO_CONTENT)
}

/// Turns a plugin on, approving the capabilities it asks for. Send the list the admin was
/// shown: if the plugin now asks for more (it was updated meanwhile), the answer is 409
/// `capabilities_changed` and it stays as it was.
#[utoipa::path(post, path = "/plugins/{id}/enable", tag = "plugins", request_body = EnablePluginRequest,
    params(("id" = String, Path, description = "Plugin id")),
    responses(
        (status = 200, body = PluginDto),
        (status = 404, body = truckbed_core::ApiErrorBody),
        (status = 409, description = "Asks for capabilities that weren't approved", body = truckbed_core::ApiErrorBody),
    ))]
pub async fn enable_plugin(
    State(state): State<AppState>,
    ManagePlugins(user): ManagePlugins,
    Path(id): Path<String>,
    Json(req): Json<EnablePluginRequest>,
) -> ApiResult<Json<PluginDto>> {
    let info = host(&state)?
        .enable(&id, req.capabilities.into())
        .await
        .map_err(plugin_error)?;
    tracing::info!(user = %user.user.username, plugin = id, "plugin enabled");
    Ok(Json(info.into()))
}

#[utoipa::path(post, path = "/plugins/{id}/disable", tag = "plugins",
    params(("id" = String, Path, description = "Plugin id")),
    responses((status = 200, body = PluginDto), (status = 404, body = truckbed_core::ApiErrorBody)))]
pub async fn disable_plugin(
    State(state): State<AppState>,
    ManagePlugins(user): ManagePlugins,
    Path(id): Path<String>,
) -> ApiResult<Json<PluginDto>> {
    let info = host(&state)?.disable(&id).await.map_err(plugin_error)?;
    tracing::info!(user = %user.user.username, plugin = id, "plugin disabled");
    Ok(Json(info.into()))
}

/// Starts one of a plugin's tasks now. It runs in the background; the plugin's `error` and
/// the log say how it went.
#[utoipa::path(post, path = "/plugins/{id}/tasks/{task}", tag = "plugins",
    params(("id" = String, Path, description = "Plugin id"), ("task" = String, Path, description = "Task name")),
    responses(
        (status = 202, description = "Started"),
        (status = 400, description = "The plugin isn't running", body = truckbed_core::ApiErrorBody),
        (status = 404, body = truckbed_core::ApiErrorBody),
    ))]
pub async fn run_plugin_task(
    State(state): State<AppState>,
    ManagePlugins(user): ManagePlugins,
    Path((id, task)): Path<(String, String)>,
) -> ApiResult<StatusCode> {
    let host = host(&state)?.clone();
    let info = host.info(&id).await.map_err(plugin_error)?;
    if !info.manifest.tasks.iter().any(|t| t.name == task) {
        return Err(ApiError::not_found("task"));
    }
    if info.state != PluginState::Enabled {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "plugin_not_running",
            "the plugin isn't running",
        ));
    }
    tracing::info!(user = %user.user.username, plugin = id, task, "plugin task started by hand");
    tokio::spawn(async move {
        let _ = host.run_task(&id, &task).await;
    });
    Ok(StatusCode::ACCEPTED)
}

const TABLE: &str = "plugin";

fn settings_admin(state: &AppState) -> ApiResult<&crate::state::SettingsAdmin> {
    state.settings.as_ref().ok_or_else(|| {
        ApiError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "settings_unavailable",
            "settings can't be managed on this server",
        )
    })
}

/// The schema with `x-env` filled in, and the secret fields.
fn plugin_schema(id: &str, schema: Option<Value>) -> (Value, Vec<String>) {
    let mut schema =
        schema.unwrap_or_else(|| serde_json::json!({ "type": "object", "properties": {} }));
    let secrets = settings::secret_fields(Some(&schema));
    if let Some(Value::Object(props)) = schema.get_mut("properties") {
        for (field, prop) in props.iter_mut() {
            if let Value::Object(prop) = prop {
                let sep = truckbed_settings::ENV_SEPARATOR;
                let env = format!(
                    "{}{}{sep}{}{sep}{}",
                    truckbed_settings::ENV_PREFIX,
                    TABLE.to_uppercase(),
                    id.to_uppercase(),
                    field.to_uppercase()
                );
                prop.insert("x-env".into(), Value::String(env));
            }
        }
    }
    (schema, secrets)
}

fn settings_view(
    s: &crate::state::SettingsAdmin,
    id: &str,
    schema: Option<Value>,
    saved: &Map<String, Value>,
) -> PluginSettingsView {
    let error = settings::resolve(schema.as_ref(), saved).err();
    let (schema, secrets) = plugin_schema(id, schema);
    let mut values = saved.clone();
    for field in &secrets {
        if values
            .get(field)
            .is_some_and(|v| !v.is_null() && v.as_str() != Some(""))
        {
            values.insert(field.clone(), Value::String(truckbed_settings::MASK.into()));
        }
    }
    let prefix = format!("{TABLE}.{id}.");
    PluginSettingsView {
        schema,
        version: truckbed_settings::version_of(&Value::Object(saved.clone())),
        values: Value::Object(values),
        env_overrides: s
            .registry
            .env_overrides()
            .into_iter()
            .filter_map(|k| k.strip_prefix(&prefix).map(str::to_owned))
            .collect(),
        error,
    }
}

async fn saved_table(s: &crate::state::SettingsAdmin, id: &str) -> ApiResult<Map<String, Value>> {
    let registry = s.registry.clone();
    let path = s.config_file.clone();
    let id = id.to_owned();
    tokio::task::spawn_blocking(move || registry.table(Some(&path), TABLE, &id))
        .await
        .map_err(ApiError::internal)?
        .map_err(|e| ApiError::new(StatusCode::BAD_REQUEST, "invalid_settings", e.to_string()))
}

/// A plugin's settings: schema, saved values and what environment variables set.
#[utoipa::path(get, path = "/plugins/{id}/settings", tag = "plugins",
    params(("id" = String, Path, description = "Plugin id")),
    responses((status = 200, body = PluginSettingsView), (status = 404, body = truckbed_core::ApiErrorBody)))]
pub async fn get_plugin_settings(
    State(state): State<AppState>,
    _manager: ManagePlugins,
    Path(id): Path<String>,
) -> ApiResult<Json<PluginSettingsView>> {
    let host = host(&state)?;
    let schema = host
        .settings_schema(&id)
        .ok_or_else(|| ApiError::not_found("plugin"))?;
    let s = settings_admin(&state)?;
    let saved = saved_table(s, &id).await?;
    Ok(Json(settings_view(s, &id, schema, &saved)))
}

/// Changes a plugin's settings (stored in `truckbed.toml` under `[plugin.<id>]`). Fields set
/// to `null` go back to their defaults; a secret sent as `"********"` keeps its value. The
/// result is checked against the plugin's schema before anything is written, and the plugin
/// restarts with it. Send the version from `GET` as `If-Match` (412 `settings_changed` if
/// someone saved in between).
#[utoipa::path(put, path = "/plugins/{id}/settings", tag = "plugins",
    params(
        ("id" = String, Path, description = "Plugin id"),
        ("If-Match" = Option<String>, Header, description = "The version from `GET /plugins/{id}/settings`"),
    ),
    request_body(content = std::collections::HashMap<String, serde_json::Value>, description = "Fields to set"),
    responses(
        (status = 200, body = PluginSettingsView),
        (status = 400, description = "Invalid value", body = truckbed_core::ApiErrorBody),
        (status = 404, body = truckbed_core::ApiErrorBody),
        (status = 412, description = "Changed by someone else since it was loaded", body = truckbed_core::ApiErrorBody),
    ))]
pub async fn put_plugin_settings(
    State(state): State<AppState>,
    ManagePlugins(user): ManagePlugins,
    Path(id): Path<String>,
    headers: HeaderMap,
    Json(values): Json<Map<String, Value>>,
) -> ApiResult<Json<PluginSettingsView>> {
    let host = host(&state)?;
    let schema = host
        .settings_schema(&id)
        .ok_or_else(|| ApiError::not_found("plugin"))?;
    let s = settings_admin(&state)?;
    let prefix = format!("{TABLE}.{id}.");
    let overridden: Vec<String> = s
        .registry
        .env_overrides()
        .into_iter()
        .filter_map(|k| k.strip_prefix(&prefix).map(str::to_owned))
        .filter(|k| values.contains_key(k))
        .collect();
    if !overridden.is_empty() {
        return Err(ApiError::bad_request(format!(
            "set by environment variables, change them there: {}",
            overridden.join(", ")
        )));
    }
    let _guard = s.write_lock.lock().await;
    let before = saved_table(s, &id).await?;
    if let Some(expected) = headers.get(header::IF_MATCH).and_then(|v| v.to_str().ok()) {
        let expected = expected.trim().trim_matches('"');
        if expected != "*"
            && expected != truckbed_settings::version_of(&Value::Object(before.clone()))
        {
            return Err(ApiError::new(
                StatusCode::PRECONDITION_FAILED,
                "settings_changed",
                format!("[plugin.{id}] was changed by someone else since you loaded it"),
            ));
        }
    }
    let (_, secrets) = plugin_schema(&id, schema.clone());
    let registry = s.registry.clone();
    let path = s.config_file.clone();
    let check_schema = schema.clone();
    let table_id = id.clone();
    let secret_list = secrets.clone();
    let after = tokio::task::spawn_blocking(move || {
        registry.save_table(&path, TABLE, &table_id, &values, &secret_list, |table| {
            settings::resolve(check_schema.as_ref(), table).map(|_| ())
        })
    })
    .await
    .map_err(ApiError::internal)?
    .map_err(|e| ApiError::new(StatusCode::BAD_REQUEST, "invalid_settings", e.to_string()))?;

    // The settings audit log, like the server's own settings.
    let mut changes = Vec::new();
    let mut fields: Vec<&String> = before.keys().chain(after.keys()).collect();
    fields.sort();
    fields.dedup();
    for field in fields {
        let (from, to) = (
            before.get(field).cloned().unwrap_or(Value::Null),
            after.get(field).cloned().unwrap_or(Value::Null),
        );
        if from == to {
            continue;
        }
        let mask = |v: Value| {
            if secrets.contains(field) && !v.is_null() {
                Value::String(truckbed_settings::MASK.into())
            } else {
                v
            }
        };
        changes.push(truckbed_settings::SettingChange {
            section: format!("{TABLE}.{id}"),
            key: field.clone(),
            from: mask(from),
            to: mask(to),
        });
    }
    if !changes.is_empty() {
        let json = serde_json::to_string(&changes).map_err(ApiError::internal)?;
        truckbed_db::audit::record(&state.db, user.user.id, &user.user.username, "save", &json)
            .await?;
        tracing::info!(user = %user.user.username, plugin = id, "plugin settings changed");
    }
    host.reload_settings(&id).await;
    Ok(Json(settings_view(s, &id, schema, &after)))
}

/// For settings export: whether field `field` of `[plugin.<id>]` must stay out. Settings of
/// plugins that aren't loaded are all left out, since nothing says which are secret.
pub fn export_secret(state: &AppState) -> impl Fn(&str, &str) -> bool + Send + 'static {
    let secrets: BTreeMap<String, Vec<String>> = state
        .plugins
        .as_ref()
        .map(|host| {
            host.settings_schemas()
                .into_iter()
                .map(|(id, schema)| (id, settings::secret_fields(schema.as_ref())))
                .collect()
        })
        .unwrap_or_default();
    move |id, field| {
        secrets
            .get(id)
            .is_none_or(|fields| fields.iter().any(|f| f == field))
    }
}

/// Every loaded plugin re-reads its settings (after an import).
pub async fn reload_all_settings(state: &AppState) {
    if let Some(host) = &state.plugins {
        for (id, _) in host.settings_schemas() {
            host.reload_settings(&id).await;
        }
    }
}
