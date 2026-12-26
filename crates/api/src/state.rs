//! Shared state and the authentication extractors.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::extract::{FromRef, FromRequestParts};
use axum::http::request::Parts;
use axum::http::{Method, header};
use truckbed_auth::LoginLimiter;
use truckbed_core::model::{Permission, SettingsArea};
use truckbed_db::Db;
use truckbed_db::users::User;
use truckbed_events::EventBus;
use truckbed_library::{LibraryManager, LibraryWatcher};

use crate::error::ApiError;

/// Name of the session cookie used by browsers.
pub const SESSION_COOKIE: &str = "truckbed_session";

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
    /// Looks titles up; the library manager refreshes them with the same one.
    pub metadata: Arc<truckbed_metadata::MetadataService>,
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
    pub transcoder: truckbed_transcode::TranscodeManager,
    /// The transcoding hardware found at startup.
    pub hardware: truckbed_transcode::HardwareInfo,
    /// Settings management; `None` where there's no config file (tests).
    pub settings: Option<SettingsAdmin>,
    /// Server-wide cap on transcode height (`None`: source height).
    pub max_transcode_height: Option<u32>,
    /// Restart requests from the dashboard.
    pub lifecycle: Lifecycle,
    /// The recent server log (dashboard live tail).
    pub logs: truckbed_events::LogBuffer,
    /// Problems found while starting (missing ffmpeg, a GPU that doesn't work...).
    pub startup_problems: Vec<crate::dto::Problem>,
    /// Sign-up, email, two-step sign-in and quick connect.
    pub accounts: crate::accounts::Accounts,
    /// The plugin host; `None` when plugins are turned off (`plugins.enabled`) or in tests.
    pub plugins: Option<Arc<truckbed_plugin_host::PluginHost>>,
    /// `plugins.allow_scripts`: approved plugin scripts are listed for the app to load. Set
    /// when saved ([`SettingsAdmin::allow_plugin_scripts`]).
    pub allow_plugin_scripts: std::sync::atomic::AtomicBool,
    /// Scoped credentials for native players' stream URLs (`?st=`).
    pub stream_tokens: crate::stream_tokens::StreamTokens,
    /// Every playback in progress, direct play included.
    pub playbacks: crate::playbacks::Playbacks,
    /// CPU, memory, GPU and bandwidth sampling (Server → Metrics).
    pub metrics: truckbed_metrics::Metrics,
    /// Notifications (Server → Notifications); started by [`crate::router`].
    pub notifications: truckbed_notifications::Notifier,
    /// The server's logo (Server → Appearance).
    pub branding: crate::branding::Branding,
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
    pub registry: Arc<truckbed_settings::SettingsRegistry>,
    /// `truckbed.toml`.
    pub config_file: PathBuf,
    /// The settings the server started with.
    pub running: serde_json::Value,
    /// One writer of the config file at a time.
    pub write_lock: tokio::sync::Mutex<()>,
    /// Builds the sign-in policy from saved settings, so account settings apply as soon as
    /// they're saved (the server binary owns the settings types).
    pub account_policy: Option<AccountPolicyFn>,
    /// Builds the playback settings from saved settings, so they apply as soon as they're
    /// saved.
    pub playback_policy: Option<PlaybackPolicyFn>,
    /// Reads `plugins.allow_scripts` from saved settings, so it applies as soon as it's saved.
    pub allow_plugin_scripts: Option<AllowPluginScriptsFn>,
}

/// See [`SettingsAdmin::account_policy`].
pub type AccountPolicyFn =
    fn(&truckbed_settings::Settings) -> Result<crate::accounts::AccountPolicy, String>;

/// See [`SettingsAdmin::playback_policy`].
pub type PlaybackPolicyFn = fn(&truckbed_settings::Settings) -> crate::playbacks::PlaybackPolicy;

/// See [`SettingsAdmin::allow_plugin_scripts`].
pub type AllowPluginScriptsFn = fn(&truckbed_settings::Settings) -> bool;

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
        match truckbed_db::libraries::list(&self.db).await {
            Ok(libs) => {
                let roots: Vec<(i64, Vec<String>)> =
                    libs.into_iter().map(|l| (l.id, l.paths)).collect();
                watcher.sync(&roots);
            }
            Err(e) => tracing::error!("cannot list libraries for the watcher: {e}"),
        }
    }

    /// Whether approved plugin scripts may be loaded (`plugins.allow_scripts`).
    pub fn plugin_scripts_allowed(&self) -> bool {
        self.allow_plugin_scripts
            .load(std::sync::atomic::Ordering::Relaxed)
    }

    /// Library ids the user may see; `None` means all.
    pub fn library_filter(user: &User) -> Option<Vec<i64>> {
        (!user.all_libraries).then(|| user.library_ids.clone())
    }
}

/// The signed-in user. Accepts, in order:
/// * `Authorization: Bearer <token>` (apps);
/// * the `truckbed_session` cookie (browsers);
/// * `?st=<stream token>` on GET/HEAD requests for one playback's own URLs only (native
///   players, see [`crate::stream_tokens`]);
///
/// Cookie-authenticated state changes must come from the server's own origin (CSRF).
///
/// While the sign-in policy requires a second step the user hasn't set up, only the
/// endpoints needed to set one up (and to sign out) answer; everything else is 403
/// `mfa_setup_required`.
#[derive(Debug, Clone)]
pub struct CurrentUser {
    pub user: User,
    /// The sign-in session the request came with; `None` for a stream token, which isn't
    /// one.
    pub session_id: Option<i64>,
}

/// Paths (below `/api/v1`) a user who must still set up two-step sign-in may use.
fn allowed_before_mfa_setup(path: &str) -> bool {
    let path = path.strip_prefix(truckbed_core::API_PREFIX).unwrap_or(path);
    path.starts_with("/auth/")
        || path.starts_with("/me/totp")
        || path.starts_with("/me/passkeys")
        || path == "/me/preferences"
}

/// Declares an extractor that is [`CurrentUser`] plus a check of what their role holds.
macro_rules! extractor {
    ($(#[$meta:meta])* $name:ident, $check:expr) => {
        $(#[$meta])*
        #[derive(Debug, Clone)]
        pub struct $name(pub CurrentUser);

        impl<S> FromRequestParts<S> for $name
        where
            S: Send + Sync,
            AppState: FromRef<S>,
        {
            type Rejection = ApiError;

            async fn from_request_parts(
                parts: &mut Parts,
                state: &S,
            ) -> Result<Self, Self::Rejection> {
                let current = CurrentUser::from_request_parts(parts, state).await?;
                let check: fn(&User) -> Result<(), ApiError> = $check;
                check(&current.user)?;
                Ok(Self(current))
            }
        }
    };
}

/// Declares an extractor that is [`CurrentUser`] plus one [`Permission`]: 403 `forbidden` for
/// a signed-in user whose role doesn't hold it.
macro_rules! permission_extractors {
    ($($(#[$meta:meta])* $name:ident => $permission:ident),+ $(,)?) => {
        $(extractor!($(#[$meta])* $name, |user| require(user, Permission::$permission));)+

        /// The extractor for each permission. A [`Permission`] without one doesn't compile.
        #[cfg(test)]
        fn extractor_of(permission: Permission) -> &'static str {
            match permission {
                $(Permission::$permission => stringify!($name),)+
                // It stands for every settings area together, and no route asks for that.
                Permission::ManageSettings => "one for each area",
            }
        }
    };
}

permission_extractors! {
    /// The signed-in user, who must hold `manage_users`.
    ManageUsers => ManageUsers,
    /// The signed-in user, who must hold `manage_libraries`.
    ManageLibraries => ManageLibraries,
    /// The signed-in user, who must hold `manage_plugins`.
    ManagePlugins => ManagePlugins,
}

/// Declares an extractor that is [`CurrentUser`] plus one [`SettingsArea`]: 403 `forbidden`
/// for a signed-in user whose role doesn't hold it. A settings section's area is checked by
/// `SectionManager` in `routes/settings.rs`.
macro_rules! area_extractors {
    ($($(#[$meta:meta])* $name:ident => $area:ident),+ $(,)?) => {
        $(extractor!($(#[$meta])* $name, |user| require_area(user, SettingsArea::$area));)+
    };
}

area_extractors! {
    /// The signed-in user, who must hold the `server` area.
    ServerArea => Server,
    /// The signed-in user, who must hold the `email` area.
    EmailArea => Email,
    /// The signed-in user, who must hold the `metrics` area.
    MetricsArea => Metrics,
    /// The signed-in user, who must hold the `logs` area.
    LogsArea => Logs,
    /// The signed-in user, who must hold the `notifications` area.
    NotificationsArea => Notifications,
    /// The signed-in user, who must hold the `appearance` area.
    AppearanceArea => Appearance,
}

extractor!(
    /// The signed-in user, who must hold at least one settings area, whichever it is.
    AnyArea,
    require_any_area
);

/// 403 `forbidden` unless the user's role holds the permission.
pub fn require(user: &User, permission: Permission) -> Result<(), ApiError> {
    if user.can(permission) {
        Ok(())
    } else {
        Err(ApiError::forbidden(format!(
            "your role doesn't allow this: it needs the `{permission}` permission"
        )))
    }
}

/// 403 `forbidden` unless the user's role holds the settings area.
pub fn require_area(user: &User, area: SettingsArea) -> Result<(), ApiError> {
    if user.holds(area) {
        Ok(())
    } else {
        Err(ApiError::forbidden(format!(
            "your role doesn't allow this: it needs the `{area}` settings area"
        )))
    }
}

/// 403 `forbidden` unless the user's role holds a settings area.
pub fn require_any_area(user: &User) -> Result<(), ApiError> {
    if user.permissions.settings.any() {
        Ok(())
    } else {
        Err(ApiError::forbidden(
            "your role doesn't allow this: it needs at least one settings area",
        ))
    }
}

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
        .get(token, |id| state.playbacks.contains(id))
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
    match truckbed_db::users::get(&state.db, grant.user_id).await? {
        Some(user) if !user.disabled && !user.awaiting_email => Ok(CurrentUser {
            user,
            session_id: None,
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
        } else {
            return Err(ApiError::unauthorized());
        };
        if via_cookie && !same_origin(parts) {
            return Err(ApiError::forbidden("cross-origin request rejected"));
        }
        match truckbed_auth::authenticate(&state.db, &token, state.auth.session_ttl).await? {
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
                    session_id: Some(session.id),
                })
            }
            None => Err(ApiError::unauthorized()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_permission_has_its_own_extractor() {
        let names: std::collections::BTreeSet<_> =
            Permission::ALL.iter().map(|p| extractor_of(*p)).collect();
        assert_eq!(names.len(), Permission::ALL.len());
    }
}
