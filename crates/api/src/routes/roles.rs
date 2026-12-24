//! Roles (the `manage_users` permission): what accounts can see and manage. Every account
//! has one. Nobody can make, change or hand out a role with a permission or a settings area
//! they don't hold themselves.

use axum::extract::State;
use axum::http::StatusCode;
use truckbed_core::events::Event;
use truckbed_core::model::{
    BuiltinRole, LibraryAccess, Permission, Permissions, Role as LegacyRole, SettingsArea,
    SettingsAreas,
};
use truckbed_core::theme::{ThemeId, ThemePolicy};
use truckbed_db::roles::{self, NewRole, Role, RoleRef, RoleUpdate};

use crate::dto::{CreateRoleRequest, RoleDto, UpdateRoleRequest};
use crate::error::{ApiError, ApiResult};
use crate::extract::{Json, Path};
use crate::state::{AppState, ManageUsers};

/// A role's name from a request: trimmed, 1-64 characters, on one line.
fn role_name(name: &str) -> ApiResult<String> {
    let name = name.trim();
    if name.is_empty() {
        return Err(ApiError::bad_request("a role needs a name"));
    }
    if name.chars().count() > 64 || name.chars().any(char::is_control) {
        return Err(ApiError::bad_request(
            "a role's name is up to 64 characters, without line breaks",
        ));
    }
    Ok(name.to_owned())
}

/// A role that manages libraries sees them all.
fn check_library_scope(permissions: Permissions, all_libraries: bool) -> ApiResult<()> {
    if permissions.manage_libraries && !all_libraries {
        return Err(ApiError::bad_request(
            "a role that manages libraries has access to every library",
        ));
    }
    Ok(())
}

/// What a request's `permissions` and `settingsAreas` ask for. `manage_settings` stands for
/// every area, for clients that don't send the list.
fn requested(permissions: &[Permission], areas: Option<&[SettingsArea]>) -> Permissions {
    let mut permissions = Permissions::from_list(permissions);
    if let Some(areas) = areas {
        permissions.settings = SettingsAreas::from_list(areas);
    }
    permissions
}

/// The most remote playbacks a role can allow per account.
const MAX_REMOTE_STREAMS: u32 = 100;

fn remote_streams(n: u32) -> ApiResult<u32> {
    if n > MAX_REMOTE_STREAMS {
        return Err(ApiError::bad_request(format!(
            "remote streams must be 0 (no limit) to {MAX_REMOTE_STREAMS}"
        )));
    }
    Ok(n)
}

/// The most themes a role's list takes: every built-in and every custom theme fits.
const MAX_ROLE_THEMES: usize = 100;

/// A role's theme list from a request: each theme once, in a stable order.
fn theme_list(mut ids: Vec<ThemeId>) -> ApiResult<Vec<ThemeId>> {
    if ids.len() > MAX_ROLE_THEMES {
        return Err(ApiError::bad_request("too many themes"));
    }
    ids.sort_unstable_by_key(ToString::to_string);
    ids.dedup();
    Ok(ids)
}

/// The role a new account or invite gets: `roleId`, else the two-value `role` of older
/// clients, else the default role. 400 when `roleId` names no role.
pub(crate) async fn role_for_new(
    state: &AppState,
    role_id: Option<i64>,
    legacy: Option<LegacyRole>,
) -> ApiResult<Role> {
    match (role_id, legacy) {
        (Some(id), _) => roles::get(&state.db, id)
            .await?
            .ok_or_else(|| ApiError::bad_request("there is no such role")),
        (None, Some(LegacyRole::Admin)) => Ok(roles::builtin(&state.db, BuiltinRole::Admin).await?),
        (None, _) => Ok(roles::builtin(&state.db, BuiltinRole::Default).await?),
    }
}

/// Where a new account's or invite's libraries come from: `libraryAccess`, else what the
/// older `allLibraries` says (which means nothing for a role that sees every library).
pub(crate) fn access_for_new(
    role: &Role,
    library_access: Option<LibraryAccess>,
    legacy_all_libraries: Option<bool>,
) -> LibraryAccess {
    match (library_access, legacy_all_libraries) {
        (Some(mode), _) => mode,
        (None, Some(false)) if !role.full_library_access() => LibraryAccess::Own,
        _ => LibraryAccess::Role,
    }
}

/// Every role: the built-in Admin role, the default role, then the others by name.
#[utoipa::path(get, path = "/roles", tag = "users",
    responses(
        (status = 200, body = [RoleDto]),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, body = truckbed_core::ApiErrorBody),
    ))]
pub async fn list_roles(
    State(state): State<AppState>,
    _manager: ManageUsers,
) -> ApiResult<Json<Vec<RoleDto>>> {
    Ok(Json(
        roles::list(&state.db)
            .await?
            .into_iter()
            .map(Into::into)
            .collect(),
    ))
}

/// Creates a role.
#[utoipa::path(post, path = "/roles", tag = "users", request_body = CreateRoleRequest,
    responses(
        (status = 201, body = RoleDto),
        (status = 400, description = "A bad name, a library or theme that doesn't exist, a language that is no language code, or more than 100 remote streams", body = truckbed_core::ApiErrorBody),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, description = "It has a permission or settings area you don't hold", body = truckbed_core::ApiErrorBody),
        (status = 409, description = "The name is taken", body = truckbed_core::ApiErrorBody),
    ))]
pub async fn create_role(
    State(state): State<AppState>,
    ManageUsers(actor): ManageUsers,
    Json(req): Json<CreateRoleRequest>,
) -> ApiResult<(StatusCode, Json<RoleDto>)> {
    let permissions = requested(&req.permissions, req.settings_areas.as_deref());
    check_library_scope(permissions, req.all_libraries)?;
    let id = roles::create(
        &state.db,
        &NewRole {
            name: role_name(&req.name)?,
            all_libraries: req.all_libraries,
            library_ids: req.library_ids,
            file_details: req.file_details,
            permissions,
            themes: ThemePolicy {
                choose: req.choose_theme,
                all: req.all_themes,
                ids: theme_list(req.theme_ids)?,
            },
            languages: req.languages.canonical().map_err(ApiError::bad_request)?,
            playlists: req.playlists,
            remote_streams: remote_streams(req.remote_streams)?,
        },
        actor.user.permissions,
    )
    .await?;
    state.bus.publish(Event::RoleCreated { role_id: id });
    tracing::info!(role = id, by = %actor.user.username, "role created");
    let role = roles::get(&state.db, id)
        .await?
        .ok_or_else(|| ApiError::internal("role vanished"))?;
    Ok((StatusCode::CREATED, Json(role.into())))
}

/// Changes a role. Its accounts see and may do the new things at once, wear the theme the
/// role now allows, and get its default languages where they have none of their own; their
/// open event streams end, so clients reconnect and refetch.
#[utoipa::path(patch, path = "/roles/{id}", tag = "users", request_body = UpdateRoleRequest,
    params(("id" = i64, Path, description = "Role id")),
    responses(
        (status = 200, body = RoleDto),
        (status = 400, description = "A bad name, a library or theme that doesn't exist, a language that is no language code, or more than 100 remote streams", body = truckbed_core::ApiErrorBody),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, description = "It has, or would get, a permission or settings area you don't hold", body = truckbed_core::ApiErrorBody),
        (status = 404, body = truckbed_core::ApiErrorBody),
        (status = 409, description = "The name is taken, or the built-in Admin role would change in more than its name", body = truckbed_core::ApiErrorBody),
    ))]
pub async fn update_role(
    State(state): State<AppState>,
    ManageUsers(actor): ManageUsers,
    Path(id): Path<i64>,
    Json(req): Json<UpdateRoleRequest>,
) -> ApiResult<Json<RoleDto>> {
    let existing = roles::get(&state.db, id)
        .await?
        .ok_or_else(|| ApiError::not_found("role"))?;
    // Only what differs is a change: a client may send the whole role back.
    let name = match req.name {
        Some(name) => Some(role_name(&name)?).filter(|n| *n != existing.name),
        None => None,
    };
    let areas = req.settings_areas.as_deref();
    let permissions = req
        .permissions
        .map(|list| requested(&list, areas))
        .filter(|p| *p != existing.permissions);
    let settings_areas = areas
        .map(SettingsAreas::from_list)
        .filter(|a| *a != existing.permissions.settings);
    let all_libraries = req.all_libraries.filter(|a| *a != existing.all_libraries);
    let library_ids = req.library_ids.filter(|ids| {
        let mut ids = ids.clone();
        ids.sort_unstable();
        ids.dedup();
        ids != existing.library_ids
    });
    // The built-in Admin role answers for itself: anything but a new name is a 409.
    if existing.builtin != Some(BuiltinRole::Admin) {
        check_library_scope(
            permissions.unwrap_or(existing.permissions),
            all_libraries.unwrap_or(existing.all_libraries),
        )?;
    }
    let themes = ThemePolicy {
        choose: req.choose_theme.unwrap_or(existing.themes.choose),
        all: req.all_themes.unwrap_or(existing.themes.all),
        ids: match req.theme_ids {
            Some(ids) => theme_list(ids)?,
            None => existing.themes.ids.clone(),
        },
    };
    let languages = match req.languages {
        Some(languages) => Some(languages.canonical().map_err(ApiError::bad_request)?)
            .filter(|l| *l != existing.languages),
        None => None,
    };
    let update = RoleUpdate {
        name,
        all_libraries,
        library_ids,
        file_details: req.file_details.filter(|f| *f != existing.file_details),
        permissions,
        settings_areas,
        themes: Some(themes).filter(|t| *t != existing.themes),
        languages,
        playlists: req.playlists.filter(|p| *p != existing.playlists),
        remote_streams: req
            .remote_streams
            .map(remote_streams)
            .transpose()?
            .filter(|n| *n != existing.remote_streams),
    };
    if !roles::update(&state.db, id, &update, actor.user.permissions).await? {
        return Err(ApiError::not_found("role"));
    }
    state.bus.publish(Event::RoleUpdated { role_id: id });
    tracing::info!(role = id, by = %actor.user.username, "role changed");
    let role = roles::get(&state.db, id)
        .await?
        .ok_or_else(|| ApiError::not_found("role"))?;
    Ok(Json(role.into()))
}

/// Deletes a role nobody is in. Move its accounts to another role, and revoke the invites
/// that name it, first.
#[utoipa::path(delete, path = "/roles/{id}", tag = "users",
    params(("id" = i64, Path, description = "Role id")),
    responses(
        (status = 204, description = "Deleted"),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, description = "It has a permission or settings area you don't hold", body = truckbed_core::ApiErrorBody),
        (status = 404, body = truckbed_core::ApiErrorBody),
        (status = 409, description = "A built-in role, or accounts or invites still use it", body = truckbed_core::ApiErrorBody),
    ))]
pub async fn delete_role(
    State(state): State<AppState>,
    ManageUsers(actor): ManageUsers,
    Path(id): Path<i64>,
) -> ApiResult<StatusCode> {
    if !roles::delete(&state.db, id, actor.user.permissions).await? {
        return Err(ApiError::not_found("role"));
    }
    state.bus.publish(Event::RoleDeleted { role_id: id });
    tracing::info!(role = id, by = %actor.user.username, "role deleted");
    Ok(StatusCode::NO_CONTENT)
}

/// The role an id names, for [`RoleRef`]-taking database calls.
pub(crate) fn by_id(role: &Role) -> RoleRef {
    RoleRef::Id(role.id)
}
