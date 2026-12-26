//! Viewing and changing server settings. Each section is in a settings area
//! ([`SettingsRegistry::area`]), and an account sees and changes the sections of the areas its
//! role holds. The dashboard renders its forms from the JSON Schema returned here, so new
//! settings need no UI work. Every change is recorded in the settings audit log; saves carry
//! the section's version so two admins can't silently overwrite each other.

use std::collections::BTreeMap;
use std::path::Path as FsPath;

use axum::extract::{FromRef, FromRequestParts, State};
use axum::http::request::Parts;
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use utoipa::{IntoParams, ToSchema};

use truckbed_core::model::{Permission, SettingsAreas};
use truckbed_db::audit::AuditAction;
use truckbed_db::users::User;
use truckbed_settings::{SettingChange, SettingsRegistry};

use super::plugins;
use crate::error::{ApiError, ApiResult};
use crate::extract::{Json, Path, Query};
use crate::state::{
    AnyArea, AppState, CurrentUser, ServerArea, SettingsAdmin, require, require_any_area,
    require_area,
};

/// The settings the caller may see and change: `schema`, `values`, `versions` and
/// `envOverrides` hold the sections of the settings areas their role holds.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SettingsView {
    /// JSON Schema of the caller's sections: titles, help text (`title`, `description`),
    /// defaults, types, and the extensions `x-restart`, `x-rescan`, `x-secret`, `x-secret-for`,
    /// `x-advanced`, `x-category`, `x-docs` and `x-env`. A section's `x-area` is the settings
    /// area it is in.
    #[schema(value_type = Object)]
    pub schema: Value,
    /// Saved values (config file and environment), by section. Secrets read `"********"`.
    #[schema(value_type = Object)]
    pub values: Value,
    /// `section.key` of settings set by environment variables: they can't be changed here.
    /// Those of plugins (`plugin.<id>.key`) are for accounts with `manage_plugins`.
    pub env_overrides: Vec<String>,
    /// Saved values differ from the ones the server is running with, in any section.
    pub restart_required: bool,
    /// Version of each section's saved values. Send it as `If-Match` when saving.
    pub versions: BTreeMap<String, String>,
    /// `POST /system/restart` works on this server, for accounts with the `server` area.
    pub can_restart: bool,
    /// A setting marked `x-rescan` changed since every library's metadata was last
    /// refreshed: titles already in the libraries still show the old details. Cleared by
    /// `POST /libraries/scan?refreshMetadata=true`.
    pub metadata_refresh_suggested: bool,
}

/// One changed setting in the audit log.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SettingChangeDto {
    pub section: String,
    pub key: String,
    /// Old value (`null`: the default). Secrets read `"********"`.
    #[schema(value_type = Object)]
    pub from: Value,
    #[schema(value_type = Object)]
    pub to: Value,
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SettingsAuditEntry {
    pub id: i64,
    pub at: i64,
    /// `null` once the account is deleted; `username` still says who it was.
    pub user_id: Option<i64>,
    pub username: String,
    /// `save` or `import`.
    pub action: String,
    pub changes: Vec<SettingChangeDto>,
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct AuditParams {
    /// At most this many entries (default 50, max 200).
    pub limit: Option<i64>,
    /// Entries older than this id, for paging.
    pub before: Option<i64>,
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ImportSettingsRequest {
    /// A `truckbed.toml` document, as from `GET /settings/export`.
    pub toml: String,
}

/// What one caller sees of the settings: the sections of the areas their role holds, and the
/// plugins' tables when they manage plugins.
#[derive(Clone, Copy)]
struct Scope {
    areas: SettingsAreas,
    plugins: bool,
}

impl Scope {
    fn of(user: &User) -> Self {
        Self {
            areas: user.permissions.settings,
            plugins: user.can(Permission::ManagePlugins),
        }
    }

    /// `section` is a section's key, or `plugin.<id>`. One this server doesn't know (from a
    /// later or an earlier version) is in no area, so only holders of all of them see it.
    fn sees(self, registry: &SettingsRegistry, section: &str) -> bool {
        match registry.area(section) {
            Some(area) => self.areas.has(area),
            None if section.split('.').next() == Some(plugins::TABLE) => self.plugins,
            None => self.areas == SettingsAreas::ALL,
        }
    }
}

/// The signed-in user and the `{section}` of the path, whose settings area they must hold. A
/// section there isn't has no area, and the handler says so (404) to holders of any.
#[derive(Debug)]
pub struct SectionManager {
    user: CurrentUser,
    section: String,
}

impl<S> FromRequestParts<S> for SectionManager
where
    S: Send + Sync,
    AppState: FromRef<S>,
{
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let user = CurrentUser::from_request_parts(parts, state).await?;
        let Path(section) = Path::<String>::from_request_parts(parts, state).await?;
        let settings = &AppState::from_ref(state).settings;
        match settings.as_ref().and_then(|s| s.registry.area(&section)) {
            Some(area) => require_area(&user.user, area)?,
            None => require_any_area(&user.user)?,
        }
        Ok(Self { user, section })
    }
}

fn admin(state: &AppState) -> ApiResult<&SettingsAdmin> {
    state.settings.as_ref().ok_or_else(|| {
        ApiError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "settings_unavailable",
            "settings can't be managed on this server",
        )
    })
}

async fn view(
    state: &AppState,
    s: &SettingsAdmin,
    saved: &truckbed_settings::Settings,
    scope: Scope,
) -> ApiResult<SettingsView> {
    let sees = |section: &str| scope.sees(&s.registry, section);
    let mut values = saved.to_json();
    let metadata_refresh_suggested =
        truckbed_db::meta::flag(&state.db, truckbed_db::meta::METADATA_REFRESH_SUGGESTED).await?;
    let restart_required = s.registry.restart_pending(&values, &s.running);
    let mut schema = s.registry.json_schema();
    for sections in [Some(&mut values), schema.get_mut("properties")] {
        if let Some(Value::Object(sections)) = sections {
            sections.retain(|section, _| sees(section));
        }
    }
    let mut versions = s.registry.versions(saved);
    versions.retain(|section, _| sees(section));
    let mut env_overrides = s.registry.env_overrides();
    env_overrides.retain(|key| {
        key.rsplit_once('.')
            .is_some_and(|(section, _)| sees(section))
    });
    Ok(SettingsView {
        schema,
        restart_required,
        values: s.registry.redact(values),
        env_overrides,
        versions,
        can_restart: state.lifecycle.can_restart,
        metadata_refresh_suggested,
    })
}

/// 400 `secret_required`: the address a secret is sent to changed, and the request doesn't
/// bring the secret again (a saved one), or as it is set (one from an environment variable).
pub(crate) fn secret_required(message: impl Into<String>) -> ApiError {
    ApiError::new(StatusCode::BAD_REQUEST, "secret_required", message)
}

fn invalid(e: truckbed_settings::SettingsError) -> ApiError {
    use truckbed_settings::SettingsError as E;
    match e {
        E::UnknownSection(_) => ApiError::not_found("settings section"),
        E::Io(e) => ApiError::internal(e),
        e @ (E::SecretRequired { .. } | E::SecretFromEnvironment { .. }) => {
            secret_required(e.to_string())
        }
        e => ApiError::new(StatusCode::BAD_REQUEST, "invalid_settings", e.to_string()),
    }
}

/// 500 `config_unreadable`: the server's own config file can't be used, whatever the request
/// asks. The message says where the file is broken and never what it has there, which can be a
/// secret in the wrong place; the server log has the reason.
fn unreadable(registry: &SettingsRegistry, e: &truckbed_settings::SettingsError) -> ApiError {
    use truckbed_settings::SettingsError as E;
    tracing::error!("the config file can't be used: {e}");
    let place = match e {
        E::Invalid { section, .. } => Some(format!("a value in [{section}] can't be used")),
        E::Load(said) => toml_position(said).or_else(|| named_setting(registry, said)),
        _ => None,
    };
    let place = place.unwrap_or_else(|| "the server log says why".into());
    ApiError::new(
        StatusCode::INTERNAL_SERVER_ERROR,
        "config_unreadable",
        format!("the server's config file is broken: {place}"),
    )
}

/// Where the TOML parser stopped, out of its message.
fn toml_position(said: &str) -> Option<String> {
    let (line, rest) = said
        .strip_prefix("TOML parse error at line ")?
        .split_once(", column ")?;
    let column = rest.split(|c: char| !c.is_ascii_digit()).next()?;
    let (line, column): (u32, u32) = (line.parse().ok()?, column.parse().ok()?);
    Some(format!(
        "it isn't valid TOML at line {line}, column {column}"
    ))
}

/// The setting whose value doesn't fit, out of a message that ends in `for key
/// "default.<section>.<key>" in <file>`. Only a name the registry has is taken, so nothing
/// else of the message gets through.
fn named_setting(registry: &SettingsRegistry, said: &str) -> Option<String> {
    let (_, key) = said.rsplit_once(" for key \"")?;
    let mut path = key.split_once('"')?.0.split('.').skip(1);
    let (section, field) = (path.next()?, path.next());
    let schema = registry.json_schema();
    let section_schema = schema["properties"].get(section)?;
    let known = field.filter(|field| section_schema["properties"].get(field).is_some());
    Some(match known {
        Some(field) => format!("the value of `{section}.{field}` can't be used"),
        None => format!("[{section}] can't be used"),
    })
}

/// Runs `read` on the settings registry and the config file; what it can't read there is
/// [`unreadable`].
async fn read_config<T: Send + 'static>(
    s: &SettingsAdmin,
    read: impl FnOnce(&SettingsRegistry, &FsPath) -> Result<T, truckbed_settings::SettingsError>
    + Send
    + 'static,
) -> ApiResult<T> {
    let registry = s.registry.clone();
    let path = s.config_file.clone();
    tokio::task::spawn_blocking(move || {
        read(&registry, &path).map_err(|e| unreadable(&registry, &e))
    })
    .await
    .map_err(ApiError::internal)?
}

async fn load_saved(s: &SettingsAdmin) -> ApiResult<truckbed_settings::Settings> {
    read_config(s, |registry, path| Ok(registry.load(Some(path))?.settings)).await
}

/// Puts settings that apply without a restart into effect (the sign-in policy, the
/// playback settings, whether plugin scripts may load).
fn apply_live(state: &AppState, s: &SettingsAdmin, saved: &truckbed_settings::Settings) {
    if let Some(policy) = s.account_policy {
        match policy(saved) {
            Ok(policy) => state.accounts.set_policy(policy),
            Err(e) => tracing::error!("saved account settings can't be applied: {e}"),
        }
    }
    if let Some(policy) = s.playback_policy {
        state.playbacks.set_policy(policy(saved));
    }
    if let Some(allowed) = s.allow_plugin_scripts {
        state
            .allow_plugin_scripts
            .store(allowed(saved), std::sync::atomic::Ordering::Relaxed);
    }
}

/// Refuses a save that sends fields environment variables set. `prefix` is the table's
/// part of their `section.key` names, e.g. `transcoding.` or `plugin.<id>.`.
pub(crate) fn reject_env_overrides(
    s: &SettingsAdmin,
    prefix: &str,
    values: &Map<String, Value>,
) -> ApiResult<()> {
    let overridden: Vec<String> = s
        .registry
        .env_overrides()
        .into_iter()
        .filter(|k| {
            k.strip_prefix(prefix)
                .is_some_and(|field| values.contains_key(field))
        })
        .collect();
    if overridden.is_empty() {
        return Ok(());
    }
    Err(ApiError::bad_request(format!(
        "set by environment variables, change them there: {}",
        overridden.join(", ")
    )))
}

/// Checks the request's `If-Match` against the table's `current` version: 412
/// `settings_changed` when someone else saved since. No header, or `*`, always matches.
/// `table` names it in the message, e.g. `transcoding` or `plugin.<id>`.
pub(crate) fn check_if_match(headers: &HeaderMap, current: &str, table: &str) -> ApiResult<()> {
    let Some(expected) = headers.get(header::IF_MATCH).and_then(|v| v.to_str().ok()) else {
        return Ok(());
    };
    let expected = expected.trim().trim_matches('"');
    if expected != "*" && expected != current {
        return Err(ApiError::new(
            StatusCode::PRECONDITION_FAILED,
            "settings_changed",
            format!("[{table}] was changed by someone else since you loaded it"),
        ));
    }
    Ok(())
}

/// Records `changes` (already masked) in the settings audit log, if there are any.
pub(crate) async fn record_changes(
    state: &AppState,
    user: &CurrentUser,
    action: AuditAction,
    changes: &[truckbed_settings::SettingChange],
) -> ApiResult<()> {
    if changes.is_empty() {
        return Ok(());
    }
    let json = serde_json::to_string(changes).map_err(ApiError::internal)?;
    truckbed_db::audit::record(&state.db, user.user.id, &user.user.username, action, &json).await?;
    for c in changes {
        tracing::info!(user = %user.user.username, setting = %format!("{}.{}", c.section, c.key), "setting changed");
    }
    Ok(())
}

/// Records `changes`, if there are any, and notes when existing titles need a metadata
/// refresh to show them.
async fn audit(
    state: &AppState,
    s: &SettingsAdmin,
    user: &CurrentUser,
    action: AuditAction,
    changes: &[SettingChange],
) -> ApiResult<()> {
    record_changes(state, user, action, changes).await?;
    if !changes.is_empty()
        && s.registry.needs_metadata_refresh(changes)
        && !truckbed_db::libraries::list(&state.db).await?.is_empty()
    {
        truckbed_db::meta::set(
            &state.db,
            truckbed_db::meta::METADATA_REFRESH_SUGGESTED,
            "1",
        )
        .await?;
    }
    Ok(())
}

/// The settings of the caller's areas: schema, saved values and what's set by environment
/// variables. Needs a settings area, whichever it is.
#[utoipa::path(get, path = "/settings", tag = "settings",
    responses(
        (status = 200, body = SettingsView),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, description = "Your role has no settings area", body = truckbed_core::ApiErrorBody),
        (status = 500, description = "`config_unreadable`: the server's config file is broken, and the `message` says where", body = truckbed_core::ApiErrorBody),
        (status = 503, description = "`settings_unavailable`", body = truckbed_core::ApiErrorBody),
    ))]
pub async fn get_settings(
    State(state): State<AppState>,
    AnyArea(user): AnyArea,
) -> ApiResult<Json<SettingsView>> {
    let s = admin(&state)?;
    let saved = load_saved(s).await?;
    Ok(Json(view(&state, s, &saved, Scope::of(&user.user)).await?))
}

/// Changes settings of one section and saves them to the config file. Fields set to `null`
/// go back to their defaults; fields not sent are unchanged. Values are validated first.
/// Settings marked `x-restart` apply after a restart. Needs the section's settings area
/// (`x-area` in its schema).
///
/// Send the section's version from `GET /settings` as `If-Match`: if someone else saved the
/// section since, nothing is written and the answer is 412 `settings_changed`.
#[utoipa::path(put, path = "/settings/{section}", tag = "settings",
    params(
        ("section" = String, Path, description = "Section key, e.g. `transcoding`"),
        ("If-Match" = Option<String>, Header, description = "The section's version from `GET /settings`"),
    ),
    request_body(content = std::collections::HashMap<String, serde_json::Value>, description = "Fields to set"),
    responses(
        (status = 200, body = SettingsView),
        (status = 400, description = "Invalid value, or `secret_required`: the save changes where a secret is sent (its `x-secret-for` settings, e.g. the mail server) and doesn't bring a saved secret again or clear it, or doesn't bring one an environment variable sets as it is set", body = truckbed_core::ApiErrorBody),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, description = "Your role doesn't have the section's settings area", body = truckbed_core::ApiErrorBody),
        (status = 404, body = truckbed_core::ApiErrorBody),
        (status = 412, description = "Changed by someone else since it was loaded", body = truckbed_core::ApiErrorBody),
        (status = 500, description = "`config_unreadable`: the server's config file is broken, and the `message` says where", body = truckbed_core::ApiErrorBody),
        (status = 503, description = "`settings_unavailable`", body = truckbed_core::ApiErrorBody),
    ))]
pub async fn put_section(
    State(state): State<AppState>,
    SectionManager { user, section }: SectionManager,
    headers: HeaderMap,
    Json(values): Json<Map<String, Value>>,
) -> ApiResult<Json<SettingsView>> {
    let s = admin(&state)?;
    reject_env_overrides(s, &format!("{section}."), &values)?;
    let _guard = s.write_lock.lock().await;
    let before = load_saved(s).await?;
    if headers.contains_key(header::IF_MATCH) {
        let versions = s.registry.versions(&before);
        let current = versions
            .get(&section)
            .ok_or_else(|| ApiError::not_found("settings section"))?;
        check_if_match(&headers, current, &section)?;
    }
    let path = s.config_file.clone();
    let registry = s.registry.clone();
    let saved =
        tokio::task::spawn_blocking(move || registry.save_section(&path, &section, &values))
            .await
            .map_err(ApiError::internal)?
            .map_err(invalid)?;
    apply_live(&state, s, &saved.settings);
    let changes = s.registry.diff(&before, &saved.settings);
    audit(&state, s, &user, AuditAction::Save, &changes).await?;
    let scope = Scope::of(&user.user);
    Ok(Json(view(&state, s, &saved.settings, scope).await?))
}

/// Recent changes to the server settings, newest first: who changed what, and when. Needs a
/// settings area, whichever it is, and holds the changes to the sections of the caller's areas;
/// those to plugins' settings are for accounts with `manage_plugins`.
#[utoipa::path(get, path = "/settings/audit", tag = "settings", params(AuditParams),
    responses(
        (status = 200, body = [SettingsAuditEntry]),
        (status = 400, body = truckbed_core::ApiErrorBody),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, description = "Your role has no settings area", body = truckbed_core::ApiErrorBody),
        (status = 503, description = "`settings_unavailable`", body = truckbed_core::ApiErrorBody),
    ))]
pub async fn audit_log(
    State(state): State<AppState>,
    AnyArea(user): AnyArea,
    Query(params): Query<AuditParams>,
) -> ApiResult<Json<Vec<SettingsAuditEntry>>> {
    /// Entries read from the database at a time.
    const BATCH: usize = 200;
    let s = admin(&state)?;
    let scope = Scope::of(&user.user);
    let limit = params.limit.unwrap_or(50).clamp(1, BATCH as i64) as usize;
    let (mut entries, mut before) = (Vec::new(), params.before);
    // An entry without a change the caller sees isn't theirs to see, so older ones are read
    // until the page is full.
    loop {
        let batch = truckbed_db::audit::list(&state.db, BATCH as i64, before).await?;
        let more = batch.len() == BATCH;
        before = batch.last().map(|e| e.id);
        for e in batch {
            let mut changes: Vec<SettingChangeDto> =
                serde_json::from_str(&e.changes).unwrap_or_default();
            changes.retain(|c| scope.sees(&s.registry, &c.section));
            if changes.is_empty() {
                continue;
            }
            entries.push(SettingsAuditEntry {
                id: e.id,
                at: e.at,
                user_id: e.user_id,
                username: e.username,
                action: e.action.as_str().to_owned(),
                changes,
            });
            if entries.len() == limit {
                return Ok(Json(entries));
            }
        }
        if !more {
            return Ok(Json(entries));
        }
    }
}

/// The config file's settings as a `truckbed.toml`, for backups: only settings changed from
/// their defaults. Secrets (API keys, passwords) and settings from environment variables are
/// left out. Needs a settings area, whichever it is, and holds the sections of the caller's
/// areas; plugins' settings are in it for accounts with `manage_plugins`.
#[utoipa::path(get, path = "/settings/export", tag = "settings",
    responses(
        (status = 200, description = "truckbed-settings.toml", content_type = "application/toml"),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, description = "Your role has no settings area", body = truckbed_core::ApiErrorBody),
        (status = 500, description = "`config_unreadable`: the server's config file is broken, and the `message` says where", body = truckbed_core::ApiErrorBody),
        (status = 503, description = "`settings_unavailable`", body = truckbed_core::ApiErrorBody),
    ))]
pub async fn export(State(state): State<AppState>, AnyArea(user): AnyArea) -> ApiResult<Response> {
    let s = admin(&state)?;
    let scope = Scope::of(&user.user);
    let part = if scope.areas == SettingsAreas::ALL && scope.plugins {
        ""
    } else {
        "# Only the settings your role lets you manage are included.\n"
    };
    let header_text = format!(
        "# TruckBed settings, exported from \"{}\" ({}).\n# Only settings changed from their \
         defaults. Secrets and settings from environment variables are not included.\n{part}\n",
        state.server_name,
        truckbed_core::SERVER_VERSION
    );
    let plugin_secret = plugins::export_secret(&state);
    let text = read_config(s, move |registry, path| {
        // A file with a value the server can't use would be a backup no import takes.
        registry.load(Some(path))?;
        registry.export(
            path,
            &|section| scope.sees(registry, section),
            // A table without a field that may be shown is left out.
            &|id, field| !scope.plugins || plugin_secret(id, field),
        )
    })
    .await?;
    let body = header_text + &text;
    Ok((
        [
            (header::CONTENT_TYPE, "application/toml; charset=utf-8"),
            (
                header::CONTENT_DISPOSITION,
                "attachment; filename=\"truckbed-settings.toml\"",
            ),
        ],
        body,
    )
        .into_response())
}

/// Refuses a file with anything the caller couldn't save on its own page: 403 for a section
/// outside their areas, and for plugins' tables without `manage_plugins`. Then 400 for a
/// section this server doesn't have, in the words for a body's field no request has.
fn check_import(
    s: &SettingsAdmin,
    user: &User,
    file: &BTreeMap<String, Map<String, Value>>,
) -> ApiResult<()> {
    let mut unknown = None;
    for section in file.keys() {
        let allowed = match s.registry.area(section) {
            Some(area) => require_area(user, area),
            None if section == plugins::TABLE => require(user, Permission::ManagePlugins),
            None => {
                unknown = unknown.or(Some(section));
                continue;
            }
        };
        allowed.map_err(|e| ApiError::forbidden(format!("[{section}]: {}", e.message())))?;
    }
    match unknown {
        None => Ok(()),
        Some(section) => Err(ApiError::bad_request(format!(
            "unknown field `{section}`: this request doesn't take it"
        ))),
    }
}

/// Applies an exported settings file: every value in it is saved; settings it doesn't
/// mention are kept. The whole file is validated first, so a bad value changes nothing.
///
/// Needs a settings area, and the area of every section in the file: one with any other
/// section is refused whole, with 403 and a message naming the section. `[plugin.<id>]` tables
/// need `manage_plugins` and are checked like `PUT /plugins/{id}/settings`.
#[utoipa::path(post, path = "/settings/import", tag = "settings", request_body = ImportSettingsRequest,
    responses(
        (status = 200, body = SettingsView),
        (status = 400, description = "Not a valid settings file, one with a section this server doesn't have (the `message` names it), or `secret_required` as for `PUT /settings/{section}`", body = truckbed_core::ApiErrorBody),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, description = "The file has a section your role can't change", body = truckbed_core::ApiErrorBody),
        (status = 404, description = "The file has settings of a plugin this server doesn't have", body = truckbed_core::ApiErrorBody),
        (status = 500, description = "`config_unreadable`: the server's config file is broken, and the `message` says where", body = truckbed_core::ApiErrorBody),
        (status = 503, description = "`settings_unavailable`, or `plugins_disabled`: the file has a plugin's settings and plugins are turned off", body = truckbed_core::ApiErrorBody),
    ))]
pub async fn import(
    State(state): State<AppState>,
    AnyArea(user): AnyArea,
    Json(req): Json<ImportSettingsRequest>,
) -> ApiResult<Json<SettingsView>> {
    let s = admin(&state)?;
    if req.toml.len() > 1 << 20 {
        return Err(ApiError::bad_request("settings file is too large"));
    }
    let file = s.registry.read_import(&req.toml).map_err(invalid)?;
    check_import(s, &user.user, &file)?;
    let _guard = s.write_lock.lock().await;
    let before = load_saved(s).await?;
    let ids = file.get(plugins::TABLE).into_iter().flat_map(Map::keys);
    let tables = plugins::ImportedTables::new(&state, s, ids).await?;
    let path = s.config_file.clone();
    let registry = s.registry.clone();
    let (saved, tables) = tokio::task::spawn_blocking(move || {
        let saved = registry.import(
            &path,
            &file,
            &|id, field| tables.is_secret(id, field),
            &|id, table| tables.check(id, table),
        );
        saved.map(|saved| (saved, tables))
    })
    .await
    .map_err(ApiError::internal)?
    .map_err(invalid)?;
    apply_live(&state, s, &saved.settings);
    let mut changes = s.registry.diff(&before, &saved.settings);
    changes.extend(tables.apply(&state, s).await?);
    audit(&state, s, &user, AuditAction::Import, &changes).await?;
    let scope = Scope::of(&user.user);
    Ok(Json(view(&state, s, &saved.settings, scope).await?))
}

/// Restarts the server, to apply settings that need it. Open connections get the shutdown
/// grace period; playback resumes when players reconnect. Needs the `server` settings area.
#[utoipa::path(post, path = "/system/restart", tag = "system",
    responses(
        (status = 202, description = "Restarting"),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, body = truckbed_core::ApiErrorBody),
        (status = 503, description = "This server can't restart itself", body = truckbed_core::ApiErrorBody),
    ))]
pub async fn restart(
    State(state): State<AppState>,
    ServerArea(user): ServerArea,
) -> ApiResult<StatusCode> {
    if !state.lifecycle.can_restart {
        return Err(ApiError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "restart_unavailable",
            "this server can't restart itself",
        ));
    }
    tracing::warn!(user = %user.user.username, "restart requested from the dashboard");
    // Answer first; the restart begins once the response is on its way.
    let state = state.clone();
    tokio::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        state.lifecycle.request_restart();
    });
    Ok(StatusCode::ACCEPTED)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Whatever the settings say of a broken file, the answer has a place in it at most.
    #[test]
    fn a_broken_config_file_is_never_quoted() {
        use truckbed_settings::SettingsError as E;

        #[derive(Default, Serialize, Deserialize, schemars::JsonSchema)]
        #[serde(default)]
        struct Demo {
            /// A number.
            count: u32,
        }
        impl truckbed_settings::SettingsSection for Demo {
            const KEY: &'static str = "demo";
            const TITLE: &'static str = "Demo";
            const AREA: truckbed_core::model::SettingsArea =
                truckbed_core::model::SettingsArea::Server;
        }
        let mut registry = SettingsRegistry::new();
        registry.register::<Demo>();

        let log = "the server log says why";
        let refused = E::Invalid {
            section: "demo",
            message: "`hunter2` is no number".into(),
        };
        let load = |said: &str| E::Load(said.into());
        for (error, place) in [
            (refused, "a value in [demo] can't be used"),
            (
                load("TOML parse error at line 3, column 14: hunter2: in x.toml TOML file"),
                "it isn't valid TOML at line 3, column 14",
            ),
            (load("TOML parse error at line hunter2, column 1"), log),
            (
                load("found string \"hunter2\" for key \"default.demo.count\" in x.toml"),
                "the value of `demo.count` can't be used",
            ),
            (
                load("found hunter2 for key \"default.demo.hunter2\" in x.toml"),
                "[demo] can't be used",
            ),
            (
                load("found x for key \"default.hunter2.count\" in x.toml"),
                log,
            ),
            (load("hunter2"), log),
            (E::File("hunter2".into()), log),
            (E::Io(std::io::Error::other("hunter2")), log),
        ] {
            let answer = unreadable(&registry, &error);
            assert_eq!(answer.code(), "config_unreadable");
            let message = format!("the server's config file is broken: {place}");
            assert_eq!(answer.message(), message, "{error}");
        }
    }

    #[test]
    fn if_match_compares_the_version() {
        let with = |value: &str| {
            let mut headers = HeaderMap::new();
            headers.insert(header::IF_MATCH, value.parse().unwrap());
            headers
        };
        assert!(check_if_match(&HeaderMap::new(), "v1", "server").is_ok());
        assert!(check_if_match(&with("*"), "v1", "server").is_ok());
        assert!(check_if_match(&with("\"v1\""), "v1", "server").is_ok());
        let stale = check_if_match(&with("v0"), "v1", "plugin.demo").unwrap_err();
        assert_eq!(stale.code(), "settings_changed");
        assert!(
            stale.message().contains("[plugin.demo]"),
            "{}",
            stale.message()
        );
    }
}
