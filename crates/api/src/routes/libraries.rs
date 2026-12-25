//! Libraries: listing for everyone; management and scanning with the `manage_libraries`
//! permission.

use std::path::PathBuf;

use axum::extract::State;
use axum::http::StatusCode;
use truckbed_core::events::Event;
use truckbed_core::model::Permission;
use truckbed_db::libraries::{self, SaveError};
use truckbed_library::IndexPhase as WorkerPhase;
use truckbed_library::{IndexStop, Phase};

use crate::dto::{
    CreateLibraryRequest, DirectoryEntry, DirectoryListing, DirectoryParams, IndexActivity,
    IndexPhase, IndexState, IndexStopped, LibraryActivity, LibraryDto, ScanParams, TaskDto,
    TaskPhase, UpdateLibraryRequest,
};
use crate::error::{ApiError, ApiResult};
use crate::extract::{Json, Path, Query};
use crate::state::{AppState, CurrentUser, ManageLibraries};

/// Libraries the signed-in user can see.
#[utoipa::path(get, path = "/libraries", tag = "libraries",
    responses(
        (status = 200, body = [LibraryDto]),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, body = truckbed_core::ApiErrorBody),
    ))]
pub async fn list_libraries(
    State(state): State<AppState>,
    current: CurrentUser,
) -> ApiResult<Json<Vec<LibraryDto>>> {
    let paths = current.user.can(Permission::ManageLibraries);
    Ok(Json(
        libraries::list(&state.db)
            .await?
            .into_iter()
            .filter(|l| current.user.can_access_library(l.id))
            .map(|l| LibraryDto::new(l, paths))
            .collect(),
    ))
}

#[utoipa::path(get, path = "/libraries/{id}", tag = "libraries",
    params(("id" = i64, Path, description = "Library id")),
    responses(
        (status = 200, body = LibraryDto),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, body = truckbed_core::ApiErrorBody),
        (status = 404, body = truckbed_core::ApiErrorBody),
    ))]
pub async fn get_library(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<i64>,
) -> ApiResult<Json<LibraryDto>> {
    let lib = libraries::get(&state.db, id)
        .await?
        .filter(|l| current.user.can_access_library(l.id))
        .ok_or_else(|| ApiError::not_found("library"))?;
    Ok(Json(LibraryDto::new(
        lib,
        current.user.can(Permission::ManageLibraries),
    )))
}

/// Checks a library's folders and normalizes them: absolute, existing, each listed once, and
/// without trailing separators (a root such as `/` or `C:\` stays whole). Reads the disk, so
/// handlers call it through [`checked_paths`].
fn validate_paths(paths: &[String]) -> ApiResult<Vec<String>> {
    let refused = |why: String| ApiError::new(StatusCode::BAD_REQUEST, "invalid_folder", why);
    if paths.is_empty() {
        return Err(refused("a library needs at least one folder".into()));
    }
    let mut clean = Vec::new();
    for p in paths {
        let path = PathBuf::from(p.trim());
        if !path.is_absolute() {
            return Err(refused(format!("`{p}` is not an absolute path")));
        }
        if !path.is_dir() {
            return Err(refused(format!(
                "`{p}` is not a folder the server can read (inside a container, use the container path)"
            )));
        }
        // Rebuilt from its components, a path loses trailing and doubled separators but
        // keeps its root.
        let s = path
            .components()
            .collect::<PathBuf>()
            .to_string_lossy()
            .into_owned();
        if !clean.contains(&s) {
            clean.push(s);
        }
    }
    Ok(clean)
}

/// [`validate_paths`] on the blocking pool.
async fn checked_paths(paths: Vec<String>) -> ApiResult<Vec<String>> {
    tokio::task::spawn_blocking(move || validate_paths(&paths))
        .await
        .map_err(ApiError::internal)?
}

/// A folder that overlaps another one is refused like any other bad folder, with a code of
/// its own.
impl From<SaveError> for ApiError {
    fn from(e: SaveError) -> Self {
        match e {
            SaveError::Overlap(_) => ApiError::new(
                StatusCode::BAD_REQUEST,
                "library_folder_overlaps",
                e.to_string(),
            ),
            SaveError::Db(e) => e.into(),
        }
    }
}

/// Adds a library and starts scanning it. Refused with `library_folder_overlaps` when one of
/// its folders is, contains or lies inside another of them or a folder of any library.
#[utoipa::path(post, path = "/libraries", tag = "libraries", request_body = CreateLibraryRequest,
    responses(
        (status = 201, body = LibraryDto),
        (status = 400, body = truckbed_core::ApiErrorBody),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, body = truckbed_core::ApiErrorBody),
    ))]
pub async fn create_library(
    State(state): State<AppState>,
    _manager: ManageLibraries,
    Json(req): Json<CreateLibraryRequest>,
) -> ApiResult<(StatusCode, Json<LibraryDto>)> {
    let name = req.name.trim();
    if name.is_empty() {
        return Err(ApiError::bad_request("name must not be empty"));
    }
    let paths = checked_paths(req.paths).await?;
    let id = libraries::add(&state.db, name, req.kind, &paths).await?;
    state.bus.publish(Event::LibraryCreated {
        library_id: id,
        kind: req.kind,
    });
    state.sync_watcher().await;
    state.library.queue_scan(id, false);
    let lib = libraries::get(&state.db, id)
        .await?
        .ok_or_else(|| ApiError::internal("library vanished"))?;
    Ok((StatusCode::CREATED, Json(LibraryDto::new(lib, true))))
}

/// Renames a library or replaces its folders. A folder it doesn't have yet is refused with
/// `library_folder_overlaps` when it is, contains or lies inside another of them or a folder
/// of any other library.
#[utoipa::path(patch, path = "/libraries/{id}", tag = "libraries", request_body = UpdateLibraryRequest,
    params(("id" = i64, Path, description = "Library id")),
    responses(
        (status = 200, body = LibraryDto),
        (status = 400, body = truckbed_core::ApiErrorBody),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, body = truckbed_core::ApiErrorBody),
        (status = 404, body = truckbed_core::ApiErrorBody),
    ))]
pub async fn update_library(
    State(state): State<AppState>,
    _manager: ManageLibraries,
    Path(id): Path<i64>,
    Json(req): Json<UpdateLibraryRequest>,
) -> ApiResult<Json<LibraryDto>> {
    let name = req.name.as_deref().map(str::trim).filter(|n| !n.is_empty());
    let paths = match &req.paths {
        Some(paths) => Some(checked_paths(paths.clone()).await?),
        None => None,
    };
    if !libraries::update(&state.db, id, name, paths.as_deref()).await? {
        return Err(ApiError::not_found("library"));
    }
    state.bus.publish(Event::LibraryUpdated { library_id: id });
    if paths.is_some() {
        state.sync_watcher().await;
        state.library.queue_scan(id, false);
    }
    let lib = libraries::get(&state.db, id)
        .await?
        .ok_or_else(|| ApiError::not_found("library"))?;
    Ok(Json(LibraryDto::new(lib, true)))
}

/// Removes a library and everything in it from TruckBed. Files on disk are untouched.
#[utoipa::path(delete, path = "/libraries/{id}", tag = "libraries",
    params(("id" = i64, Path, description = "Library id")),
    responses(
        (status = 204, description = "Deleted"),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, body = truckbed_core::ApiErrorBody),
        (status = 404, body = truckbed_core::ApiErrorBody),
    ))]
pub async fn delete_library(
    State(state): State<AppState>,
    _manager: ManageLibraries,
    Path(id): Path<i64>,
) -> ApiResult<StatusCode> {
    if !libraries::delete(&state.db, id).await? {
        return Err(ApiError::not_found("library"));
    }
    state.bus.publish(Event::LibraryDeleted { library_id: id });
    state.sync_watcher().await;
    Ok(StatusCode::NO_CONTENT)
}

/// Queues a scan of one library.
#[utoipa::path(post, path = "/libraries/{id}/scan", tag = "libraries",
    params(("id" = i64, Path, description = "Library id"), ScanParams),
    responses(
        (status = 202, description = "Scan queued"),
        (status = 400, body = truckbed_core::ApiErrorBody),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, body = truckbed_core::ApiErrorBody),
        (status = 404, body = truckbed_core::ApiErrorBody),
    ))]
pub async fn scan_library(
    State(state): State<AppState>,
    _manager: ManageLibraries,
    Path(id): Path<i64>,
    Query(params): Query<ScanParams>,
) -> ApiResult<StatusCode> {
    libraries::get(&state.db, id)
        .await?
        .ok_or_else(|| ApiError::not_found("library"))?;
    state.library.queue_scan(id, params.refresh_metadata);
    Ok(StatusCode::ACCEPTED)
}

/// Queues a scan of every library.
#[utoipa::path(post, path = "/libraries/scan", tag = "libraries", params(ScanParams),
    responses(
        (status = 202, description = "Scans queued"),
        (status = 400, body = truckbed_core::ApiErrorBody),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, body = truckbed_core::ApiErrorBody),
    ))]
pub async fn scan_all(
    State(state): State<AppState>,
    _manager: ManageLibraries,
    Query(params): Query<ScanParams>,
) -> StatusCode {
    state.library.queue_scan_all(params.refresh_metadata).await;
    if params.refresh_metadata {
        // Every title gets the current metadata settings: nothing left to suggest.
        if let Err(e) =
            truckbed_db::meta::delete(&state.db, truckbed_db::meta::METADATA_REFRESH_SUGGESTED)
                .await
        {
            tracing::warn!("cannot clear the metadata refresh suggestion: {e}");
        }
    }
    StatusCode::ACCEPTED
}

/// What the library workers are doing: scans, and the index of the files.
#[utoipa::path(get, path = "/libraries/activity", tag = "libraries",
    responses(
        (status = 200, body = LibraryActivity),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, body = truckbed_core::ApiErrorBody),
    ))]
pub async fn activity(
    State(state): State<AppState>,
    _manager: ManageLibraries,
) -> ApiResult<Json<LibraryActivity>> {
    Ok(Json(activity_now(&state).await?))
}

/// Pauses the library index. The file being read is dropped at once and read again after a
/// resume. Scans, metadata and playback carry on; the pause survives a restart.
#[utoipa::path(post, path = "/libraries/index/pause", tag = "libraries",
    responses(
        (status = 200, body = LibraryActivity),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, body = truckbed_core::ApiErrorBody),
    ))]
pub async fn pause_index(
    State(state): State<AppState>,
    _manager: ManageLibraries,
) -> ApiResult<Json<LibraryActivity>> {
    state.library.set_index_paused(true).await?;
    Ok(Json(activity_now(&state).await?))
}

/// Resumes the library index.
#[utoipa::path(post, path = "/libraries/index/resume", tag = "libraries",
    responses(
        (status = 200, body = LibraryActivity),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, body = truckbed_core::ApiErrorBody),
    ))]
pub async fn resume_index(
    State(state): State<AppState>,
    _manager: ManageLibraries,
) -> ApiResult<Json<LibraryActivity>> {
    state.library.set_index_paused(false).await?;
    Ok(Json(activity_now(&state).await?))
}

async fn index_now(state: &AppState) -> ApiResult<IndexActivity> {
    let status = state.library.index_status();
    let progress = truckbed_db::media::index_progress(&state.db).await?;
    let keyframes = status.keyframes.then_some(progress.keyframes);
    let left = progress.files - progress.analyzed.min(progress.files)
        + keyframes.map_or(0, |k| progress.files - k.min(progress.files));
    Ok(IndexActivity {
        state: if status.paused {
            IndexState::Paused
        } else if left == 0 {
            IndexState::Done
        } else {
            IndexState::Running
        },
        phase: status.phase.map(|p| match p {
            WorkerPhase::Analyzing => IndexPhase::Analyzing,
            WorkerPhase::Keyframes => IndexPhase::Keyframes,
        }),
        stopped: status.stopped.filter(|_| left > 0).map(|s| match s {
            IndexStop::FfprobeMissing => IndexStopped::FfprobeMissing,
            IndexStop::FilesUnreadable => IndexStopped::FilesUnreadable,
        }),
        files: progress.files,
        analyzed: progress.analyzed,
        keyframes,
    })
}

pub(crate) async fn activity_now(state: &AppState) -> ApiResult<LibraryActivity> {
    let (running, queued) = state.library.status();
    let index = index_now(state).await?;
    Ok(LibraryActivity {
        running: running.map(|t| TaskDto {
            library_id: t.library_id,
            phase: match t.phase {
                Phase::Scanning => TaskPhase::Scanning,
                Phase::Metadata => TaskPhase::Metadata,
            },
            done: t.done,
            total: t.total,
        }),
        queued,
        index,
    })
}

/// Lists folders on the server, for picking library paths.
#[utoipa::path(get, path = "/system/directories", tag = "system", params(DirectoryParams),
    responses(
        (status = 200, body = DirectoryListing),
        (status = 400, body = truckbed_core::ApiErrorBody),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, body = truckbed_core::ApiErrorBody),
    ))]
pub async fn directories(
    _manager: ManageLibraries,
    Query(params): Query<DirectoryParams>,
) -> ApiResult<Json<DirectoryListing>> {
    let requested = params.path.filter(|p| !p.trim().is_empty());
    let listing = tokio::task::spawn_blocking(move || list_dirs(requested.as_deref()))
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(listing))
}

fn list_dirs(path: Option<&str>) -> ApiResult<DirectoryListing> {
    #[cfg(windows)]
    if path.is_none() {
        let directories = ('A'..='Z')
            .map(|d| format!("{d}:\\"))
            .filter(|p| std::path::Path::new(p).is_dir())
            .map(|p| DirectoryEntry {
                name: p.clone(),
                path: p,
            })
            .collect();
        return Ok(DirectoryListing {
            path: String::new(),
            parent: None,
            directories,
        });
    }
    let path = PathBuf::from(path.unwrap_or("/"));
    if !path.is_absolute() {
        return Err(ApiError::bad_request("path must be absolute"));
    }
    let entries = std::fs::read_dir(&path)
        .map_err(|e| ApiError::bad_request(format!("{}: {e}", path.display())))?;
    let mut directories: Vec<DirectoryEntry> = entries
        .filter_map(Result::ok)
        .filter(|e| e.path().is_dir())
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            (!name.starts_with('.')).then(|| DirectoryEntry {
                path: e.path().to_string_lossy().into_owned(),
                name,
            })
        })
        .collect();
    directories.sort_by_key(|d| d.name.to_lowercase());
    Ok(DirectoryListing {
        parent: path.parent().map(|p| p.to_string_lossy().into_owned()),
        path: path.to_string_lossy().into_owned(),
        directories,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_root_folder_stays_a_root() {
        // `/` on Unix, the drive root (`C:\`) on Windows.
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().ancestors().last().unwrap();
        let p = root.to_string_lossy().into_owned();
        let cleaned = validate_paths(std::slice::from_ref(&p)).unwrap();
        assert_eq!(cleaned, vec![p]);
        assert!(std::path::Path::new(&cleaned[0]).is_absolute());
        assert_eq!(std::path::Path::new(&cleaned[0]), root);
    }

    #[test]
    fn path_validation() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().to_string_lossy().into_owned();
        assert_eq!(
            validate_paths(&[format!("{p}/"), p.clone()]).unwrap(),
            vec![p]
        );
        assert!(validate_paths(&[]).is_err());
        assert!(validate_paths(&["relative".into()]).is_err());
        let missing = dir.path().join("missing").to_string_lossy().into_owned();
        assert!(validate_paths(&[missing]).is_err());
        let listing = list_dirs(Some(&dir.path().to_string_lossy())).unwrap();
        assert!(listing.directories.is_empty());
        assert!(std::path::Path::new(&listing.path).is_absolute());
    }
}
