//! Your own sign-in security: authenticator app with recovery codes, passkeys;
//! and the reset for someone who lost theirs.

use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use truckbed_auth::mfa;
use truckbed_auth::passkeys::prelude::{Passkey, RegisterPublicKeyCredential, Uuid};
use truckbed_core::events::Event;
use truckbed_db::accounts;
use truckbed_db::users;
use utoipa::ToSchema;

use super::account::{
    CEREMONY_TTL, PasskeyType, PasskeyUserVerification, relying_party, stored_passkeys, too_many,
};
use crate::accounts::Pending;
use crate::error::{ApiError, ApiResult};
use crate::extract::{Json, Path};
use crate::state::{AppState, CurrentUser, ManageUsers};

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PasswordConfirm {
    /// Your current password: changes to how you sign in need it.
    pub password: String,
}

/// 403 `wrong_password` unless `password` is the signed-in user's own
/// ([`check_own_password`]).
pub(crate) async fn confirm_password(
    state: &AppState,
    user_id: i64,
    password: String,
) -> ApiResult<()> {
    if !check_own_password(state, user_id, password).await? {
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "wrong_password",
            "that password isn't right",
        ));
    }
    Ok(())
}

/// Whether `password` is the signed-in user's own password. Wrong guesses are counted per
/// user, shared by every route that asks for it again, and too many answer 429.
pub(crate) async fn check_own_password(
    state: &AppState,
    user_id: i64,
    password: String,
) -> ApiResult<bool> {
    let key = format!("confirm:{user_id}");
    let attempt = state
        .accounts
        .code_limiter
        .attempt(&key, None)
        .await
        .map_err(too_many)?;
    let hash = users::password_hash(&state.db, user_id)
        .await?
        .ok_or_else(ApiError::unauthorized)?;
    let valid = truckbed_auth::verify_password(password, hash).await;
    if valid {
        attempt.withdrawn();
    } else {
        attempt.failed();
    }
    Ok(valid)
}

// ---------------------------------------------------------------------------------------
// Authenticator app

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct TotpStatus {
    pub enabled: bool,
    /// Unused recovery codes left.
    pub recovery_codes_left: i64,
}

/// Whether an authenticator app is set up, and how many recovery codes are left.
#[utoipa::path(get, path = "/me/totp", tag = "users",
    responses(
        (status = 200, body = TotpStatus),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, body = truckbed_core::ApiErrorBody),
    ))]
pub async fn totp_status(
    State(state): State<AppState>,
    current: CurrentUser,
) -> ApiResult<Json<TotpStatus>> {
    Ok(Json(TotpStatus {
        enabled: current.user.totp_enabled,
        recovery_codes_left: accounts::recovery_codes_left(&state.db, current.user.id).await?,
    }))
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct TotpSetup {
    /// The secret for typing in by hand (base32).
    pub secret: String,
    /// `otpauth://` link, also what the QR code holds.
    pub uri: String,
    /// The link as a QR code (SVG, dark on white).
    pub qr_svg: String,
}

/// Starts setting up an authenticator app: scan the QR code, then confirm with a code from
/// the app (`POST /me/totp/confirm`). Starting again replaces an unconfirmed setup.
#[utoipa::path(post, path = "/me/totp", tag = "users", request_body = PasswordConfirm,
    responses(
        (status = 200, body = TotpSetup),
        (status = 400, body = truckbed_core::ApiErrorBody),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, description = "`wrong_password`", body = truckbed_core::ApiErrorBody),
        (status = 409, description = "Already set up", body = truckbed_core::ApiErrorBody),
        (status = 429, description = "Too many wrong passwords", body = truckbed_core::ApiErrorBody),
    ))]
pub async fn totp_begin(
    State(state): State<AppState>,
    current: CurrentUser,
    Json(req): Json<PasswordConfirm>,
) -> ApiResult<Json<TotpSetup>> {
    confirm_password(&state, current.user.id, req.password).await?;
    let secret = mfa::new_totp_secret();
    if !accounts::begin_totp(&state.db, current.user.id, &secret).await? {
        return Err(ApiError::conflict(
            "an authenticator app is already set up; turn it off first",
        ));
    }
    let uri = mfa::totp_uri(&secret, &state.server_name, &current.user.username);
    Ok(Json(TotpSetup {
        secret: mfa::base32(&secret),
        qr_svg: mfa::qr_svg(&uri).unwrap_or_default(),
        uri,
    }))
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CodeRequest {
    /// A 6-digit code from the authenticator app.
    pub code: String,
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct RecoveryCodes {
    /// Each works once, instead of a code from the app. Shown only now.
    pub codes: Vec<String>,
}

fn fresh_codes() -> (Vec<String>, Vec<Vec<u8>>) {
    let codes = mfa::new_recovery_codes();
    let hashes = codes.iter().map(|c| mfa::hash_recovery_code(c)).collect();
    (codes, hashes)
}

/// Turns the authenticator app on with a first code from it. Returns recovery codes.
#[utoipa::path(post, path = "/me/totp/confirm", tag = "users", request_body = CodeRequest,
    responses(
        (status = 200, body = RecoveryCodes),
        (status = 400, description = "`invalid_code`, or no setup started", body = truckbed_core::ApiErrorBody),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, body = truckbed_core::ApiErrorBody),
        (status = 409, description = "Already set up", body = truckbed_core::ApiErrorBody),
        (status = 429, description = "Too many wrong codes", body = truckbed_core::ApiErrorBody),
    ))]
pub async fn totp_confirm(
    State(state): State<AppState>,
    current: CurrentUser,
    Json(req): Json<CodeRequest>,
) -> ApiResult<Json<RecoveryCodes>> {
    let user_id = current.user.id;
    let key = format!("totp-setup:{user_id}");
    let attempt = state
        .accounts
        .code_limiter
        .attempt(&key, None)
        .await
        .map_err(too_many)?;
    let Some(totp) = accounts::totp(&state.db, user_id)
        .await?
        .filter(|t| t.enabled_at.is_none())
    else {
        attempt.withdrawn();
        return Err(ApiError::bad_request(
            "start setting up the authenticator app first",
        ));
    };
    let step = mfa::check_totp(&totp.secret, &req.code, mfa::unix_secs());
    let Some(step) = step else {
        attempt.failed();
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "invalid_code",
            "that code isn't right; check the time on your phone",
        ));
    };
    attempt.withdrawn();
    accounts::use_totp_step(&state.db, user_id, step as i64).await?;
    let (codes, hashes) = fresh_codes();
    if !accounts::enable_totp(&state.db, user_id, &hashes).await? {
        return Err(ApiError::conflict("already set up"));
    }
    state.bus.publish(Event::UserUpdated { user_id });
    tracing::info!(user_id, "authenticator app set up");
    Ok(Json(RecoveryCodes { codes }))
}

/// Turns the authenticator app off (and its recovery codes).
#[utoipa::path(post, path = "/me/totp/disable", tag = "users", request_body = PasswordConfirm,
    responses(
        (status = 204, description = "Turned off"),
        (status = 400, body = truckbed_core::ApiErrorBody),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, description = "`wrong_password`", body = truckbed_core::ApiErrorBody),
        (status = 429, description = "Too many wrong passwords", body = truckbed_core::ApiErrorBody),
    ))]
pub async fn totp_disable(
    State(state): State<AppState>,
    current: CurrentUser,
    Json(req): Json<PasswordConfirm>,
) -> ApiResult<StatusCode> {
    confirm_password(&state, current.user.id, req.password).await?;
    accounts::disable_totp(&state.db, current.user.id).await?;
    state.bus.publish(Event::UserUpdated {
        user_id: current.user.id,
    });
    tracing::info!(user_id = current.user.id, "authenticator app turned off");
    Ok(StatusCode::NO_CONTENT)
}

/// Replaces your recovery codes with new ones (the old ones stop working).
#[utoipa::path(post, path = "/me/totp/recovery-codes", tag = "users", request_body = PasswordConfirm,
    responses(
        (status = 200, body = RecoveryCodes),
        (status = 400, body = truckbed_core::ApiErrorBody),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, description = "`wrong_password`", body = truckbed_core::ApiErrorBody),
        (status = 409, description = "No authenticator app set up", body = truckbed_core::ApiErrorBody),
        (status = 429, description = "Too many wrong passwords", body = truckbed_core::ApiErrorBody),
    ))]
pub async fn new_recovery_codes(
    State(state): State<AppState>,
    current: CurrentUser,
    Json(req): Json<PasswordConfirm>,
) -> ApiResult<Json<RecoveryCodes>> {
    confirm_password(&state, current.user.id, req.password).await?;
    if !current.user.totp_enabled {
        return Err(ApiError::conflict("set up an authenticator app first"));
    }
    let (codes, hashes) = fresh_codes();
    accounts::replace_recovery_codes(&state.db, current.user.id, &hashes).await?;
    Ok(Json(RecoveryCodes { codes }))
}

// ---------------------------------------------------------------------------------------
// Passkeys

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PasskeyDto {
    pub id: i64,
    pub name: String,
    /// The address it works on.
    pub host: String,
    pub created_at: i64,
    pub last_used_at: Option<i64>,
}

impl From<accounts::Passkey> for PasskeyDto {
    fn from(k: accounts::Passkey) -> Self {
        Self {
            id: k.id,
            name: k.name,
            host: k.rp_id,
            created_at: k.created_at,
            last_used_at: k.last_used_at,
        }
    }
}

/// Your passkeys.
#[utoipa::path(get, path = "/me/passkeys", tag = "users",
    responses(
        (status = 200, body = [PasskeyDto]),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, body = truckbed_core::ApiErrorBody),
    ))]
pub async fn list_passkeys(
    State(state): State<AppState>,
    current: CurrentUser,
) -> ApiResult<Json<Vec<PasskeyDto>>> {
    Ok(Json(
        accounts::passkeys(&state.db, current.user.id)
            .await?
            .into_iter()
            .map(Into::into)
            .collect(),
    ))
}

/// Options for `navigator.credentials.create()`, and the ceremony to finish.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PasskeyRegistrationChallenge {
    pub ceremony: String,
    #[schema(value_type = PasskeyCreationOptions)]
    pub options: Value,
}

// These only describe what `webauthn-rs` serializes, like the sign-in options in `account.rs`.

/// What `navigator.credentials.create()` takes, binary fields as base64url.
#[derive(ToSchema)]
#[schema(rename_all = "camelCase")]
pub struct PasskeyCreationOptions {
    pub public_key: PasskeyCreation,
}

#[derive(ToSchema)]
#[schema(rename_all = "camelCase")]
pub struct PasskeyCreation {
    pub rp: PasskeyRelyingParty,
    pub user: PasskeyUser,
    /// Base64url.
    pub challenge: String,
    pub pub_key_cred_params: Vec<PasskeyAlgorithm>,
    /// Milliseconds.
    pub timeout: u32,
    /// The account's passkeys for this address: a device that has one of them makes no other.
    pub exclude_credentials: Vec<PasskeyExcluded>,
    pub authenticator_selection: PasskeyAuthenticatorSelection,
    pub attestation: PasskeyAttestation,
    pub extensions: PasskeyCreationExtensions,
}

/// The server, by the host the browser is on.
#[derive(ToSchema)]
pub struct PasskeyRelyingParty {
    pub id: String,
    pub name: String,
}

#[derive(ToSchema)]
#[schema(rename_all = "camelCase")]
pub struct PasskeyUser {
    /// Base64url.
    pub id: String,
    pub name: String,
    pub display_name: String,
}

#[derive(ToSchema)]
pub struct PasskeyAlgorithm {
    pub r#type: PasskeyType,
    /// The COSE number of the algorithm.
    pub alg: i64,
}

#[derive(ToSchema)]
pub struct PasskeyExcluded {
    pub r#type: PasskeyType,
    /// Base64url.
    pub id: String,
}

#[derive(ToSchema)]
#[schema(rename_all = "camelCase")]
pub struct PasskeyAuthenticatorSelection {
    pub resident_key: PasskeyResidentKey,
    pub require_resident_key: bool,
    pub user_verification: PasskeyUserVerification,
}

#[derive(ToSchema)]
#[schema(rename_all = "lowercase")]
pub enum PasskeyResidentKey {
    Preferred,
}

#[derive(ToSchema)]
#[schema(rename_all = "lowercase")]
pub enum PasskeyAttestation {
    None,
}

#[derive(ToSchema)]
#[schema(rename_all = "camelCase")]
pub struct PasskeyCreationExtensions {
    pub credential_protection_policy: PasskeyProtection,
    pub enforce_credential_protection_policy: bool,
    pub uvm: bool,
    pub cred_props: bool,
}

#[derive(ToSchema)]
#[schema(rename_all = "camelCase")]
pub enum PasskeyProtection {
    UserVerificationRequired,
}

/// Starts adding a passkey: pass the options to `navigator.credentials.create()`, then
/// `POST /me/passkeys/finish`.
#[utoipa::path(post, path = "/me/passkeys/start", tag = "users", request_body = PasswordConfirm,
    responses(
        (status = 200, body = PasskeyRegistrationChallenge),
        (status = 400, description = "`passkeys_unavailable`: not on this address", body = truckbed_core::ApiErrorBody),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, description = "`wrong_password`", body = truckbed_core::ApiErrorBody),
        (status = 429, description = "Too many wrong passwords", body = truckbed_core::ApiErrorBody),
        (status = 503, description = "Too many sign-ins are in progress", body = truckbed_core::ApiErrorBody),
    ))]
pub async fn passkey_register_start(
    State(state): State<AppState>,
    current: CurrentUser,
    headers: HeaderMap,
    Json(req): Json<PasswordConfirm>,
) -> ApiResult<Json<PasskeyRegistrationChallenge>> {
    let (rp, rp_id) = relying_party(&state, &headers)?;
    confirm_password(&state, current.user.id, req.password).await?;
    let user = &current.user;
    let handle = users::webauthn_id(&state.db, user.id, &Uuid::new_v4().to_string()).await?;
    let handle = Uuid::parse_str(&handle).map_err(ApiError::internal)?;
    let existing: Vec<_> = stored_passkeys(&state, user.id, &rp_id)
        .await?
        .into_iter()
        .map(|(_, key)| key.cred_id().clone())
        .collect();
    let (options, registration) = rp
        .start_passkey_registration(handle, &user.username, &user.display_name, Some(existing))
        .map_err(ApiError::internal)?;
    let ceremony = state
        .accounts
        .pending
        .insert(
            Pending::PasskeyRegistration {
                user_id: user.id,
                rp_id,
                state: Box::new(registration),
            },
            CEREMONY_TTL,
        )
        .ok_or_else(|| ApiError::unavailable("too many sign-ins in progress", 60))?;
    let mut options = serde_json::to_value(&options).map_err(ApiError::internal)?;
    // webauthn-rs asks for a non-discoverable credential ("discouraged"), but passwordless
    // sign-in only finds discoverable ones. Ask for one where the device can make it; the
    // finish step doesn't depend on it, and keys that can't still work as the second step.
    if let Some(selection) = options
        .pointer_mut("/publicKey/authenticatorSelection")
        .and_then(Value::as_object_mut)
    {
        selection.insert("residentKey".into(), "preferred".into());
    }
    Ok(Json(PasskeyRegistrationChallenge { ceremony, options }))
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PasskeyRegisterFinish {
    pub ceremony: String,
    /// What to call it, e.g. "Phone".
    pub name: Option<String>,
    /// The browser's `PublicKeyCredential`, binary fields as base64url.
    #[schema(value_type = HashMap<String, Value>)]
    pub credential: Value,
}

fn passkey_name(name: Option<String>) -> ApiResult<String> {
    let name = name.unwrap_or_default();
    let name = name.trim();
    if name.is_empty() {
        return Ok("Passkey".into());
    }
    if name.chars().count() > 64 || name.chars().any(char::is_control) {
        return Err(ApiError::bad_request(
            "a passkey name is 1-64 characters, without control characters",
        ));
    }
    Ok(name.to_owned())
}

/// Saves the new passkey.
#[utoipa::path(post, path = "/me/passkeys/finish", tag = "users", request_body = PasskeyRegisterFinish,
    responses(
        (status = 201, body = PasskeyDto),
        (status = 400, description = "`passkey_failed`", body = truckbed_core::ApiErrorBody),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, description = "The request's `Origin` isn't this server", body = truckbed_core::ApiErrorBody),
        (status = 409, description = "That passkey is already registered", body = truckbed_core::ApiErrorBody),
    ))]
pub async fn passkey_register_finish(
    State(state): State<AppState>,
    current: CurrentUser,
    headers: HeaderMap,
    Json(req): Json<PasskeyRegisterFinish>,
) -> ApiResult<(StatusCode, Json<PasskeyDto>)> {
    let failed = || {
        ApiError::new(
            StatusCode::BAD_REQUEST,
            "passkey_failed",
            "the passkey couldn't be added; try again",
        )
    };
    let name = passkey_name(req.name)?;
    let (rp, rp_id) = relying_party(&state, &headers)?;
    let Some(Pending::PasskeyRegistration {
        user_id,
        rp_id: started_on,
        state: registration,
    }) = state.accounts.pending.take(&req.ceremony)
    else {
        return Err(failed());
    };
    if user_id != current.user.id || started_on != rp_id {
        return Err(failed());
    }
    let credential: RegisterPublicKeyCredential =
        serde_json::from_value(req.credential).map_err(|_| failed())?;
    let key: Passkey = rp
        .finish_passkey_registration(&credential, &registration)
        .map_err(|e| {
            tracing::info!("passkey registration refused: {e}");
            failed()
        })?;
    let json = serde_json::to_string(&key).map_err(ApiError::internal)?;
    let id = accounts::add_passkey(
        &state.db,
        user_id,
        key.cred_id().as_ref(),
        &rp_id,
        &name,
        &json,
    )
    .await?;
    state.bus.publish(Event::UserUpdated { user_id });
    tracing::info!(user_id, rp_id = %rp_id, "passkey added");
    let saved = accounts::passkeys(&state.db, user_id)
        .await?
        .into_iter()
        .find(|k| k.id == id)
        .ok_or_else(|| ApiError::internal("passkey vanished"))?;
    Ok((StatusCode::CREATED, Json(saved.into())))
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct RenamePasskey {
    pub name: String,
}

/// Renames one of your passkeys.
#[utoipa::path(patch, path = "/me/passkeys/{id}", tag = "users", request_body = RenamePasskey,
    params(("id" = i64, Path, description = "Passkey id")),
    responses(
        (status = 204, description = "Renamed"),
        (status = 400, body = truckbed_core::ApiErrorBody),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, body = truckbed_core::ApiErrorBody),
        (status = 404, body = truckbed_core::ApiErrorBody),
    ))]
pub async fn rename_passkey(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<i64>,
    Json(req): Json<RenamePasskey>,
) -> ApiResult<StatusCode> {
    let name = passkey_name(Some(req.name))?;
    if !accounts::rename_passkey(&state.db, current.user.id, id, &name).await? {
        return Err(ApiError::not_found("passkey"));
    }
    Ok(StatusCode::NO_CONTENT)
}

/// Removes one of your passkeys. Asks for your password: without its last second step, an
/// account signs in with the password alone.
#[utoipa::path(post, path = "/me/passkeys/{id}/remove", tag = "users", request_body = PasswordConfirm,
    params(("id" = i64, Path, description = "Passkey id")),
    responses(
        (status = 204, description = "Removed"),
        (status = 400, body = truckbed_core::ApiErrorBody),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, description = "`wrong_password`", body = truckbed_core::ApiErrorBody),
        (status = 404, body = truckbed_core::ApiErrorBody),
        (status = 429, description = "Too many wrong passwords", body = truckbed_core::ApiErrorBody),
    ))]
pub async fn remove_passkey(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<i64>,
    Json(req): Json<PasswordConfirm>,
) -> ApiResult<StatusCode> {
    // First, so that an id that names none of your passkeys isn't about the password.
    let yours = accounts::passkeys(&state.db, current.user.id).await?;
    if !yours.iter().any(|key| key.id == id) {
        return Err(ApiError::not_found("passkey"));
    }
    confirm_password(&state, current.user.id, req.password).await?;
    if !accounts::delete_passkey(&state.db, current.user.id, id).await? {
        return Err(ApiError::not_found("passkey"));
    }
    state.bus.publish(Event::UserUpdated {
        user_id: current.user.id,
    });
    Ok(StatusCode::NO_CONTENT)
}

/// Removes a user's authenticator app, recovery codes and passkeys, for someone who lost
/// their phone. They sign in with just their password again. Needs the `manage_users`
/// permission, and every permission and settings area the user's role holds.
#[utoipa::path(delete, path = "/users/{id}/mfa", tag = "users",
    params(("id" = i64, Path, description = "User id")),
    responses(
        (status = 204, description = "Reset"),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, description = "The account's role has a permission or settings area you don't hold", body = truckbed_core::ApiErrorBody),
        (status = 404, body = truckbed_core::ApiErrorBody),
    ))]
pub async fn reset_user_mfa(
    State(state): State<AppState>,
    ManageUsers(actor): ManageUsers,
    Path(id): Path<i64>,
) -> ApiResult<StatusCode> {
    if !accounts::reset_mfa(&state.db, id, actor.user.permissions).await? {
        return Err(ApiError::not_found("user"));
    }
    state.bus.publish(Event::UserUpdated { user_id: id });
    tracing::warn!(user_id = id, by = %actor.user.username, "two-step sign-in reset for a user");
    Ok(StatusCode::NO_CONTENT)
}
