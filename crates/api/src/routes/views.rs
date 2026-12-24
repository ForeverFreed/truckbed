//! Smart views (DESIGN.md §10): saved library views, listed in their owner's sidebar.

use axum::extract::State;
use axum::http::StatusCode;
use truckbed_db::views;

use crate::dto::{SavedQuery, SmartViewDto, SmartViewRequest};
use crate::error::{ApiError, ApiResult};
use crate::extract::{Json, Path};
use crate::state::{AppState, CurrentUser};

const MAX_NAME: usize = 80;

fn dto(v: views::SmartView) -> SmartViewDto {
    SmartViewDto {
        id: v.id,
        library_id: v.library_id,
        name: v.name,
        // A view saved by an older version that no longer parses shows the library unfiltered
        // rather than failing the whole list.
        query: serde_json::from_str(&v.query).unwrap_or_default(),
    }
}

/// Checks a view before it's stored; returns its name (trimmed) and query JSON.
async fn validate(
    state: &AppState,
    current: &CurrentUser,
    req: &SmartViewRequest,
) -> ApiResult<(String, String)> {
    let name = req.name.trim();
    if name.is_empty() || name.chars().count() > MAX_NAME {
        return Err(ApiError::bad_request(format!(
            "a view's name is 1–{MAX_NAME} characters"
        )));
    }
    if !current.user.can_access_library(req.library_id)
        || truckbed_db::libraries::get(&state.db, req.library_id)
            .await?
            .is_none()
    {
        return Err(ApiError::not_found("library"));
    }
    let query: &SavedQuery = &req.query;
    if query
        .search
        .as_deref()
        .is_some_and(|s| s.chars().count() > 200)
    {
        return Err(ApiError::bad_request("search is at most 200 characters"));
    }
    if let Some(filter) = &query.filter {
        filter.to_db().map_err(ApiError::bad_request)?;
    }
    let json = serde_json::to_string(query).map_err(ApiError::internal)?;
    Ok((name.to_owned(), json))
}

/// Your smart views, in sidebar order (only those of libraries you can still see).
#[utoipa::path(get, path = "/me/views", tag = "users",
    responses(
        (status = 200, body = Vec<SmartViewDto>),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, body = truckbed_core::ApiErrorBody),
    ))]
pub async fn list_views(
    State(state): State<AppState>,
    current: CurrentUser,
) -> ApiResult<Json<Vec<SmartViewDto>>> {
    let list = views::list(&state.db, current.user.id).await?;
    Ok(Json(
        list.into_iter()
            .filter(|v| current.user.can_access_library(v.library_id))
            .map(dto)
            .collect(),
    ))
}

/// Saves a library view under a name; it's added at the end of your sidebar list.
#[utoipa::path(post, path = "/me/views", tag = "users", request_body = SmartViewRequest,
    responses(
        (status = 201, body = SmartViewDto),
        (status = 400, body = truckbed_core::ApiErrorBody),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, body = truckbed_core::ApiErrorBody),
        (status = 404, body = truckbed_core::ApiErrorBody),
        (status = 409, description = "`view_limit`: you keep as many views as an account may", body = truckbed_core::ApiErrorBody),
    ))]
pub async fn create_view(
    State(state): State<AppState>,
    current: CurrentUser,
    Json(req): Json<SmartViewRequest>,
) -> ApiResult<(StatusCode, Json<SmartViewDto>)> {
    let (name, query) = validate(&state, &current, &req).await?;
    let view = views::create(&state.db, current.user.id, req.library_id, &name, &query)
        .await?
        .ok_or_else(|| {
            ApiError::new(
                StatusCode::CONFLICT,
                "view_limit",
                format!(
                    "you can keep at most {} views; delete one first",
                    views::MAX_VIEWS
                ),
            )
        })?;
    Ok((StatusCode::CREATED, Json(dto(view))))
}

/// Renames one of your views and replaces what it shows.
#[utoipa::path(put, path = "/me/views/{id}", tag = "users", request_body = SmartViewRequest,
    params(("id" = i64, Path, description = "View id")),
    responses(
        (status = 200, body = SmartViewDto),
        (status = 400, body = truckbed_core::ApiErrorBody),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, body = truckbed_core::ApiErrorBody),
        (status = 404, body = truckbed_core::ApiErrorBody),
    ))]
pub async fn update_view(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<i64>,
    Json(req): Json<SmartViewRequest>,
) -> ApiResult<Json<SmartViewDto>> {
    let existing = views::get(&state.db, current.user.id, id)
        .await?
        .ok_or_else(|| ApiError::not_found("view"))?;
    if existing.library_id != req.library_id {
        return Err(ApiError::bad_request("a view stays in its library"));
    }
    let (name, query) = validate(&state, &current, &req).await?;
    let view = views::update(&state.db, current.user.id, id, &name, &query)
        .await?
        .ok_or_else(|| ApiError::not_found("view"))?;
    Ok(Json(dto(view)))
}

/// Deletes one of your views.
#[utoipa::path(delete, path = "/me/views/{id}", tag = "users",
    params(("id" = i64, Path, description = "View id")),
    responses(
        (status = 204),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, body = truckbed_core::ApiErrorBody),
        (status = 404, body = truckbed_core::ApiErrorBody),
    ))]
pub async fn delete_view(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<i64>,
) -> ApiResult<StatusCode> {
    if views::delete(&state.db, current.user.id, id).await? {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(ApiError::not_found("view"))
    }
}
