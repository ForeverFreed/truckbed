//! User management (the `manage_users` permission), and each user's own profile,
//! preferences and devices.

use std::collections::BTreeMap;

use axum::extract::State;
use axum::http::StatusCode;
use axum::http::{HeaderMap, HeaderValue, header};
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Deserializer, Serialize};
use truckbed_auth::mail::check_email;
use truckbed_auth::{check_display_name, check_password_policy, check_username};
use truckbed_core::events::Event;
use truckbed_core::language::LanguageDefaults;
use truckbed_core::model::{LibraryAccess, SubtitleMode};
use truckbed_core::theme::{ThemeChoice, ThemeId};
use truckbed_db::users::{self, NewUser, User, UserUpdate};
use truckbed_db::{sessions, user_data};
use utoipa::{IntoParams, ToSchema};

use crate::dto::{
    CreateUserRequest, DeviceDto, GroupBy, LibraryFilters, SortField, SortOrder, UpdateMeRequest,
    UserDto,
};
use crate::emails::LinkEmail;
use crate::error::{ApiError, ApiResult};
use crate::extract::{Bytes, Json, Path, Query};
use crate::state::{AppState, CurrentUser, ManageUsers};

/// A display name from a request: blank means "not given"; anything else must pass
/// [`check_display_name`].
pub(crate) fn display_name(name: Option<String>) -> ApiResult<Option<String>> {
    match name {
        Some(name) if !name.trim().is_empty() => check_display_name(&name)
            .map(Some)
            .map_err(ApiError::bad_request),
        _ => Ok(None),
    }
}

/// 400 `invalid_username` unless it may be a new account's username.
pub(crate) fn valid_username(username: &str) -> ApiResult<()> {
    check_username(username).map_err(|m| invalid("invalid_username", m))
}

/// 400 `invalid_password` unless it may be an account's new password.
pub(crate) fn valid_password(password: &str) -> ApiResult<()> {
    check_password_policy(password).map_err(|m| invalid("invalid_password", m))
}

/// The email address, trimmed; 400 `invalid_email` for text that isn't one.
pub(crate) fn valid_email(email: &str) -> ApiResult<String> {
    check_email(email).map_err(|m| invalid("invalid_email", m))
}

/// A refusal with a code of its own, so that a form can show it at the field it is about.
pub(crate) fn invalid(code: &str, message: impl Into<String>) -> ApiError {
    ApiError::new(StatusCode::BAD_REQUEST, code, message)
}

/// An email address from a request: `None` when not given, `Some(None)` for `""` (remove).
fn email_change(email: Option<String>) -> ApiResult<Option<Option<String>>> {
    match email.as_deref().map(str::trim) {
        None => Ok(None),
        Some("") => Ok(Some(None)),
        Some(e) => valid_email(e).map(|e| Some(Some(e))),
    }
}

/// The inactive periods the users list filters by, in months.
const INACTIVE_MONTHS: [u32; 3] = [3, 6, 12];

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
#[serde(rename_all = "camelCase")]
pub struct UsersParams {
    /// Only accounts inactive for at least 3, 6 or 12 calendar months: last active (or, never
    /// active, made) that long ago or longer. Absent: every account.
    pub inactive_months: Option<u32>,
}

/// The account whose password `actor` may set, or send a reset email for: it exists (404)
/// and its role has nothing the actor's doesn't (403). That is settled again by the write, in
/// its own transaction; asked here, it comes before what else may be wrong with the request.
async fn password_target(state: &AppState, actor: &User, id: i64) -> ApiResult<User> {
    let target = users::get(&state.db, id)
        .await?
        .ok_or_else(|| ApiError::not_found("user"))?;
    if !actor.permissions.covers(target.permissions) {
        return Err(ApiError::forbidden(users::OUT_OF_REACH));
    }
    Ok(target)
}

/// Every account on the server, or only the inactive ones.
#[utoipa::path(get, path = "/users", tag = "users", params(UsersParams),
    responses(
        (status = 200, body = [UserDto]),
        (status = 400, description = "`inactiveMonths` isn't 3, 6 or 12", body = truckbed_core::ApiErrorBody),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, body = truckbed_core::ApiErrorBody),
    ))]
pub async fn list_users(
    State(state): State<AppState>,
    _manager: ManageUsers,
    Query(params): Query<UsersParams>,
) -> ApiResult<Json<Vec<UserDto>>> {
    let list = match params.inactive_months {
        None => users::list(&state.db).await?,
        Some(months) if INACTIVE_MONTHS.contains(&months) => {
            users::list_inactive(&state.db, months, truckbed_db::now_ms()).await?
        }
        Some(_) => return Err(ApiError::bad_request("inactiveMonths must be 3, 6 or 12")),
    };
    Ok(Json(list.into_iter().map(Into::into).collect()))
}

/// Creates an account.
#[utoipa::path(post, path = "/users", tag = "users", request_body = CreateUserRequest,
    responses(
        (status = 201, body = UserDto),
        (status = 400, description = "`invalid_username`, `invalid_password`, `invalid_email`, or `bad_request`: a role or library that doesn't exist, or a library list for a role with full library access", body = truckbed_core::ApiErrorBody),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, description = "The role has a permission or settings area you don't hold", body = truckbed_core::ApiErrorBody),
        (status = 409, description = "`username_taken` or `email_taken`", body = truckbed_core::ApiErrorBody),
    ))]
pub async fn create_user(
    State(state): State<AppState>,
    ManageUsers(actor): ManageUsers,
    Json(req): Json<CreateUserRequest>,
) -> ApiResult<(StatusCode, Json<UserDto>)> {
    valid_username(&req.username)?;
    valid_password(&req.password)?;
    let email = email_change(req.email)?.flatten();
    let role = super::roles::role_for_new(&state, req.role_id).await?;
    let hash = truckbed_auth::hash_password(req.password).await?;
    let id = users::create_as(
        &state.db,
        &NewUser {
            display_name: display_name(req.display_name)?.unwrap_or_else(|| req.username.clone()),
            username: req.username,
            password_hash: hash,
            role: super::roles::by_id(&role),
            library_access: req.library_access.unwrap_or(LibraryAccess::Role),
            library_ids: req.library_ids,
            email_verified: email.is_some(),
            email,
        },
        actor.user.permissions,
    )
    .await?;
    state.bus.publish(Event::UserCreated { user_id: id });
    let user = users::get(&state.db, id)
        .await?
        .ok_or_else(|| ApiError::internal("user vanished"))?;
    Ok((StatusCode::CREATED, Json(user.into())))
}

/// Changes to an account; fields left out stay as they are.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct UpdateUserRequest {
    pub display_name: Option<String>,
    /// Sets a new password. Logs the user out everywhere. Not for your own account: change
    /// yours with `PUT /auth/password`.
    pub password: Option<String>,
    /// Moves the account to this role. Nobody but a member of the built-in Admin role can
    /// change their own role.
    pub role_id: Option<i64>,
    /// Where the account's libraries come from. A role with full library access only takes
    /// `role`; an account moved into such a role goes back to `role` by itself.
    pub library_access: Option<LibraryAccess>,
    /// Replaces the account's own library list (`ownLibraryIds`).
    pub library_ids: Option<Vec<i64>>,
    pub disabled: Option<bool>,
    /// A new address (confirmed, since someone who manages users set it); `""` removes it.
    /// Not for your own account: change yours with `PATCH /me`.
    pub email: Option<String>,
    /// `true` confirms the address by hand, and lets an account that's waiting for its
    /// email confirmation sign in.
    pub email_verified: Option<bool>,
}

/// Changes an account. Resetting the password or disabling signs the user out everywhere.
/// Your own address and password aren't changed here but with `PATCH /me` and
/// `PUT /auth/password`, which ask for your current password.
#[utoipa::path(patch, path = "/users/{id}", tag = "users", request_body = UpdateUserRequest,
    params(("id" = i64, Path, description = "User id")),
    responses(
        (status = 200, body = UserDto),
        (status = 400, description = "`invalid_password`, `invalid_email`, or `bad_request`: a role or library that doesn't exist, or a library list for a role with full library access", body = truckbed_core::ApiErrorBody),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, description = "The account's role, or its new one, has a permission or settings area you don't hold; or it is your own role, email address or password", body = truckbed_core::ApiErrorBody),
        (status = 404, body = truckbed_core::ApiErrorBody),
        (status = 409, description = "`email_taken`, or `conflict`: it would remove the last admin, or disable your own account", body = truckbed_core::ApiErrorBody),
    ))]
pub async fn update_user(
    State(state): State<AppState>,
    ManageUsers(actor): ManageUsers,
    Path(id): Path<i64>,
    Json(req): Json<UpdateUserRequest>,
) -> ApiResult<Json<UserDto>> {
    let existing = password_target(&state, &actor.user, id).await?;
    // The role, when the request names another one than the account has.
    let new_role = match req.role_id {
        Some(role_id) if role_id != existing.role_id => {
            Some(super::roles::role_for_new(&state, Some(role_id)).await?)
        }
        _ => None,
    };
    if new_role.is_some() && id == actor.user.id && !actor.user.is_admin() {
        return Err(ApiError::forbidden("you can't change your own role"));
    }
    if id == actor.user.id && (req.email.is_some() || req.password.is_some()) {
        // The routes for your own ask for the current password: an open session isn't enough.
        return Err(ApiError::forbidden(
            "you can't change your own email address or password here: your profile does, with \
             your current password",
        ));
    }
    if id == actor.user.id && req.disabled == Some(true) {
        return Err(ApiError::conflict("you can't disable your own account"));
    }
    let password_hash = match req.password {
        Some(password) => {
            valid_password(&password)?;
            Some(truckbed_auth::hash_password(password).await?)
        }
        None => None,
    };
    let sign_out = password_hash.is_some() || req.disabled == Some(true);
    let email = email_change(req.email)?;
    // An address set here counts as confirmed.
    let email_verified = match (&email, req.email_verified) {
        (_, Some(v)) => Some(v),
        (Some(Some(_)), None) => Some(true),
        _ => None,
    };
    let updated = users::update_as(
        &state.db,
        id,
        &UserUpdate {
            display_name: display_name(req.display_name)?,
            password_hash,
            role: new_role.as_ref().map(super::roles::by_id),
            library_access: req.library_access,
            library_ids: req.library_ids,
            disabled: req.disabled,
            email,
            email_verified,
            // A confirmed address leaves nothing to wait for.
            awaiting_email: (email_verified == Some(true)).then_some(false),
        },
        actor.user.permissions,
    )
    .await?;
    if !updated {
        return Err(ApiError::not_found("user"));
    }
    if sign_out {
        // Never the caller's own account: both are refused for it above.
        sessions::delete_for_user(&state.db, id, None).await?;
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
    responses(
        (status = 204, description = "Deleted"),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, description = "The account's role has a permission or settings area you don't hold", body = truckbed_core::ApiErrorBody),
        (status = 404, body = truckbed_core::ApiErrorBody),
        (status = 409, description = "Your own account, or the last admin", body = truckbed_core::ApiErrorBody),
    ))]
pub async fn delete_user(
    State(state): State<AppState>,
    ManageUsers(actor): ManageUsers,
    Path(id): Path<i64>,
) -> ApiResult<StatusCode> {
    if id == actor.user.id {
        return Err(ApiError::conflict("you can't delete your own account"));
    }
    if !users::delete_as(&state.db, id, actor.user.permissions).await? {
        return Err(ApiError::not_found("user"));
    }
    state.bus.publish(Event::UserDeleted { user_id: id });
    Ok(StatusCode::NO_CONTENT)
}

fn links_unavailable() -> ApiError {
    ApiError::new(
        StatusCode::CONFLICT,
        "email_links_unavailable",
        "this server can't send email links: set up email and the server's public address",
    )
}

/// Emails the account a password reset link, at its confirmed address. The same rules as
/// setting its password (`PATCH /users/{id}`) apply, and the same as a reset someone asks
/// for on the sign-in page: one email per account every few minutes, none for a disabled
/// account. Works whether or not `auth.password_reset` offers resets on the sign-in page,
/// as long as email links can be sent (`smtp` and `server.public_url` set).
#[utoipa::path(post, path = "/users/{id}/password-reset", tag = "users",
    params(("id" = i64, Path, description = "User id")),
    responses(
        (status = 202, description = "The email is on its way"),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, description = "The account's role has a permission or settings area you don't hold", body = truckbed_core::ApiErrorBody),
        (status = 404, body = truckbed_core::ApiErrorBody),
        (status = 409, description = "`email_links_unavailable` (email or the server's public address isn't set up), `no_email_address` (the account has no confirmed address) or `account_disabled`", body = truckbed_core::ApiErrorBody),
        (status = 429, description = "`reset_email_recent`: one went to this account in the last few minutes", body = truckbed_core::ApiErrorBody),
        (status = 502, description = "`email_failed`", body = truckbed_core::ApiErrorBody),
    ))]
pub async fn send_password_reset(
    State(state): State<AppState>,
    ManageUsers(actor): ManageUsers,
    Path(id): Path<i64>,
) -> ApiResult<StatusCode> {
    let target = password_target(&state, &actor.user, id).await?;
    if !state.accounts.policy().can_send_links() {
        return Err(links_unavailable());
    }
    if target.disabled {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "account_disabled",
            "this account is disabled: enable it first",
        ));
    }
    let Some(email) = target.email.as_deref().filter(|_| target.email_verified) else {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "no_email_address",
            "this account has no confirmed email address",
        ));
    };
    let cap = actor.user.permissions;
    match crate::emails::send_reset_link(&state, id, &target.display_name, email, cap).await? {
        LinkEmail::Sent => {}
        LinkEmail::Recent => {
            return Err(ApiError::new(
                StatusCode::TOO_MANY_REQUESTS,
                "reset_email_recent",
                "a reset email went to this account in the last few minutes: try again later",
            ));
        }
        LinkEmail::Unavailable => return Err(links_unavailable()),
    }
    tracing::info!(
        user_id = id,
        by = actor.user.id,
        "password reset email sent by an admin"
    );
    Ok(StatusCode::ACCEPTED)
}

// ---- preferences --------------------------------------------------------------------------

/// Per-user UI preferences (DESIGN.md §10–11). Stored server-side so they follow the user
/// to every device. In a stored document, a missing field is at its default, and a field that
/// isn't one of these is dropped.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", default)]
pub struct UserPreferences {
    /// Show 4K/HDR badges on cards.
    pub show_tech_badges: bool,
    pub density: Density,
    /// Start the next episode automatically, after a countdown.
    pub autoplay_next: bool,
    pub subtitle_size: SubtitleSize,
    /// Dark box behind subtitles.
    pub subtitle_background: bool,
    /// Color of subtitle text.
    pub subtitle_color: SubtitleColor,
    /// Edge around subtitle letters, for contrast without (or with) the box.
    pub subtitle_edge: SubtitleEdge,
    /// Single-letter keyboard shortcuts (DESIGN.md §10).
    pub keyboard_shortcuts: bool,
    /// Your own theme; `null` for the server's. Only a role that lets its accounts choose
    /// takes one, and only themes the role allows. `GET /appearance` says what you wear.
    pub theme: Option<ThemeChoice>,
    /// The audio language to pick at playback start, as an ISO 639 code (any form: `de`,
    /// `ger`, `deu`; stored as ISO 639-2/B). `null` for your role's.
    pub audio_language: Option<String>,
    /// The subtitle language to pick, in the same form. `null` for your role's.
    pub subtitle_language: Option<String>,
    /// When subtitles show. `null` for your role's.
    pub subtitle_mode: Option<SubtitleMode>,
    /// Open/closed state of disclosure panels, by panel id (e.g. `techDetails`).
    #[schema(value_type = BTreeMap<String, bool>)]
    pub disclosure: BTreeMap<String, bool>,
    /// View settings per library, keyed by library id.
    #[schema(value_type = BTreeMap<String, LibraryViewPrefs>)]
    pub libraries: BTreeMap<String, LibraryViewPrefs>,
}

impl Default for UserPreferences {
    fn default() -> Self {
        Self {
            show_tech_badges: false,
            density: Density::Comfortable,
            autoplay_next: true,
            subtitle_size: SubtitleSize::Medium,
            subtitle_background: true,
            subtitle_color: SubtitleColor::White,
            subtitle_edge: SubtitleEdge::Outline,
            keyboard_shortcuts: true,
            theme: None,
            audio_language: None,
            subtitle_language: None,
            subtitle_mode: None,
            disclosure: Default::default(),
            libraries: Default::default(),
        }
    }
}

/// The theme choice in a stored preferences document. A name that is no theme can't be worn:
/// a choice that shows one is no choice, and one it doesn't show becomes that field's default.
fn stored_theme(mut stored: serde_json::Value) -> Option<ThemeChoice> {
    let fields = stored.as_object_mut()?;
    let pair = fields.get("matchDevice") == Some(&serde_json::Value::Bool(true));
    for (field, shown) in [("theme", !pair), ("darkTheme", pair), ("lightTheme", pair)] {
        let names_a_theme = |name: &serde_json::Value| {
            let name = name.as_str().map(str::parse::<ThemeId>);
            matches!(name, Some(Ok(_)))
        };
        if fields.get(field).is_some_and(|name| !names_a_theme(name)) {
            if shown {
                return None;
            }
            fields.remove(field);
        }
    }
    serde_json::from_value(stored).ok()
}

impl UserPreferences {
    /// Reads a stored document; `None` when it isn't one. Its theme choice is read on its own
    /// ([`stored_theme`]): a theme that is gone costs nobody the rest of their preferences.
    pub fn from_stored(data: &str) -> Option<Self> {
        let mut document: serde_json::Value = serde_json::from_str(data).ok()?;
        let theme = document.get_mut("theme").map(serde_json::Value::take);
        let mut prefs: Self = serde_json::from_value(document).ok()?;
        prefs.theme = theme.and_then(stored_theme);
        Some(prefs)
    }

    /// The three language defaults, as they are stored here.
    pub fn languages(&self) -> LanguageDefaults {
        LanguageDefaults {
            audio_language: self.audio_language.clone(),
            subtitle_language: self.subtitle_language.clone(),
            subtitle_mode: self.subtitle_mode,
        }
    }

    /// Puts each language in its stored form; a message for a value that is no language code.
    pub fn canonicalize(&mut self) -> Result<(), String> {
        let languages = self.languages().canonical()?;
        self.audio_language = languages.audio_language;
        self.subtitle_language = languages.subtitle_language;
        Ok(())
    }

    /// Bounds that keep one user's document small.
    pub fn validate(&self) -> Result<(), String> {
        if self.disclosure.len() > 200 || self.disclosure.keys().any(|k| k.len() > 64) {
            return Err("too many disclosure entries".into());
        }
        if self.libraries.len() > 500 || self.libraries.keys().any(|k| k.parse::<i64>().is_err()) {
            return Err("libraries must be keyed by library id".into());
        }
        for lib in self.libraries.values() {
            if lib.columns.len() > 30
                || lib.filters.codecs.len() > 30
                || lib.filters.resolutions.len() > 4
            {
                return Err("too many columns or filter values".into());
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum Density {
    #[default]
    Comfortable,
    Compact,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum SubtitleSize {
    Small,
    #[default]
    Medium,
    Large,
}

/// Subtitle text colors: the usual caption palette, each readable on the dark box.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum SubtitleColor {
    #[default]
    White,
    Yellow,
    Cyan,
    Green,
}

/// How subtitle letters are edged (the usual caption edge styles).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum SubtitleEdge {
    None,
    /// A dark outline all round.
    #[default]
    Outline,
    /// A soft shadow down and to the right.
    Shadow,
    /// Lit from above: a dark edge below.
    Raised,
    /// Pressed in: a dark edge above.
    Depressed,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum LibraryView {
    #[default]
    Grid,
    List,
}

/// How one library is shown: remembered per user (DESIGN.md §5.2).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", default)]
pub struct LibraryViewPrefs {
    pub view: LibraryView,
    pub sort: SortField,
    pub order: SortOrder,
    pub group: GroupBy,
    pub filters: LibraryFilters,
    /// Visible list-view columns, in order (empty: the defaults).
    pub columns: Vec<String>,
}

/// Your UI preferences (defaults until first saved).
#[utoipa::path(get, path = "/me/preferences", tag = "users",
    responses(
        (status = 200, body = UserPreferences),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, body = truckbed_core::ApiErrorBody),
    ))]
pub async fn get_preferences(
    State(state): State<AppState>,
    current: CurrentUser,
) -> ApiResult<Json<UserPreferences>> {
    Ok(Json(stored_preferences(&state, current.user.id).await?))
}

/// A user's saved preferences, or the defaults.
pub(crate) async fn stored_preferences(
    state: &AppState,
    user_id: i64,
) -> ApiResult<UserPreferences> {
    let stored = user_data::preferences(&state.db, user_id).await?;
    Ok(read_preferences(stored.as_deref()))
}

/// What a stored document says, or the defaults.
fn read_preferences(stored: Option<&str>) -> UserPreferences {
    // A document from an older version may not parse field-for-field: fall back to
    // defaults rather than locking the user out of their settings.
    stored
        .and_then(UserPreferences::from_stored)
        .unwrap_or_default()
}

/// Changes to your UI preferences. A field with a value replaces the stored one, `null` puts
/// it back to its default, and a field left out stays as it is.
#[derive(Debug, Default, PartialEq, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct UpdatePreferencesRequest {
    /// Show 4K/HDR badges on cards.
    #[serde(default, deserialize_with = "named")]
    pub show_tech_badges: Option<Option<bool>>,
    #[serde(default, deserialize_with = "named")]
    pub density: Option<Option<Density>>,
    /// Start the next episode automatically, after a countdown.
    #[serde(default, deserialize_with = "named")]
    pub autoplay_next: Option<Option<bool>>,
    #[serde(default, deserialize_with = "named")]
    pub subtitle_size: Option<Option<SubtitleSize>>,
    /// Dark box behind subtitles.
    #[serde(default, deserialize_with = "named")]
    pub subtitle_background: Option<Option<bool>>,
    /// Color of subtitle text.
    #[serde(default, deserialize_with = "named")]
    pub subtitle_color: Option<Option<SubtitleColor>>,
    /// Edge around subtitle letters, for contrast without (or with) the box.
    #[serde(default, deserialize_with = "named")]
    pub subtitle_edge: Option<Option<SubtitleEdge>>,
    /// Single-letter keyboard shortcuts (DESIGN.md §10).
    #[serde(default, deserialize_with = "named")]
    pub keyboard_shortcuts: Option<Option<bool>>,
    /// Your own theme; `null` for the server's. Your role must let you choose one, and allow
    /// the themes it names; `null` is always allowed.
    #[serde(default, deserialize_with = "named")]
    pub theme: Option<Option<ThemeChoice>>,
    /// The audio language to pick at playback start, as an ISO 639 code (any form: `de`,
    /// `ger`, `deu`). `null` for your role's.
    #[serde(default, deserialize_with = "named")]
    pub audio_language: Option<Option<String>>,
    /// The subtitle language to pick, in the same form. `null` for your role's.
    #[serde(default, deserialize_with = "named")]
    pub subtitle_language: Option<Option<String>>,
    /// When subtitles show. `null` for your role's.
    #[serde(default, deserialize_with = "named")]
    pub subtitle_mode: Option<Option<SubtitleMode>>,
    /// Open/closed state of disclosure panels, by panel id. Each panel is a field of its own:
    /// `null` forgets its state, and a panel left out keeps it.
    #[serde(default, deserialize_with = "named")]
    pub disclosure: Option<Option<BTreeMap<String, Option<bool>>>>,
    /// View settings by library id. Each library is a field of its own: a view replaces the
    /// stored one whole, `null` forgets it, and a library left out keeps its view.
    #[serde(default, deserialize_with = "named")]
    #[schema(value_type = Option<BTreeMap<String, LibraryViewChange>>)]
    pub libraries: Option<Option<BTreeMap<String, Option<LibraryViewPrefs>>>>,
}

/// What a change says about one library: its new view, or `null` to forget the one it has.
// The contract's name for `Option<LibraryViewPrefs>`, which utoipa can't describe as a map's value.
#[derive(ToSchema)]
pub struct LibraryViewChange(pub Option<LibraryViewPrefs>);

/// Reads a field that is in the request: `Some(None)` for `null`, which by itself serde reads
/// like a field left out.
fn named<'de, T: Deserialize<'de>, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<Option<T>>, D::Error> {
    Option::deserialize(deserializer).map(Some)
}

/// Puts what a request says about a field in place of the `stored` value.
fn put<T>(stored: &mut T, change: Option<Option<T>>, default: T) {
    if let Some(value) = change {
        *stored = value.unwrap_or(default);
    }
}

/// [`put`] for a map, in which each entry is a field of its own.
fn put_entries<T>(
    stored: &mut BTreeMap<String, T>,
    change: Option<Option<BTreeMap<String, Option<T>>>>,
) {
    match change {
        None => {}
        Some(None) => stored.clear(),
        Some(Some(entries)) => {
            for (key, value) in entries {
                match value {
                    Some(value) => stored.insert(key, value),
                    None => stored.remove(&key),
                };
            }
        }
    }
}

impl UpdatePreferencesRequest {
    /// The whole document after this change to the stored one (`prefs`); a message when that
    /// isn't one an account can have.
    fn apply(self, mut prefs: UserPreferences) -> Result<UserPreferences, String> {
        let new = UserPreferences::default();
        put(
            &mut prefs.show_tech_badges,
            self.show_tech_badges,
            new.show_tech_badges,
        );
        put(&mut prefs.density, self.density, new.density);
        put(
            &mut prefs.autoplay_next,
            self.autoplay_next,
            new.autoplay_next,
        );
        put(
            &mut prefs.subtitle_size,
            self.subtitle_size,
            new.subtitle_size,
        );
        put(
            &mut prefs.subtitle_background,
            self.subtitle_background,
            new.subtitle_background,
        );
        put(
            &mut prefs.subtitle_color,
            self.subtitle_color,
            new.subtitle_color,
        );
        put(
            &mut prefs.subtitle_edge,
            self.subtitle_edge,
            new.subtitle_edge,
        );
        put(
            &mut prefs.keyboard_shortcuts,
            self.keyboard_shortcuts,
            new.keyboard_shortcuts,
        );
        // In these, `null` is a value of the document too, and the default.
        prefs.theme = self.theme.unwrap_or(prefs.theme);
        prefs.audio_language = self.audio_language.unwrap_or(prefs.audio_language);
        prefs.subtitle_language = self.subtitle_language.unwrap_or(prefs.subtitle_language);
        prefs.subtitle_mode = self.subtitle_mode.unwrap_or(prefs.subtitle_mode);
        put_entries(&mut prefs.disclosure, self.disclosure);
        put_entries(&mut prefs.libraries, self.libraries);
        prefs.validate()?;
        prefs.canonicalize()?;
        Ok(prefs)
    }
}

/// Changes your UI preferences: only what the request names. Answers with the whole document
/// after the change. A `theme` must be one your role lets you pick (400), and the role must let
/// you choose at all (403). A language that is no language code is a 400.
#[utoipa::path(patch, path = "/me/preferences", tag = "users", request_body = UpdatePreferencesRequest,
    responses(
        (status = 200, body = UserPreferences),
        (status = 400, body = truckbed_core::ApiErrorBody),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, body = truckbed_core::ApiErrorBody),
    ))]
pub async fn update_preferences(
    State(state): State<AppState>,
    current: CurrentUser,
    Json(req): Json<UpdatePreferencesRequest>,
) -> ApiResult<Json<UserPreferences>> {
    // Only one the request names: whoever holds a theme their role stopped allowing can still
    // change the rest.
    if let Some(Some(choice)) = &req.theme {
        crate::routes::themes::check_own_choice(&state, &current.user, choice).await?;
    }
    let change = |stored: Option<&str>| -> ApiResult<_> {
        let stored = read_preferences(stored);
        if req == UpdatePreferencesRequest::default() {
            return Ok((None, stored));
        }
        let prefs = req.apply(stored).map_err(ApiError::bad_request)?;
        let data = serde_json::to_string(&prefs).map_err(ApiError::internal)?;
        Ok((Some(data), prefs))
    };
    let prefs = user_data::change_preferences(&state.db, current.user.id, change).await?;
    Ok(Json(prefs))
}

fn devices(list: Vec<sessions::Session>, current: Option<i64>) -> Vec<DeviceDto> {
    list.into_iter()
        .map(|s| DeviceDto {
            current: Some(s.id) == current,
            id: s.id,
            device_name: s.device_name,
            client: s.client,
            created_at: s.created_at,
            last_seen_at: s.last_seen_at,
        })
        .collect()
}

/// Devices you're signed in on, most recently used first.
#[utoipa::path(get, path = "/me/sessions", tag = "users",
    responses(
        (status = 200, body = [DeviceDto]),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, body = truckbed_core::ApiErrorBody),
    ))]
pub async fn my_devices(
    State(state): State<AppState>,
    current: CurrentUser,
) -> ApiResult<Json<Vec<DeviceDto>>> {
    let list = sessions::list_for_user(&state.db, current.user.id).await?;
    Ok(Json(devices(list, current.session_id)))
}

/// Signs one of your devices out.
#[utoipa::path(delete, path = "/me/sessions/{id}", tag = "users",
    params(("id" = i64, Path, description = "Session id")),
    responses(
        (status = 204, description = "Signed out"),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, body = truckbed_core::ApiErrorBody),
        (status = 404, body = truckbed_core::ApiErrorBody),
    ))]
pub async fn sign_out_device(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<i64>,
) -> ApiResult<StatusCode> {
    if !sessions::delete_own(&state.db, current.user.id, id).await? {
        return Err(ApiError::not_found("session"));
    }
    Ok(StatusCode::NO_CONTENT)
}

/// Signs out every device but this one.
#[utoipa::path(delete, path = "/me/sessions", tag = "users",
    responses(
        (status = 204, description = "Signed out"),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, body = truckbed_core::ApiErrorBody),
    ))]
pub async fn sign_out_other_devices(
    State(state): State<AppState>,
    current: CurrentUser,
) -> ApiResult<StatusCode> {
    sessions::delete_for_user(&state.db, current.user.id, current.session_id).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// A user's signed-in devices. Needs the `manage_users` permission.
#[utoipa::path(get, path = "/users/{id}/sessions", tag = "users",
    params(("id" = i64, Path, description = "User id")),
    responses(
        (status = 200, body = [DeviceDto]),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, body = truckbed_core::ApiErrorBody),
        (status = 404, body = truckbed_core::ApiErrorBody),
    ))]
pub async fn user_devices(
    State(state): State<AppState>,
    ManageUsers(actor): ManageUsers,
    Path(id): Path<i64>,
) -> ApiResult<Json<Vec<DeviceDto>>> {
    users::get(&state.db, id)
        .await?
        .ok_or_else(|| ApiError::not_found("user"))?;
    let list = sessions::list_for_user(&state.db, id).await?;
    Ok(Json(devices(list, actor.session_id)))
}

/// Signs a user out on every device. Your own current device stays signed in. Needs the
/// `manage_users` permission, and every permission and settings area the user's role holds.
#[utoipa::path(delete, path = "/users/{id}/sessions", tag = "users",
    params(("id" = i64, Path, description = "User id")),
    responses(
        (status = 204, description = "Signed out"),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, description = "The account's role has a permission or settings area you don't hold", body = truckbed_core::ApiErrorBody),
        (status = 404, body = truckbed_core::ApiErrorBody),
    ))]
pub async fn sign_out_user(
    State(state): State<AppState>,
    ManageUsers(actor): ManageUsers,
    Path(id): Path<i64>,
) -> ApiResult<StatusCode> {
    let keep = actor.session_id.filter(|_| id == actor.user.id);
    if !sessions::delete_for_user_as(&state.db, id, keep, actor.user.permissions).await? {
        return Err(ApiError::not_found("user"));
    }
    Ok(StatusCode::NO_CONTENT)
}

/// Changes your own profile: the name other people see, and your email address. A new
/// address gets a confirmation link (when email is set up); until it's confirmed, reset
/// links don't go there. Changing or removing the address needs your current password, and an
/// earlier confirmed address is told.
#[utoipa::path(patch, path = "/me", tag = "users", request_body = UpdateMeRequest,
    responses(
        (status = 200, body = UserDto),
        (status = 400, description = "`invalid_email`, `bad_request` (the name), or `password_required`: the address changes and `currentPassword` is missing", body = truckbed_core::ApiErrorBody),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, description = "`wrong_password`", body = truckbed_core::ApiErrorBody),
        (status = 409, description = "`email_taken`", body = truckbed_core::ApiErrorBody),
        (status = 429, description = "Too many new addresses or wrong passwords in a short time", body = truckbed_core::ApiErrorBody),
    ))]
pub async fn update_me(
    State(state): State<AppState>,
    current: CurrentUser,
    Json(req): Json<UpdateMeRequest>,
) -> ApiResult<Json<UserDto>> {
    let name = match req.display_name {
        Some(name) => Some(check_display_name(&name).map_err(ApiError::bad_request)?),
        None => None,
    };
    let email = email_change(req.email)?.filter(|new| {
        // Unchanged (apart from case): keep its confirmation.
        !matches!((new, &current.user.email), (Some(n), Some(o)) if n.eq_ignore_ascii_case(o))
            && !(new.is_none() && current.user.email.is_none())
    });
    if email.is_some() {
        // Whoever holds the confirmed address can reset the password.
        let password = req.current_password.ok_or_else(|| {
            ApiError::new(
                StatusCode::BAD_REQUEST,
                "password_required",
                "changing your email address needs your current password",
            )
        })?;
        super::security::confirm_password(&state, current.user.id, password).await?;
    }
    if matches!(email, Some(Some(_))) {
        // Each new address gets an email, and it may be anyone's.
        super::account::throttle(&state, &format!("address:{}", current.user.id)).await?;
    }
    users::update(
        &state.db,
        current.user.id,
        &UserUpdate {
            display_name: name,
            email_verified: email.as_ref().map(|_| false),
            email: email.clone(),
            ..Default::default()
        },
    )
    .await?;
    if email.is_some()
        && current.user.email_verified
        && let Some(old) = &current.user.email
    {
        crate::emails::notify_address_changed(&state, &current.user.display_name, old);
    }
    if let Some(Some(address)) = &email
        && state.accounts.policy().can_send_links()
        && let Err(e) = crate::emails::send_verify_link(
            &state,
            current.user.id,
            &current.user.display_name,
            address,
        )
        .await
    {
        tracing::warn!("confirmation email failed: {}", e.message());
    }
    state.bus.publish(Event::UserUpdated {
        user_id: current.user.id,
    });
    let user = users::get(&state.db, current.user.id)
        .await?
        .ok_or_else(ApiError::unauthorized)?;
    Ok(Json(super::auth::me_dto(&state, user).await?))
}

/// Pixel size of stored profile pictures (square). Shown at most ~96 CSS px, so 256 covers
/// 2.5x screens.
const AVATAR_PX: u32 = 256;

/// Decodes an uploaded picture (PNG, JPEG or WebP; the content decides, not the header),
/// turns it upright, crops it to the center square and re-encodes it as a small JPEG. The
/// original never reaches the disk, so its metadata (location, camera) doesn't either.
fn avatar_jpeg(data: &[u8]) -> Result<Vec<u8>, String> {
    let img = crate::images::decode_upload(data)?;
    let side = img.width().min(img.height());
    let square = img.crop_imm(
        (img.width() - side) / 2,
        (img.height() - side) / 2,
        side,
        side,
    );
    let small = square
        .resize_exact(AVATAR_PX, AVATAR_PX, image::imageops::FilterType::Lanczos3)
        .into_rgb8();
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 85)
        .encode_image(&small)
        .map_err(|e| e.to_string())?;
    Ok(out)
}

/// Sets your profile picture. Send the image itself as the body (PNG, JPEG or WebP, up to
/// 2 MB); it's cropped to a square and stored small.
#[utoipa::path(put, path = "/me/avatar", tag = "users",
    request_body(content = crate::dto::BinaryBody, content_type = "image/*", description = "The picture"),
    responses(
        (status = 200, body = UserDto),
        (status = 400, body = truckbed_core::ApiErrorBody),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, body = truckbed_core::ApiErrorBody),
    ))]
pub async fn put_avatar(
    State(state): State<AppState>,
    current: CurrentUser,
    Bytes(body): Bytes,
) -> ApiResult<Json<UserDto>> {
    let jpeg = tokio::task::spawn_blocking(move || avatar_jpeg(&body))
        .await
        .map_err(ApiError::internal)?
        .map_err(ApiError::bad_request)?;
    users::set_avatar(&state.db, current.user.id, Some(&jpeg)).await?;
    state.bus.publish(Event::UserUpdated {
        user_id: current.user.id,
    });
    let user = users::get(&state.db, current.user.id)
        .await?
        .ok_or_else(ApiError::unauthorized)?;
    Ok(Json(user.into()))
}

/// Removes your profile picture (back to your initial).
#[utoipa::path(delete, path = "/me/avatar", tag = "users",
    responses(
        (status = 200, body = UserDto),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, body = truckbed_core::ApiErrorBody),
    ))]
pub async fn delete_avatar(
    State(state): State<AppState>,
    current: CurrentUser,
) -> ApiResult<Json<UserDto>> {
    users::set_avatar(&state.db, current.user.id, None).await?;
    state.bus.publish(Event::UserUpdated {
        user_id: current.user.id,
    });
    let user = users::get(&state.db, current.user.id)
        .await?
        .ok_or_else(ApiError::unauthorized)?;
    Ok(Json(user.into()))
}

/// A user's profile picture (JPEG). Use the user's `avatarUrl`: it changes with the picture,
/// so the response can be cached for good.
#[utoipa::path(get, path = "/users/{id}/avatar", tag = "users",
    params(("id" = i64, Path, description = "User id")),
    responses(
        (status = 200, description = "The picture", content_type = "image/jpeg"),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, body = truckbed_core::ApiErrorBody),
        (status = 404, body = truckbed_core::ApiErrorBody),
    ))]
pub async fn get_avatar(
    State(state): State<AppState>,
    _current: CurrentUser,
    Path(id): Path<i64>,
) -> ApiResult<Response> {
    let (image, _) = users::avatar(&state.db, id)
        .await?
        .ok_or_else(|| ApiError::not_found("profile picture"))?;
    let mut headers = HeaderMap::new();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static("image/jpeg"));
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, max-age=31536000, immutable"),
    );
    Ok((headers, image).into_response())
}
