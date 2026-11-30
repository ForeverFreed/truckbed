//! First-run setup, login, logout and the current user.

use std::net::SocketAddr;

use axum::Extension;
use axum::Json;
use axum::extract::{ConnectInfo, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use nitrate_auth::{check_password_policy, check_username};
use nitrate_core::events::Event;
use nitrate_core::model::Role;
use nitrate_db::sessions;
use nitrate_db::users::{self, NewUser, UserUpdate};

use crate::dto::{
    ChangePasswordRequest, LoginRequest, LoginResponse, SetupRequest, SetupStatus, UserDto,
};
use crate::error::{ApiError, ApiResult};
use crate::state::{AppState, CurrentUser, SESSION_COOKIE};

fn session_cookie(state: &AppState, token: &str) -> HeaderValue {
    let secure = if state.auth.secure_cookies {
        "; Secure"
    } else {
        ""
    };
    let value = format!(
        "{SESSION_COOKIE}={token}; Path=/; HttpOnly; SameSite=Lax; Max-Age={}{secure}",
        state.auth.session_ttl.as_secs()
    );
    HeaderValue::from_str(&value).expect("cookie is ASCII")
}

fn clear_cookie() -> HeaderValue {
    HeaderValue::from_static("nitrate_session=; Path=/; HttpOnly; SameSite=Lax; Max-Age=0")
}

fn with_cookie(body: LoginResponse, cookie: HeaderValue, status: StatusCode) -> Response {
    let mut response = (status, Json(body)).into_response();
    response.headers_mut().insert(header::SET_COOKIE, cookie);
    response
}

fn client_ip(headers: &HeaderMap, peer: Option<SocketAddr>) -> Option<std::net::IpAddr> {
    // Behind a reverse proxy every request comes from the proxy; X-Forwarded-For lets
    // throttling still tell clients apart. (Trusted-proxy configuration is Phase 4.)
    headers
        .get("x-forwarded-for")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.split(',').next())
        .and_then(|ip| ip.trim().parse().ok())
        .or(peer.map(|p| p.ip()))
}

/// Whether the server still needs its first admin account.
#[utoipa::path(get, path = "/setup", tag = "auth",
    responses((status = 200, body = SetupStatus)))]
pub async fn setup_status(State(state): State<AppState>) -> ApiResult<Json<SetupStatus>> {
    let required = users::count(&state.db).await? == 0;
    Ok(Json(SetupStatus {
        setup_required: required,
    }))
}

/// Creates the first admin account. Needs the one-time setup token the server printed to
/// its log (and wrote to `<config>/setup-token`) on first start.
#[utoipa::path(post, path = "/setup", tag = "auth", request_body = SetupRequest,
    responses(
        (status = 201, body = LoginResponse),
        (status = 403, description = "Wrong setup token", body = nitrate_core::ApiErrorBody),
        (status = 409, description = "Already set up", body = nitrate_core::ApiErrorBody),
    ))]
pub async fn setup(
    State(state): State<AppState>,
    Json(req): Json<SetupRequest>,
) -> ApiResult<Response> {
    let expected = state.setup_token.lock().expect("setup lock").clone();
    let Some(expected) = expected else {
        return Err(ApiError::conflict("server is already set up"));
    };
    if !nitrate_auth::constant_time_eq(req.setup_token.trim(), &expected) {
        return Err(ApiError::forbidden("wrong setup token"));
    }
    if users::count(&state.db).await? > 0 {
        return Err(ApiError::conflict("server is already set up"));
    }
    check_username(&req.username).map_err(ApiError::bad_request)?;
    check_password_policy(&req.password).map_err(ApiError::bad_request)?;

    let hash = nitrate_auth::hash_password(req.password).await?;
    let id = users::create(
        &state.db,
        &NewUser {
            display_name: req
                .display_name
                .filter(|d| !d.trim().is_empty())
                .unwrap_or_else(|| req.username.clone()),
            username: req.username,
            password_hash: hash,
            role: Role::Admin,
            all_libraries: true,
            library_ids: vec![],
        },
    )
    .await?;
    *state.setup_token.lock().expect("setup lock") = None;
    if let Some(path) = &state.setup_token_file {
        let _ = std::fs::remove_file(path);
    }
    state.bus.publish(Event::UserCreated { user_id: id });
    tracing::info!(user_id = id, "setup complete: first admin created");

    let (token, _) =
        nitrate_auth::create_session(&state.db, id, "Setup", "web", state.auth.session_ttl).await?;
    let user = users::get(&state.db, id)
        .await?
        .ok_or_else(|| ApiError::internal("user vanished"))?;
    let cookie = session_cookie(&state, &token);
    Ok(with_cookie(
        LoginResponse {
            token,
            user: user.into(),
        },
        cookie,
        StatusCode::CREATED,
    ))
}

/// Signs in. Returns a bearer token and also sets the session cookie for browsers.
#[utoipa::path(post, path = "/auth/login", tag = "auth", request_body = LoginRequest,
    responses(
        (status = 200, body = LoginResponse),
        (status = 401, description = "Wrong username or password", body = nitrate_core::ApiErrorBody),
        (status = 429, description = "Too many failed attempts", body = nitrate_core::ApiErrorBody),
    ))]
pub async fn login(
    State(state): State<AppState>,
    headers: HeaderMap,
    peer: Option<Extension<ConnectInfo<SocketAddr>>>,
    Json(req): Json<LoginRequest>,
) -> ApiResult<Response> {
    let ip = client_ip(&headers, peer.map(|Extension(ConnectInfo(addr))| addr));
    if let Err(wait) = state.limiter.check(&req.username, ip) {
        return Err(ApiError::too_many_requests(wait.as_secs().max(1)));
    }
    let found = users::get_for_login(&state.db, &req.username).await?;
    // Verify against a dummy hash for unknown users so timing doesn't reveal which
    // usernames exist.
    let hash = match &found {
        Some((_, hash)) => hash.clone(),
        None => nitrate_auth::dummy_hash().await,
    };
    let valid = nitrate_auth::verify_password(req.password, hash).await;
    let user = match found {
        Some((user, _)) if valid && !user.disabled => user,
        _ => {
            state.limiter.record_failure(&req.username, ip);
            return Err(ApiError::new(
                StatusCode::UNAUTHORIZED,
                "invalid_credentials",
                "wrong username or password",
            ));
        }
    };
    state.limiter.record_success(&req.username);

    let device = req
        .device_name
        .filter(|d| !d.trim().is_empty())
        .unwrap_or_else(|| {
            headers
                .get(header::USER_AGENT)
                .and_then(|v| v.to_str().ok())
                .map(|ua| ua.chars().take(80).collect())
                .unwrap_or_else(|| "Unknown device".into())
        });
    let client = req.client.unwrap_or_else(|| "unknown".into());
    let (token, _) =
        nitrate_auth::create_session(&state.db, user.id, &device, &client, state.auth.session_ttl)
            .await?;
    let cookie = session_cookie(&state, &token);
    Ok(with_cookie(
        LoginResponse {
            token,
            user: user.into(),
        },
        cookie,
        StatusCode::OK,
    ))
}

/// Ends the current session.
#[utoipa::path(post, path = "/auth/logout", tag = "auth",
    responses((status = 204, description = "Signed out")))]
pub async fn logout(State(state): State<AppState>, current: CurrentUser) -> ApiResult<Response> {
    sessions::delete(&state.db, current.session_id).await?;
    let mut response = StatusCode::NO_CONTENT.into_response();
    response
        .headers_mut()
        .insert(header::SET_COOKIE, clear_cookie());
    Ok(response)
}

/// The signed-in user.
#[utoipa::path(get, path = "/auth/me", tag = "auth",
    responses((status = 200, body = UserDto), (status = 401, body = nitrate_core::ApiErrorBody)))]
pub async fn me(current: CurrentUser) -> Json<UserDto> {
    Json(current.user.into())
}

/// Changes your own password. Other sessions are signed out.
#[utoipa::path(put, path = "/auth/password", tag = "auth", request_body = ChangePasswordRequest,
    responses((status = 204, description = "Password changed"), (status = 403, body = nitrate_core::ApiErrorBody)))]
pub async fn change_password(
    State(state): State<AppState>,
    current: CurrentUser,
    Json(req): Json<ChangePasswordRequest>,
) -> ApiResult<StatusCode> {
    let hash = users::password_hash(&state.db, current.user.id)
        .await?
        .ok_or_else(ApiError::unauthorized)?;
    if !nitrate_auth::verify_password(req.current_password, hash).await {
        return Err(ApiError::forbidden("current password is wrong"));
    }
    check_password_policy(&req.new_password).map_err(ApiError::bad_request)?;
    let hash = nitrate_auth::hash_password(req.new_password).await?;
    users::update(
        &state.db,
        current.user.id,
        &UserUpdate {
            password_hash: Some(hash),
            ..Default::default()
        },
    )
    .await?;
    sessions::delete_for_user(&state.db, current.user.id, Some(current.session_id)).await?;
    Ok(StatusCode::NO_CONTENT)
}
