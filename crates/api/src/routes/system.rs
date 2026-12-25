//! Server operation: the live log (the `logs` settings area), server-wide problems (any settings
//! area), and the live event stream every client follows.

use std::collections::HashMap;
use std::convert::Infallible;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::Duration;

use axum::extract::State;
use axum::response::sse::{Event as SseEvent, KeepAlive, Sse};
use futures::Stream;
use serde::Deserialize;
use tokio::sync::broadcast::error::RecvError;
use tokio::sync::{mpsc, watch};
use tokio::time::Instant;
use truckbed_core::events::Event;
use truckbed_core::logs::{LogLevel, LogLine};
use truckbed_core::model::{Permission, SettingsArea};
use truckbed_db::users::{self, User};
use truckbed_db::{items, media, sessions};
use truckbed_library::scan::{MISSING_GRACE_DAYS, folder_available};
use utoipa::IntoParams;

use crate::dto::{LogParams, Problem, Severity};
use crate::error::ApiResult;
use crate::extract::{Json, Query};
use crate::routes::{libraries, playback};
use crate::state::{AnyArea, AppState, CurrentUser, LogsArea};

/// Recent server log lines, oldest first (the server keeps the last few thousand in memory).
/// Needs the `logs` settings area.
#[utoipa::path(get, path = "/system/logs", tag = "system", params(LogParams),
    responses(
        (status = 200, body = [LogLine]),
        (status = 400, body = truckbed_core::ApiErrorBody),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, body = truckbed_core::ApiErrorBody),
    ))]
pub async fn logs(
    State(state): State<AppState>,
    _manager: LogsArea,
    Query(params): Query<LogParams>,
) -> Json<Vec<LogLine>> {
    Json(state.logs.recent(
        params.after.unwrap_or(0),
        params.level.unwrap_or(LogLevel::Trace),
        params.q.as_deref(),
        params.limit.unwrap_or(1000).clamp(1, 5000),
    ))
}

/// Server-wide problems to act on, worst first. Empty when all is well. Needs a settings area,
/// whichever it is.
#[utoipa::path(get, path = "/system/problems", tag = "system",
    responses(
        (status = 200, body = [Problem]),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, body = truckbed_core::ApiErrorBody),
    ))]
pub async fn problems(
    State(state): State<AppState>,
    _manager: AnyArea,
) -> ApiResult<Json<Vec<Problem>>> {
    let mut out = state.startup_problems.clone();

    // A library folder that's gone, or empty although the library has files there (unmounted
    // share, unplugged disk): the rule the scan goes by. All are checked at once, so folders
    // that don't answer don't add up.
    let libs = truckbed_db::libraries::list(&state.db).await?;
    let mut folders = Vec::new();
    for lib in &libs {
        for path in &lib.paths {
            let has_files = media::has_files_under(&state.db, lib.id, path).await?;
            folders.push(folder_answers(path, FOLDER_TIMEOUT, move |folder| {
                folder_available(folder, has_files, Duration::from_secs(1))
            }));
        }
    }
    let mut available = futures::future::join_all(folders).await.into_iter();
    // Folders that overlap, stored before saving a library refused them.
    for overlap in truckbed_db::libraries::overlaps(&libs) {
        let (folder, other) = (overlap.folder, overlap.other);
        out.push(
            Problem::new("library_folders_overlap", Severity::Warning)
                .param("library", folder.library)
                .param("libraryId", folder.library_id.to_string())
                .param("path", folder.path)
                .param("otherLibrary", other.library)
                .param("otherLibraryId", other.library_id.to_string())
                .param("otherPath", other.path),
        );
    }
    for lib in libs {
        for (path, ok) in lib.paths.into_iter().zip(&mut available) {
            if !ok {
                out.push(
                    Problem::new("library_folder_missing", Severity::Error)
                        .param("library", lib.name.clone())
                        .param("libraryId", lib.id.to_string())
                        .param("path", path),
                );
            }
        }
        // What the last scan couldn't read or look up (the next clean scan clears it), and
        // files ffprobe refused (until they change, or a scan refreshes all metadata).
        let failures = lib.last_scan_failures
            + media::probe_error_count(&state.db, lib.id)
                .await
                .unwrap_or(0);
        if failures > 0 {
            out.push(
                Problem::new("scan_failures", Severity::Warning)
                    .param("library", lib.name.clone())
                    .param("libraryId", lib.id.to_string())
                    .param("count", failures.to_string()),
            );
        }
        // Titles hidden because the last scan didn't find their files.
        let missing = items::missing_count(&state.db, lib.id).await?;
        if missing > 0 {
            out.push(
                Problem::new("library_titles_missing", Severity::Warning)
                    .param("library", lib.name.clone())
                    .param("libraryId", lib.id.to_string())
                    .param("count", missing.to_string())
                    .param("days", MISSING_GRACE_DAYS.to_string()),
            );
        }
    }

    // Plugins that stopped, wait for approval or settings, and files that aren't plugins.
    if let Some(host) = &state.plugins {
        use truckbed_plugin_host::PluginState;
        for plugin in host.list().await {
            let code = match plugin.state {
                PluginState::NeedsApproval => "plugin_needs_approval",
                PluginState::Misconfigured => "plugin_misconfigured",
                PluginState::Disabled if plugin.error.is_some() => "plugin_stopped",
                _ => continue,
            };
            let mut problem = Problem::new(code, Severity::Warning)
                .param("plugin", plugin.manifest.name.clone())
                .param("pluginId", plugin.manifest.id.clone());
            if let Some(error) = plugin.error {
                problem = problem.detail(error);
            }
            out.push(problem);
        }
        for broken in host.broken() {
            out.push(
                Problem::new("plugin_file_invalid", Severity::Warning)
                    .param("file", broken.file)
                    .detail(broken.error),
            );
        }
    }

    // Notification destinations whose last notification couldn't be delivered.
    for failing in state.notifications.failing() {
        out.push(
            Problem::new("notification_failing", Severity::Warning)
                .param("destination", failing.name)
                .param("destinationId", failing.destination_id.to_string())
                .detail(failing.error),
        );
    }

    let day_ago = truckbed_db::now_ms() - 24 * 3600 * 1000;
    let errors = state.logs.count_since(LogLevel::Error, day_ago);
    if errors > 0 {
        out.push(
            Problem::new("errors_logged", Severity::Warning).param("count", errors.to_string()),
        );
    }

    if let Some(s) = &state.settings {
        let registry = s.registry.clone();
        let path = s.config_file.clone();
        let saved = tokio::task::spawn_blocking(move || registry.load(Some(&path))).await;
        if let Ok(Ok(saved)) = saved
            && s.registry
                .restart_pending(&saved.settings.to_json(), &s.running)
        {
            out.push(Problem::new("restart_required", Severity::Warning));
        }
    }

    // Account features that send links are on, but email can't send them.
    let policy = state.accounts.policy();
    if (policy.password_reset || policy.verify_email) && !policy.can_send_links() {
        let mut missing = Vec::new();
        if policy.smtp.is_none() {
            missing.push("smtp");
        }
        if policy.public_url.is_none() {
            missing.push("publicUrl");
        }
        out.push(
            Problem::new("email_links_unavailable", Severity::Warning)
                .param("missing", missing.join(",")),
        );
    }

    out.sort_by_key(|p| p.severity != Severity::Error);
    Ok(Json(out))
}

/// How long a library folder has to answer before it counts as missing: network file systems
/// can hang.
const FOLDER_TIMEOUT: Duration = Duration::from_secs(2);

/// A folder's check that is running: its answer once there is one, and when it is overdue.
#[derive(Clone)]
struct FolderCheck {
    answer: watch::Receiver<Option<bool>>,
    deadline: Instant,
}

/// The checks that are running. A thread that hangs on a folder can't be stopped, so there is
/// one for each folder at most, whoever asks and how often.
static FOLDER_CHECKS: LazyLock<Mutex<HashMap<PathBuf, FolderCheck>>> =
    LazyLock::new(Mutex::default);

/// What `check` says about `folder`, or `false` when it takes longer than `within`. While a
/// check of the folder is running this waits for that one, no longer than it was given.
async fn folder_answers(
    folder: &str,
    within: Duration,
    check: impl FnOnce(&Path) -> bool + Send + 'static,
) -> bool {
    let folder = PathBuf::from(folder);
    let mut running = {
        let mut checks = FOLDER_CHECKS.lock().expect("folder checks lock");
        match checks.get(&folder) {
            Some(running) => running.clone(),
            None => {
                let (answer, receiver) = watch::channel(None);
                let running = FolderCheck {
                    answer: receiver,
                    deadline: Instant::now() + within,
                };
                checks.insert(folder.clone(), running.clone());
                tokio::task::spawn_blocking(move || {
                    // Off the list however the check ends.
                    let done = Checked(folder);
                    let ok = check(&done.0);
                    drop(done);
                    let _ = answer.send(Some(ok));
                });
                running
            }
        }
    };
    let deadline = running.deadline;
    let answer = running.answer.wait_for(Option::is_some);
    matches!(
        tokio::time::timeout_at(deadline, answer).await,
        Ok(Ok(answer)) if *answer == Some(true)
    )
}

/// Takes a folder's check off [`FOLDER_CHECKS`] when it is over.
struct Checked(PathBuf);

impl Drop for Checked {
    fn drop(&mut self) {
        if let Ok(mut checks) = FOLDER_CHECKS.lock() {
            checks.remove(&self.0);
        }
    }
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct EventParams {
    /// Also stream new log lines (`log` events). Ignored without the `logs` settings
    /// area.
    #[serde(default)]
    pub logs: bool,
}

/// Live updates, as Server-Sent Events. Each message's `event` is one of:
///
/// * `ready`: the stream is open (`{}`); refetch anything that may have changed while
///   disconnected;
/// * `server`: an [`Event`] from the server's event bus. Everyone gets their own watch
///   state and account changes (from any device), changes to their own role, and changes to
///   libraries they can see. `manage_users` adds every account's, role's and playback's
///   events, sign-ups, sign-in lockouts and failed conversions; `manage_libraries` adds scan
///   starts, failed scans, item updates and metadata refreshes; `manage_plugins` adds plugins
///   stopped after crashing.
///   `playback_message` goes to the playback's viewer only. When the server begins to stop or
///   restart, every stream gets `server_stopping` as its last message;
/// * `lagged`: some events were dropped (`{"missed": n}`); refetch;
/// * `activity` (`manage_libraries`): the library worker's state, as
///   `GET /libraries/activity`, when it changes;
/// * `sessions` (`manage_users`): active playbacks, as `GET /playback`, when they change;
/// * `log` (the `logs` settings area, with `?logs=true`): a new [`LogLine`].
///
/// The stream ends when its sign-in does (signed out, expired, account disabled or deleted)
/// and when what the account may see changes: its role, the role's permissions or file
/// details, or its libraries. Reconnect to get the new view.
#[utoipa::path(get, path = "/events", tag = "system", params(EventParams),
    responses(
        (status = 200, description = "An event stream", content_type = "text/event-stream"),
        (status = 400, body = truckbed_core::ApiErrorBody),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, body = truckbed_core::ApiErrorBody),
    ))]
pub async fn events(
    State(state): State<AppState>,
    current: CurrentUser,
    Query(params): Query<EventParams>,
) -> Sse<impl Stream<Item = Result<SseEvent, Infallible>>> {
    let (tx, rx) = mpsc::channel::<SseEvent>(256);
    tokio::spawn(pump(
        state,
        current.user,
        current.session_id,
        params.logs,
        tx,
    ));
    let stream = futures::stream::unfold(rx, |mut rx| async move {
        rx.recv().await.map(|event| (Ok(event), rx))
    });
    Sse::new(stream).keep_alive(KeepAlive::new().interval(Duration::from_secs(20)))
}

fn message(name: &str, data: &impl serde::Serialize) -> Option<SseEvent> {
    SseEvent::default().event(name).json_data(data).ok()
}

/// How often an open stream checks that its user may still have it. Changes to the account
/// itself are checked at once, when their event arrives.
const RECHECK: Duration = Duration::from_secs(5);

/// Whether the sign-in a stream was opened with still stands and still shows the same
/// things: the session wasn't signed out and hasn't expired, the account wasn't deleted,
/// disabled or given another role or other libraries, and its role still allows the same.
async fn still_entitled(state: &AppState, user: &User, session_id: Option<i64>) -> bool {
    let Some(session_id) = session_id else {
        return false;
    };
    if !matches!(sessions::is_valid(&state.db, session_id).await, Ok(true)) {
        return false;
    }
    let Ok(Some(now)) = users::get(&state.db, user.id).await else {
        return false;
    };
    !now.disabled && !now.awaiting_email && same_view(&now, user)
}

/// Whether two readings of an account get the same stream: the same role with the same
/// permissions, file details and playlists, and the same libraries (both lists are sorted).
fn same_view(a: &User, b: &User) -> bool {
    a.role_id == b.role_id
        && a.builtin == b.builtin
        && a.permissions == b.permissions
        && a.file_details == b.file_details
        && a.playlists == b.playlists
        && a.all_libraries == b.all_libraries
        && a.library_ids == b.library_ids
}

/// Feeds one client's stream until it disconnects or loses the right to it.
async fn pump(
    state: AppState,
    user: User,
    session_id: Option<i64>,
    logs: bool,
    tx: mpsc::Sender<SseEvent>,
) {
    let (sees_activity, sees_sessions) = (
        user.can(Permission::ManageLibraries),
        user.can(Permission::ManageUsers),
    );
    let mut recheck = tokio::time::interval(RECHECK);
    recheck.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut bus = state.bus.subscribe();
    let mut log_rx = (logs && user.holds(SettingsArea::Logs)).then(|| state.logs.subscribe());
    let mut tick = tokio::time::interval(Duration::from_secs(1));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let (mut last_activity, mut last_sessions, mut ticks) = (String::new(), String::new(), 0u64);
    if let Some(m) = message("ready", &serde_json::json!({}))
        && tx.send(m).await.is_err()
    {
        return;
    }
    loop {
        let out = tokio::select! {
            () = tx.closed() => return,
            () = state.lifecycle.shutting_down() => {
                // The last message before the stream ends. `try_send`: a full channel means a
                // client that stopped reading, and the server doesn't wait for anyone.
                let stopping = Event::ServerStopping {
                    restart: state.lifecycle.restart_requested(),
                    message: state.playbacks.shutdown_message(),
                };
                if let Some(m) = message("server", &stopping) {
                    let _ = tx.try_send(m);
                }
                return;
            }
            _ = recheck.tick() => {
                if !still_entitled(&state, &user, session_id).await {
                    return;
                }
                None
            }
            event = bus.recv() => match event {
                Ok(event) if about_user(&event, &user)
                    && !still_entitled(&state, &user, session_id).await => return,
                Ok(event) if visible(&user, &event) => message("server", &*event),
                Ok(_) => None,
                Err(RecvError::Lagged(missed)) => message("lagged", &serde_json::json!({ "missed": missed })),
                Err(RecvError::Closed) => return,
            },
            line = next_log(&mut log_rx) => match line {
                Ok(line) => message("log", &*line),
                Err(RecvError::Lagged(missed)) => message("lagged", &serde_json::json!({ "missed": missed })),
                Err(RecvError::Closed) => return,
            },
            _ = tick.tick(), if sees_activity || sees_sessions => {
                ticks += 1;
                // A failed read of the index counters skips this tick; the next one retries.
                if sees_activity
                    && let Ok(activity) = libraries::activity_now(&state).await
                {
                    let json = serde_json::to_string(&activity).unwrap_or_default();
                    if json != last_activity {
                        last_activity = json;
                        if let Some(m) = message("activity", &activity)
                            && tx.send(m).await.is_err()
                        {
                            return;
                        }
                    }
                }
                if sees_sessions && ticks % 2 == 0 {
                    let sessions = playback::active_sessions(&state).await;
                    let json = serde_json::to_string(&sessions).unwrap_or_default();
                    if json != last_sessions {
                        last_sessions = json;
                        if let Some(m) = message("sessions", &sessions)
                            && tx.send(m).await.is_err()
                        {
                            return;
                        }
                    }
                }
                None
            }
        };
        if let Some(m) = out
            && tx.send(m).await.is_err()
        {
            return;
        }
    }
}

async fn next_log(
    rx: &mut Option<tokio::sync::broadcast::Receiver<std::sync::Arc<LogLine>>>,
) -> Result<std::sync::Arc<LogLine>, RecvError> {
    match rx {
        Some(rx) => rx.recv().await,
        None => std::future::pending().await,
    }
}

/// Whether an event says this account, or the role it is in, changed or went away.
fn about_user(event: &Event, user: &User) -> bool {
    match event {
        Event::UserUpdated { user_id } | Event::UserDeleted { user_id } => *user_id == user.id,
        Event::RoleUpdated { role_id } | Event::RoleDeleted { role_id } => *role_id == user.role_id,
        _ => false,
    }
}

/// Which bus events a user may see: their own watch state, account and role, changes to the
/// libraries they can access, and a change of the theme they may be wearing. `manage_users`
/// adds everyone's accounts, roles and playbacks, sign-ups, lockouts and failed conversions,
/// but a message to a player goes to its viewer only; `manage_libraries` adds what the
/// library workers do; `manage_plugins` adds plugins that stopped.
pub fn visible(user: &User, event: &Event) -> bool {
    let users = user.can(Permission::ManageUsers);
    match event {
        Event::PlaybackProgress { user_id, .. }
        | Event::ItemPlayed { user_id, .. }
        | Event::PlaybackStarted { user_id, .. }
        | Event::PlaybackPaused { user_id, .. }
        | Event::PlaybackResumed { user_id, .. }
        | Event::PlaybackStopped { user_id, .. }
        | Event::WatchHistoryCleared { user_id }
        | Event::UserUpdated { user_id } => users || *user_id == user.id,
        Event::PlaybackMessage { user_id, .. } => *user_id == user.id,
        // Sign-ups, sign-in lockouts and failed conversions name accounts, addresses and
        // files: they're for the people who manage users.
        Event::UserCreated { .. }
        | Event::UserDeleted { .. }
        | Event::UserSignedUp { .. }
        | Event::SignInLockedOut { .. }
        | Event::TranscodeFailed { .. } => users,
        Event::LibraryScanFailed { .. } => user.can(Permission::ManageLibraries),
        Event::PluginStopped { .. } => user.can(Permission::ManagePlugins),
        Event::AppearanceChanged | Event::ServerStopping { .. } => true,
        Event::RoleCreated { role_id }
        | Event::RoleUpdated { role_id }
        | Event::RoleDeleted { role_id } => users || *role_id == user.role_id,
        Event::LibraryCreated { library_id, .. }
        | Event::LibraryUpdated { library_id }
        | Event::LibraryDeleted { library_id }
        | Event::LibraryScanFinished { library_id, .. }
        | Event::ItemAdded { library_id, .. }
        | Event::ItemRemoved { library_id, .. } => user.can_access_library(*library_id),
        Event::LibraryScanStarted { .. }
        | Event::ItemUpdated { .. }
        | Event::MetadataRefreshed { .. } => user.can(Permission::ManageLibraries),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, mpsc as std_mpsc};

    use super::*;

    /// A folder on a mount that hangs has one check waiting for it, however often it's asked
    /// for, and is checked again once that check is over.
    #[tokio::test]
    async fn a_folder_that_hangs_holds_one_thread() {
        let started = Arc::new(AtomicUsize::new(0));
        let (release, gate) = std_mpsc::channel::<()>();
        let gate = Arc::new(Mutex::new(gate));
        let ask = |within| {
            let (started, gate) = (started.clone(), gate.clone());
            folder_answers("/hangs/films", within, move |_| {
                started.fetch_add(1, Ordering::SeqCst);
                gate.lock().unwrap().recv().is_ok()
            })
        };
        let short = Duration::from_millis(50);
        for _ in 0..5 {
            assert!(!ask(short).await);
        }
        // Another folder isn't held up by it.
        assert!(folder_answers("/hangs/shows", FOLDER_TIMEOUT, |_| true).await);
        assert_eq!(started.load(Ordering::SeqCst), 1);

        // The mount answers again. The gate is left open for the checks that follow.
        drop(release);
        let again = || {
            let started = started.clone();
            folder_answers("/hangs/films", FOLDER_TIMEOUT, move |_| {
                started.fetch_add(1, Ordering::SeqCst);
                true
            })
        };
        tokio::time::timeout(Duration::from_secs(10), async {
            while !again().await {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("the folder never counted as available again");
        assert_eq!(started.load(Ordering::SeqCst), 2);
    }
}
