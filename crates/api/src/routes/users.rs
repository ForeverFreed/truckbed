//! User management (admins), and each user's own preferences.

use axum::Json;
use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::http::{HeaderMap, HeaderValue, header};
use axum::response::{IntoResponse, Response};
use truckbed_auth::{check_display_name, check_password_policy, check_username};
use truckbed_core::events::Event;
use truckbed_core::model::Role;
use truckbed_db::sessions;
use truckbed_db::users::{self, NewUser, UserUpdate};

use crate::dto::{
    CreateUserRequest, DeviceDto, UpdateMeRequest, UpdateUserRequest, UserDto, UserPreferences,
};
use crate::error::{ApiError, ApiResult};
use crate::state::{AdminUser, AppState, CurrentUser};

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

/// An email address from a request: `None` when not given, `Some(None)` for `""` (remove).
fn email_change(email: Option<String>) -> ApiResult<Option<Option<String>>> {
    match email.as_deref().map(str::trim) {
        None => Ok(None),
        Some("") => Ok(Some(None)),
        Some(e) => truckbed_auth::mail::check_email(e)
            .map(|e| Some(Some(e)))
            .map_err(ApiError::bad_request),
    }
}

/// Every account on the server.
#[utoipa::path(get, path = "/users", tag = "users",
    responses((status = 200, body = [UserDto]), (status = 403, body = truckbed_core::ApiErrorBody)))]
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
    responses((status = 201, body = UserDto), (status = 409, description = "Username taken", body = truckbed_core::ApiErrorBody)))]
pub async fn create_user(
    State(state): State<AppState>,
    _admin: AdminUser,
    Json(req): Json<CreateUserRequest>,
) -> ApiResult<(StatusCode, Json<UserDto>)> {
    check_username(&req.username).map_err(ApiError::bad_request)?;
    check_password_policy(&req.password).map_err(ApiError::bad_request)?;
    let email = email_change(req.email)?.flatten();
    let hash = truckbed_auth::hash_password(req.password).await?;
    let id = users::create(
        &state.db,
        &NewUser {
            display_name: display_name(req.display_name)?.unwrap_or_else(|| req.username.clone()),
            username: req.username,
            password_hash: hash,
            role: req.role,
            all_libraries: req.all_libraries,
            library_ids: req.library_ids,
            email_verified: email.is_some(),
            email,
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
    responses((status = 200, body = UserDto), (status = 404, body = truckbed_core::ApiErrorBody)))]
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
            Some(truckbed_auth::hash_password(password).await?)
        }
        None => None,
    };
    let sign_out = password_hash.is_some() || req.disabled == Some(true);
    let email = email_change(req.email)?;
    // An address an admin sets counts as confirmed.
    let email_verified = match (&email, req.email_verified) {
        (_, Some(v)) => Some(v),
        (Some(Some(_)), None) => Some(true),
        _ => None,
    };
    users::update(
        &state.db,
        id,
        &UserUpdate {
            display_name: display_name(req.display_name)?,
            password_hash,
            role: req.role,
            all_libraries: req.all_libraries,
            library_ids: req.library_ids,
            disabled: req.disabled,
            email,
            email_verified,
        },
    )
    .await?;
    if email_verified == Some(true) {
        users::set_awaiting_email(&state.db, id, false).await?;
    }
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
    responses((status = 204, description = "Deleted"), (status = 409, body = truckbed_core::ApiErrorBody)))]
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
    responses((status = 200, body = UserPreferences), (status = 401, body = truckbed_core::ApiErrorBody)))]
pub async fn get_preferences(
    State(state): State<AppState>,
    current: CurrentUser,
) -> ApiResult<Json<UserPreferences>> {
    let stored = truckbed_db::user_data::preferences(&state.db, current.user.id).await?;
    // A document from an older version may not parse field-for-field: fall back to
    // defaults rather than locking the user out of their settings.
    let prefs = stored
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();
    Ok(Json(prefs))
}

/// Replaces your UI preferences.
#[utoipa::path(put, path = "/me/preferences", tag = "users", request_body = UserPreferences,
    responses((status = 200, body = UserPreferences), (status = 400, body = truckbed_core::ApiErrorBody)))]
pub async fn put_preferences(
    State(state): State<AppState>,
    current: CurrentUser,
    Json(prefs): Json<UserPreferences>,
) -> ApiResult<Json<UserPreferences>> {
    prefs.validate().map_err(ApiError::bad_request)?;
    let data = serde_json::to_string(&prefs).map_err(ApiError::internal)?;
    truckbed_db::user_data::set_preferences(&state.db, current.user.id, &data).await?;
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
    responses((status = 200, body = [DeviceDto]), (status = 401, body = truckbed_core::ApiErrorBody)))]
pub async fn my_devices(
    State(state): State<AppState>,
    current: CurrentUser,
) -> ApiResult<Json<Vec<DeviceDto>>> {
    let list = sessions::list_for_user(&state.db, current.user.id).await?;
    Ok(Json(devices(list, Some(current.session_id))))
}

/// Signs one of your devices out.
#[utoipa::path(delete, path = "/me/sessions/{id}", tag = "users",
    params(("id" = i64, Path, description = "Session id")),
    responses((status = 204, description = "Signed out"), (status = 404, body = truckbed_core::ApiErrorBody)))]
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
    responses((status = 204, description = "Signed out")))]
pub async fn sign_out_other_devices(
    State(state): State<AppState>,
    current: CurrentUser,
) -> ApiResult<StatusCode> {
    sessions::delete_for_user(&state.db, current.user.id, Some(current.session_id)).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// A user's signed-in devices (admins).
#[utoipa::path(get, path = "/users/{id}/sessions", tag = "users",
    params(("id" = i64, Path, description = "User id")),
    responses((status = 200, body = [DeviceDto]), (status = 404, body = truckbed_core::ApiErrorBody)))]
pub async fn user_devices(
    State(state): State<AppState>,
    AdminUser(admin): AdminUser,
    Path(id): Path<i64>,
) -> ApiResult<Json<Vec<DeviceDto>>> {
    users::get(&state.db, id)
        .await?
        .ok_or_else(|| ApiError::not_found("user"))?;
    let list = sessions::list_for_user(&state.db, id).await?;
    Ok(Json(devices(list, Some(admin.session_id))))
}

/// Signs a user out on every device (admins). Your own current device stays signed in.
#[utoipa::path(delete, path = "/users/{id}/sessions", tag = "users",
    params(("id" = i64, Path, description = "User id")),
    responses((status = 204, description = "Signed out"), (status = 404, body = truckbed_core::ApiErrorBody)))]
pub async fn sign_out_user(
    State(state): State<AppState>,
    AdminUser(admin): AdminUser,
    Path(id): Path<i64>,
) -> ApiResult<StatusCode> {
    users::get(&state.db, id)
        .await?
        .ok_or_else(|| ApiError::not_found("user"))?;
    let keep = (id == admin.user.id).then_some(admin.session_id);
    sessions::delete_for_user(&state.db, id, keep).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Changes your own profile: the name other people see, and your email address. A new
/// address gets a confirmation link (when email is set up); until it's confirmed, reset
/// links don't go there.
#[utoipa::path(patch, path = "/me", tag = "users", request_body = UpdateMeRequest,
    responses((status = 200, body = UserDto), (status = 400, body = truckbed_core::ApiErrorBody)))]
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
    Ok(Json(super::auth::me_dto(&state, user)))
}

/// Pixel size of stored profile pictures (square). Shown at most ~96 CSS px, so 256 covers
/// 2.5x screens.
const AVATAR_PX: u32 = 256;

/// Decodes an uploaded picture (PNG, JPEG or WebP; the content decides, not the header),
/// turns it upright, crops it to the centre square and re-encodes it as a small JPEG. The
/// original never reaches the disk, so its metadata (location, camera) doesn't either.
fn avatar_jpeg(data: &[u8]) -> Result<Vec<u8>, String> {
    use image::ImageDecoder;
    let unreadable = |e: image::ImageError| format!("not a picture this server can read ({e})");
    let mut reader = image::ImageReader::new(std::io::Cursor::new(data))
        .with_guessed_format()
        .map_err(|e| e.to_string())?;
    if !matches!(
        reader.format(),
        Some(image::ImageFormat::Png | image::ImageFormat::Jpeg | image::ImageFormat::WebP)
    ) {
        return Err("use a PNG, JPEG or WebP picture".into());
    }
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(12_000);
    limits.max_image_height = Some(12_000);
    limits.max_alloc = Some(256 << 20);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().map_err(unreadable)?;
    let orientation = decoder
        .orientation()
        .unwrap_or(image::metadata::Orientation::NoTransforms);
    let mut img = image::DynamicImage::from_decoder(decoder).map_err(unreadable)?;
    img.apply_orientation(orientation);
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
    responses((status = 200, body = UserDto), (status = 400, body = truckbed_core::ApiErrorBody)))]
pub async fn put_avatar(
    State(state): State<AppState>,
    current: CurrentUser,
    body: Bytes,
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
    responses((status = 200, body = UserDto)))]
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
