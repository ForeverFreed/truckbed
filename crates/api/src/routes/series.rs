//! Series-level playback choices and next-episode selection.

use axum::extract::State;
use serde::{Deserialize, Serialize};
use truckbed_core::model::ItemKind;
use truckbed_db::{items, series};
use utoipa::ToSchema;

use super::items::visible_item;
use crate::{
    dto::ItemSummaryDto,
    error::{ApiError, ApiResult},
    extract::{Json, Path},
    state::{AppState, CurrentUser},
};

/// Track identity rather than stream index: indices can change between episodes.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AudioPreference {
    pub language: Option<String>,
    pub title: Option<String>,
    pub channels: Option<i32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SubtitlePreference {
    pub language: Option<String>,
    pub title: Option<String>,
    pub is_forced: bool,
    pub is_hearing_impaired: bool,
    pub burn: bool,
}

/// A null subtitle is an explicit choice of Off. No saved document means use defaults.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SeriesTrackPreferences {
    pub audio: Option<AudioPreference>,
    pub subtitle: Option<SubtitlePreference>,
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct TrackPreferencesResponse {
    pub preferences: Option<SeriesTrackPreferences>,
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct NextEpisodeResponse {
    pub episode: Option<ItemSummaryDto>,
}

async fn series_for(
    state: &AppState,
    current: &CurrentUser,
    id: i64,
) -> ApiResult<(i64, ItemKind)> {
    let item = visible_item(state, current, id).await?;
    let kind = item.kind;
    let series_id = if kind == ItemKind::Series {
        item.id
    } else if kind == ItemKind::Episode {
        items::ancestors(&state.db, id)
            .await?
            .into_iter()
            .find(|p| p.kind == ItemKind::Series)
            .map(|p| p.id)
            .ok_or_else(|| ApiError::not_found("series"))?
    } else {
        return Err(ApiError::bad_request(
            "only series and episodes have series playback preferences",
        ));
    };
    visible_item(state, current, series_id).await?;
    Ok((series_id, kind))
}

/// First unwatched episode of a series, or the episode following an episode, across seasons.
#[utoipa::path(get, path = "/items/{id}/next-episode", tag = "playback",
    params(("id" = i64, Path, description = "Series or episode id")),
    responses(
        (status = 200, body = NextEpisodeResponse),
        (status = 400, description = "Not a series or an episode", body = truckbed_core::ApiErrorBody),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, body = truckbed_core::ApiErrorBody),
        (status = 404, body = truckbed_core::ApiErrorBody),
    ))]
pub async fn next_episode(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<i64>,
) -> ApiResult<Json<NextEpisodeResponse>> {
    let (series_id, kind) = series_for(&state, &current, id).await?;
    let after = (kind == ItemKind::Episode).then_some(id);
    let id = series::next_episode(&state.db, series_id, current.user.id, after).await?;
    let episode = match id {
        Some(id) => items::summary(&state.db, id, current.user.id)
            .await?
            .map(|summary| ItemSummaryDto::for_user(summary, &current.user)),
        None => None,
    };
    Ok(Json(NextEpisodeResponse { episode }))
}

/// Read this user's remembered audio and subtitle choices for a series or episode.
#[utoipa::path(get, path = "/items/{id}/track-preferences", tag = "playback",
    params(("id" = i64, Path, description = "Series or episode id")),
    responses(
        (status = 200, body = TrackPreferencesResponse),
        (status = 400, description = "Not a series or an episode", body = truckbed_core::ApiErrorBody),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, body = truckbed_core::ApiErrorBody),
        (status = 404, body = truckbed_core::ApiErrorBody),
    ))]
pub async fn get_track_preferences(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<i64>,
) -> ApiResult<Json<TrackPreferencesResponse>> {
    let (series_id, _) = series_for(&state, &current, id).await?;
    let stored = series::track_preferences(&state.db, current.user.id, series_id).await?;
    let preferences = stored
        .map(|data| serde_json::from_str(&data).map_err(ApiError::internal))
        .transpose()?;
    Ok(Json(TrackPreferencesResponse { preferences }))
}

/// Save track identities for this user and series; null subtitle means subtitles off.
#[utoipa::path(put, path = "/items/{id}/track-preferences", tag = "playback", request_body = SeriesTrackPreferences,
    params(("id" = i64, Path, description = "Series or episode id")),
    responses(
        (status = 200, body = TrackPreferencesResponse),
        (status = 400, description = "An unreadable body, or not a series or an episode", body = truckbed_core::ApiErrorBody),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, body = truckbed_core::ApiErrorBody),
        (status = 404, body = truckbed_core::ApiErrorBody),
    ))]
pub async fn put_track_preferences(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<i64>,
    Json(preferences): Json<SeriesTrackPreferences>,
) -> ApiResult<Json<TrackPreferencesResponse>> {
    let (series_id, _) = series_for(&state, &current, id).await?;
    let json = serde_json::to_string(&preferences).map_err(ApiError::internal)?;
    series::set_track_preferences(&state.db, current.user.id, series_id, &json).await?;
    Ok(Json(TrackPreferencesResponse {
        preferences: Some(preferences),
    }))
}
