//! Invite links (the `manage_users` permission): create, list, revoke. The person invited opens
//! `/signup?invite=<token>` and creates their own account.

use axum::extract::State;
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use truckbed_auth::mail::OutgoingEmail;
use truckbed_core::model::LibraryAccess;
use truckbed_db::accounts::{self, Invite, NewInvite};
use truckbed_db::now_ms;
use truckbed_db::roles::{self, Role};
use utoipa::ToSchema;

use crate::error::{ApiError, ApiResult};
use crate::extract::{Json, Path};
use crate::state::{AppState, ManageUsers};

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct InviteDto {
    pub id: i64,
    /// Who made it (`null` once their account is deleted).
    pub created_by: Option<i64>,
    /// The address it was emailed to.
    pub email: Option<String>,
    pub note: String,
    /// The role its accounts get (`GET /roles`).
    pub role_id: i64,
    pub role_name: String,
    /// Where its accounts' libraries come from: the role (`role`), the role plus
    /// `ownLibraryIds` (`role_plus`), or only `ownLibraryIds` (`own`).
    pub library_access: LibraryAccess,
    /// The library list its accounts get as their own.
    pub own_library_ids: Vec<i64>,
    /// What an account made with it would see now, after combining the role with
    /// `libraryAccess`: `true` for every library, including ones added later.
    pub all_libraries: bool,
    /// The libraries such an account would see when `allLibraries` is `false`.
    pub library_ids: Vec<i64>,
    pub max_uses: i64,
    pub uses: i64,
    pub created_at: i64,
    pub expires_at: i64,
    /// Can still create an account (not used up, not expired).
    pub usable: bool,
}

impl InviteDto {
    /// `role` is the invite's role, if it could be read.
    fn new(i: Invite, role: Option<&Role>) -> Self {
        let (all_libraries, library_ids) = match role {
            Some(role) => roles::effective_access(
                role.full_library_access(),
                role.all_libraries,
                &role.library_ids,
                i.library_access,
                &i.library_ids,
            ),
            None => (false, Vec::new()),
        };
        Self {
            usable: i.usable(),
            id: i.id,
            created_by: i.created_by,
            email: i.email,
            note: i.note,
            role_id: i.role_id,
            role_name: role.map(|r| r.name.clone()).unwrap_or_default(),
            library_access: i.library_access,
            own_library_ids: i.library_ids,
            all_libraries,
            library_ids,
            max_uses: i.max_uses,
            uses: i.uses,
            created_at: i.created_at,
            expires_at: i.expires_at,
        }
    }
}

/// A new invite. Its role must be one whose permissions and settings areas the person creating
/// it holds.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CreateInviteRequest {
    /// Email the link to this address (needs email set up). The account's address counts as
    /// confirmed when it signs up with it.
    pub email: Option<String>,
    /// For you, and quoted in the email: "for Sam".
    #[serde(default)]
    pub note: String,
    /// The role its accounts get. Default: the default role.
    pub role_id: Option<i64>,
    /// Where its accounts' libraries come from. Default: `role`. A role with full library
    /// access (the built-in Admin role, or one with `manage_libraries`) only takes `role`.
    pub library_access: Option<LibraryAccess>,
    /// From before roles were configurable, and ignored when `libraryAccess` is sent:
    /// `true` (the default) is `libraryAccess: "role"`, `false` is `"own"`.
    pub all_libraries: Option<bool>,
    /// The library list its accounts get as their own, used by `role_plus` and `own`.
    #[serde(default)]
    pub library_ids: Vec<i64>,
    /// Accounts it can create: 1-100. Default: 1.
    #[serde(default = "one")]
    pub max_uses: i64,
    /// Days it works: 1-90. Default: 7.
    #[serde(default = "week")]
    pub expires_in_days: u32,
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
    responses(
        (status = 200, body = [InviteDto]),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, body = truckbed_core::ApiErrorBody),
    ))]
pub async fn list_invites(
    State(state): State<AppState>,
    _manager: ManageUsers,
) -> ApiResult<Json<Vec<InviteDto>>> {
    let roles = roles::list(&state.db).await?;
    Ok(Json(
        accounts::list_invites(&state.db)
            .await?
            .into_iter()
            .map(|invite| {
                let role = roles.iter().find(|r| r.id == invite.role_id);
                InviteDto::new(invite, role)
            })
            .collect(),
    ))
}

/// Creates an invite link, and emails it when an address is given.
#[utoipa::path(post, path = "/invites", tag = "users", request_body = CreateInviteRequest,
    responses(
        (status = 201, body = InviteCreated),
        (status = 400, description = "`invalid_email` or `bad_request`", body = truckbed_core::ApiErrorBody),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, description = "The role has a permission or settings area you don't hold", body = truckbed_core::ApiErrorBody),
    ))]
pub async fn create_invite(
    State(state): State<AppState>,
    ManageUsers(actor): ManageUsers,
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
        Some(e) => Some(super::users::valid_email(e)?),
        None => None,
    };
    let role = super::roles::role_for_new(&state, req.role_id, None).await?;
    let library_access = super::roles::access_for_new(&role, req.library_access, req.all_libraries);
    let token = truckbed_auth::new_token();
    let id = accounts::create_invite(
        &state.db,
        &NewInvite {
            token_hash: &truckbed_auth::hash_token(&token),
            created_by: actor.user.id,
            email: email.as_deref(),
            note,
            role: super::roles::by_id(&role),
            library_access,
            library_ids: &req.library_ids,
            max_uses: req.max_uses,
            expires_at: now_ms() + i64::from(req.expires_in_days) * 86_400_000,
        },
        actor.user.permissions,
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
                    &actor.user.display_name,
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
    tracing::info!(invite = id, by = %actor.user.username, emailed, "invite created");
    Ok((
        StatusCode::CREATED,
        Json(InviteCreated {
            invite: InviteDto::new(invite, Some(&role)),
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
    responses(
        (status = 204, description = "Revoked"),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, body = truckbed_core::ApiErrorBody),
        (status = 404, body = truckbed_core::ApiErrorBody),
    ))]
pub async fn delete_invite(
    State(state): State<AppState>,
    _manager: ManageUsers,
    Path(id): Path<i64>,
) -> ApiResult<StatusCode> {
    if !accounts::delete_invite(&state.db, id).await? {
        return Err(ApiError::not_found("invite"));
    }
    Ok(StatusCode::NO_CONTENT)
}
