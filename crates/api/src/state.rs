//! Shared state and the authentication extractors.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::extract::{FromRef, FromRequestParts};
use axum::http::request::Parts;
use axum::http::{Method, header};
use nitrate_auth::LoginLimiter;
use nitrate_db::Db;
use nitrate_db::users::User;
use nitrate_events::EventBus;
use nitrate_library::{LibraryManager, LibraryWatcher};

use crate::error::ApiError;

/// Name of the session cookie used by browsers.
pub const SESSION_COOKIE: &str = "nitrate_session";

#[derive(Debug, Clone)]
pub struct AuthConfig {
    /// Sessions expire after this much inactivity.
    pub session_ttl: Duration,
    /// Mark the session cookie `Secure` (serve over HTTPS / behind a TLS proxy).
    pub secure_cookies: bool,
}

pub struct AppStateInner {
    pub server_name: String,
    pub db: Db,
    pub bus: EventBus,
    pub library: LibraryManager,
    pub watcher: Option<LibraryWatcher>,
    pub auth: AuthConfig,
    pub limiter: LoginLimiter,
    /// One-time token for creating the first admin; `None` once set up.
    pub setup_token: Mutex<Option<String>>,
    /// File the setup token was written to, removed after setup.
    pub setup_token_file: Option<PathBuf>,
    /// Resized images are cached here.
    pub image_cache: PathBuf,
    /// Text subtitles converted to WebVTT.
    pub subtitle_cache: PathBuf,
    pub transcoder: nitrate_transcode::TranscodeManager,
    /// The transcoding hardware found at startup.
    pub hardware: nitrate_transcode::vaapi::HardwareInfo,
    /// Settings management; `None` where there's no config file (tests).
    pub settings: Option<SettingsAdmin>,
    /// Server-wide cap on transcode height (`None`: source height).
    pub max_transcode_height: Option<u32>,
    /// Restart requests from the dashboard.
    pub lifecycle: Lifecycle,
    /// The recent server log (dashboard live tail).
    pub logs: nitrate_events::LogBuffer,
    /// Problems found while starting (missing ffmpeg, a GPU that doesn't work...).
    pub startup_problems: Vec<crate::dto::Problem>,
    /// Sign-up, email, two-step sign-in and quick connect (Phase 4).
    pub accounts: crate::accounts::Accounts,
    /// The plugin host; `None` when plugins are turned off (`plugins.enabled`) or in tests.
    pub plugins: Option<Arc<nitrate_plugin_host::PluginHost>>,
    /// Scoped credentials for native players' stream URLs (`?st=`).
    pub stream_tokens: crate::stream_tokens::StreamTokens,
}

/// Lets an admin restart the server from the dashboard. The binary's serve loop waits on
/// [`requested`](Self::requested), shuts down cleanly, then starts itself again.
#[derive(Default)]
pub struct Lifecycle {
    /// The process can restart itself (false in tests and embedded uses).
    pub can_restart: bool,
    restart: std::sync::atomic::AtomicBool,
    notify: tokio::sync::Notify,
    /// Flips to `true` when the server starts shutting down, so endless responses (live
    /// event streams) end instead of holding the shutdown up for the whole grace period.
    stopping: tokio::sync::watch::Sender<bool>,
}

impl Lifecycle {
    pub fn restartable() -> Self {
        Self {
            can_restart: true,
            ..Self::default()
        }
    }

    /// Asks the server to restart. Returns `false` if it can't.
    pub fn request_restart(&self) -> bool {
        if !self.can_restart {
            return false;
        }
        self.restart
            .store(true, std::sync::atomic::Ordering::SeqCst);
        self.notify.notify_waiters();
        self.notify.notify_one();
        true
    }

    /// Whether a restart was asked for.
    pub fn restart_requested(&self) -> bool {
        self.restart.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// Tells long-lived responses to finish: the server is shutting down.
    pub fn begin_shutdown(&self) {
        self.stopping.send_replace(true);
    }

    /// Resolves once [`begin_shutdown`](Self::begin_shutdown) was called.
    pub async fn shutting_down(&self) {
        let mut rx = self.stopping.subscribe();
        let _ = rx.wait_for(|stopping| *stopping).await;
    }

    /// Resolves when a restart is asked for.
    pub async fn requested(&self) {
        if self.restart_requested() {
            return;
        }
        self.notify.notified().await;
    }
}

/// What the settings endpoints need.
pub struct SettingsAdmin {
    pub registry: Arc<nitrate_settings::SettingsRegistry>,
    /// `nitrate.toml`.
    pub config_file: PathBuf,
    /// The settings the server started with.
    pub running: serde_json::Value,
    /// One writer of the config file at a time.
    pub write_lock: tokio::sync::Mutex<()>,
    /// Builds the sign-in policy from saved settings, so account settings apply as soon as
    /// they're saved (the server binary owns the settings types).
    pub account_policy: Option<AccountPolicyFn>,
}

/// See [`SettingsAdmin::account_policy`].
pub type AccountPolicyFn =
    fn(&nitrate_settings::Settings) -> Result<crate::accounts::AccountPolicy, String>;

/// Shared state handed to every handler. Cheap to clone.
#[derive(Clone)]
pub struct AppState(pub Arc<AppStateInner>);

impl std::ops::Deref for AppState {
    type Target = AppStateInner;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl AppState {
    /// Re-registers file watches after libraries changed.
    pub async fn sync_watcher(&self) {
        let Some(watcher) = &self.watcher else {
            return;
        };
        match nitrate_db::libraries::list(&self.db).await {
            Ok(libs) => {
                let roots: Vec<(i64, Vec<String>)> =
                    libs.into_iter().map(|l| (l.id, l.paths)).collect();
                watcher.sync(&roots);
            }
            Err(e) => tracing::error!("cannot list libraries for the watcher: {e}"),
        }
    }

    /// Library ids the user may see; `None` means all.
    pub fn library_filter(user: &User) -> Option<Vec<i64>> {
        (!user.is_admin() && !user.all_libraries).then(|| user.library_ids.clone())
    }
}

/// The signed-in user. Accepts, in order:
/// * `Authorization: Bearer <token>` (apps);
/// * the `nitrate_session` cookie (browsers);
/// * `?st=<stream token>` on GET/HEAD requests for one playback's own URLs only (native
///   players, see [`crate::stream_tokens`]);
/// * `?token=<token>` on GET/HEAD requests only, for media URLs used by `<video>`/`<img>`
///   elements and players that can't send headers.
///
/// Cookie-authenticated state changes must come from the server's own origin (CSRF).
///
/// While the sign-in policy requires a second step the user hasn't set up, only the
/// endpoints needed to set one up (and to sign out) answer; everything else is 403
/// `mfa_setup_required`.
#[derive(Debug, Clone)]
pub struct CurrentUser {
    pub user: User,
    pub session_id: i64,
}

/// Paths (below `/api/v1`) a user who must still set up two-step sign-in may use.
fn allowed_before_mfa_setup(path: &str) -> bool {
    let path = path.strip_prefix("/api/v1").unwrap_or(path);
    path.starts_with("/auth/")
        || path.starts_with("/me/totp")
        || path.starts_with("/me/passkeys")
        || path == "/me/preferences"
}

/// Like [`CurrentUser`], but the user must be an admin.
#[derive(Debug, Clone)]
pub struct AdminUser(pub CurrentUser);

fn bearer(parts: &Parts) -> Option<String> {
    let value = parts.headers.get(header::AUTHORIZATION)?.to_str().ok()?;
    let token = value
        .strip_prefix("Bearer ")
        .or_else(|| value.strip_prefix("bearer "))?;
    Some(token.trim().to_owned())
}

pub fn cookie(parts: &Parts, name: &str) -> Option<String> {
    parts
        .headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .filter_map(|pair| pair.trim().split_once('='))
        .find(|(k, _)| *k == name)
        .map(|(_, v)| v.to_owned())
}

fn query_token(parts: &Parts) -> Option<String> {
    if parts.method != Method::GET && parts.method != Method::HEAD {
        return None;
    }
    parts.uri.query()?.split('&').find_map(|pair| {
        let (k, v) = pair.split_once('=')?;
        (k == "token").then(|| v.to_owned())
    })
}

fn stream_token(parts: &Parts) -> Option<String> {
    if parts.method != Method::GET && parts.method != Method::HEAD {
        return None;
    }
    crate::stream_tokens::from_query(parts.uri.query()).map(str::to_owned)
}

/// The user behind a stream token, if the token covers this request's path.
async fn stream_user(
    state: &AppState,
    parts: &Parts,
    token: &str,
) -> Result<CurrentUser, ApiError> {
    let grant = state
        .stream_tokens
        .get(token, |id| state.transcoder.get(id).is_some())
        .ok_or_else(ApiError::unauthorized)?;
    let file_id = parts.uri.query().and_then(|q| {
        q.split('&')
            .find_map(|p| p.strip_prefix("fileId="))
            .and_then(|v| v.parse().ok())
    });
    if !grant.allows(parts.uri.path(), file_id) {
        return Err(ApiError::forbidden(
            "this stream token doesn't cover this URL",
        ));
    }
    match nitrate_db::users::get(&state.db, grant.user_id).await? {
        Some(user) if !user.disabled && !user.awaiting_email => Ok(CurrentUser {
            user,
            // Not a sign-in session: the token only reaches the stream routes, which don't
            // use it.
            session_id: 0,
        }),
        _ => Err(ApiError::unauthorized()),
    }
}

/// For cookie auth on unsafe methods: the Origin (if sent) must match the Host.
fn same_origin(parts: &Parts) -> bool {
    if matches!(parts.method, Method::GET | Method::HEAD | Method::OPTIONS) {
        return true;
    }
    let Some(origin) = parts
        .headers
        .get(header::ORIGIN)
        .and_then(|o| o.to_str().ok())
    else {
        // Browsers send Origin on cross-site POSTs, so its absence means same-site or a
        // non-browser client.
        return true;
    };
    let host = parts
        .headers
        .get(header::HOST)
        .and_then(|h| h.to_str().ok());
    let origin_host = origin.split_once("://").map(|(_, rest)| rest);
    matches!((origin_host, host), (Some(o), Some(h)) if o.eq_ignore_ascii_case(h))
}

impl<S> FromRequestParts<S> for CurrentUser
where
    S: Send + Sync,
    AppState: FromRef<S>,
{
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let state = AppState::from_ref(state);
        let (token, via_cookie) = if let Some(token) = bearer(parts) {
            (token, false)
        } else if let Some(token) = cookie(parts, SESSION_COOKIE) {
            (token, true)
        } else if let Some(token) = stream_token(parts) {
            return stream_user(&state, parts, &token).await;
        } else if let Some(token) = query_token(parts) {
            (token, false)
        } else {
            return Err(ApiError::unauthorized());
        };
        if via_cookie && !same_origin(parts) {
            return Err(ApiError::forbidden("cross-origin request rejected"));
        }
        match nitrate_auth::authenticate(&state.db, &token, state.auth.session_ttl).await? {
            Some((user, session)) => {
                if state.accounts.policy().mfa_setup_required(&user)
                    && !allowed_before_mfa_setup(parts.uri.path())
                {
                    return Err(ApiError::new(
                        axum::http::StatusCode::FORBIDDEN,
                        "mfa_setup_required",
                        "set up two-step sign-in first",
                    ));
                }
                Ok(CurrentUser {
                    user,
                    session_id: session.id,
                })
            }
            None => Err(ApiError::unauthorized()),
        }
    }
}

impl<S> FromRequestParts<S> for AdminUser
where
    S: Send + Sync,
    AppState: FromRef<S>,
{
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let current = CurrentUser::from_request_parts(parts, state).await?;
        if !current.user.is_admin() {
            return Err(ApiError::forbidden("admin only"));
        }
        Ok(AdminUser(current))
    }
}
