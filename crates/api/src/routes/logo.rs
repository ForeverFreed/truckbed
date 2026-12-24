//! The server's logo: uploaded and removed on Server → Appearance (the `appearance` area), and
//! served to anyone, since the sign-in page shows it.

use axum::body::Body;
use axum::extract::State;
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use truckbed_core::events::Event;
use utoipa::IntoParams;

use crate::branding::{MAX_LOGO_BYTES, logo_png};
use crate::error::{ApiError, ApiResult};
use crate::extract::Query;
use crate::state::{AppState, AppearanceArea};

/// Sets the server's logo, shown instead of TruckBed's mark in the app and on the sign-in
/// page. Send the image itself as the body: PNG, JPEG or WebP, at most 1 MiB, checked by its
/// content (a file's name or `Content-Type` doesn't count; SVG isn't accepted). It's stored as a
/// PNG no larger than 1024 × 256 px. Publishes `appearance_changed`; `GET /system/info` then
/// gives its `logoUrl`.
#[utoipa::path(put, path = "/system/logo", tag = "system",
    request_body(content = crate::dto::BinaryBody, content_type = "image/*", description = "The picture"),
    responses(
        (status = 204, description = "Saved"),
        (status = 400, description = "Not a PNG, JPEG or WebP picture that can be read", body = truckbed_core::ApiErrorBody),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, body = truckbed_core::ApiErrorBody),
        (status = 413, description = "`logo_too_large`: over 1 MiB", body = truckbed_core::ApiErrorBody),
    ))]
pub async fn put_logo(
    State(state): State<AppState>,
    _manager: AppearanceArea,
    body: Body,
) -> ApiResult<StatusCode> {
    let data = axum::body::to_bytes(body, MAX_LOGO_BYTES)
        .await
        .map_err(|_| {
            ApiError::new(
                StatusCode::PAYLOAD_TOO_LARGE,
                "logo_too_large",
                "the logo can be at most 1 MiB",
            )
        })?;
    let png = tokio::task::spawn_blocking(move || logo_png(&data))
        .await
        .map_err(ApiError::internal)?
        .map_err(ApiError::bad_request)?;
    state.branding.set(png).await.map_err(ApiError::internal)?;
    state.bus.publish(Event::AppearanceChanged);
    Ok(StatusCode::NO_CONTENT)
}

/// Removes the server's logo: TruckBed's mark shows again. Publishes `appearance_changed`.
#[utoipa::path(delete, path = "/system/logo", tag = "system",
    responses(
        (status = 204, description = "Removed"),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, body = truckbed_core::ApiErrorBody),
    ))]
pub async fn delete_logo(
    State(state): State<AppState>,
    _manager: AppearanceArea,
) -> ApiResult<StatusCode> {
    state.branding.remove().await.map_err(ApiError::internal)?;
    state.bus.publish(Event::AppearanceChanged);
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct LogoParams {
    /// The version from `logoUrl`.
    pub v: Option<String>,
}

/// The server's logo (PNG). Needs no sign-in. Use `logoUrl` from `GET /system/info`: with
/// the current version the response is cached for good; without it, or with an old one,
/// clients check again each time.
#[utoipa::path(get, path = "/system/logo", tag = "system", security(), params(LogoParams),
    responses(
        (status = 200, description = "The logo", content_type = "image/png"),
        (status = 400, body = truckbed_core::ApiErrorBody),
        (status = 404, description = "There is no logo", body = truckbed_core::ApiErrorBody),
    ))]
pub async fn get_logo(
    State(state): State<AppState>,
    Query(params): Query<LogoParams>,
) -> ApiResult<Response> {
    let logo = state
        .branding
        .logo()
        .ok_or_else(|| ApiError::not_found("logo"))?;
    let mut headers = HeaderMap::new();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static("image/png"));
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    let cache = if params.v.as_deref() == Some(logo.version.as_str()) {
        "public, max-age=31536000, immutable"
    } else {
        "no-cache"
    };
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static(cache));
    Ok((headers, logo.png.clone()).into_response())
}
