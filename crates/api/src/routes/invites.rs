//! Invite links (admins): create, list, revoke. The person invited opens
//! `/signup?invite=<token>` and creates their own account.

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use truckbed_auth::mail::{OutgoingEmail, check_email};
use truckbed_db::accounts::{self, Invite, NewInvite};
use truckbed_db::now_ms;
use utoipa::ToSchema;

use crate::error::{ApiError, ApiResult};
use crate::state::{AdminUser, AppState};

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct InviteDto {
    pub id: i64,
    /// Who made it (`null` once their account is deleted).
    pub created_by: Option<i64>,
    /// The address it was emailed to.
    pub email: Option<String>,
    pub note: String,
    pub all_libraries: bool,
    pub library_ids: Vec<i64>,
    pub max_uses: i64,
    pub uses: i64,
    pub created_at: i64,
    pub expires_at: i64,
    /// Can still create an account (not used up, not expired).
    pub usable: bool,
}

impl From<Invite> for InviteDto {
    fn from(i: Invite) -> Self {
        Self {
            usable: i.usable(),
            id: i.id,
            created_by: i.created_by,
            email: i.email,
            note: i.note,
            all_libraries: i.all_libraries,
            library_ids: i.library_ids,
            max_uses: i.max_uses,
            uses: i.uses,
            created_at: i.created_at,
            expires_at: i.expires_at,
        }
    }
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CreateInviteRequest {
    /// Email the link to this address (needs email set up). The account's address counts as
    /// confirmed when it signs up with it.
    pub email: Option<String>,
    /// For you, and quoted in the email: "for Sam".
    #[serde(default)]
    pub note: String,
    /// Access to every library, including ones added later. Default: true.
    #[serde(default = "yes")]
    pub all_libraries: bool,
    #[serde(default)]
    pub library_ids: Vec<i64>,
    /// Accounts it can create: 1-100. Default: 1.
    #[serde(default = "one")]
    pub max_uses: i64,
    /// Days it works: 1-90. Default: 7.
    #[serde(default = "week")]
    pub expires_in_days: u32,
}

fn yes() -> bool {
    true
}
fn one() -> i64 {
    1
}
fn week() -> u32 {
    7
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct InviteCreated {
    pub invite: InviteDto,
    /// The link's token. Shown only now.
    pub token: String,
    /// The full link, when the server's public address is set (else build it from the
    /// address you use: `/signup?invite=<token>`).
    pub link: Option<String>,
    /// The link was emailed to `invite.email`.
    pub emailed: bool,
    /// Why emailing it failed (the invite still works).
    pub email_error: Option<String>,
}

/// Every invite, newest first.
#[utoipa::path(get, path = "/invites", tag = "users",
    responses((status = 200, body = [InviteDto]), (status = 403, body = truckbed_core::ApiErrorBody)))]
pub async fn list_invites(
    State(state): State<AppState>,
    _admin: AdminUser,
) -> ApiResult<Json<Vec<InviteDto>>> {
    Ok(Json(
        accounts::list_invites(&state.db)
            .await?
            .into_iter()
            .map(Into::into)
            .collect(),
    ))
}

/// Creates an invite link, and emails it when an address is given.
#[utoipa::path(post, path = "/invites", tag = "users", request_body = CreateInviteRequest,
    responses(
        (status = 201, body = InviteCreated),
        (status = 400, body = truckbed_core::ApiErrorBody),
    ))]
pub async fn create_invite(
    State(state): State<AppState>,
    AdminUser(admin): AdminUser,
    Json(req): Json<CreateInviteRequest>,
) -> ApiResult<(StatusCode, Json<InviteCreated>)> {
    if !(1..=100).contains(&req.max_uses) {
        return Err(ApiError::bad_request("an invite can create 1-100 accounts"));
    }
    if !(1..=90).contains(&req.expires_in_days) {
        return Err(ApiError::bad_request("an invite works for 1-90 days"));
    }
    let note = req.note.trim();
    if note.chars().count() > 200 || note.chars().any(char::is_control) {
        return Err(ApiError::bad_request(
            "the note is up to 200 characters, without line breaks",
        ));
    }
    let email = match req
        .email
        .as_deref()
        .map(str::trim)
        .filter(|e| !e.is_empty())
    {
        Some(e) => Some(check_email(e).map_err(ApiError::bad_request)?),
        None => None,
    };
    let token = truckbed_auth::new_token();
    let id = accounts::create_invite(
        &state.db,
        &NewInvite {
            token_hash: &truckbed_auth::hash_token(&token),
            created_by: admin.user.id,
            email: email.as_deref(),
            note,
            all_libraries: req.all_libraries,
            library_ids: &req.library_ids,
            max_uses: req.max_uses,
            expires_at: now_ms() + i64::from(req.expires_in_days) * 86_400_000,
        },
    )
    .await?;
    let policy = state.accounts.policy();
    let link = policy.link(&format!("/signup?invite={token}"));
    let (mut emailed, mut email_error) = (false, None);
    if let Some(to) = &email {
        match &link {
            Some(link) if policy.smtp.is_some() => {
                let (subject, body) = crate::emails::invite_email(
                    &state.server_name,
                    &admin.user.display_name,
                    link,
                    req.expires_in_days,
                    note,
                );
                match crate::emails::send(
                    &state,
                    OutgoingEmail {
                        to: to.clone(),
                        subject,
                        body,
                    },
                )
                .await
                {
                    Ok(()) => emailed = true,
                    Err(e) => email_error = Some(e.message().to_owned()),
                }
            }
            _ => {
                email_error =
                    Some("email isn't set up (mail server and the server's public address)".into())
            }
        }
    }
    let invite = accounts::get_invite(&state.db, id)
        .await?
        .ok_or_else(|| ApiError::internal("invite vanished"))?;
    tracing::info!(invite = id, by = %admin.user.username, emailed, "invite created");
    Ok((
        StatusCode::CREATED,
        Json(InviteCreated {
            invite: invite.into(),
            token,
            link,
            emailed,
            email_error,
        }),
    ))
}

/// Revokes an invite: its link stops working. Accounts made with it stay.
#[utoipa::path(delete, path = "/invites/{id}", tag = "users",
    params(("id" = i64, Path, description = "Invite id")),
    responses((status = 204, description = "Revoked"), (status = 404, body = truckbed_core::ApiErrorBody)))]
pub async fn delete_invite(
    State(state): State<AppState>,
    _admin: AdminUser,
    Path(id): Path<i64>,
) -> ApiResult<StatusCode> {
    if !accounts::delete_invite(&state.db, id).await? {
        return Err(ApiError::not_found("invite"));
    }
    Ok(StatusCode::NO_CONTENT)
}
