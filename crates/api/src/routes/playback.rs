//! Starting playback and serving HLS.

use std::path::Path as FsPath;

use axum::Json;
use axum::body::Body;
use axum::extract::{Path, State};
use axum::http::{HeaderValue, Request, StatusCode, header};
use axum::response::{IntoResponse, Response};
use nitrate_core::model::StreamKind;
use nitrate_db::items;
use nitrate_transcode::decision::{
    self, AudioPlan, ClientCapabilities, PlayMode, Reason, VideoPlan,
};
use nitrate_transcode::{SessionInfo, SessionSpec};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use super::items::{serve_file, visible_item};
use crate::error::{ApiError, ApiResult};
use crate::state::{AdminUser, AppState, CurrentUser};

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PlaybackRequest {
    /// Which version of the item (default: the first).
    pub file_id: Option<i64>,
    /// Source stream index of the audio track (default: the file's default track).
    pub audio_stream_index: Option<i32>,
    /// Source stream index of a subtitle to draw into the picture (forces a transcode).
    pub burn_subtitle_index: Option<i32>,
    /// Where to start, in ms.
    #[serde(default)]
    pub start_ms: i64,
    /// Re-encode even if the file could be played or remuxed.
    #[serde(default)]
    pub force_transcode: bool,
    /// What the client can play.
    #[serde(default)]
    pub capabilities: ClientCapabilities,
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PlaybackInfo {
    pub mode: PlayMode,
    /// Why the file isn't played as-is (empty for direct play).
    pub reasons: Vec<Reason>,
    /// What to load: the file itself (direct) or an HLS master playlist.
    pub url: String,
    /// HLS session; end it with `DELETE /playback/{session}` when playback stops.
    pub session_id: Option<String>,
    pub file_id: i64,
    pub duration_ms: Option<i64>,
    pub video: VideoPlan,
    pub audio: Option<AudioPlan>,
    pub audio_stream_index: Option<i32>,
    pub burn_subtitle_index: Option<i32>,
    /// Encoder used for re-encoded video (`software`, `vaapi`, `nvenc`).
    pub encoder: Option<String>,
}

/// Decides how to play an item on this client and, unless it plays as-is, starts an HLS
/// session at `startMs`.
#[utoipa::path(post, path = "/items/{id}/playback", tag = "playback", request_body = PlaybackRequest,
    params(("id" = i64, Path, description = "Item id")),
    responses(
        (status = 200, body = PlaybackInfo),
        (status = 404, body = nitrate_core::ApiErrorBody),
        (status = 422, description = "This client can't play the file", body = nitrate_core::ApiErrorBody),
        (status = 503, description = "Too many transcodes running", body = nitrate_core::ApiErrorBody),
    ))]
pub async fn start_playback(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<i64>,
    Json(req): Json<PlaybackRequest>,
) -> ApiResult<Json<PlaybackInfo>> {
    let item = visible_item(&state, &current, id).await?;
    if !item.kind.is_playable() {
        return Err(ApiError::bad_request(
            "only movies and episodes can be played",
        ));
    }
    let files = items::files_for_item(&state.db, id).await?;
    let file = match req.file_id {
        Some(file_id) => files.into_iter().find(|f| f.id == file_id),
        None => files.into_iter().next(),
    }
    .ok_or_else(|| ApiError::not_found("file"))?;
    if file.probed_at.is_none() || file.probe_error.is_some() {
        return Err(ApiError::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "not_analysed",
            "this file hasn't been analysed (yet); try again after the library scan",
        ));
    }
    let streams = items::streams(&state.db, file.id).await?;
    let keyframes = items::keyframes(&state.db, file.id).await?;
    let d = decision::decide(
        &file,
        &streams,
        &req.capabilities,
        &decision::Request {
            audio_index: req.audio_stream_index,
            burn_subtitle: req.burn_subtitle_index,
            force_transcode: req.force_transcode,
            has_keyframes: keyframes.as_ref().is_some_and(|k| !k.is_empty()),
            max_transcode_height: state.max_transcode_height,
        },
    )?;

    let mut info = PlaybackInfo {
        mode: d.mode,
        reasons: d.reasons.clone(),
        url: format!("/api/v1/items/{id}/stream?fileId={}", file.id),
        session_id: None,
        file_id: file.id,
        duration_ms: file.duration_ms,
        video: d.video.clone(),
        audio: d.audio.clone(),
        audio_stream_index: d.audio_index,
        burn_subtitle_index: d.burn_subtitle,
        encoder: None,
    };
    if d.mode == PlayMode::Direct {
        return Ok(Json(info));
    }

    let duration_ms = file
        .duration_ms
        .or(item.runtime_ms)
        .filter(|d| *d > 0)
        .ok_or_else(|| {
            ApiError::new(
                StatusCode::UNPROCESSABLE_ENTITY,
                "cannot_play",
                "the file's duration is unknown",
            )
        })?;
    let video = streams
        .iter()
        .find(|s| s.index == d.video_index && s.kind == Some(StreamKind::Video));
    if matches!(d.video, VideoPlan::Encode { .. }) {
        info.encoder = Some(state.transcoder.encoder_name().to_owned());
    }
    let session = state
        .transcoder
        .create(SessionSpec {
            user_id: current.user.id,
            item_id: id,
            file_id: file.id,
            input: file.path.clone().into(),
            decision: d,
            start_ms: req.start_ms.clamp(0, duration_ms),
            duration_ms,
            keyframes_ms: keyframes,
            source_width: video.and_then(|v| v.width).unwrap_or(0).max(0) as u32,
            source_height: video.and_then(|v| v.height).unwrap_or(0).max(0) as u32,
            frame_rate: video.and_then(|v| v.frame_rate),
            source_bitrate: file.bitrate.map(|b| b.max(0) as u64),
        })
        .await?;
    info.url = format!("/api/v1/playback/{}/master.m3u8", session.id);
    info.session_id = Some(session.id.clone());
    Ok(Json(info))
}

fn own_session(
    state: &AppState,
    current: &CurrentUser,
    id: &str,
) -> ApiResult<std::sync::Arc<nitrate_transcode::session::Session>> {
    state
        .transcoder
        .get(id)
        .filter(|s| s.user_id == current.user.id || current.user.is_admin())
        .ok_or_else(|| ApiError::not_found("playback session"))
}

fn playlist(body: String) -> Response {
    (
        [
            (header::CONTENT_TYPE, "application/vnd.apple.mpegurl"),
            (header::CACHE_CONTROL, "no-cache"),
        ],
        body,
    )
        .into_response()
}

async fn media_file(path: &FsPath, request: Request<Body>) -> ApiResult<Response> {
    let mut response = serve_file(path, request).await?;
    let headers = response.headers_mut();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static("video/mp4"));
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, max-age=3600"),
    );
    Ok(response)
}

/// The HLS master playlist of a session.
#[utoipa::path(get, path = "/playback/{session}/master.m3u8", tag = "playback",
    params(("session" = String, Path, description = "Playback session id")),
    responses(
        (status = 200, description = "HLS master playlist", content_type = "application/vnd.apple.mpegurl"),
        (status = 404, body = nitrate_core::ApiErrorBody),
    ))]
pub async fn master(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(session): Path<String>,
) -> ApiResult<Response> {
    let session = own_session(&state, &current, &session)?;
    Ok(playlist(session.master_playlist().await?))
}

/// A rendition's media playlist (`index.m3u8`), init segment (`init.mp4`) or media segment
/// (`{n}.m4s`). Segments are produced on demand; a request may wait for the encoder.
#[utoipa::path(get, path = "/playback/{session}/{rendition}/{file}", tag = "playback",
    params(
        ("session" = String, Path, description = "Playback session id"),
        ("rendition" = String, Path, description = "Rendition id, from the master playlist"),
        ("file" = String, Path, description = "`index.m3u8`, `init.mp4` or `{n}.m4s`"),
    ),
    responses(
        (status = 200, description = "Playlist or segment"),
        (status = 404, body = nitrate_core::ApiErrorBody),
        (status = 503, description = "Not ready in time; retry", body = nitrate_core::ApiErrorBody),
    ))]
pub async fn rendition_file(
    State(state): State<AppState>,
    current: CurrentUser,
    Path((session, rendition, file)): Path<(String, String, String)>,
    request: Request<Body>,
) -> ApiResult<Response> {
    let session = own_session(&state, &current, &session)?;
    if rendition != session.rendition {
        return Err(ApiError::not_found("rendition"));
    }
    match file.as_str() {
        "index.m3u8" => Ok(playlist(session.media_playlist())),
        "init.mp4" => media_file(&session.init_segment().await?, request).await,
        name => {
            let index: usize = name
                .strip_suffix(".m4s")
                .and_then(|n| n.parse().ok())
                .ok_or_else(|| ApiError::not_found("file"))?;
            media_file(&session.segment(index).await?, request).await
        }
    }
}

/// Ends a playback session (stops its encoder and deletes its files).
#[utoipa::path(delete, path = "/playback/{session}", tag = "playback",
    params(("session" = String, Path, description = "Playback session id")),
    responses((status = 204, description = "Ended"), (status = 404, body = nitrate_core::ApiErrorBody)))]
pub async fn stop_playback(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(session): Path<String>,
) -> ApiResult<StatusCode> {
    let session = own_session(&state, &current, &session)?;
    state.transcoder.stop(&session.id).await;
    Ok(StatusCode::NO_CONTENT)
}

/// Every running playback session (admins).
#[utoipa::path(get, path = "/playback", tag = "playback",
    responses((status = 200, body = [SessionInfo]), (status = 403, body = nitrate_core::ApiErrorBody)))]
pub async fn list_sessions(
    State(state): State<AppState>,
    _admin: AdminUser,
) -> Json<Vec<SessionInfo>> {
    Json(state.transcoder.list().await)
}
