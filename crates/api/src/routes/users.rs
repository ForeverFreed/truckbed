//! User management (admins), and each user's own preferences.

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use nitrate_auth::{check_password_policy, check_username};
use nitrate_core::events::Event;
use nitrate_core::model::Role;
use nitrate_db::sessions;
use nitrate_db::users::{self, NewUser, UserUpdate};

use crate::dto::{CreateUserRequest, UpdateUserRequest, UserDto, UserPreferences};
use crate::error::{ApiError, ApiResult};
use crate::state::{AdminUser, AppState, CurrentUser};

/// Every account on the server.
#[utoipa::path(get, path = "/users", tag = "users",
    responses((status = 200, body = [UserDto]), (status = 403, body = nitrate_core::ApiErrorBody)))]
pub async fn list_users(
    State(state): State<AppState>,
    _admin: AdminUser,
) -> ApiResult<Json<Vec<UserDto>>> {
    Ok(Json(
        users::list(&state.db)
            .await?
            .into_iter()
            .map(Into::into)
            .collect(),
    ))
}

/// Creates an account.
#[utoipa::path(post, path = "/users", tag = "users", request_body = CreateUserRequest,
    responses((status = 201, body = UserDto), (status = 409, description = "Username taken", body = nitrate_core::ApiErrorBody)))]
pub async fn create_user(
    State(state): State<AppState>,
    _admin: AdminUser,
    Json(req): Json<CreateUserRequest>,
) -> ApiResult<(StatusCode, Json<UserDto>)> {
    check_username(&req.username).map_err(ApiError::bad_request)?;
    check_password_policy(&req.password).map_err(ApiError::bad_request)?;
    let hash = nitrate_auth::hash_password(req.password).await?;
    let id = users::create(
        &state.db,
        &NewUser {
            display_name: req
                .display_name
                .filter(|d| !d.trim().is_empty())
                .unwrap_or_else(|| req.username.clone()),
            username: req.username,
            password_hash: hash,
            role: req.role,
            all_libraries: req.all_libraries,
            library_ids: req.library_ids,
        },
    )
    .await?;
    state.bus.publish(Event::UserCreated { user_id: id });
    let user = users::get(&state.db, id)
        .await?
        .ok_or_else(|| ApiError::internal("user vanished"))?;
    Ok((StatusCode::CREATED, Json(user.into())))
}

/// Changes an account. Resetting the password or disabling signs the user out everywhere.
#[utoipa::path(patch, path = "/users/{id}", tag = "users", request_body = UpdateUserRequest,
    params(("id" = i64, Path, description = "User id")),
    responses((status = 200, body = UserDto), (status = 404, body = nitrate_core::ApiErrorBody)))]
pub async fn update_user(
    State(state): State<AppState>,
    AdminUser(admin): AdminUser,
    Path(id): Path<i64>,
    Json(req): Json<UpdateUserRequest>,
) -> ApiResult<Json<UserDto>> {
    let existing = users::get(&state.db, id)
        .await?
        .ok_or_else(|| ApiError::not_found("user"))?;
    let demoting =
        existing.is_admin() && (req.role == Some(Role::User) || req.disabled == Some(true));
    if demoting && users::count_active_admins(&state.db).await? <= 1 {
        return Err(ApiError::conflict("can't remove the last admin"));
    }
    if id == admin.user.id && req.disabled == Some(true) {
        return Err(ApiError::conflict("you can't disable your own account"));
    }
    let password_hash = match req.password {
        Some(password) => {
            check_password_policy(&password).map_err(ApiError::bad_request)?;
            Some(nitrate_auth::hash_password(password).await?)
        }
        None => None,
    };
    let sign_out = password_hash.is_some() || req.disabled == Some(true);
    users::update(
        &state.db,
        id,
        &UserUpdate {
            display_name: req.display_name.filter(|d| !d.trim().is_empty()),
            password_hash,
            role: req.role,
            all_libraries: req.all_libraries,
            library_ids: req.library_ids,
            disabled: req.disabled,
        },
    )
    .await?;
    if sign_out {
        let keep = (id == admin.user.id).then_some(admin.session_id);
        sessions::delete_for_user(&state.db, id, keep).await?;
    }
    state.bus.publish(Event::UserUpdated { user_id: id });
    let user = users::get(&state.db, id)
        .await?
        .ok_or_else(|| ApiError::not_found("user"))?;
    Ok(Json(user.into()))
}

/// Deletes an account and its watch history.
#[utoipa::path(delete, path = "/users/{id}", tag = "users",
    params(("id" = i64, Path, description = "User id")),
    responses((status = 204, description = "Deleted"), (status = 409, body = nitrate_core::ApiErrorBody)))]
pub async fn delete_user(
    State(state): State<AppState>,
    AdminUser(admin): AdminUser,
    Path(id): Path<i64>,
) -> ApiResult<StatusCode> {
    if id == admin.user.id {
        return Err(ApiError::conflict("you can't delete your own account"));
    }
    let existing = users::get(&state.db, id)
        .await?
        .ok_or_else(|| ApiError::not_found("user"))?;
    if existing.is_admin() && users::count_active_admins(&state.db).await? <= 1 {
        return Err(ApiError::conflict("can't remove the last admin"));
    }
    users::delete(&state.db, id).await?;
    state.bus.publish(Event::UserDeleted { user_id: id });
    Ok(StatusCode::NO_CONTENT)
}

/// Your UI preferences (defaults until first saved).
#[utoipa::path(get, path = "/me/preferences", tag = "users",
    responses((status = 200, body = UserPreferences), (status = 401, body = nitrate_core::ApiErrorBody)))]
pub async fn get_preferences(
    State(state): State<AppState>,
    current: CurrentUser,
) -> ApiResult<Json<UserPreferences>> {
    let stored = nitrate_db::user_data::preferences(&state.db, current.user.id).await?;
    // A document from an older version may not parse field-for-field: fall back to
    // defaults rather than locking the user out of their settings.
    let prefs = stored
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();
    Ok(Json(prefs))
}

/// Replaces your UI preferences.
#[utoipa::path(put, path = "/me/preferences", tag = "users", request_body = UserPreferences,
    responses((status = 200, body = UserPreferences), (status = 400, body = nitrate_core::ApiErrorBody)))]
pub async fn put_preferences(
    State(state): State<AppState>,
    current: CurrentUser,
    Json(prefs): Json<UserPreferences>,
) -> ApiResult<Json<UserPreferences>> {
    prefs.validate().map_err(ApiError::bad_request)?;
    let data = serde_json::to_string(&prefs).map_err(ApiError::internal)?;
    nitrate_db::user_data::set_preferences(&state.db, current.user.id, &data).await?;
    Ok(Json(prefs))
}
