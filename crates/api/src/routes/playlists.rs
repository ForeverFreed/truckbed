//! Playlists (docs/decisions.md#playlists): each account's own ordered lists of movies and
//! episodes. Only the account that made a playlist sees it. A role without playlists gets 403
//! from every route here; its accounts' playlists stay stored.

use axum::extract::{FromRef, FromRequestParts, State};
use axum::http::StatusCode;
use axum::http::request::Parts;
use truckbed_db::playlists;

use super::items::visible_item;
use crate::dto::{
    AddToPlaylistRequest, AddToPlaylistResponse, MoveEntryRequest, PlaylistDetailDto, PlaylistDto,
    PlaylistEntryDto, PlaylistRequest,
};
use crate::error::{ApiError, ApiResult};
use crate::extract::{Json, Path};
use crate::state::{AppState, CurrentUser};

const MAX_NAME: usize = 80;

/// The signed-in user, whose role must give them playlists: 403 `forbidden` otherwise.
#[derive(Debug, Clone)]
pub struct PlaylistUser(pub CurrentUser);

impl<S> FromRequestParts<S> for PlaylistUser
where
    S: Send + Sync,
    AppState: FromRef<S>,
{
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let current = CurrentUser::from_request_parts(parts, state).await?;
        if !current.user.playlists {
            return Err(ApiError::forbidden("your role doesn't have playlists"));
        }
        Ok(Self(current))
    }
}

fn name(name: &str) -> ApiResult<String> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > MAX_NAME || name.chars().any(char::is_control) {
        return Err(ApiError::bad_request(format!(
            "a playlist's name is 1–{MAX_NAME} characters, without line breaks"
        )));
    }
    Ok(name.to_owned())
}

fn dto(p: playlists::Playlist) -> PlaylistDto {
    PlaylistDto {
        id: p.id,
        name: p.name,
        item_count: p.item_count,
        runtime_ms: p.runtime_ms,
        created_at: p.created_at,
        updated_at: p.updated_at,
    }
}

/// One of the user's playlists, as they can see it; 404 for anyone else's.
async fn own(state: &AppState, current: &CurrentUser, id: i64) -> ApiResult<PlaylistDto> {
    let libraries = AppState::library_filter(&current.user);
    playlists::get(&state.db, current.user.id, id, libraries.as_deref())
        .await?
        .map(dto)
        .ok_or_else(|| ApiError::not_found("playlist"))
}

/// 404 for an entry whose title the account can't see, like one that isn't in the playlist:
/// such an entry stays stored, and its owner can't move or remove it until they see it again.
async fn seen_entry(state: &AppState, current: &CurrentUser, item_id: i64) -> ApiResult<()> {
    match visible_item(state, current, item_id).await {
        Ok(_) => Ok(()),
        Err(e) if e.code() == "not_found" => Err(ApiError::not_found("playlist entry")),
        Err(e) => Err(e),
    }
}

/// Your playlists, by name. Counts and running times leave out the titles in libraries you
/// can't see and the ones missing from disk.
#[utoipa::path(get, path = "/playlists", tag = "playlists",
    responses(
        (status = 200, body = Vec<PlaylistDto>),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, description = "Your role doesn't have playlists", body = truckbed_core::ApiErrorBody),
    ))]
pub async fn list_playlists(
    State(state): State<AppState>,
    PlaylistUser(current): PlaylistUser,
) -> ApiResult<Json<Vec<PlaylistDto>>> {
    let libraries = AppState::library_filter(&current.user);
    let list = playlists::list(&state.db, current.user.id, libraries.as_deref()).await?;
    Ok(Json(list.into_iter().map(dto).collect()))
}

/// Makes an empty playlist.
#[utoipa::path(post, path = "/playlists", tag = "playlists", request_body = PlaylistRequest,
    responses(
        (status = 201, body = PlaylistDto),
        (status = 400, body = truckbed_core::ApiErrorBody),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, description = "Your role doesn't have playlists", body = truckbed_core::ApiErrorBody),
        (status = 409, description = "`playlist_limit`: you keep as many playlists as an account may", body = truckbed_core::ApiErrorBody),
    ))]
pub async fn create_playlist(
    State(state): State<AppState>,
    PlaylistUser(current): PlaylistUser,
    Json(req): Json<PlaylistRequest>,
) -> ApiResult<(StatusCode, Json<PlaylistDto>)> {
    let id = playlists::create(&state.db, current.user.id, &name(&req.name)?).await?;
    Ok((StatusCode::CREATED, Json(own(&state, &current, id).await?)))
}

/// One of your playlists with its titles in order. Titles in libraries you can't see, or
/// missing from disk, are left out, not removed.
#[utoipa::path(get, path = "/playlists/{id}", tag = "playlists",
    params(("id" = i64, Path, description = "Playlist id")),
    responses(
        (status = 200, body = PlaylistDetailDto),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, description = "Your role doesn't have playlists", body = truckbed_core::ApiErrorBody),
        (status = 404, body = truckbed_core::ApiErrorBody),
    ))]
pub async fn get_playlist(
    State(state): State<AppState>,
    PlaylistUser(current): PlaylistUser,
    Path(id): Path<i64>,
) -> ApiResult<Json<PlaylistDetailDto>> {
    let playlist = own(&state, &current, id).await?;
    let libraries = AppState::library_filter(&current.user);
    let entries = playlists::entries(&state.db, id, current.user.id, libraries.as_deref())
        .await?
        .into_iter()
        .map(|e| PlaylistEntryDto {
            item: crate::dto::ItemSummaryDto::for_user(e.summary, &current.user),
            series_title: e.series_title,
            season_number: e.season_number,
        })
        .collect();
    Ok(Json(PlaylistDetailDto { playlist, entries }))
}

/// Renames one of your playlists.
#[utoipa::path(patch, path = "/playlists/{id}", tag = "playlists", request_body = PlaylistRequest,
    params(("id" = i64, Path, description = "Playlist id")),
    responses(
        (status = 200, body = PlaylistDto),
        (status = 400, body = truckbed_core::ApiErrorBody),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, description = "Your role doesn't have playlists", body = truckbed_core::ApiErrorBody),
        (status = 404, body = truckbed_core::ApiErrorBody),
    ))]
pub async fn rename_playlist(
    State(state): State<AppState>,
    PlaylistUser(current): PlaylistUser,
    Path(id): Path<i64>,
    Json(req): Json<PlaylistRequest>,
) -> ApiResult<Json<PlaylistDto>> {
    if !playlists::rename(&state.db, current.user.id, id, &name(&req.name)?).await? {
        return Err(ApiError::not_found("playlist"));
    }
    Ok(Json(own(&state, &current, id).await?))
}

/// Deletes one of your playlists. The titles stay in the library.
#[utoipa::path(delete, path = "/playlists/{id}", tag = "playlists",
    params(("id" = i64, Path, description = "Playlist id")),
    responses(
        (status = 204, description = "Deleted"),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, description = "Your role doesn't have playlists", body = truckbed_core::ApiErrorBody),
        (status = 404, body = truckbed_core::ApiErrorBody),
    ))]
pub async fn delete_playlist(
    State(state): State<AppState>,
    PlaylistUser(current): PlaylistUser,
    Path(id): Path<i64>,
) -> ApiResult<StatusCode> {
    if playlists::delete(&state.db, current.user.id, id).await? {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(ApiError::not_found("playlist"))
    }
}

/// Adds titles to one of your playlists: movies and episodes as they are, a series or a
/// season as its episodes in order. A title already in the playlist stays where it is and
/// counts as `alreadyThere`; that's no error. The new entries go before the entry `before`
/// names, or at the end.
#[utoipa::path(post, path = "/playlists/{id}/items", tag = "playlists", request_body = AddToPlaylistRequest,
    params(("id" = i64, Path, description = "Playlist id")),
    responses(
        (status = 200, body = AddToPlaylistResponse),
        (status = 400, body = truckbed_core::ApiErrorBody),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, description = "Your role doesn't have playlists", body = truckbed_core::ApiErrorBody),
        (status = 404, description = "No such playlist of yours, or a title you can't see", body = truckbed_core::ApiErrorBody),
        (status = 409, description = "`playlist_full`: the playlist would hold more titles than it may; nothing was added", body = truckbed_core::ApiErrorBody),
    ))]
pub async fn add_to_playlist(
    State(state): State<AppState>,
    PlaylistUser(current): PlaylistUser,
    Path(id): Path<i64>,
    Json(req): Json<AddToPlaylistRequest>,
) -> ApiResult<Json<AddToPlaylistResponse>> {
    let max = usize::try_from(playlists::MAX_ENTRIES).unwrap_or(usize::MAX);
    if req.item_ids.is_empty() || req.item_ids.len() > max {
        return Err(ApiError::bad_request(format!(
            "add 1–{max} titles at a time"
        )));
    }
    for item_id in &req.item_ids {
        visible_item(&state, &current, *item_id).await?;
    }
    let added = playlists::add(&state.db, current.user.id, id, &req.item_ids, req.before)
        .await?
        .ok_or_else(|| ApiError::not_found("playlist"))?;
    Ok(Json(AddToPlaylistResponse {
        added: added.added,
        already_there: added.already,
    }))
}

/// Takes a title out of one of your playlists. The title stays in the library. An entry you
/// can't see is refused like one that isn't there.
#[utoipa::path(delete, path = "/playlists/{id}/items/{item}", tag = "playlists",
    params(("id" = i64, Path, description = "Playlist id"), ("item" = i64, Path, description = "The entry's title (item id)")),
    responses(
        (status = 204, description = "Removed"),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, description = "Your role doesn't have playlists", body = truckbed_core::ApiErrorBody),
        (status = 404, body = truckbed_core::ApiErrorBody),
    ))]
pub async fn remove_from_playlist(
    State(state): State<AppState>,
    PlaylistUser(current): PlaylistUser,
    Path((id, item_id)): Path<(i64, i64)>,
) -> ApiResult<StatusCode> {
    seen_entry(&state, &current, item_id).await?;
    if playlists::remove(&state.db, current.user.id, id, item_id).await? {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(ApiError::not_found("playlist entry"))
    }
}

/// Moves an entry of one of your playlists before another, or to the end. Entries you can't
/// see keep their places among the others, and can't be moved or named as the one to move
/// before.
#[utoipa::path(post, path = "/playlists/{id}/items/{item}/move", tag = "playlists", request_body = MoveEntryRequest,
    params(("id" = i64, Path, description = "Playlist id"), ("item" = i64, Path, description = "The entry's title (item id)")),
    responses(
        (status = 204, description = "Moved"),
        (status = 400, body = truckbed_core::ApiErrorBody),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, description = "Your role doesn't have playlists", body = truckbed_core::ApiErrorBody),
        (status = 404, description = "No such playlist of yours, or a title that isn't in it", body = truckbed_core::ApiErrorBody),
    ))]
pub async fn move_entry(
    State(state): State<AppState>,
    PlaylistUser(current): PlaylistUser,
    Path((id, item_id)): Path<(i64, i64)>,
    Json(req): Json<MoveEntryRequest>,
) -> ApiResult<StatusCode> {
    seen_entry(&state, &current, item_id).await?;
    if let Some(before) = req.before {
        seen_entry(&state, &current, before).await?;
    }
    if playlists::move_entry(&state.db, current.user.id, id, item_id, req.before).await? {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(ApiError::not_found("playlist entry"))
    }
}
