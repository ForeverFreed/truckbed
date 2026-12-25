//! First-run setup, login, logout and the current user.

use std::net::SocketAddr;

use axum::Extension;
use axum::extract::{ConnectInfo, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde::Serialize;
use truckbed_auth::LimitKey;
use truckbed_core::events::Event;
use truckbed_core::model::{BuiltinRole, LibraryAccess};
use truckbed_db::sessions;
use truckbed_db::users::{self, NewUser, User, UserUpdate};
use utoipa::ToSchema;

use super::users::{valid_password, valid_username};
use crate::accounts::Pending;
use crate::dto::{
    ChangePasswordRequest, LoginRequest, LoginResponse, SetupRequest, SetupStatus, UserDto,
};
use crate::error::{ApiError, ApiResult};
use crate::extract::Json;
use crate::state::{AppState, CurrentUser, SESSION_COOKIE};

/// How long a password sign-in waits for its second step.
const MFA_TTL: std::time::Duration = std::time::Duration::from_secs(5 * 60);

/// A second sign-in step the account can use.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub enum MfaMethod {
    /// A 6-digit code from an authenticator app.
    Totp,
    /// One of the account's single-use recovery codes.
    RecoveryCode,
    /// A passkey on this device or a phone.
    Passkey,
}

/// The password was right; finish signing in with one of `methods`.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MfaChallenge {
    /// Send it with the code or passkey. Works for 5 minutes.
    pub mfa_token: String,
    pub methods: Vec<MfaMethod>,
}

pub(crate) fn session_cookie(state: &AppState, token: &str) -> HeaderValue {
    cookie_header(
        token,
        state.auth.session_ttl.as_secs(),
        state.auth.secure_cookies,
    )
}

/// Tells the browser to forget the session cookie.
fn clear_cookie(state: &AppState) -> HeaderValue {
    cookie_header("", 0, state.auth.secure_cookies)
}

/// The session cookie's `Set-Cookie` value: every attribute but the value and its lifetime
/// is the same whether it is set or cleared.
fn cookie_header(value: &str, max_age_secs: u64, secure: bool) -> HeaderValue {
    let secure = if secure { "; Secure" } else { "" };
    let header = format!(
        "{SESSION_COOKIE}={value}; Path=/; HttpOnly; SameSite=Lax; Max-Age={max_age_secs}{secure}"
    );
    HeaderValue::from_str(&header).expect("cookie is ASCII")
}

fn with_cookie(body: LoginResponse, cookie: HeaderValue, status: StatusCode) -> Response {
    let mut response = (status, Json(body)).into_response();
    response.headers_mut().insert(header::SET_COOKIE, cookie);
    response
}

/// The client's address, through trusted reverse proxies (`server.trusted_proxies`).
pub(crate) fn client_ip(
    state: &AppState,
    headers: &HeaderMap,
    peer: Option<Extension<ConnectInfo<SocketAddr>>>,
) -> Option<std::net::IpAddr> {
    static HINT: std::sync::Once = std::sync::Once::new();
    let trusted = state.accounts.policy().trusted_proxies;
    let peer = peer.map(|Extension(ConnectInfo(addr))| addr);
    if let Some(peer) = peer
        && headers.contains_key("x-forwarded-for")
        && !trusted.iter().any(|net| net.contains(peer.ip()))
    {
        HINT.call_once(|| {
            tracing::warn!(
                from = %peer.ip(),
                "ignoring X-Forwarded-For from an address that isn't in server.trusted_proxies; \
                 if it's your reverse proxy, add it there (docs/settings.md, Trusted proxies)"
            );
        });
    }
    crate::accounts::client_ip(headers, peer, &trusted)
}

/// A name a client gives for itself or its device: trimmed and cut to 80 characters, `None`
/// when blank. It is kept in memory or in the database, also for callers without an account.
fn given_name(given: Option<String>) -> Option<String> {
    given
        .map(|d| d.trim().chars().take(80).collect::<String>())
        .filter(|d| !d.is_empty())
}

/// The client's name for the device list, e.g. `truckbed-tv`.
pub(crate) fn client_name(given: Option<String>) -> String {
    given_name(given).unwrap_or_else(|| "unknown".into())
}

/// The device name for the device list: what the client said, else its user agent.
pub(crate) fn device_name(headers: &HeaderMap, given: Option<String>) -> String {
    given_name(given).unwrap_or_else(|| {
        headers
            .get(header::USER_AGENT)
            .and_then(|v| v.to_str().ok())
            .map(|ua| ua.chars().take(80).collect())
            .unwrap_or_else(|| "Unknown device".into())
    })
}

/// The user as the signed-in client sees themselves: with what the sign-in policy still
/// asks of them.
pub(crate) async fn me_dto(state: &AppState, user: User) -> ApiResult<UserDto> {
    let setup = state.accounts.policy().mfa_setup_required(&user);
    let own = super::users::stored_preferences(state, user.id)
        .await?
        .languages();
    let role = truckbed_db::roles::languages(&state.db, user.role_id)
        .await?
        .unwrap_or_default();
    Ok(UserDto {
        mfa_setup_required: setup,
        language_defaults: Some(own.or(&role)),
        role_language_defaults: Some(role),
        ..user.into()
    })
}

/// Starts a session for a user who proved who they are: the token in the body and the
/// cookie for browsers.
pub(crate) async fn sign_in(
    state: &AppState,
    user: User,
    device: &str,
    client: &str,
    status: StatusCode,
) -> ApiResult<Response> {
    let (token, _) =
        truckbed_auth::create_session(&state.db, user.id, device, client, state.auth.session_ttl)
            .await?;
    let cookie = session_cookie(state, &token);
    Ok(with_cookie(
        LoginResponse {
            token,
            user: me_dto(state, user).await?,
        },
        cookie,
        status,
    ))
}

/// Whether the server still needs its first admin account.
#[utoipa::path(get, path = "/setup", tag = "auth", security(),
    responses((status = 200, body = SetupStatus)))]
pub async fn setup_status(State(state): State<AppState>) -> ApiResult<Json<SetupStatus>> {
    let required = users::count(&state.db).await? == 0;
    Ok(Json(SetupStatus {
        setup_required: required,
    }))
}

/// Creates the first admin account. Needs the one-time setup token the server printed to
/// its log (and wrote to `<config>/setup-token`) on first start.
#[utoipa::path(post, path = "/setup", tag = "auth", security(), request_body = SetupRequest,
    responses(
        (status = 201, body = LoginResponse),
        (status = 400, description = "`invalid_username`, `invalid_password` or `bad_request`", body = truckbed_core::ApiErrorBody),
        (status = 403, description = "Wrong setup token", body = truckbed_core::ApiErrorBody),
        (status = 409, description = "Already set up", body = truckbed_core::ApiErrorBody),
    ))]
pub async fn setup(
    State(state): State<AppState>,
    Json(req): Json<SetupRequest>,
) -> ApiResult<Response> {
    let expected = state.setup_token.lock().expect("setup lock").clone();
    let Some(expected) = expected else {
        return Err(ApiError::conflict("server is already set up"));
    };
    if !truckbed_core::constant_time_eq(req.setup_token.trim(), &expected) {
        return Err(ApiError::forbidden("wrong setup token"));
    }
    valid_username(&req.username)?;
    valid_password(&req.password)?;

    let hash = truckbed_auth::hash_password(req.password).await?;
    // The check for existing accounts and the insert are one transaction, so two setups at
    // once create one admin.
    let id = users::create_first(
        &state.db,
        &NewUser {
            display_name: crate::routes::users::display_name(req.display_name)?
                .unwrap_or_else(|| req.username.clone()),
            username: req.username,
            password_hash: hash,
            role: BuiltinRole::Admin.into(),
            library_access: LibraryAccess::Role,
            library_ids: vec![],
            email: None,
            email_verified: false,
        },
    )
    .await?
    .ok_or_else(|| ApiError::conflict("server is already set up"))?;
    *state.setup_token.lock().expect("setup lock") = None;
    if let Some(path) = &state.setup_token_file {
        let _ = tokio::fs::remove_file(path).await;
    }
    state.bus.publish(Event::UserCreated { user_id: id });
    tracing::info!(user_id = id, "setup complete: first admin created");

    let user = users::get(&state.db, id)
        .await?
        .ok_or_else(|| ApiError::internal("user vanished"))?;
    sign_in(&state, user, "Setup", "web", StatusCode::CREATED).await
}

/// Signs in. Returns a bearer token and also sets the session cookie for browsers.
///
/// The username may also be the account's confirmed email address. When the account has
/// two-step sign-in, the answer is 202 with a challenge instead: finish with
/// `POST /auth/login/mfa` (a code) or `POST /auth/passkey/start` (a passkey).
///
/// After too many failures for one account (under any of its names), every attempt gets
/// 401 until the minute is over, the right password included.
#[utoipa::path(post, path = "/auth/login", tag = "auth", security(), request_body = LoginRequest,
    responses(
        (status = 200, body = LoginResponse),
        (status = 202, description = "A second step is needed", body = MfaChallenge),
        (status = 400, body = truckbed_core::ApiErrorBody),
        (status = 401, description = "Wrong username or password", body = truckbed_core::ApiErrorBody),
        (status = 403, description = "`email_not_verified`: the account's email address isn't confirmed yet (a link was sent to it)", body = truckbed_core::ApiErrorBody),
        (status = 429, description = "Too many failed attempts with this name or from this address", body = truckbed_core::ApiErrorBody),
        (status = 502, description = "`email_failed`: the account's email address isn't confirmed yet, and the link couldn't be sent", body = truckbed_core::ApiErrorBody),
        (status = 503, description = "Too many sign-ins are in progress", body = truckbed_core::ApiErrorBody),
    ))]
pub async fn login(
    State(state): State<AppState>,
    headers: HeaderMap,
    peer: Option<Extension<ConnectInfo<SocketAddr>>>,
    Json(req): Json<LoginRequest>,
) -> ApiResult<Response> {
    let ip = client_ip(&state, &headers, peer);
    let login = req.username.trim();
    // Counted before anything about it is looked up, so attempts sent together can't all
    // pass.
    let mut attempt = state
        .limiter
        .attempt(login, ip)
        .await
        .map_err(|wait| ApiError::too_many_requests(wait.as_secs().max(1)))?;
    let mut found = users::get_for_login(&state.db, login).await?;
    if found.is_none()
        && login.contains('@')
        && let Some(user) = users::find_by_email(&state.db, login).await?
        && user.email_verified
        && let Some(hash) = users::password_hash(&state.db, user.id).await?
    {
        found = Some((user, hash));
    }
    // One throttle per account as well: its username and its email address are two names
    // for the same password. While it's locked every attempt is answered like a wrong
    // password (a 429 would tell which names belong to the same account), and the password
    // isn't looked at.
    let locked = match &found {
        Some((user, _)) => attempt
            .count_also(LimitKey::Account(user.id))
            .await
            .is_err(),
        None => false,
    };
    // Verify against a dummy hash for unknown users and locked accounts, so timing doesn't
    // reveal which usernames exist or which are locked.
    let hash = match &found {
        Some((_, hash)) if !locked => hash.clone(),
        _ => truckbed_auth::dummy_hash().await,
    };
    let valid = truckbed_auth::verify_password(req.password, hash).await && !locked;
    let user = match found {
        Some((user, _)) if valid && !user.disabled => user,
        found => {
            // For the people who manage users (notifications, plugins): the answer is the
            // same 401 either way.
            if attempt.failed() {
                state.bus.publish(Event::SignInLockedOut {
                    name: login.chars().filter(|c| !c.is_control()).take(64).collect(),
                    address: ip.map(|ip| ip.to_string()),
                    user_id: found.map(|(user, _)| user.id),
                });
            }
            return Err(ApiError::new(
                StatusCode::UNAUTHORIZED,
                "invalid_credentials",
                "wrong username or password",
            ));
        }
    };
    attempt.succeeded();

    if user.awaiting_email {
        if let Some(email) = &user.email {
            crate::emails::send_verify_link(&state, user.id, &user.display_name, email)
                .await
                .map_err(|_| {
                    ApiError::new(
                        StatusCode::BAD_GATEWAY,
                        "email_failed",
                        "confirm your email address first; the link couldn't be sent, so try \
                         again later",
                    )
                })?;
        }
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "email_not_verified",
            "confirm your email address first: open the link we sent you",
        ));
    }

    let device = device_name(&headers, req.device_name);
    let client = client_name(req.client);
    if user.has_mfa() {
        let mut methods = Vec::new();
        if user.totp_enabled {
            methods.push(MfaMethod::Totp);
            methods.push(MfaMethod::RecoveryCode);
        }
        if user.passkeys > 0 {
            methods.push(MfaMethod::Passkey);
        }
        let token = state
            .accounts
            .pending
            .insert(
                Pending::Mfa {
                    user_id: user.id,
                    device,
                    client,
                    failures: 0,
                },
                MFA_TTL,
            )
            .ok_or_else(|| ApiError::unavailable("too many sign-ins in progress", 60))?;
        return Ok((
            StatusCode::ACCEPTED,
            Json(MfaChallenge {
                mfa_token: token,
                methods,
            }),
        )
            .into_response());
    }
    sign_in(&state, user, &device, &client, StatusCode::OK).await
}

/// Ends the current session.
#[utoipa::path(post, path = "/auth/logout", tag = "auth",
    responses(
        (status = 204, description = "Signed out"),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, body = truckbed_core::ApiErrorBody),
    ))]
pub async fn logout(State(state): State<AppState>, current: CurrentUser) -> ApiResult<Response> {
    if let Some(session) = current.session_id {
        sessions::delete(&state.db, session).await?;
    }
    let mut response = StatusCode::NO_CONTENT.into_response();
    response
        .headers_mut()
        .insert(header::SET_COOKIE, clear_cookie(&state));
    Ok(response)
}

/// The signed-in user.
#[utoipa::path(get, path = "/auth/me", tag = "auth",
    responses(
        (status = 200, body = UserDto),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, body = truckbed_core::ApiErrorBody),
    ))]
pub async fn me(State(state): State<AppState>, current: CurrentUser) -> ApiResult<Json<UserDto>> {
    Ok(Json(me_dto(&state, current.user).await?))
}

/// Changes your own password. Other sessions are signed out.
#[utoipa::path(put, path = "/auth/password", tag = "auth", request_body = ChangePasswordRequest,
    responses(
        (status = 204, description = "Password changed"),
        (status = 400, description = "`invalid_password`: the new one", body = truckbed_core::ApiErrorBody),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, body = truckbed_core::ApiErrorBody),
        (status = 429, description = "Too many wrong current passwords", body = truckbed_core::ApiErrorBody),
    ))]
pub async fn change_password(
    State(state): State<AppState>,
    current: CurrentUser,
    Json(req): Json<ChangePasswordRequest>,
) -> ApiResult<StatusCode> {
    if !super::security::check_own_password(&state, current.user.id, req.current_password).await? {
        return Err(ApiError::forbidden("current password is wrong"));
    }
    valid_password(&req.new_password)?;
    let hash = truckbed_auth::hash_password(req.new_password).await?;
    users::update(
        &state.db,
        current.user.id,
        &UserUpdate {
            password_hash: Some(hash),
            ..Default::default()
        },
    )
    .await?;
    sessions::delete_for_user(&state.db, current.user.id, current.session_id).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn set_and_cleared_cookies_share_their_attributes() {
        assert_eq!(
            cookie_header("abc", 60, true),
            "truckbed_session=abc; Path=/; HttpOnly; SameSite=Lax; Max-Age=60; Secure"
        );
        assert_eq!(
            cookie_header("", 0, true),
            "truckbed_session=; Path=/; HttpOnly; SameSite=Lax; Max-Age=0; Secure"
        );
        assert_eq!(
            cookie_header("", 0, false),
            "truckbed_session=; Path=/; HttpOnly; SameSite=Lax; Max-Age=0"
        );
    }
}
