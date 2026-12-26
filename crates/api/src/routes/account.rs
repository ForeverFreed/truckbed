//! Signing up and getting back in: sign-in options, open and invite sign-up,
//! email confirmation, password reset, the second sign-in step, quick connect (approving a
//! TV from a phone), passkey sign-in, and the dashboard's test email.

use std::net::SocketAddr;
use std::time::Duration;

use axum::Extension;
use axum::extract::{ConnectInfo, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use rand::RngExt;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use truckbed_auth::mail::OutgoingEmail;
use truckbed_auth::mfa;
use truckbed_auth::passkeys::prelude::{Passkey, PublicKeyCredential};
use truckbed_core::events::Event;
use truckbed_core::model::{BuiltinRole, LibraryAccess, Permissions};
use truckbed_db::accounts::{self, EmailPurpose};
use truckbed_db::roles::{self, RoleRef};
use truckbed_db::sessions;
use truckbed_db::users::{self, NewUser};
use utoipa::ToSchema;

use super::auth::{client_ip, client_name, device_name, sign_in};
use super::users::{invalid, valid_email, valid_password, valid_username};
use crate::accounts::Pending;
use crate::dto::LoginResponse;
use crate::emails::LinkEmail;
use crate::error::{ApiError, ApiResult};
use crate::extract::{Json, Path};
use crate::state::{AppState, CurrentUser, EmailArea};

/// Quick-connect codes work this long.
const QUICK_CONNECT_TTL: Duration = Duration::from_secs(10 * 60);
/// Passkey prompts must be answered within this time.
pub(crate) const CEREMONY_TTL: Duration = Duration::from_secs(5 * 60);
/// Wrong codes before a second-step challenge is dropped (sign in again).
const MAX_CODE_FAILURES: u32 = 5;

pub(crate) fn too_many(wait: Duration) -> ApiError {
    ApiError::too_many_requests(wait.as_secs().max(1))
}

/// Counts an unauthenticated action that costs something (an account, an email, a code)
/// against the client's address.
async fn throttle_action(
    state: &AppState,
    action: &str,
    ip: Option<std::net::IpAddr>,
) -> ApiResult<()> {
    let ip = ip.map_or_else(|| "unknown".to_owned(), |ip| ip.to_string());
    throttle(state, &format!("{action}@{ip}")).await
}

/// Counts something that costs an email or an account under `key`: 429 past the limit.
pub(crate) async fn throttle(state: &AppState, key: &str) -> ApiResult<()> {
    state
        .accounts
        .action_limiter
        .attempt(key, None)
        .await
        .map_err(too_many)?
        .failed();
    Ok(())
}

// ---------------------------------------------------------------------------------------
// Options

/// What the sign-in page can offer.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AuthOptions {
    /// Anyone can create an account ("Create account" on the sign-in page).
    pub open_signup: bool,
    /// New accounts confirm their email address before they can sign in.
    pub verify_email: bool,
    /// "Forgot password?" works.
    pub password_reset: bool,
    /// Devices can sign in with a code approved on another device.
    pub quick_connect: bool,
    /// The server can email links (confirmation, reset): email is set up and it knows its
    /// public address. When it's off, nobody gets a link to confirm a new email address.
    pub email_links: bool,
}

/// What the sign-in page can offer: sign-up, password reset, quick connect.
#[utoipa::path(get, path = "/auth/options", tag = "auth", security(),
    responses((status = 200, body = AuthOptions)))]
pub async fn options(State(state): State<AppState>) -> Json<AuthOptions> {
    let policy = state.accounts.policy();
    Json(AuthOptions {
        open_signup: policy.open_signup,
        verify_email: policy.verification_required(),
        password_reset: policy.password_reset_available(),
        quick_connect: policy.quick_connect,
        email_links: policy.can_send_links(),
    })
}

// ---------------------------------------------------------------------------------------
// Sign-up

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SignupRequest {
    pub username: String,
    pub password: String,
    pub display_name: Option<String>,
    /// Required when new accounts must confirm their address.
    pub email: Option<String>,
    /// From an invite link. Needed unless sign-up is open to everyone.
    pub invite_token: Option<String>,
    pub device_name: Option<String>,
    pub client: Option<String>,
}

/// The account exists, but its email address must be confirmed before signing in.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SignupPending {
    /// The address to confirm.
    pub email: String,
    /// The confirmation link was sent there. When it couldn't be, signing in sends a new one.
    pub email_sent: bool,
}

/// What an invite link offers, for the sign-up page.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct InviteInfo {
    pub server_name: String,
    /// The address it was sent to, to prefill the form.
    pub email: Option<String>,
    pub expires_at: i64,
}

/// Checks an invite link before showing the sign-up form.
#[utoipa::path(get, path = "/auth/invites/{token}", tag = "auth", security(),
    params(("token" = String, Path, description = "The token from the invite link")),
    responses(
        (status = 200, body = InviteInfo),
        (status = 404, description = "`invite_invalid`: unknown, used up or expired", body = truckbed_core::ApiErrorBody),
    ))]
pub async fn invite_info(
    State(state): State<AppState>,
    Path(token): Path<String>,
) -> ApiResult<Json<InviteInfo>> {
    let invite = accounts::find_invite(&state.db, &truckbed_auth::hash_token(&token))
        .await?
        .filter(accounts::Invite::usable)
        .ok_or_else(invite_invalid)?;
    Ok(Json(InviteInfo {
        server_name: state.server_name.clone(),
        email: invite.email,
        expires_at: invite.expires_at,
    }))
}

fn invite_invalid() -> ApiError {
    truckbed_db::DbError::from(truckbed_db::Refusal::InviteUnusable).into()
}

/// Creates an account: with an invite link, or by anyone when open sign-up is on. Signs in
/// (201), or, when new accounts must confirm their email address, sends the link and
/// answers 202. The account is there also when that email fails: `emailSent` is false then.
#[utoipa::path(post, path = "/auth/signup", tag = "auth", security(), request_body = SignupRequest,
    responses(
        (status = 201, body = LoginResponse),
        (status = 202, description = "The account waits for its email address to be confirmed", body = SignupPending),
        (status = 400, description = "`invalid_username`, `invalid_password`, `invalid_email` (also when one is needed and missing) or `bad_request`", body = truckbed_core::ApiErrorBody),
        (status = 403, description = "`signup_closed`", body = truckbed_core::ApiErrorBody),
        (status = 404, description = "`invite_invalid`", body = truckbed_core::ApiErrorBody),
        (status = 409, description = "`username_taken` or `email_taken`", body = truckbed_core::ApiErrorBody),
        (status = 429, body = truckbed_core::ApiErrorBody),
    ))]
pub async fn signup(
    State(state): State<AppState>,
    headers: HeaderMap,
    peer: Option<Extension<ConnectInfo<SocketAddr>>>,
    Json(req): Json<SignupRequest>,
) -> ApiResult<Response> {
    let ip = client_ip(&state, &headers, peer);
    let policy = state.accounts.policy();
    let invite = match req.invite_token.as_deref().filter(|t| !t.is_empty()) {
        Some(token) => Some(
            accounts::find_invite(&state.db, &truckbed_auth::hash_token(token))
                .await?
                .filter(accounts::Invite::usable)
                .ok_or_else(invite_invalid)?,
        ),
        None if policy.open_signup => None,
        None => {
            return Err(ApiError::new(
                StatusCode::FORBIDDEN,
                "signup_closed",
                "this server doesn't take sign-ups; ask its owner for an invite",
            ));
        }
    };
    throttle_action(&state, "signup", ip).await?;
    valid_username(&req.username)?;
    valid_password(&req.password)?;
    let display_name =
        super::users::display_name(req.display_name)?.unwrap_or_else(|| req.username.clone());
    let email = match req
        .email
        .as_deref()
        .map(str::trim)
        .filter(|e| !e.is_empty())
    {
        Some(e) => Some(valid_email(e)?),
        None => None,
    };
    let verify = policy.verification_required();
    if verify && email.is_none() {
        return Err(invalid(
            "invalid_email",
            "an email address is needed to create an account here",
        ));
    }
    // The invite went to this address, so following it proves the address.
    let email_verified = match (&email, invite.as_ref().and_then(|i| i.email.as_ref())) {
        (Some(email), Some(sent_to)) => email.eq_ignore_ascii_case(sent_to),
        _ => false,
    };
    // An invite says which role and libraries its accounts get. Open sign-up gives the
    // default role, with its libraries or (the setting's default) none.
    let (role, library_access, library_ids) = match &invite {
        Some(invite) => (
            RoleRef::Id(invite.role_id),
            invite.library_access,
            invite.library_ids.clone(),
        ),
        None => {
            let default_role = roles::builtin(&state.db, BuiltinRole::Default).await?;
            let access = if policy.signup_all_libraries || default_role.full_library_access() {
                LibraryAccess::Role
            } else {
                LibraryAccess::Own
            };
            (RoleRef::Id(default_role.id), access, vec![])
        }
    };
    // Unconfirmed addresses wait for the email when the server asks for confirmation.
    let awaiting_email = verify && email.is_some() && !email_verified;
    let hash = truckbed_auth::hash_password(req.password).await?;
    let id = users::create_signup(
        &state.db,
        &NewUser {
            username: req.username,
            display_name,
            password_hash: hash,
            role,
            library_access,
            library_ids,
            email: email.clone(),
            email_verified,
        },
        users::Signup {
            invite_id: invite.as_ref().map(|i| i.id),
            awaiting_email,
        },
    )
    .await?;
    state.bus.publish(Event::UserCreated { user_id: id });
    state.bus.publish(Event::UserSignedUp {
        user_id: id,
        invite_id: invite.as_ref().map(|i| i.id),
    });
    let user = users::get(&state.db, id)
        .await?
        .ok_or_else(|| ApiError::internal("user vanished"))?;
    tracing::info!(
        user_id = id,
        username = %user.username,
        invite = invite.as_ref().map(|i| i.id),
        "account created by sign-up"
    );
    if let Some(email) = &email
        && !email_verified
    {
        if awaiting_email {
            // The account and the invite's use are written: a failed email can't undo them.
            let sent = crate::emails::send_verify_link(&state, id, &user.display_name, email).await;
            if let Err(e) = &sent {
                tracing::warn!(
                    user_id = id,
                    "confirmation email for a new account failed: {}",
                    e.message()
                );
            }
            return Ok((
                StatusCode::ACCEPTED,
                Json(SignupPending {
                    email: email.clone(),
                    email_sent: matches!(sent, Ok(LinkEmail::Sent | LinkEmail::Recent)),
                }),
            )
                .into_response());
        }
        // Confirmation isn't required, but reset links only go to confirmed addresses.
        if policy.can_send_links()
            && let Err(e) =
                crate::emails::send_verify_link(&state, id, &user.display_name, email).await
        {
            tracing::warn!(
                "confirmation email for a new account failed: {}",
                e.message()
            );
        }
    }
    let device = device_name(&headers, req.device_name);
    let client = client_name(req.client);
    sign_in(&state, user, &device, &client, StatusCode::CREATED).await
}

// ---------------------------------------------------------------------------------------
// Email links

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct TokenRequest {
    /// The token from the link.
    pub token: String,
}

/// Confirms an email address with the link sent to it. An account that was waiting for
/// this is signed in (200); otherwise the address is just marked confirmed (204).
#[utoipa::path(post, path = "/auth/verify-email", tag = "auth", security(), request_body = TokenRequest,
    responses(
        (status = 200, body = LoginResponse),
        (status = 204, description = "Confirmed"),
        (status = 400, body = truckbed_core::ApiErrorBody),
        (status = 404, description = "`link_invalid`: unknown, used, expired, or sent to an address the account no longer has", body = truckbed_core::ApiErrorBody),
    ))]
pub async fn verify_email(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<TokenRequest>,
) -> ApiResult<Response> {
    let confirmed = accounts::confirm_address(&state.db, &truckbed_auth::hash_token(&req.token))
        .await?
        .ok_or_else(link_invalid)?;
    let user_id = confirmed.user_id;
    state.bus.publish(Event::UserUpdated { user_id });
    if confirmed.was_waiting {
        let user = users::get(&state.db, user_id)
            .await?
            .ok_or_else(link_invalid)?;
        if !user.disabled {
            let device = device_name(&headers, None);
            return sign_in(&state, user, &device, "web", StatusCode::OK).await;
        }
    }
    Ok(StatusCode::NO_CONTENT.into_response())
}

fn link_invalid() -> ApiError {
    ApiError::new(
        StatusCode::NOT_FOUND,
        "link_invalid",
        "this link doesn't work any more: it was used already or it expired",
    )
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ResetRequest {
    /// Username or email address.
    pub login: String,
}

/// Sends a password reset link to the account's confirmed email address. Always answers
/// 202 at once, before it looks for the account, so neither the answer nor the time it takes
/// can be used to find accounts.
#[utoipa::path(post, path = "/auth/password-reset", tag = "auth", security(), request_body = ResetRequest,
    responses(
        (status = 202, description = "If the account has a confirmed address, a link is on its way"),
        (status = 400, body = truckbed_core::ApiErrorBody),
        (status = 403, description = "`password_reset_unavailable`", body = truckbed_core::ApiErrorBody),
        (status = 429, body = truckbed_core::ApiErrorBody),
    ))]
pub async fn request_reset(
    State(state): State<AppState>,
    headers: HeaderMap,
    peer: Option<Extension<ConnectInfo<SocketAddr>>>,
    Json(req): Json<ResetRequest>,
) -> ApiResult<StatusCode> {
    if !state.accounts.policy().password_reset_available() {
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "password_reset_unavailable",
            "this server can't send reset links; ask its owner to reset your password",
        ));
    }
    let ip = client_ip(&state, &headers, peer);
    throttle_action(&state, "reset", ip).await?;
    tokio::spawn(async move {
        if let Err(e) = send_requested_reset(&state, req.login.trim()).await {
            tracing::warn!("a requested password reset email failed: {}", e.message());
        }
    });
    Ok(StatusCode::ACCEPTED)
}

/// Emails the reset link someone asked for on the sign-in page, if `login` (a username or an
/// email address) is an account that can get one. At most one per account every few minutes,
/// whoever asks. Runs after the answer: only the log says what came of it.
async fn send_requested_reset(state: &AppState, login: &str) -> ApiResult<()> {
    let user = match users::get_for_login(&state.db, login).await? {
        Some((user, _)) => Some(user),
        None if login.contains('@') => users::find_by_email(&state.db, login).await?,
        None => None,
    };
    if let Some(user) = user
        && !user.disabled
        && user.email_verified
        && let Some(email) = &user.email
    {
        let cap = Permissions::ALL;
        let link =
            crate::emails::send_reset_link(state, user.id, &user.display_name, email, cap).await;
        tracing::info!(user_id = user.id, sent = ?link.as_ref().ok(), "password reset requested");
        link?;
    }
    Ok(())
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ResetConfirmRequest {
    pub token: String,
    pub new_password: String,
}

/// Sets a new password with a reset link. Every device is signed out; sign in again. A link
/// ends when it is used, when the account gets a new password or another address by any other
/// way, and after an hour.
#[utoipa::path(post, path = "/auth/password-reset/confirm", tag = "auth", security(), request_body = ResetConfirmRequest,
    responses(
        (status = 204, description = "Password changed"),
        (status = 400, description = "`invalid_password`", body = truckbed_core::ApiErrorBody),
        (status = 404, description = "`link_invalid`: unknown, ended, or sent to an address the account no longer has", body = truckbed_core::ApiErrorBody),
    ))]
pub async fn confirm_reset(
    State(state): State<AppState>,
    Json(req): Json<ResetConfirmRequest>,
) -> ApiResult<StatusCode> {
    valid_password(&req.new_password)?;
    let token = truckbed_auth::hash_token(&req.token);
    // Looked at first, so that only a link that works costs a password hash. What counts is
    // the look `reset_password` takes.
    if !accounts::email_token_valid(&state.db, EmailPurpose::ResetPassword, &token).await? {
        return Err(link_invalid());
    }
    let hash = truckbed_auth::hash_password(req.new_password).await?;
    let user_id = accounts::reset_password(&state.db, &token, &hash)
        .await?
        .ok_or_else(link_invalid)?;
    sessions::delete_for_user(&state.db, user_id, None).await?;
    state.bus.publish(Event::UserUpdated { user_id });
    tracing::info!(user_id, "password reset with an email link");
    Ok(StatusCode::NO_CONTENT)
}

// ---------------------------------------------------------------------------------------
// Second step

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MfaLoginRequest {
    /// From the login answer.
    pub mfa_token: String,
    /// A 6-digit authenticator code, or a recovery code.
    pub code: String,
}

/// Whether an authenticator code or a recovery code is right for the account. A right one is
/// used up.
async fn code_is_right(state: &AppState, user_id: i64, code: &str) -> ApiResult<bool> {
    if mfa::is_recovery_code(code) {
        let hash = mfa::hash_recovery_code(code);
        return Ok(accounts::use_recovery_code(&state.db, user_id, &hash).await?);
    }
    let totp = accounts::totp(&state.db, user_id).await?;
    let Some(totp) = totp.filter(|t| t.enabled_at.is_some()) else {
        return Ok(false);
    };
    match mfa::check_totp(&totp.secret, code, mfa::unix_secs()) {
        Some(step) => Ok(accounts::use_totp_step(&state.db, user_id, step as i64).await?),
        None => Ok(false),
    }
}

/// Finishes a sign-in with an authenticator code or a recovery code. After 5 wrong codes
/// the challenge ends: start again with the password.
#[utoipa::path(post, path = "/auth/login/mfa", tag = "auth", security(), request_body = MfaLoginRequest,
    responses(
        (status = 200, body = LoginResponse),
        (status = 400, body = truckbed_core::ApiErrorBody),
        (status = 401, description = "`invalid_code`, or `mfa_expired` (start again)", body = truckbed_core::ApiErrorBody),
        (status = 429, body = truckbed_core::ApiErrorBody),
    ))]
pub async fn mfa_login(
    State(state): State<AppState>,
    Json(req): Json<MfaLoginRequest>,
) -> ApiResult<Response> {
    // The attempt is counted before the challenge is held: past the limit the challenge
    // stays, and the right code works once the wait is over.
    let user_id = state
        .accounts
        .pending
        .with(&req.mfa_token, |p| match p {
            Pending::Mfa { user_id, .. } => Some(*user_id),
            _ => None,
        })
        .flatten()
        .ok_or_else(mfa_expired)?;
    let attempt = state
        .accounts
        .code_limiter
        .attempt(&format!("mfa:{user_id}"), None)
        .await
        .map_err(too_many)?;
    let Some(mut held) = state.accounts.pending.hold(&req.mfa_token) else {
        // Another request with the same challenge got it in between.
        attempt.withdrawn();
        return Err(mfa_expired());
    };
    let Pending::Mfa {
        device,
        client,
        failures,
        ..
    } = held.step()
    else {
        return Err(mfa_expired());
    };
    let checked = async {
        let user = users::get(&state.db, user_id).await?;
        let Some(user) = user.filter(|u| !u.disabled) else {
            return Ok(None);
        };
        let valid = code_is_right(&state, user.id, &req.code).await?;
        ApiResult::Ok(Some((user, valid)))
    };
    let (user, valid) = match checked.await {
        Ok(Some(checked)) => checked,
        Ok(None) => {
            held.used();
            return Err(mfa_expired());
        }
        Err(e) => {
            // Nobody knows whether the code was right.
            attempt.withdrawn();
            return Err(e);
        }
    };
    if !valid {
        attempt.failed();
        *failures += 1;
        if *failures >= MAX_CODE_FAILURES {
            held.used();
        }
        return Err(ApiError::new(
            StatusCode::UNAUTHORIZED,
            "invalid_code",
            "that code isn't right",
        ));
    }
    attempt.succeeded();
    let signed_in = sign_in(&state, user, device, client, StatusCode::OK).await?;
    held.used();
    Ok(signed_in)
}

fn mfa_expired() -> ApiError {
    ApiError::new(
        StatusCode::UNAUTHORIZED,
        "mfa_expired",
        "the sign-in took too long; enter your password again",
    )
}

// ---------------------------------------------------------------------------------------
// Passkey sign-in

/// The page's origin, which passkeys are bound to. It must be this server (the `Host` the
/// request came to, or the configured public address).
pub(crate) fn passkey_origin(state: &AppState, headers: &HeaderMap) -> ApiResult<String> {
    let origin = headers
        .get(header::ORIGIN)
        .and_then(|o| o.to_str().ok())
        .ok_or_else(|| ApiError::bad_request("passkeys need the request's Origin header"))?;
    let origin_host = origin.split_once("://").map(|(_, rest)| rest);
    let host = headers.get(header::HOST).and_then(|h| h.to_str().ok());
    let public = state.accounts.policy().public_url;
    let same_host = matches!((origin_host, host), (Some(o), Some(h)) if o.eq_ignore_ascii_case(h));
    let public_match = public
        .as_deref()
        .is_some_and(|p| p.trim_end_matches('/').eq_ignore_ascii_case(origin));
    if !same_host && !public_match {
        return Err(ApiError::forbidden("cross-origin request rejected"));
    }
    Ok(origin.to_owned())
}

pub(crate) fn relying_party(
    state: &AppState,
    headers: &HeaderMap,
) -> ApiResult<(truckbed_auth::passkeys::prelude::Webauthn, String)> {
    let origin = passkey_origin(state, headers)?;
    truckbed_auth::passkeys::relying_party(&origin, &state.server_name).map_err(|e| {
        ApiError::new(
            StatusCode::BAD_REQUEST,
            "passkeys_unavailable",
            format!("passkeys don't work on this address: {e}"),
        )
    })
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PasskeyStartRequest {
    /// From the login answer, to use a passkey as the second step. Without it, the browser
    /// offers any passkey saved for this server (no username needed).
    pub mfa_token: Option<String>,
}

/// Options for `navigator.credentials.get()`, and the ceremony to finish.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PasskeyChallenge {
    pub ceremony: String,
    #[schema(value_type = PasskeyRequestOptions)]
    pub options: Value,
}

// The passkey options are sent as `webauthn-rs` serializes them. The types below, and those in
// `security.rs`, only describe that JSON in the contract: nothing builds them, and
// `tests/api/passkey_options.rs` compares them with what the routes send. What the crate could
// send and these routes never do isn't in them.

/// What `navigator.credentials.get()` takes, binary fields as base64url.
#[derive(ToSchema)]
#[schema(rename_all = "camelCase")]
pub struct PasskeyRequestOptions {
    pub public_key: PasskeyRequest,
}

#[derive(ToSchema)]
#[schema(rename_all = "camelCase")]
pub struct PasskeyRequest {
    /// Base64url.
    pub challenge: String,
    /// Milliseconds.
    pub timeout: u32,
    pub rp_id: String,
    /// The account's passkeys, as its second step; empty without `mfaToken`: any passkey saved
    /// for this server.
    pub allow_credentials: Vec<PasskeyAllowed>,
    pub user_verification: PasskeyUserVerification,
    /// Only without `mfaToken`.
    #[schema(nullable = false)]
    pub extensions: Option<PasskeyRequestExtensions>,
}

/// A passkey the browser may use.
#[derive(ToSchema)]
pub struct PasskeyAllowed {
    pub r#type: PasskeyType,
    /// Base64url.
    pub id: String,
    /// How the browser may reach it, when it said so as the passkey was added.
    #[schema(nullable = false)]
    pub transports: Option<Vec<PasskeyTransport>>,
}

#[derive(ToSchema)]
pub enum PasskeyType {
    #[schema(rename = "public-key")]
    PublicKey,
}

#[derive(ToSchema)]
#[schema(rename_all = "lowercase")]
pub enum PasskeyTransport {
    Usb,
    Nfc,
    Ble,
    Internal,
    Hybrid,
    Test,
    /// One the server doesn't know.
    Unknown,
}

#[derive(ToSchema)]
#[schema(rename_all = "lowercase")]
pub enum PasskeyUserVerification {
    Required,
}

#[derive(ToSchema)]
pub struct PasskeyRequestExtensions {
    pub uvm: bool,
}

/// Starts signing in with a passkey.
#[utoipa::path(post, path = "/auth/passkey/start", tag = "auth", security(), request_body = PasskeyStartRequest,
    responses(
        (status = 200, body = PasskeyChallenge),
        (status = 400, description = "`passkeys_unavailable`, `no_passkeys`", body = truckbed_core::ApiErrorBody),
        (status = 401, description = "`mfa_expired`", body = truckbed_core::ApiErrorBody),
        (status = 403, description = "The request's `Origin` isn't this server", body = truckbed_core::ApiErrorBody),
        (status = 429, body = truckbed_core::ApiErrorBody),
        (status = 503, description = "Too many sign-ins are in progress", body = truckbed_core::ApiErrorBody),
    ))]
pub async fn passkey_start(
    State(state): State<AppState>,
    headers: HeaderMap,
    peer: Option<Extension<ConnectInfo<SocketAddr>>>,
    Json(req): Json<PasskeyStartRequest>,
) -> ApiResult<Json<PasskeyChallenge>> {
    let (rp, rp_id) = relying_party(&state, &headers)?;
    let failed = |e: truckbed_auth::passkeys::prelude::WebauthnError| ApiError::internal(e);
    let (options, pending) = match req.mfa_token {
        Some(mfa) => {
            let user_id = state
                .accounts
                .pending
                .with(&mfa, |p| match p {
                    Pending::Mfa { user_id, .. } => Some(*user_id),
                    _ => None,
                })
                .flatten()
                .ok_or_else(mfa_expired)?;
            let keys = stored_passkeys(&state, user_id, &rp_id).await?;
            if keys.is_empty() {
                return Err(ApiError::new(
                    StatusCode::BAD_REQUEST,
                    "no_passkeys",
                    "no passkey of this account works on this address",
                ));
            }
            let creds: Vec<Passkey> = keys.into_iter().map(|(_, key)| key).collect();
            let (options, state_) = rp.start_passkey_authentication(&creds).map_err(failed)?;
            (
                serde_json::to_value(&options).map_err(ApiError::internal)?,
                Pending::PasskeySecondStep {
                    mfa,
                    rp_id,
                    state: Box::new(state_),
                },
            )
        }
        None => {
            throttle_action(&state, "passkey", client_ip(&state, &headers, peer)).await?;
            let (mut options, state_) = rp.start_discoverable_authentication().map_err(failed)?;
            // A button press, not the autofill-style conditional prompt.
            options.mediation = None;
            (
                serde_json::to_value(&options).map_err(ApiError::internal)?,
                Pending::PasskeyDiscoverable {
                    rp_id,
                    state: Box::new(state_),
                    device: device_name(&headers, None),
                    client: "web".into(),
                },
            )
        }
    };
    let ceremony = state
        .accounts
        .pending
        .insert(pending, CEREMONY_TTL)
        .ok_or_else(|| ApiError::unavailable("too many sign-ins in progress", 60))?;
    Ok(Json(PasskeyChallenge { ceremony, options }))
}

/// A user's passkeys registered on this relying party, with their row ids.
pub(crate) async fn stored_passkeys(
    state: &AppState,
    user_id: i64,
    rp_id: &str,
) -> ApiResult<Vec<(i64, Passkey)>> {
    Ok(accounts::passkeys(&state.db, user_id)
        .await?
        .into_iter()
        .filter(|k| k.rp_id == rp_id)
        .filter_map(|k| {
            serde_json::from_str::<Passkey>(&k.credential)
                .ok()
                .map(|p| (k.id, p))
        })
        .collect())
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PasskeyFinishRequest {
    pub ceremony: String,
    /// The `PublicKeyCredential` from the browser, binary fields as base64url.
    #[schema(value_type = HashMap<String, Value>)]
    pub credential: Value,
    pub device_name: Option<String>,
}

fn passkey_failed() -> ApiError {
    ApiError::new(
        StatusCode::UNAUTHORIZED,
        "passkey_failed",
        "that passkey didn't sign you in",
    )
}

/// Finishes signing in with a passkey.
#[utoipa::path(post, path = "/auth/passkey/finish", tag = "auth", security(), request_body = PasskeyFinishRequest,
    responses(
        (status = 200, body = LoginResponse),
        (status = 400, description = "`passkeys_unavailable`, or `bad_request`", body = truckbed_core::ApiErrorBody),
        (status = 401, description = "`passkey_failed`, or `mfa_expired` (start again)", body = truckbed_core::ApiErrorBody),
        (status = 403, description = "The request's `Origin` isn't this server", body = truckbed_core::ApiErrorBody),
    ))]
pub async fn passkey_finish(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<PasskeyFinishRequest>,
) -> ApiResult<Response> {
    let credential: PublicKeyCredential =
        serde_json::from_value(req.credential).map_err(|_| passkey_failed())?;
    let (rp, rp_id) = relying_party(&state, &headers)?;
    match state.accounts.pending.take(&req.ceremony) {
        Some(Pending::PasskeyDiscoverable {
            rp_id: started_on,
            state: ceremony,
            device,
            client,
        }) if started_on == rp_id => {
            let (handle, cred_id) = rp
                .identify_discoverable_authentication(&credential)
                .map_err(|_| passkey_failed())?;
            let stored = accounts::passkey_by_credential(&state.db, cred_id)
                .await?
                .filter(|k| k.rp_id == rp_id)
                .ok_or_else(passkey_failed)?;
            let user = users::find_by_webauthn_id(&state.db, &handle.to_string())
                .await?
                .filter(|u| u.id == stored.user_id && !u.disabled && !u.awaiting_email)
                .ok_or_else(passkey_failed)?;
            let mut key: Passkey =
                serde_json::from_str(&stored.credential).map_err(ApiError::internal)?;
            let result = rp
                .finish_discoverable_authentication_v2(&credential, *ceremony, &key)
                .map_err(|_| passkey_failed())?;
            let updated = key.update_credential(&result) == Some(true);
            let json = updated
                .then(|| serde_json::to_string(&key))
                .transpose()
                .map_err(ApiError::internal)?;
            accounts::passkey_used(&state.db, stored.id, json.as_deref()).await?;
            let device = req
                .device_name
                .map(|d| device_name(&headers, Some(d)))
                .unwrap_or(device);
            sign_in(&state, user, &device, &client, StatusCode::OK).await
        }
        Some(Pending::PasskeySecondStep {
            mfa,
            rp_id: started_on,
            state: ceremony,
        }) if started_on == rp_id => {
            // The ceremony is over either way; the challenge the password earned is not.
            let Some(mut held) = state.accounts.pending.hold(&mfa) else {
                return Err(mfa_expired());
            };
            let Pending::Mfa {
                user_id,
                device,
                client,
                ..
            } = held.step()
            else {
                return Err(mfa_expired());
            };
            let user = users::get(&state.db, *user_id).await?;
            let Some(user) = user.filter(|u| !u.disabled) else {
                held.used();
                return Err(mfa_expired());
            };
            let Ok(result) = rp.finish_passkey_authentication(&credential, &ceremony) else {
                held.used();
                return Err(passkey_failed());
            };
            for (id, mut key) in stored_passkeys(&state, user.id, &rp_id).await? {
                if key.cred_id() == result.cred_id() {
                    let updated = key.update_credential(&result) == Some(true);
                    let json = updated
                        .then(|| serde_json::to_string(&key))
                        .transpose()
                        .map_err(ApiError::internal)?;
                    accounts::passkey_used(&state.db, id, json.as_deref()).await?;
                }
            }
            let signed_in = sign_in(&state, user, device, client, StatusCode::OK).await?;
            held.used();
            Ok(signed_in)
        }
        _ => Err(passkey_failed()),
    }
}

// ---------------------------------------------------------------------------------------
// Quick connect

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct QuickConnectRequest {
    /// Shown to the person approving, and in the device list, e.g. "Living room TV".
    pub device_name: Option<String>,
    pub client: Option<String>,
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct QuickConnectCode {
    /// Show this; someone signed in enters it on their device. 6 letters and digits.
    pub code: String,
    /// Keep this secret; poll with it.
    pub secret: String,
    pub expires_at: i64,
}

const CODE_ALPHABET: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";

fn normalize_code(code: &str) -> String {
    code.chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_uppercase())
        .collect()
}

/// Starts a quick-connect sign-in: the device shows the code and polls until someone
/// approves it on a signed-in device (`POST /me/quick-connect`).
#[utoipa::path(post, path = "/auth/quick-connect", tag = "auth", security(), request_body = QuickConnectRequest,
    responses(
        (status = 200, body = QuickConnectCode),
        (status = 400, body = truckbed_core::ApiErrorBody),
        (status = 403, description = "`quick_connect_disabled`", body = truckbed_core::ApiErrorBody),
        (status = 429, body = truckbed_core::ApiErrorBody),
        (status = 503, description = "Too many sign-ins are in progress", body = truckbed_core::ApiErrorBody),
    ))]
pub async fn quick_connect_start(
    State(state): State<AppState>,
    headers: HeaderMap,
    peer: Option<Extension<ConnectInfo<SocketAddr>>>,
    Json(req): Json<QuickConnectRequest>,
) -> ApiResult<Json<QuickConnectCode>> {
    if !state.accounts.policy().quick_connect {
        return Err(quick_connect_disabled());
    }
    throttle_action(&state, "quick-connect", client_ip(&state, &headers, peer)).await?;
    let code = loop {
        let mut rng = rand::rng();
        let code: String = (0..6)
            .map(|_| CODE_ALPHABET[rng.random_range(0..CODE_ALPHABET.len())] as char)
            .collect();
        let taken = state
            .accounts
            .pending
            .find_mut(
                |p| matches!(p, Pending::QuickConnect { code: c, .. } if *c == code),
                |_| (),
            )
            .is_some();
        if !taken {
            break code;
        }
    };
    let secret = state
        .accounts
        .pending
        .insert(
            Pending::QuickConnect {
                code: code.clone(),
                device: device_name(&headers, req.device_name),
                client: client_name(req.client),
                approved_by: None,
            },
            QUICK_CONNECT_TTL,
        )
        .ok_or_else(|| ApiError::unavailable("too many sign-ins in progress", 60))?;
    Ok(Json(QuickConnectCode {
        code,
        secret,
        expires_at: truckbed_db::now_ms() + QUICK_CONNECT_TTL.as_millis() as i64,
    }))
}

fn quick_connect_disabled() -> ApiError {
    ApiError::new(
        StatusCode::FORBIDDEN,
        "quick_connect_disabled",
        "signing in with a code is turned off on this server",
    )
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct QuickConnectPoll {
    pub secret: String,
}

/// Not approved yet: ask again in a couple of seconds.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct QuickConnectWaiting {
    /// Always `true`.
    pub waiting: bool,
}

/// Checks whether the code was approved: 200 signs the device in, 202 means not yet.
#[utoipa::path(post, path = "/auth/quick-connect/poll", tag = "auth", security(), request_body = QuickConnectPoll,
    responses(
        (status = 200, body = LoginResponse),
        (status = 202, description = "Waiting for approval", body = QuickConnectWaiting),
        (status = 400, body = truckbed_core::ApiErrorBody),
        (status = 404, description = "`quick_connect_expired`: start again", body = truckbed_core::ApiErrorBody),
    ))]
pub async fn quick_connect_poll(
    State(state): State<AppState>,
    Json(req): Json<QuickConnectPoll>,
) -> ApiResult<Response> {
    let expired = || {
        ApiError::new(
            StatusCode::NOT_FOUND,
            "quick_connect_expired",
            "the code expired; get a new one",
        )
    };
    let approved = state
        .accounts
        .pending
        .with(&req.secret, |p| match p {
            Pending::QuickConnect { approved_by, .. } => Some(*approved_by),
            _ => None,
        })
        .flatten()
        .ok_or_else(expired)?;
    let Some(_) = approved else {
        return Ok((
            StatusCode::ACCEPTED,
            Json(QuickConnectWaiting { waiting: true }),
        )
            .into_response());
    };
    let Some(mut held) = state.accounts.pending.hold(&req.secret) else {
        // Another poll got it in between.
        return Err(expired());
    };
    let Pending::QuickConnect {
        device,
        client,
        approved_by: Some(user_id),
        ..
    } = held.step()
    else {
        return Err(expired());
    };
    let user = users::get(&state.db, *user_id).await?;
    let Some(user) = user.filter(|u| !u.disabled) else {
        held.used();
        return Err(expired());
    };
    let signed_in = sign_in(&state, user, device, client, StatusCode::OK).await?;
    tracing::info!(user_id, device = %device, "device signed in with quick connect");
    held.used();
    Ok(signed_in)
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ApproveRequest {
    /// The code the other device shows (case, spaces and dashes don't matter).
    pub code: String,
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ApprovedDevice {
    /// The device that's now being signed in as you.
    pub device_name: String,
}

/// Approves a quick-connect code: the device showing it signs in as you.
#[utoipa::path(post, path = "/me/quick-connect", tag = "users", request_body = ApproveRequest,
    responses(
        (status = 200, body = ApprovedDevice),
        (status = 400, body = truckbed_core::ApiErrorBody),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, description = "`quick_connect_disabled`", body = truckbed_core::ApiErrorBody),
        (status = 404, description = "`code_not_found`", body = truckbed_core::ApiErrorBody),
        (status = 429, body = truckbed_core::ApiErrorBody),
    ))]
pub async fn quick_connect_approve(
    State(state): State<AppState>,
    current: CurrentUser,
    Json(req): Json<ApproveRequest>,
) -> ApiResult<Json<ApprovedDevice>> {
    if !state.accounts.policy().quick_connect {
        return Err(quick_connect_disabled());
    }
    let key = format!("qc:{}", current.user.id);
    let attempt = state
        .accounts
        .code_limiter
        .attempt(&key, None)
        .await
        .map_err(too_many)?;
    let code = normalize_code(&req.code);
    let user_id = current.user.id;
    let device = state.accounts.pending.find_mut(
        |p| matches!(p, Pending::QuickConnect { code: c, approved_by: None, .. } if *c == code),
        |p| match p {
            Pending::QuickConnect {
                approved_by,
                device,
                ..
            } => {
                *approved_by = Some(user_id);
                device.clone()
            }
            _ => unreachable!("matched a quick-connect entry"),
        },
    );
    match device {
        Some(device_name) => {
            attempt.succeeded();
            tracing::info!(user_id, device = %device_name, "quick connect approved");
            Ok(Json(ApprovedDevice { device_name }))
        }
        None => {
            attempt.failed();
            Err(ApiError::new(
                StatusCode::NOT_FOUND,
                "code_not_found",
                "no device is waiting with that code; check it, or get a new one on the device",
            ))
        }
    }
}

// ---------------------------------------------------------------------------------------
// Test email

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct TestEmailRequest {
    /// Where to send it; your own address when left out.
    pub to: Option<String>,
}

/// Sends a test email with the saved email settings. Needs the `email` settings area.
#[utoipa::path(post, path = "/system/email/test", tag = "settings", request_body = TestEmailRequest,
    responses(
        (status = 204, description = "Sent"),
        (status = 400, description = "No address to send to, or `invalid_email`", body = truckbed_core::ApiErrorBody),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, body = truckbed_core::ApiErrorBody),
        (status = 409, description = "`email_not_configured`", body = truckbed_core::ApiErrorBody),
        (status = 502, description = "`email_failed`: the mail server refused or couldn't be reached", body = truckbed_core::ApiErrorBody),
    ))]
pub async fn test_email(
    State(state): State<AppState>,
    EmailArea(admin): EmailArea,
    Json(req): Json<TestEmailRequest>,
) -> ApiResult<StatusCode> {
    let to = match req.to.as_deref().map(str::trim).filter(|t| !t.is_empty()) {
        Some(to) => valid_email(to)?,
        None => admin.user.email.clone().ok_or_else(|| {
            ApiError::bad_request("add your email address to your profile, or enter one")
        })?,
    };
    let (subject, body) = crate::emails::test_email(&state.server_name);
    crate::emails::send(&state, OutgoingEmail { to, subject, body }).await?;
    Ok(StatusCode::NO_CONTENT)
}
