//! Watch history and statistics: your own (`/me/...`), anyone's for an account with
//! `manage_users` (`/users/{id}/...`), and the server-wide statistics (`/statistics/...`,
//! `manage_users`).
//!
//! The entries are written from the playbacks themselves ([`crate::playbacks`]). Clearing a
//! history, or removing one entry, also resets the watched marks and resume positions it
//! covers.

use axum::extract::State;
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use truckbed_core::events::Event;
use truckbed_core::model::{ItemKind, Permissions, PlayMode};
use truckbed_db::history;
use truckbed_db::users::{self, User};
use utoipa::{IntoParams, ToSchema};

use crate::error::{ApiError, ApiResult};
use crate::extract::{Json, Path, Query};
use crate::state::{AppState, CurrentUser, ManageUsers};

/// The most entries one page of a history holds.
const MAX_PAGE: i64 = 100;

/// The periods statistics cover, in days; absent: all time.
const PERIODS: [u32; 3] = [7, 30, 90];

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct HistoryParams {
    /// Entries older than this entry (its `id`): the page after the one that ended with it.
    pub before: Option<i64>,
    /// At most this many entries (default 50, max 100).
    pub limit: Option<i64>,
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct PeriodParams {
    /// Only what started in the last 7, 30 or 90 days. Absent: all time.
    pub days: Option<u32>,
}

/// One playback in a watch history.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct HistoryEntryDto {
    pub id: i64,
    /// The title, when it is still in a library the caller can see.
    pub item_id: Option<i64>,
    /// `movie` or `episode`.
    pub kind: ItemKind,
    /// The title's name as it was played; kept when it leaves the library.
    pub title: String,
    /// An episode's series, when it is still in a library the caller can see.
    pub series_id: Option<i64>,
    pub series_title: Option<String>,
    pub season_number: Option<i32>,
    pub episode_number: Option<i32>,
    /// Unix ms.
    pub started_at: i64,
    /// Unix ms: when it ended, or for a playback still running, when it was last written.
    pub ended_at: i64,
    /// Time spent playing (not paused or buffering).
    pub played_ms: i64,
    pub position_ms: Option<i64>,
    /// The heaviest way it was streamed: `transcode` over `remux` over `direct`.
    pub play_method: PlayMode,
    /// The signed-in device's name and the client app.
    pub device: String,
    pub client: String,
    pub address: Option<String>,
    /// Times the player ran out of data after it had started playing.
    pub buffering_count: i64,
    /// Average bits per second of what was sent, weighted by playing time. `null` when
    /// unknown, and for a caller whose role has file details off.
    pub bitrate: Option<i64>,
}

/// A page of a watch history, newest first.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct HistoryPage {
    pub entries: Vec<HistoryEntryDto>,
    /// Pass as `before` for the next page; `null` on the last one.
    pub next_before: Option<i64>,
}

/// Plays and playing time of one play method.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PlayMethodStat {
    pub play_method: PlayMode,
    pub plays: i64,
    pub played_ms: i64,
}

/// Plays and playing time on one device and client app.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DeviceStat {
    pub device: String,
    pub client: String,
    pub plays: i64,
    pub played_ms: i64,
}

/// One account's totals for a period.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct StatisticsDto {
    /// The period: 7, 30 or 90 days; `null`: all time.
    pub days: Option<u32>,
    pub plays: i64,
    /// Time spent playing.
    pub played_ms: i64,
    /// Times playback ran out of data after it had started.
    pub buffering_count: i64,
    /// Average bits per second of what was sent, weighted by playing time. `null` when
    /// unknown, and for a caller whose role has file details off.
    pub bitrate: Option<i64>,
    /// Most plays first.
    pub play_methods: Vec<PlayMethodStat>,
    /// Most plays first.
    pub devices: Vec<DeviceStat>,
}

/// A movie or series in the most played lists.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct RankedTitle {
    /// The movie or series, when it is still in a library the caller can see.
    pub item_id: Option<i64>,
    pub title: String,
    /// Watch history entries: for a series, its episodes'.
    pub plays: i64,
}

/// The ten movies and the ten series with the most watch history entries.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MostPlayed {
    pub days: Option<u32>,
    pub movies: Vec<RankedTitle>,
    pub series: Vec<RankedTitle>,
}

/// One account's totals, for the statistics page.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct UserTotalsDto {
    pub user_id: i64,
    pub username: String,
    pub display_name: String,
    pub plays: i64,
    pub played_ms: i64,
    /// Unix ms: when their latest playback in the period ended.
    pub last_played_at: Option<i64>,
}

/// Every account's totals for a period.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct UserTotalsList {
    pub days: Option<u32>,
    pub users: Vec<UserTotalsDto>,
}

/// Unix ms the period starts at: 400 for a period that isn't 7, 30 or 90 days.
fn since(days: Option<u32>) -> ApiResult<Option<i64>> {
    match days {
        None => Ok(None),
        Some(d) if PERIODS.contains(&d) => {
            Ok(Some(truckbed_db::now_ms() - i64::from(d) * 86_400_000))
        }
        Some(_) => Err(ApiError::bad_request("days must be 7, 30 or 90")),
    }
}

/// A title's id when the caller may see its library.
fn visible_id(viewer: &User, id: Option<i64>, library_id: Option<i64>) -> Option<i64> {
    id.filter(|_| library_id.is_some_and(|l| viewer.can_access_library(l)))
}

fn entry_dto(viewer: &User, e: history::Entry) -> HistoryEntryDto {
    HistoryEntryDto {
        id: e.id,
        item_id: visible_id(viewer, e.item_id, e.item_library_id),
        kind: e.kind,
        title: e.title,
        series_id: visible_id(viewer, e.series_id, e.series_library_id),
        series_title: e.series_title,
        season_number: e.season_number,
        episode_number: e.episode_number,
        started_at: e.started_at,
        ended_at: e.ended_at,
        played_ms: e.played_ms,
        position_ms: e.position_ms,
        play_method: e.play_method,
        device: e.device,
        client: e.client,
        address: e.address,
        buffering_count: e.buffering_count,
        bitrate: e.bitrate.filter(|_| viewer.file_details),
    }
}

/// The account `/users/{id}/...` names: 404 if there's none.
async fn target(state: &AppState, id: i64) -> ApiResult<User> {
    users::get(&state.db, id)
        .await?
        .ok_or_else(|| ApiError::not_found("user"))
}

async fn page(
    state: &AppState,
    viewer: &User,
    user_id: i64,
    params: HistoryParams,
) -> ApiResult<HistoryPage> {
    let limit = params.limit.unwrap_or(50).clamp(1, MAX_PAGE);
    let entries = history::list(&state.db, user_id, params.before, limit).await?;
    let next_before = (entries.len() as i64 == limit)
        .then(|| entries.last().map(|e| e.id))
        .flatten();
    Ok(HistoryPage {
        entries: entries.into_iter().map(|e| entry_dto(viewer, e)).collect(),
        next_before,
    })
}

async fn statistics(
    state: &AppState,
    viewer: &User,
    user_id: i64,
    days: Option<u32>,
) -> ApiResult<StatisticsDto> {
    let s = history::statistics(&state.db, user_id, since(days)?).await?;
    Ok(StatisticsDto {
        days,
        plays: s.plays,
        played_ms: s.played_ms,
        buffering_count: s.buffering_count,
        bitrate: s.bitrate.filter(|_| viewer.file_details),
        play_methods: s
            .by_method
            .into_iter()
            .map(|t| PlayMethodStat {
                play_method: t.key,
                plays: t.plays,
                played_ms: t.played_ms,
            })
            .collect(),
        devices: s
            .by_device
            .into_iter()
            .map(|t| DeviceStat {
                device: t.key.0,
                client: t.key.1,
                plays: t.plays,
                played_ms: t.played_ms,
            })
            .collect(),
    })
}

/// Clears `user_id`'s watch history, watched marks and resume positions, and tells their
/// open clients: for someone whose role holds `cap`, 403 when the account's role has more.
async fn clear(state: &AppState, user_id: i64, cap: Permissions) -> ApiResult<StatusCode> {
    history::clear(&state.db, user_id, cap)
        .await?
        .ok_or_else(|| ApiError::not_found("user"))?;
    state.bus.publish(Event::WatchHistoryCleared { user_id });
    Ok(StatusCode::NO_CONTENT)
}

/// Removes `user_id`'s entry and resets its title's watch state; open clients hear of the
/// title as no longer watched. For someone whose role holds `cap`, 403 when the account's role
/// has more.
async fn remove(
    state: &AppState,
    user_id: i64,
    entry: i64,
    cap: Permissions,
) -> ApiResult<StatusCode> {
    let item = history::remove(&state.db, user_id, entry, cap)
        .await?
        .ok_or_else(|| ApiError::not_found("history entry"))?;
    if let Some(item_id) = item {
        state.bus.publish(Event::ItemPlayed {
            user_id,
            item_id,
            played: false,
        });
    }
    Ok(StatusCode::NO_CONTENT)
}

/// Your watch history, newest first: one entry per playback that played for at least
/// `playback.history_min_seconds`. A playback still running is in it once it has.
#[utoipa::path(get, path = "/me/history", tag = "history", params(HistoryParams),
    responses(
        (status = 200, body = HistoryPage),
        (status = 400, body = truckbed_core::ApiErrorBody),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, body = truckbed_core::ApiErrorBody),
    ))]
pub async fn my_history(
    State(state): State<AppState>,
    current: CurrentUser,
    Query(params): Query<HistoryParams>,
) -> ApiResult<Json<HistoryPage>> {
    let id = current.user.id;
    Ok(Json(page(&state, &current.user, id, params).await?))
}

/// Clears your watch history, and with it every watched mark and resume position of yours:
/// Continue watching and Next up start over. Publishes `watch_history_cleared`.
#[utoipa::path(delete, path = "/me/history", tag = "history",
    responses(
        (status = 204, description = "Cleared"),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, body = truckbed_core::ApiErrorBody),
    ))]
pub async fn clear_my_history(
    State(state): State<AppState>,
    current: CurrentUser,
) -> ApiResult<StatusCode> {
    clear(&state, current.user.id, Permissions::ALL).await
}

/// Removes one entry of your watch history, and resets that title's watched mark and
/// resume position (for an episode, that episode's).
#[utoipa::path(delete, path = "/me/history/{entry}", tag = "history",
    params(("entry" = i64, Path, description = "History entry id")),
    responses(
        (status = 204, description = "Removed"),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, body = truckbed_core::ApiErrorBody),
        (status = 404, body = truckbed_core::ApiErrorBody),
    ))]
pub async fn remove_my_entry(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(entry): Path<i64>,
) -> ApiResult<StatusCode> {
    remove(&state, current.user.id, entry, Permissions::ALL).await
}

/// Your totals for a period: plays, time watched, play methods, devices, buffering and the
/// average bitrate.
#[utoipa::path(get, path = "/me/statistics", tag = "history", params(PeriodParams),
    responses(
        (status = 200, body = StatisticsDto),
        (status = 400, body = truckbed_core::ApiErrorBody),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, body = truckbed_core::ApiErrorBody),
    ))]
pub async fn my_statistics(
    State(state): State<AppState>,
    current: CurrentUser,
    Query(params): Query<PeriodParams>,
) -> ApiResult<Json<StatisticsDto>> {
    let id = current.user.id;
    Ok(Json(
        statistics(&state, &current.user, id, params.days).await?,
    ))
}

/// A user's watch history, newest first. Needs the `manage_users` permission.
#[utoipa::path(get, path = "/users/{id}/history", tag = "history",
    params(("id" = i64, Path, description = "User id"), HistoryParams),
    responses(
        (status = 200, body = HistoryPage),
        (status = 400, body = truckbed_core::ApiErrorBody),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, body = truckbed_core::ApiErrorBody),
        (status = 404, body = truckbed_core::ApiErrorBody),
    ))]
pub async fn user_history(
    State(state): State<AppState>,
    ManageUsers(actor): ManageUsers,
    Path(id): Path<i64>,
    Query(params): Query<HistoryParams>,
) -> ApiResult<Json<HistoryPage>> {
    target(&state, id).await?;
    Ok(Json(page(&state, &actor.user, id, params).await?))
}

/// Clears a user's watch history, watched marks and resume positions. Needs the
/// `manage_users` permission, and every permission and settings area the user's role holds.
/// Publishes `watch_history_cleared`.
#[utoipa::path(delete, path = "/users/{id}/history", tag = "history",
    params(("id" = i64, Path, description = "User id")),
    responses(
        (status = 204, description = "Cleared"),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, body = truckbed_core::ApiErrorBody),
        (status = 404, body = truckbed_core::ApiErrorBody),
    ))]
pub async fn clear_user_history(
    State(state): State<AppState>,
    ManageUsers(actor): ManageUsers,
    Path(id): Path<i64>,
) -> ApiResult<StatusCode> {
    clear(&state, id, actor.user.permissions).await
}

/// Removes one entry of a user's watch history, and resets that title's watched mark and
/// resume position for them. Needs the `manage_users` permission, and every permission and
/// settings area the user's role holds.
#[utoipa::path(delete, path = "/users/{id}/history/{entry}", tag = "history",
    params(
        ("id" = i64, Path, description = "User id"),
        ("entry" = i64, Path, description = "History entry id"),
    ),
    responses(
        (status = 204, description = "Removed"),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, body = truckbed_core::ApiErrorBody),
        (status = 404, body = truckbed_core::ApiErrorBody),
    ))]
pub async fn remove_user_entry(
    State(state): State<AppState>,
    ManageUsers(actor): ManageUsers,
    Path((id, entry)): Path<(i64, i64)>,
) -> ApiResult<StatusCode> {
    // Only for the answer: which of the two there is none of.
    target(&state, id).await?;
    remove(&state, id, entry, actor.user.permissions).await
}

/// A user's totals for a period. Needs the `manage_users` permission.
#[utoipa::path(get, path = "/users/{id}/statistics", tag = "history",
    params(("id" = i64, Path, description = "User id"), PeriodParams),
    responses(
        (status = 200, body = StatisticsDto),
        (status = 400, body = truckbed_core::ApiErrorBody),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, body = truckbed_core::ApiErrorBody),
        (status = 404, body = truckbed_core::ApiErrorBody),
    ))]
pub async fn user_statistics(
    State(state): State<AppState>,
    ManageUsers(actor): ManageUsers,
    Path(id): Path<i64>,
    Query(params): Query<PeriodParams>,
) -> ApiResult<Json<StatisticsDto>> {
    target(&state, id).await?;
    Ok(Json(
        statistics(&state, &actor.user, id, params.days).await?,
    ))
}

/// The ten movies and the ten series with the most watch history entries over a period,
/// most first; a series counts its episodes' entries. Needs the `manage_users` permission.
#[utoipa::path(get, path = "/statistics/most-played", tag = "history", params(PeriodParams),
    responses(
        (status = 200, body = MostPlayed),
        (status = 400, body = truckbed_core::ApiErrorBody),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, body = truckbed_core::ApiErrorBody),
    ))]
pub async fn most_played(
    State(state): State<AppState>,
    ManageUsers(actor): ManageUsers,
    Query(params): Query<PeriodParams>,
) -> ApiResult<Json<MostPlayed>> {
    let (movies, series) = history::most_played(&state.db, since(params.days)?).await?;
    let ranked = |list: Vec<history::Ranked>| {
        list.into_iter()
            .map(|r| RankedTitle {
                item_id: visible_id(&actor.user, r.item_id, r.library_id),
                title: r.title,
                plays: r.plays,
            })
            .collect()
    };
    Ok(Json(MostPlayed {
        days: params.days,
        movies: ranked(movies),
        series: ranked(series),
    }))
}

/// Every account's totals over a period (accounts that watched nothing included), by name.
/// Needs the `manage_users` permission.
#[utoipa::path(get, path = "/statistics/users", tag = "history", params(PeriodParams),
    responses(
        (status = 200, body = UserTotalsList),
        (status = 400, body = truckbed_core::ApiErrorBody),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, body = truckbed_core::ApiErrorBody),
    ))]
pub async fn user_totals(
    State(state): State<AppState>,
    _manager: ManageUsers,
    Query(params): Query<PeriodParams>,
) -> ApiResult<Json<UserTotalsList>> {
    let users = history::user_totals(&state.db, since(params.days)?).await?;
    Ok(Json(UserTotalsList {
        days: params.days,
        users: users
            .into_iter()
            .map(|u| UserTotalsDto {
                user_id: u.user_id,
                username: u.username,
                display_name: u.display_name,
                plays: u.plays,
                played_ms: u.played_ms,
                last_played_at: u.last_played_at,
            })
            .collect(),
    }))
}
