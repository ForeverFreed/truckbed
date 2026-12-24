//! Viewing and changing server settings (the `manage_settings` permission). The dashboard renders its forms from the
//! JSON Schema returned here, so new settings need no UI work. Every change is recorded in
//! the settings audit log; saves carry the section's version so two admins can't silently
//! overwrite each other.

use std::collections::BTreeMap;

use axum::extract::State;
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use utoipa::{IntoParams, ToSchema};

use truckbed_db::audit::AuditAction;

use crate::error::{ApiError, ApiResult};
use crate::extract::{Json, Path, Query};
use crate::state::{AppState, CurrentUser, ManageSettings, SettingsAdmin};

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SettingsView {
    /// JSON Schema of every section: titles, help text (`title`, `description`), defaults,
    /// types, and the extensions `x-restart`, `x-rescan`, `x-secret`, `x-advanced`,
    /// `x-category`, `x-docs` and `x-env`.
    #[schema(value_type = Object)]
    pub schema: Value,
    /// Saved values (config file and environment), by section. Secrets read `"********"`.
    #[schema(value_type = Object)]
    pub values: Value,
    /// `section.key` of settings set by environment variables: they can't be changed here.
    pub env_overrides: Vec<String>,
    /// Saved values differ from the ones the server is running with.
    pub restart_required: bool,
    /// Version of each section's saved values. Send it as `If-Match` when saving.
    pub versions: BTreeMap<String, String>,
    /// `POST /system/restart` works on this server.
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
) -> ApiResult<SettingsView> {
    let values = saved.to_json();
    let metadata_refresh_suggested =
        truckbed_db::meta::flag(&state.db, truckbed_db::meta::METADATA_REFRESH_SUGGESTED).await?;
    Ok(SettingsView {
        schema: s.registry.json_schema(),
        restart_required: s.registry.restart_pending(&values, &s.running),
        values: s.registry.redact(values),
        env_overrides: s.registry.env_overrides(),
        versions: s.registry.versions(saved),
        can_restart: state.lifecycle.can_restart,
        metadata_refresh_suggested,
    })
}

fn invalid(e: truckbed_settings::SettingsError) -> ApiError {
    use truckbed_settings::SettingsError as E;
    match e {
        E::UnknownSection(_) => ApiError::not_found("settings section"),
        E::Io(e) => ApiError::internal(e),
        e => ApiError::new(StatusCode::BAD_REQUEST, "invalid_settings", e.to_string()),
    }
}

async fn load_saved(s: &SettingsAdmin) -> ApiResult<truckbed_settings::Settings> {
    let registry = s.registry.clone();
    let path = s.config_file.clone();
    tokio::task::spawn_blocking(move || registry.load(Some(&path)))
        .await
        .map_err(ApiError::internal)?
        .map(|l| l.settings)
        .map_err(invalid)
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

/// Records what changed between `before` and `after`, if anything did, and notes when
/// existing titles need a metadata refresh to show the change.
async fn audit(
    state: &AppState,
    s: &SettingsAdmin,
    user: &CurrentUser,
    action: AuditAction,
    before: &truckbed_settings::Settings,
    after: &truckbed_settings::Settings,
) -> ApiResult<()> {
    let changes = s.registry.diff(before, after);
    record_changes(state, user, action, &changes).await?;
    if !changes.is_empty()
        && s.registry.needs_metadata_refresh(&changes)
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

/// Every setting: schema, saved values and what's set by environment variables.
#[utoipa::path(get, path = "/settings", tag = "settings",
    responses(
        (status = 200, body = SettingsView),
        (status = 400, description = "`invalid_settings`: the config file can't be read", body = truckbed_core::ApiErrorBody),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, body = truckbed_core::ApiErrorBody),
        (status = 503, description = "`settings_unavailable`", body = truckbed_core::ApiErrorBody),
    ))]
pub async fn get_settings(
    State(state): State<AppState>,
    _manager: ManageSettings,
) -> ApiResult<Json<SettingsView>> {
    let s = admin(&state)?;
    let saved = load_saved(s).await?;
    Ok(Json(view(&state, s, &saved).await?))
}

/// Changes settings of one section and saves them to the config file. Fields set to `null`
/// go back to their defaults; fields not sent are unchanged. Values are validated first.
/// Settings marked `x-restart` apply after a restart.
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
        (status = 400, description = "Invalid value", body = truckbed_core::ApiErrorBody),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, body = truckbed_core::ApiErrorBody),
        (status = 404, body = truckbed_core::ApiErrorBody),
        (status = 412, description = "Changed by someone else since it was loaded", body = truckbed_core::ApiErrorBody),
        (status = 503, description = "`settings_unavailable`", body = truckbed_core::ApiErrorBody),
    ))]
pub async fn put_section(
    State(state): State<AppState>,
    ManageSettings(user): ManageSettings,
    Path(section): Path<String>,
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
    audit(
        &state,
        s,
        &user,
        AuditAction::Save,
        &before,
        &saved.settings,
    )
    .await?;
    Ok(Json(view(&state, s, &saved.settings).await?))
}

/// Recent changes to the server settings, newest first: who changed what, and when.
#[utoipa::path(get, path = "/settings/audit", tag = "settings", params(AuditParams),
    responses(
        (status = 200, body = [SettingsAuditEntry]),
        (status = 400, body = truckbed_core::ApiErrorBody),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, body = truckbed_core::ApiErrorBody),
    ))]
pub async fn audit_log(
    State(state): State<AppState>,
    _manager: ManageSettings,
    Query(params): Query<AuditParams>,
) -> ApiResult<Json<Vec<SettingsAuditEntry>>> {
    let limit = params.limit.unwrap_or(50).clamp(1, 200);
    let entries = truckbed_db::audit::list(&state.db, limit, params.before).await?;
    Ok(Json(
        entries
            .into_iter()
            .map(|e| SettingsAuditEntry {
                id: e.id,
                at: e.at,
                user_id: e.user_id,
                username: e.username,
                action: e.action.as_str().to_owned(),
                changes: serde_json::from_str(&e.changes).unwrap_or_default(),
            })
            .collect(),
    ))
}

/// The config file's settings as a `truckbed.toml`, for backups: only settings changed from
/// their defaults. Secrets (API keys, passwords) and settings from environment variables are
/// left out.
#[utoipa::path(get, path = "/settings/export", tag = "settings",
    responses(
        (status = 200, description = "truckbed-settings.toml", content_type = "application/toml"),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, body = truckbed_core::ApiErrorBody),
        (status = 503, description = "`settings_unavailable`", body = truckbed_core::ApiErrorBody),
    ))]
pub async fn export(
    State(state): State<AppState>,
    _manager: ManageSettings,
) -> ApiResult<Response> {
    let s = admin(&state)?;
    let header_text = format!(
        "# TruckBed settings, exported from \"{}\" ({}).\n# Only settings changed from their \
         defaults. Secrets and settings from environment variables are not included.\n\n",
        state.server_name,
        truckbed_core::SERVER_VERSION
    );
    let registry = s.registry.clone();
    let path = s.config_file.clone();
    let secret = super::plugins::export_secret(&state);
    let text = tokio::task::spawn_blocking(move || registry.export_toml(&path, &secret))
        .await
        .map_err(ApiError::internal)?
        .map_err(|e| ApiError::internal(e.to_string()))?;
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

/// Applies an exported settings file: every value in it is saved; settings it doesn't
/// mention are kept. The whole file is validated first, so a bad value changes nothing.
#[utoipa::path(post, path = "/settings/import", tag = "settings", request_body = ImportSettingsRequest,
    responses(
        (status = 200, body = SettingsView),
        (status = 400, description = "Not a valid settings file", body = truckbed_core::ApiErrorBody),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, body = truckbed_core::ApiErrorBody),
        (status = 404, description = "The file has a section this server doesn't know", body = truckbed_core::ApiErrorBody),
        (status = 503, description = "`settings_unavailable`", body = truckbed_core::ApiErrorBody),
    ))]
pub async fn import(
    State(state): State<AppState>,
    ManageSettings(user): ManageSettings,
    Json(req): Json<ImportSettingsRequest>,
) -> ApiResult<Json<SettingsView>> {
    let s = admin(&state)?;
    if req.toml.len() > 1 << 20 {
        return Err(ApiError::bad_request("settings file is too large"));
    }
    let _guard = s.write_lock.lock().await;
    let before = load_saved(s).await?;
    let path = s.config_file.clone();
    let registry = s.registry.clone();
    let saved = tokio::task::spawn_blocking(move || registry.import_toml(&path, &req.toml))
        .await
        .map_err(ApiError::internal)?
        .map_err(invalid)?;
    apply_live(&state, s, &saved.settings);
    super::plugins::reload_all_settings(&state).await;
    audit(
        &state,
        s,
        &user,
        AuditAction::Import,
        &before,
        &saved.settings,
    )
    .await?;
    Ok(Json(view(&state, s, &saved.settings).await?))
}

/// Restarts the server, to apply settings that need it. Open connections get the shutdown
/// grace period; playback resumes when players reconnect.
#[utoipa::path(post, path = "/system/restart", tag = "system",
    responses(
        (status = 202, description = "Restarting"),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, body = truckbed_core::ApiErrorBody),
        (status = 503, description = "This server can't restart itself", body = truckbed_core::ApiErrorBody),
    ))]
pub async fn restart(
    State(state): State<AppState>,
    ManageSettings(user): ManageSettings,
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
