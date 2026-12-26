//! Plugins (the `manage_plugins` permission): install, approve and enable, settings, tasks;
//! the plugins' own HTTP routes, for every signed-in account; and what running plugins add
//! to the app (`GET /ui/extensions`). See `docs/plugins.md`.

use std::collections::BTreeMap;
use std::sync::Arc;

use axum::body::Body;
use axum::extract::State;
use axum::http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use truckbed_core::model::Permission;
use truckbed_db::users::User;
use truckbed_plugin_host::{
    BrokenPlugin, CallError, Capabilities, PluginError, PluginHost, PluginInfo, PluginState,
    RouteCaller, RouteError, RouteRequest, RouteResponse, RouteSpec, UiPage, UiScript, UiSlot,
    UiSpec, settings,
};
use utoipa::ToSchema;

use super::settings::{check_if_match, record_changes, reject_env_overrides};
use crate::error::{ApiError, ApiResult};
use crate::extract::{Bytes, Json, Path};
use crate::state::{AppState, CurrentUser, ManagePlugins};
use truckbed_db::audit::AuditAction;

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
    /// It adds slots or pages to the app (the plugin's `ui`).
    #[serde(default)]
    pub ui: bool,
    /// It brings scripts the app loads with the full access of whoever is signed in
    /// (`ui.scripts`; loaded only while `plugins.allow_scripts` is on).
    #[serde(default)]
    pub scripts: bool,
}

impl From<&Capabilities> for CapabilitiesDto {
    fn from(c: &Capabilities) -> Self {
        Self {
            network: c.network.iter().cloned().collect(),
            storage: c.storage,
            events: c.events.iter().cloned().collect(),
            routes: c.routes,
            ui: c.ui,
            scripts: c.scripts,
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
            ui: c.ui,
            scripts: c.scripts,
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

/// A place in the app a plugin can add to (`manifest::UI_SLOTS`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum UiSlotName {
    /// A section of results in search, with actions on each result.
    SearchResults,
}

impl UiSlotName {
    pub const ALL: [UiSlotName; 1] = [UiSlotName::SearchResults];

    pub fn as_str(self) -> &'static str {
        match self {
            UiSlotName::SearchResults => "search_results",
        }
    }
}

/// A slot a plugin fills: TruckBed draws what the route answers (JSON).
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct UiSlotDto {
    pub slot: UiSlotName,
    /// The section's heading, shown as text.
    pub title: String,
    /// The route below `/api/v1/plugins/{id}/http`: `GET` the results, `POST` an action.
    pub route: String,
}

/// A page of a plugin's own: the route answers one HTML document.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct UiPageDto {
    /// Unique in the plugin (lowercase letters, digits, `_`).
    pub id: String,
    /// Its entry in the navigation, shown as text.
    pub title: String,
    /// The route below `/api/v1/plugins/{id}/http` (`GET`).
    pub route: String,
}

/// A script the app loads: the route answers JavaScript.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct UiScriptDto {
    /// The route below `/api/v1/plugins/{id}/http` (`GET`).
    pub route: String,
}

impl UiSlotDto {
    /// `None` for a slot this server doesn't know (the manifest was checked against the same
    /// list when the plugin loaded).
    fn from_spec(s: &UiSlot) -> Option<Self> {
        Some(Self {
            slot: UiSlotName::ALL.into_iter().find(|n| n.as_str() == s.slot)?,
            title: s.title.clone(),
            route: s.route.clone(),
        })
    }
}

impl From<&UiPage> for UiPageDto {
    fn from(p: &UiPage) -> Self {
        Self {
            id: p.id.clone(),
            title: p.title.clone(),
            route: p.route.clone(),
        }
    }
}

impl From<&UiScript> for UiScriptDto {
    fn from(s: &UiScript) -> Self {
        Self {
            route: s.route.clone(),
        }
    }
}

/// What a plugin adds to the app (its manifest's `ui`).
#[derive(Debug, Default, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PluginUiDto {
    pub slots: Vec<UiSlotDto>,
    pub pages: Vec<UiPageDto>,
    pub scripts: Vec<UiScriptDto>,
}

impl From<&UiSpec> for PluginUiDto {
    fn from(ui: &UiSpec) -> Self {
        Self {
            slots: ui.slots.iter().filter_map(UiSlotDto::from_spec).collect(),
            pages: ui.pages.iter().map(Into::into).collect(),
            scripts: ui.scripts.iter().map(Into::into).collect(),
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
    /// Extension points: `events`, `metadata`, `routes`, `tasks`, `ui`.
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
    /// What it adds to the app (when it provides `ui`; empty lists otherwise).
    pub ui: PluginUiDto,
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
            ui: m.ui.as_ref().map(Into::into).unwrap_or_default(),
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
    /// `plugins.allow_scripts`: the app loads approved plugin scripts.
    pub allow_scripts: bool,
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
            allow_scripts: state.plugin_scripts_allowed(),
        });
    };
    Ok(PluginsView {
        enabled: true,
        directory: Some(host.dir().display().to_string()),
        plugins: host.list().await.into_iter().map(Into::into).collect(),
        broken: host.broken().into_iter().map(Into::into).collect(),
        allow_scripts: state.plugin_scripts_allowed(),
    })
}

/// Installed plugins, and files in the plugins folder that couldn't be loaded.
#[utoipa::path(get, path = "/plugins", tag = "plugins",
    responses(
        (status = 200, body = PluginsView),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, body = truckbed_core::ApiErrorBody),
    ))]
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
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, body = truckbed_core::ApiErrorBody),
        (status = 503, description = "Plugins are turned off", body = truckbed_core::ApiErrorBody),
    ))]
pub async fn install_plugin(
    State(state): State<AppState>,
    ManagePlugins(user): ManagePlugins,
    Bytes(body): Bytes,
) -> ApiResult<(StatusCode, Json<PluginDto>)> {
    let host = host(&state)?;
    let info = host.install(body.to_vec()).await.map_err(plugin_error)?;
    tracing::info!(user = %user.user.username, plugin = info.manifest.id, "plugin installed from the dashboard");
    Ok((StatusCode::CREATED, Json(info.into())))
}

/// Loads the plugins folder again: new, changed and removed files.
#[utoipa::path(post, path = "/plugins/rescan", tag = "plugins",
    responses(
        (status = 200, body = PluginsView),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, body = truckbed_core::ApiErrorBody),
        (status = 503, body = truckbed_core::ApiErrorBody),
    ))]
pub async fn rescan_plugins(
    State(state): State<AppState>,
    _manager: ManagePlugins,
) -> ApiResult<Json<PluginsView>> {
    host(&state)?.rescan().await.map_err(plugin_error)?;
    Ok(Json(view(&state).await?))
}

#[utoipa::path(get, path = "/plugins/{id}", tag = "plugins",
    params(("id" = String, Path, description = "Plugin id")),
    responses(
        (status = 200, body = PluginDto),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, body = truckbed_core::ApiErrorBody),
        (status = 404, body = truckbed_core::ApiErrorBody),
        (status = 503, description = "Plugins are turned off", body = truckbed_core::ApiErrorBody),
    ))]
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
    responses(
        (status = 204),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, body = truckbed_core::ApiErrorBody),
        (status = 404, body = truckbed_core::ApiErrorBody),
        (status = 503, description = "Plugins are turned off", body = truckbed_core::ApiErrorBody),
    ))]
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
        (status = 400, body = truckbed_core::ApiErrorBody),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, body = truckbed_core::ApiErrorBody),
        (status = 404, body = truckbed_core::ApiErrorBody),
        (status = 409, description = "Asks for capabilities that weren't approved", body = truckbed_core::ApiErrorBody),
        (status = 503, description = "Plugins are turned off", body = truckbed_core::ApiErrorBody),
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
    responses(
        (status = 200, body = PluginDto),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, body = truckbed_core::ApiErrorBody),
        (status = 404, body = truckbed_core::ApiErrorBody),
        (status = 503, description = "Plugins are turned off", body = truckbed_core::ApiErrorBody),
    ))]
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
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, body = truckbed_core::ApiErrorBody),
        (status = 404, body = truckbed_core::ApiErrorBody),
        (status = 503, description = "Plugins are turned off", body = truckbed_core::ApiErrorBody),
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

/// The config file's name for the plugins' tables: `[plugin.<id>]`.
pub(super) const TABLE: &str = "plugin";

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
    responses(
        (status = 200, body = PluginSettingsView),
        (status = 400, description = "`invalid_settings`: the config file can't be read", body = truckbed_core::ApiErrorBody),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, body = truckbed_core::ApiErrorBody),
        (status = 404, body = truckbed_core::ApiErrorBody),
        (status = 503, description = "Plugins are turned off, or `settings_unavailable`", body = truckbed_core::ApiErrorBody),
    ))]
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
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, body = truckbed_core::ApiErrorBody),
        (status = 404, body = truckbed_core::ApiErrorBody),
        (status = 412, description = "Changed by someone else since it was loaded", body = truckbed_core::ApiErrorBody),
        (status = 503, description = "Plugins are turned off, or `settings_unavailable`", body = truckbed_core::ApiErrorBody),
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
    reject_env_overrides(settings_admin(&state)?, &format!("{TABLE}.{id}."), &values)?;
    // In a task of its own: once the file is written, the history and the running plugin follow
    // also when the client goes away.
    tokio::spawn(async move { save_settings(&state, &user, &id, schema, &headers, values).await })
        .await
        .map_err(ApiError::internal)?
        .map(Json)
}

/// Saves what [`put_plugin_settings`] was sent, records the change and restarts the plugin with
/// it.
async fn save_settings(
    state: &AppState,
    user: &CurrentUser,
    id: &str,
    schema: Option<Value>,
    headers: &HeaderMap,
    values: Map<String, Value>,
) -> ApiResult<PluginSettingsView> {
    let s = settings_admin(state)?;
    let _guard = s.write_lock.lock().await;
    let before = saved_table(s, id).await?;
    check_if_match(
        headers,
        &truckbed_settings::version_of(&Value::Object(before.clone())),
        &format!("{TABLE}.{id}"),
    )?;
    let (_, secrets) = plugin_schema(id, schema.clone());
    let registry = s.registry.clone();
    let path = s.config_file.clone();
    let check_schema = schema.clone();
    let table_id = id.to_owned();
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
    let changes = table_changes(id, &secrets, &before, &after);
    record_changes(state, user, AuditAction::Save, &changes).await?;
    host(state)?.reload_settings(id).await;
    Ok(settings_view(s, id, schema, &after))
}

/// What changed in `[plugin.<id>]`, for the settings audit log: secrets are masked.
fn table_changes(
    id: &str,
    secrets: &[String],
    before: &Map<String, Value>,
    after: &Map<String, Value>,
) -> Vec<truckbed_settings::SettingChange> {
    truckbed_settings::diff_table(&format!("{TABLE}.{id}"), before, after, |f| {
        secrets.iter().any(|s| s == f)
    })
}

/// The plugins whose `[plugin.<id>]` tables an imported settings file has: each one's schema,
/// secret fields and saved table. Take it, and save the file, under the settings' write lock.
pub(super) struct ImportedTables(BTreeMap<String, ImportedTable>);

struct ImportedTable {
    schema: Option<Value>,
    secrets: Vec<String>,
    before: Map<String, Value>,
}

impl ImportedTables {
    /// 503 `plugins_disabled` while plugins are off and 404 for one this server doesn't have:
    /// nothing could check their tables.
    pub(super) async fn new(
        state: &AppState,
        s: &crate::state::SettingsAdmin,
        ids: impl Iterator<Item = &String>,
    ) -> ApiResult<Self> {
        let mut tables = BTreeMap::new();
        for id in ids {
            let schema = host(state)?
                .settings_schema(id)
                .ok_or_else(|| ApiError::not_found(&format!("plugin `{id}`")))?;
            let table = ImportedTable {
                secrets: settings::secret_fields(schema.as_ref()),
                schema,
                before: saved_table(s, id).await?,
            };
            tables.insert(id.clone(), table);
        }
        Ok(Self(tables))
    }

    pub(super) fn is_secret(&self, id: &str, field: &str) -> bool {
        self.0
            .get(id)
            .is_some_and(|t| t.secrets.iter().any(|s| s == field))
    }

    /// The same check as saving the plugin's settings.
    pub(super) fn check(&self, id: &str, table: &Map<String, Value>) -> Result<(), String> {
        let plugin = self.0.get(id).ok_or("there is no such plugin")?;
        settings::resolve(plugin.schema.as_ref(), table).map(|_| ())
    }

    /// After the file was saved: each plugin restarts with its settings. Returns what changed.
    pub(super) async fn apply(
        &self,
        state: &AppState,
        s: &crate::state::SettingsAdmin,
    ) -> ApiResult<Vec<truckbed_settings::SettingChange>> {
        let mut changes = Vec::new();
        for (id, table) in &self.0 {
            let after = saved_table(s, id).await?;
            changes.extend(table_changes(id, &table.secrets, &table.before, &after));
            host(state)?.reload_settings(id).await;
        }
        Ok(changes)
    }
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

/// What one running plugin adds to the app, for the caller.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PluginUiExtensionsDto {
    /// The plugin's id: its routes are at `/api/v1/plugins/{id}/http{route}`.
    pub id: String,
    pub name: String,
    pub slots: Vec<UiSlotDto>,
    pub pages: Vec<UiPageDto>,
    /// Empty unless `plugins.allow_scripts` is on and the plugin's scripts were approved.
    pub scripts: Vec<UiScriptDto>,
    /// Hosts the plugin is approved to contact: pictures it names may come from these (over
    /// `https`) or from its own routes. `*` means any host.
    pub image_hosts: Vec<String>,
}

/// What the caller's running plugins add to the app.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct UiExtensionsView {
    /// By plugin id; each plugin's entries in its manifest's order. Plugins that add nothing
    /// the caller may use are left out.
    pub plugins: Vec<PluginUiExtensionsDto>,
}

/// What the caller's running plugins add to the app: slots, pages and scripts, each listed
/// only when the caller may call its route (the same check as the route itself). Scripts are
/// listed only while `plugins.allow_scripts` is on, for plugins whose scripts were approved.
/// Off, waiting for approval or needing settings: not listed. Plugins turned off on the
/// server: an empty list.
#[utoipa::path(get, path = "/ui/extensions", tag = "plugins",
    responses(
        (status = 200, body = UiExtensionsView),
        (status = 401, description = "Not signed in", body = truckbed_core::ApiErrorBody),
        (status = 403, body = truckbed_core::ApiErrorBody),
    ))]
pub async fn ui_extensions(
    State(state): State<AppState>,
    current: CurrentUser,
) -> Json<UiExtensionsView> {
    let Some(host) = &state.plugins else {
        return Json(UiExtensionsView { plugins: vec![] });
    };
    let allow_scripts = state.plugin_scripts_allowed();
    let user = &current.user;
    let plugins = host
        .running_ui()
        .into_iter()
        .filter_map(|(manifest, granted)| {
            let ui = manifest.ui.as_ref()?;
            let routes = &manifest.routes;
            let may = |path: &str, methods: &[&str]| {
                methods
                    .iter()
                    .all(|method| authorize(routes, method, path, user).is_ok())
            };
            let slots: Vec<UiSlotDto> = if granted.ui {
                ui.slots
                    .iter()
                    .filter(|s| may(&s.route, &["GET", "POST"]))
                    .filter_map(UiSlotDto::from_spec)
                    .collect()
            } else {
                vec![]
            };
            let pages: Vec<UiPageDto> = if granted.ui {
                ui.pages
                    .iter()
                    .filter(|p| may(&p.route, &["GET"]))
                    .map(Into::into)
                    .collect()
            } else {
                vec![]
            };
            let scripts: Vec<UiScriptDto> = if allow_scripts && granted.scripts {
                ui.scripts
                    .iter()
                    .filter(|s| may(&s.route, &["GET"]))
                    .map(Into::into)
                    .collect()
            } else {
                vec![]
            };
            (!slots.is_empty() || !pages.is_empty() || !scripts.is_empty()).then(|| {
                PluginUiExtensionsDto {
                    image_hosts: manifest.capabilities.network.iter().cloned().collect(),
                    id: manifest.id,
                    name: manifest.name,
                    slots,
                    pages,
                    scripts,
                }
            })
        })
        .collect();
    Json(UiExtensionsView { plugins })
}

/// Largest request body a plugin route is sent.
pub const MAX_ROUTE_REQUEST_BYTES: usize = 1 << 20;
/// Largest answer a plugin route may give.
const MAX_ROUTE_RESPONSE_BYTES: usize = 16 << 20;
/// The only request headers a plugin sees: never cookies, `Authorization` or the like.
static ROUTE_REQUEST_HEADERS: [HeaderName; 3] = [
    header::CONTENT_TYPE,
    header::ACCEPT,
    header::ACCEPT_LANGUAGE,
];
/// The only response headers a plugin can set. Everything else (cookies, redirects, CORS,
/// its own security policy) is dropped.
static ROUTE_RESPONSE_HEADERS: [HeaderName; 6] = [
    header::CONTENT_TYPE,
    header::CACHE_CONTROL,
    header::ETAG,
    header::LAST_MODIFIED,
    header::CONTENT_LANGUAGE,
    header::CONTENT_DISPOSITION,
];

/// A plugin's own HTTP route (`provides: ["routes"]`): the request goes to the plugin and
/// its answer comes back, for signed-in accounts only. Which methods and paths exist, and
/// the permission each needs, are in the plugin's manifest (`GET /plugins/{id}`, `routes`);
/// anything else is 404 without the plugin being asked.
///
/// The plugin sees the method, the path below `/http` (as sent), the query (without stream
/// tokens), the `Content-Type`, `Accept` and `Accept-Language` headers, the body and who is
/// calling (id, username, display name, permissions); never cookies or tokens. Its answer
/// keeps only `Content-Type`, `Cache-Control`, `ETag`, `Last-Modified`, `Content-Language`
/// and `Content-Disposition`, and always carries `Content-Security-Policy: sandbox` and
/// `X-Content-Type-Options: nosniff`, so a page it returns can't act as the signed-in viewer.
#[utoipa::path(method(get, post, put, patch, delete), path = "/plugins/{id}/http/{path}", tag = "plugins",
    params(
        ("id" = String, Path, description = "Plugin id"),
        ("path" = String, Path, description = "The route's path without its leading `/` (it can contain `/`)"),
    ),
    request_body(content = crate::dto::BinaryBody, content_type = "*/*", description = "Passed to the plugin as it is, up to 1 MiB"),
    responses(
        (status = 200, description = "The plugin's answer: any status from 200 to 599 except redirects, with the body and content type it chose", content_type = "*/*", body = crate::dto::BinaryBody),
        (status = 401, description = "Not signed in", body = truckbed_core::ApiErrorBody),
        (status = 403, description = "The route needs a permission the caller's role doesn't hold", body = truckbed_core::ApiErrorBody),
        (status = 404, description = "No such plugin, or a method and path its manifest doesn't list", body = truckbed_core::ApiErrorBody),
        (status = 413, description = "The body is larger than 1 MiB", body = truckbed_core::ApiErrorBody),
        (status = 502, description = "`plugin_failed`: the plugin returned an error, crashed, ran out of time or gave an answer it may not (a redirect, more than 16 MiB)", body = truckbed_core::ApiErrorBody),
        (status = 503, description = "`plugin_unavailable`: it's off, waits for approval, needs settings, or was turned off or restarted before it answered; `plugin_busy`: it was busy for too long; `plugins_disabled`", body = truckbed_core::ApiErrorBody),
    ))]
pub async fn plugin_http(
    State(state): State<AppState>,
    current: CurrentUser,
    method: Method,
    uri: Uri,
    Path((id, _path)): Path<(String, String)>,
    headers: HeaderMap,
    body: Body,
) -> ApiResult<Response> {
    let host = host(&state)?;
    let not_found = || ApiError::not_found("plugin route");
    let (routes, plugin_state) = host
        .routes(&id)
        .ok_or_else(|| ApiError::not_found("plugin"))?;
    // The path as sent (still percent-encoded): the manifest's paths are matched against it,
    // and the plugin gets it as it is.
    let path = route_path(uri.path()).ok_or_else(not_found)?;
    authorize(&routes, method.as_str(), &path, &current.user)?;
    if plugin_state != PluginState::Enabled {
        return Err(unavailable(plugin_state));
    }
    let body = axum::body::to_bytes(body, MAX_ROUTE_REQUEST_BYTES)
        .await
        .map_err(|_| {
            ApiError::new(
                StatusCode::PAYLOAD_TOO_LARGE,
                "payload_too_large",
                format!(
                    "plugin routes accept at most {} MiB",
                    MAX_ROUTE_REQUEST_BYTES >> 20
                ),
            )
        })?;
    let user = &current.user;
    let request = RouteRequest {
        method: method.as_str().to_owned(),
        path,
        query: route_query(uri.query()),
        headers: ROUTE_REQUEST_HEADERS
            .iter()
            .flat_map(|name| {
                headers.get_all(name).iter().filter_map(|v| {
                    v.to_str()
                        .ok()
                        .map(|v| (name.as_str().to_owned(), v.to_owned()))
                })
            })
            .collect(),
        body: body.to_vec(),
        caller: RouteCaller {
            user_id: user.id,
            username: user.username.clone(),
            display_name: user.display_name.clone(),
            permissions: Permission::ALL
                .iter()
                .filter(|p| user.can(**p))
                .map(|p| p.as_str().to_owned())
                .collect(),
        },
    };
    let answer = host.handle_http(&id, request).await.map_err(|e| match e {
        RouteError::NotFound(_) => ApiError::not_found("plugin"),
        RouteError::Unavailable(state) => unavailable(state),
        RouteError::Busy => ApiError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "plugin_busy",
            "the plugin is busy; try again in a moment",
        ),
        RouteError::Failed(CallError::Plugin(message)) => {
            plugin_failed(format!("the plugin couldn't answer: {message}"))
        }
        RouteError::Failed(e) => plugin_failed(e.to_string()),
    })?;
    route_response(answer)
}

/// Whether `user` may call `method` on `path` of a plugin with these routes: the route that
/// answers it (404 when none does), and the permission it needs (403). Plugin routes and the
/// UI extensions list (`GET /ui/extensions`) both decide with this.
fn authorize<'a>(
    routes: &'a [RouteSpec],
    method: &str,
    path: &str,
    user: &User,
) -> ApiResult<&'a RouteSpec> {
    let not_found = || ApiError::not_found("plugin route");
    let route =
        truckbed_plugin_host::manifest::find_route(routes, method, path).ok_or_else(not_found)?;
    if let Some(permission) = &route.permission {
        let permission: Permission = permission.parse().map_err(|_| not_found())?;
        crate::state::require(user, permission)?;
    }
    Ok(route)
}

fn plugin_failed(message: String) -> ApiError {
    ApiError::new(StatusCode::BAD_GATEWAY, "plugin_failed", message)
}

fn unavailable(state: PluginState) -> ApiError {
    let why = match state {
        PluginState::Disabled => "the plugin is turned off",
        PluginState::NeedsApproval => "the plugin waits for an admin to approve its update",
        PluginState::Misconfigured => "the plugin's settings need attention",
        PluginState::Enabled => "the plugin was restarted; try again",
    };
    ApiError::new(StatusCode::SERVICE_UNAVAILABLE, "plugin_unavailable", why)
}

/// The part of `/…/plugins/{id}/http/<rest>` after `/http`, as sent. `None` for a path with
/// `.` or `..` segments or an encoded slash or backslash, which a plugin might resolve into
/// another route than the one whose permission was checked.
fn route_path(full: &str) -> Option<String> {
    let (_, after) = full.split_once("/plugins/")?;
    let (_, rest) = after.split_once('/')?;
    let rest = rest.strip_prefix("http")?;
    if !rest.starts_with('/') {
        return None;
    }
    let safe = rest[1..].split('/').all(|segment| {
        let decoded = percent_decode(segment);
        decoded != "." && decoded != ".." && !decoded.contains(['/', '\\'])
    });
    safe.then(|| rest.to_owned())
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = |b: u8| (b as char).to_digit(16);
        match (bytes[i], bytes.get(i + 1), bytes.get(i + 2)) {
            (b'%', Some(&h), Some(&l)) if hex(h).is_some() && hex(l).is_some() => {
                out.push((hex(h).unwrap_or(0) * 16 + hex(l).unwrap_or(0)) as u8);
                i += 3;
            }
            (b, _, _) => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The query as sent, without stream tokens (`st=`).
fn route_query(query: Option<&str>) -> String {
    query
        .unwrap_or_default()
        .split('&')
        .filter(|pair| !pair.is_empty() && *pair != "st" && !pair.starts_with("st="))
        .collect::<Vec<_>>()
        .join("&")
}

/// The plugin's answer as the caller gets it: checked, filtered, sandboxed.
fn route_response(answer: RouteResponse) -> ApiResult<Response> {
    let status = StatusCode::from_u16(answer.status)
        .ok()
        .filter(|s| (200..600).contains(&s.as_u16()) && !s.is_redirection())
        .ok_or_else(|| {
            plugin_failed(format!(
                "the plugin answered with status {}, which routes can't use",
                answer.status
            ))
        })?;
    if answer.body.len() > MAX_ROUTE_RESPONSE_BYTES {
        return Err(plugin_failed(format!(
            "the plugin's answer is larger than {} MiB",
            MAX_ROUTE_RESPONSE_BYTES >> 20
        )));
    }
    let mut headers = HeaderMap::new();
    for (name, value) in &answer.headers {
        let (Ok(name), Ok(value)) = (
            HeaderName::from_bytes(name.as_bytes()),
            HeaderValue::from_str(value),
        ) else {
            continue;
        };
        if ROUTE_RESPONSE_HEADERS.contains(&name) {
            headers.append(name, value);
        }
    }
    // No access to the app's origin (scripts, cookies, storage), even opened in a tab.
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static("sandbox"),
    );
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    Ok((status, headers, answer.body).into_response())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slot_names_are_the_hosts() {
        let names: Vec<&str> = UiSlotName::ALL.iter().map(|n| n.as_str()).collect();
        assert_eq!(names, truckbed_plugin_host::manifest::UI_SLOTS);
        for name in UiSlotName::ALL {
            assert_eq!(
                serde_json::to_value(name).unwrap(),
                serde_json::Value::String(name.as_str().into())
            );
        }
    }

    #[test]
    fn route_paths_are_taken_as_sent() {
        let path = |p: &str| route_path(p);
        assert_eq!(
            path("/plugins/seerr/http/search").as_deref(),
            Some("/search")
        );
        assert_eq!(
            path("/api/v1/plugins/seerr/http/a/b%20c").as_deref(),
            Some("/a/b%20c")
        );
        assert_eq!(path("/plugins/seerr/http/").as_deref(), Some("/"));
        assert_eq!(path("/plugins/seerr/httpx/a"), None);
        assert_eq!(path("/plugins/seerr/enable"), None);
        // Segments a plugin might resolve elsewhere.
        for bad in [
            "/plugins/p/http/a/../admin",
            "/plugins/p/http/a/./b",
            "/plugins/p/http/a/%2e%2E/admin",
            "/plugins/p/http/a/.%2e",
            "/plugins/p/http/a%2Fb",
            "/plugins/p/http/a%5cb",
        ] {
            assert_eq!(path(bad), None, "{bad}");
        }
    }

    #[test]
    fn stream_tokens_stay_out_of_the_query() {
        assert_eq!(route_query(None), "");
        assert_eq!(route_query(Some("q=a+b&st=secret&x=%26")), "q=a+b&x=%26");
        assert_eq!(route_query(Some("st&first=1&last=st")), "first=1&last=st");
    }

    #[test]
    fn answers_are_checked_and_sandboxed() {
        let answer = |status: u16, headers: &[(&str, &str)], body: Vec<u8>| RouteResponse {
            status,
            headers: headers
                .iter()
                .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
                .collect(),
            body,
        };
        for bad in [0, 100, 199, 301, 302, 304, 399, 600, 999] {
            let err = route_response(answer(bad, &[], vec![])).unwrap_err();
            assert_eq!(err.code(), "plugin_failed", "{bad}");
        }
        let err =
            route_response(answer(200, &[], vec![0; MAX_ROUTE_RESPONSE_BYTES + 1])).unwrap_err();
        assert_eq!(err.code(), "plugin_failed");

        let ok = route_response(answer(
            418,
            &[
                ("Content-Type", "text/html"),
                ("set-cookie", "a=b"),
                ("location", "/"),
                ("content-security-policy", "default-src *"),
                ("x-content-type-options", "sniff"),
                ("access-control-allow-origin", "*"),
                ("etag", "\"1\""),
                ("bad header", "x"),
            ],
            b"hi".to_vec(),
        ))
        .unwrap();
        assert_eq!(ok.status(), StatusCode::IM_A_TEAPOT);
        let mut names: Vec<&str> = ok.headers().keys().map(HeaderName::as_str).collect();
        names.sort_unstable();
        assert_eq!(
            names,
            [
                "content-security-policy",
                "content-type",
                "etag",
                "x-content-type-options"
            ]
        );
        assert_eq!(ok.headers()[header::CONTENT_SECURITY_POLICY], "sandbox");
        assert_eq!(ok.headers()[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
    }
}
