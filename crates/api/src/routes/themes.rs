//! Themes: the built-in and custom themes, the server's theme, and the theme each person
//! sees. Custom themes and the server's theme need the `manage_settings` permission.

use axum::extract::{FromRef, FromRequestParts, State};
use axum::http::StatusCode;
use axum::http::request::Parts;
use truckbed_core::events::Event;
use truckbed_core::model::BuiltinTheme;
use truckbed_core::theme::{ThemeChoice, ThemeColors, ThemeId, ThemePolicy};
use truckbed_db::themes::{self, CustomTheme};
use truckbed_db::users::User;

use crate::dto::{
    AppearanceDto, AppearanceSource, CreateThemeRequest, ThemeCatalog, ThemeDto,
    UpdateThemeRequest, UserPreferences,
};
use crate::error::{ApiError, ApiResult};
use crate::extract::{Json, Path};
use crate::state::{AppState, CurrentUser, ManageSettings};

/// The signed-in user, or nobody: for routes that also answer signed-out clients.
pub struct MaybeUser(pub Option<CurrentUser>);

impl<S> FromRequestParts<S> for MaybeUser
where
    S: Send + Sync,
    AppState: FromRef<S>,
{
    type Rejection = std::convert::Infallible;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        Ok(Self(
            CurrentUser::from_request_parts(parts, state).await.ok(),
        ))
    }
}

/// A custom theme's name from a request: trimmed, 1-64 characters, on one line.
fn theme_name(name: &str) -> ApiResult<String> {
    let name = name.trim();
    if name.is_empty() {
        return Err(ApiError::bad_request("a theme needs a name"));
    }
    if name.chars().count() > 64 || name.chars().any(char::is_control) {
        return Err(ApiError::bad_request(
            "a theme's name is up to 64 characters, without line breaks",
        ));
    }
    Ok(name.to_owned())
}

fn theme_colors(colors: ThemeColors) -> ApiResult<ThemeColors> {
    colors.validate().map_err(ApiError::bad_request)?;
    Ok(colors.normalized())
}

/// The custom theme a path names. 404 for an id that names none, 409 for a built-in theme.
fn custom_id(id: &str) -> ApiResult<i64> {
    match id.parse() {
        Ok(ThemeId::Custom(id)) => Ok(id),
        Ok(ThemeId::Builtin(_)) => Err(ApiError::conflict(
            "a built-in theme can't be changed or deleted",
        )),
        Err(_) => Err(ApiError::not_found("theme")),
    }
}

/// Every theme: the built-in ones in their own order, then the custom ones by name.
fn all_themes(custom: Vec<CustomTheme>) -> Vec<ThemeDto> {
    BuiltinTheme::ALL
        .iter()
        .map(|theme| ThemeDto::from(*theme))
        .chain(custom.into_iter().map(ThemeDto::from))
        .collect()
}

/// What the user's role lets them do about themes.
async fn policy_of(state: &AppState, user: &User) -> ApiResult<ThemePolicy> {
    Ok(truckbed_db::roles::theme_policy(&state.db, user.role_id)
        .await?
        .unwrap_or_default())
}

/// The user's saved theme, if they saved one.
async fn saved_choice(state: &AppState, user: &User) -> ApiResult<Option<ThemeChoice>> {
    let stored = truckbed_db::user_data::preferences(&state.db, user.id).await?;
    Ok(stored
        .and_then(|s| serde_json::from_str::<UserPreferences>(&s).ok())
        .and_then(|prefs| prefs.theme))
}

/// 400 unless a person in a role with this policy may save this choice as their own.
pub(crate) async fn check_own_choice(
    state: &AppState,
    user: &User,
    choice: &ThemeChoice,
) -> ApiResult<()> {
    let policy = policy_of(state, user).await?;
    if !policy.choose {
        return Err(ApiError::forbidden(
            "your role doesn't let you choose a theme",
        ));
    }
    let custom = themes::list(&state.db).await?;
    match choice.problem(themes::scheme_in(&custom), |id| policy.allows(id)) {
        Some(problem) => Err(ApiError::bad_request(problem)),
        None => Ok(()),
    }
}

/// The theme the caller sees: their own when they chose one their role allows, else the
/// server's. Needs no sign-in: without one it answers with the server's theme, which the
/// signed-out pages wear. `themes` holds the one or two themes the choice shows.
#[utoipa::path(get, path = "/appearance", tag = "system", security(),
    responses((status = 200, body = AppearanceDto)))]
pub async fn get_appearance(
    State(state): State<AppState>,
    MaybeUser(current): MaybeUser,
) -> ApiResult<Json<AppearanceDto>> {
    let custom = themes::list(&state.db).await?;
    let scheme = themes::scheme_in(&custom);
    let own = match &current {
        Some(current) => match saved_choice(&state, &current.user).await? {
            Some(choice) => {
                let policy = policy_of(&state, &current.user).await?;
                choice
                    .problem(&scheme, |id| policy.allows(id))
                    .is_none()
                    .then_some(choice)
            }
            None => None,
        },
        None => None,
    };
    let (choice, source) = match own {
        Some(choice) => (choice.settled(&scheme), AppearanceSource::User),
        None => (
            themes::appearance(&state.db).await?.settled(&scheme),
            AppearanceSource::Server,
        ),
    };
    let shown = choice.shown();
    drop(scheme);
    let themes = all_themes(custom)
        .into_iter()
        .filter(|theme| shown.contains(&theme.id))
        .collect();
    Ok(Json(AppearanceDto {
        choice,
        source,
        themes,
    }))
}

/// Sets the server's theme: what signed-out pages wear, and everyone who hasn't chosen (or
/// may not choose) their own.
#[utoipa::path(put, path = "/appearance", tag = "settings", request_body = ThemeChoice,
    responses(
        (status = 200, body = ThemeChoice),
        (status = 400, description = "A theme that doesn't exist, or a pair that isn't one dark and one light theme", body = truckbed_core::ApiErrorBody),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, body = truckbed_core::ApiErrorBody),
    ))]
pub async fn put_appearance(
    State(state): State<AppState>,
    ManageSettings(actor): ManageSettings,
    Json(choice): Json<ThemeChoice>,
) -> ApiResult<Json<ThemeChoice>> {
    let custom = themes::list(&state.db).await?;
    let scheme = themes::scheme_in(&custom);
    if let Some(problem) = choice.problem(&scheme, |_| true) {
        return Err(ApiError::bad_request(problem));
    }
    let choice = choice.settled(&scheme);
    themes::set_appearance(&state.db, &choice).await?;
    state.bus.publish(Event::AppearanceChanged);
    tracing::info!(by = %actor.user.username, theme = %choice.theme, match_device = choice.match_device, "server theme changed");
    Ok(Json(choice))
}

/// Every theme, the server's theme, and which themes you may pick for yourself.
#[utoipa::path(get, path = "/themes", tag = "users",
    responses(
        (status = 200, body = ThemeCatalog),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, body = truckbed_core::ApiErrorBody),
    ))]
pub async fn list_themes(
    State(state): State<AppState>,
    current: CurrentUser,
) -> ApiResult<Json<ThemeCatalog>> {
    let custom = themes::list(&state.db).await?;
    let server = themes::appearance(&state.db)
        .await?
        .settled(themes::scheme_in(&custom));
    let policy = policy_of(&state, &current.user).await?;
    let themes = all_themes(custom);
    let allowed = themes
        .iter()
        .map(|theme| theme.id)
        .filter(|id| policy.allows(*id))
        .collect();
    Ok(Json(ThemeCatalog {
        themes,
        server,
        can_choose: policy.choose,
        allowed,
    }))
}

/// Adds a custom theme.
#[utoipa::path(post, path = "/themes", tag = "settings", request_body = CreateThemeRequest,
    responses(
        (status = 201, body = ThemeDto),
        (status = 400, description = "A bad name or color, or main text that can't be read on its background", body = truckbed_core::ApiErrorBody),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, body = truckbed_core::ApiErrorBody),
        (status = 409, description = "The name is taken (`conflict`), or the server has as many custom themes as it keeps (`theme_limit`)", body = truckbed_core::ApiErrorBody),
    ))]
pub async fn create_theme(
    State(state): State<AppState>,
    ManageSettings(actor): ManageSettings,
    Json(req): Json<CreateThemeRequest>,
) -> ApiResult<(StatusCode, Json<ThemeDto>)> {
    let name = theme_name(&req.name)?;
    let colors = theme_colors(req.colors)?;
    let id = themes::create(&state.db, &name, &colors).await?;
    state.bus.publish(Event::AppearanceChanged);
    tracing::info!(theme = id, by = %actor.user.username, "custom theme created");
    let theme = themes::get(&state.db, id)
        .await?
        .ok_or_else(|| ApiError::internal("theme vanished"))?;
    Ok((StatusCode::CREATED, Json(theme.into())))
}

/// Changes a custom theme's name, colors or both. Everyone wearing it sees the change.
#[utoipa::path(patch, path = "/themes/{id}", tag = "settings", request_body = UpdateThemeRequest,
    params(("id" = String, Path, description = "A custom theme's id, e.g. `custom-3`")),
    responses(
        (status = 200, body = ThemeDto),
        (status = 400, description = "A bad name or color, or main text that can't be read on its background", body = truckbed_core::ApiErrorBody),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, body = truckbed_core::ApiErrorBody),
        (status = 404, body = truckbed_core::ApiErrorBody),
        (status = 409, description = "The name is taken, or the theme is built in", body = truckbed_core::ApiErrorBody),
    ))]
pub async fn update_theme(
    State(state): State<AppState>,
    ManageSettings(actor): ManageSettings,
    Path(id): Path<String>,
    Json(req): Json<UpdateThemeRequest>,
) -> ApiResult<Json<ThemeDto>> {
    let id = custom_id(&id)?;
    let name = req.name.as_deref().map(theme_name).transpose()?;
    let colors = req.colors.map(theme_colors).transpose()?;
    if !themes::update(&state.db, id, name.as_deref(), colors.as_ref()).await? {
        return Err(ApiError::not_found("theme"));
    }
    state.bus.publish(Event::AppearanceChanged);
    tracing::info!(theme = id, by = %actor.user.username, "custom theme changed");
    let theme = themes::get(&state.db, id)
        .await?
        .ok_or_else(|| ApiError::not_found("theme"))?;
    Ok(Json(theme.into()))
}

/// Deletes a custom theme. Whoever wore it sees the server's theme; a server that wore it
/// goes back to the default theme. It leaves every role's list.
#[utoipa::path(delete, path = "/themes/{id}", tag = "settings",
    params(("id" = String, Path, description = "A custom theme's id, e.g. `custom-3`")),
    responses(
        (status = 204, description = "Deleted"),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, body = truckbed_core::ApiErrorBody),
        (status = 404, body = truckbed_core::ApiErrorBody),
        (status = 409, description = "The theme is built in", body = truckbed_core::ApiErrorBody),
    ))]
pub async fn delete_theme(
    State(state): State<AppState>,
    ManageSettings(actor): ManageSettings,
    Path(id): Path<String>,
) -> ApiResult<StatusCode> {
    let id = custom_id(&id)?;
    if !themes::delete(&state.db, id).await? {
        return Err(ApiError::not_found("theme"));
    }
    state.bus.publish(Event::AppearanceChanged);
    tracing::info!(theme = id, by = %actor.user.username, "custom theme deleted");
    Ok(StatusCode::NO_CONTENT)
}
