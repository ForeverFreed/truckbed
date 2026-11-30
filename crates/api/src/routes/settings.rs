//! Viewing and changing server settings (admins). The dashboard renders its forms from the
//! JSON Schema returned here, so new settings need no UI work.

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use serde::Serialize;
use serde_json::{Map, Value};
use utoipa::ToSchema;

use crate::error::{ApiError, ApiResult};
use crate::state::{AdminUser, AppState, SettingsAdmin};

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SettingsView {
    /// JSON Schema of every section: titles, help text (`description`), defaults, types,
    /// and the extensions `x-restart`, `x-secret` and `x-env`.
    #[schema(value_type = Object)]
    pub schema: Value,
    /// Saved values (config file and environment), by section. Secrets read `"********"`.
    #[schema(value_type = Object)]
    pub values: Value,
    /// `section.key` of settings set by environment variables: they can't be changed here.
    pub env_overrides: Vec<String>,
    /// Saved values differ from the ones the server is running with.
    pub restart_required: bool,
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

fn view(s: &SettingsAdmin, saved: &nitrate_settings::Settings) -> SettingsView {
    let values = saved.to_json();
    SettingsView {
        schema: s.registry.json_schema(),
        restart_required: values != s.running,
        values: s.registry.redact(values),
        env_overrides: s.registry.env_overrides(),
    }
}

fn invalid(e: nitrate_settings::SettingsError) -> ApiError {
    use nitrate_settings::SettingsError as E;
    match e {
        E::UnknownSection(_) => ApiError::not_found("settings section"),
        E::Io(e) => ApiError::internal(e),
        e => ApiError::new(StatusCode::BAD_REQUEST, "invalid_settings", e.to_string()),
    }
}

/// Every setting: schema, saved values and what's set by environment variables.
#[utoipa::path(get, path = "/settings", tag = "settings",
    responses((status = 200, body = SettingsView), (status = 403, body = nitrate_core::ApiErrorBody)))]
pub async fn get_settings(
    State(state): State<AppState>,
    _admin: AdminUser,
) -> ApiResult<Json<SettingsView>> {
    let s = admin(&state)?;
    let saved = s.registry.load(Some(&s.config_file)).map_err(invalid)?;
    Ok(Json(view(s, &saved.settings)))
}

/// Changes settings of one section and saves them to the config file. Fields set to `null`
/// go back to their defaults; fields not sent are unchanged. Values are validated first.
/// Settings marked `x-restart` apply after a restart.
#[utoipa::path(put, path = "/settings/{section}", tag = "settings",
    params(("section" = String, Path, description = "Section key, e.g. `transcoding`")),
    request_body(content = std::collections::HashMap<String, serde_json::Value>, description = "Fields to set"),
    responses(
        (status = 200, body = SettingsView),
        (status = 400, description = "Invalid value", body = nitrate_core::ApiErrorBody),
        (status = 404, body = nitrate_core::ApiErrorBody),
    ))]
pub async fn put_section(
    State(state): State<AppState>,
    AdminUser(user): AdminUser,
    Path(section): Path<String>,
    Json(values): Json<Map<String, Value>>,
) -> ApiResult<Json<SettingsView>> {
    let s = admin(&state)?;
    let overridden: Vec<String> = s
        .registry
        .env_overrides()
        .into_iter()
        .filter(|k| {
            k.split_once('.')
                .is_some_and(|(sec, key)| sec == section && values.contains_key(key))
        })
        .collect();
    if !overridden.is_empty() {
        return Err(ApiError::bad_request(format!(
            "set by environment variables, change them there: {}",
            overridden.join(", ")
        )));
    }
    let _guard = s.write_lock.lock().await;
    let path = s.config_file.clone();
    let registry = s.registry.clone();
    let saved =
        tokio::task::spawn_blocking(move || registry.save_section(&path, &section, &values))
            .await
            .map_err(ApiError::internal)?
            .map_err(invalid)?;
    tracing::info!(user = %user.user.username, "settings saved");
    Ok(Json(view(s, &saved.settings)))
}
