//! The emails the server sends, and the one-time links in them. Plain text, server English
//! (like the settings help; localized later).

use std::time::Duration;

use truckbed_auth::mail::{MailError, OutgoingEmail};
use truckbed_core::model::Permissions;
use truckbed_db::accounts::{self, EmailPurpose, NewEmailToken};
use truckbed_db::now_ms;

use crate::error::{ApiError, ApiResult};
use crate::state::AppState;

/// Reset links work for an hour.
pub const RESET_TTL: Duration = Duration::from_secs(3600);
/// Confirmation links work for two days.
pub const VERIFY_TTL: Duration = Duration::from_secs(2 * 86_400);
/// At most one confirmation email per address, and one reset email per account, in this time,
/// however often someone asks.
pub const RESEND_AFTER: Duration = Duration::from_secs(5 * 60);

fn ms(d: Duration) -> i64 {
    i64::try_from(d.as_millis()).unwrap_or(i64::MAX / 2)
}

/// Sends an email, mapping failures to a 502 `email_failed` the dashboard can show.
pub async fn send(state: &AppState, email: OutgoingEmail) -> ApiResult<()> {
    let policy = state.accounts.policy();
    state
        .accounts
        .mailer
        .send(policy.smtp.as_ref(), email)
        .await
        .map_err(|e| match e {
            MailError::NotConfigured => ApiError::new(
                axum::http::StatusCode::CONFLICT,
                "email_not_configured",
                e.to_string(),
            ),
            e => {
                tracing::warn!("sending email failed: {e}");
                ApiError::new(
                    axum::http::StatusCode::BAD_GATEWAY,
                    "email_failed",
                    e.to_string(),
                )
            }
        })
}

/// What became of a link that wasn't refused by the mail server.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkEmail {
    Sent,
    /// One like it went out less than [`RESEND_AFTER`] ago (or is being sent), and works.
    Recent,
    /// The server can't email links: no mail server, or no public address.
    Unavailable,
}

/// Creates a one-time link for `purpose` and emails it, at most once per [`RESEND_AFTER`],
/// for someone whose role holds `cap`: 403 when the account's role has more. The email is
/// sent, and recorded as sent or not, also when the caller goes away meanwhile.
async fn send_link(
    state: &AppState,
    user_id: i64,
    display_name: &str,
    to: &str,
    purpose: EmailPurpose,
    cap: Permissions,
) -> ApiResult<LinkEmail> {
    let policy = state.accounts.policy();
    let (path, ttl) = match purpose {
        EmailPurpose::ResetPassword => ("/reset-password", RESET_TTL),
        EmailPurpose::VerifyEmail => ("/verify-email", VERIFY_TTL),
    };
    let token = truckbed_auth::new_token();
    let Some(link) = policy.link(&format!("{path}?token={token}")) else {
        return Ok(LinkEmail::Unavailable);
    };
    if policy.smtp.is_none() {
        return Ok(LinkEmail::Unavailable);
    }
    let Some(id) = accounts::claim_email_token(
        &state.db,
        &NewEmailToken {
            user_id,
            purpose,
            token_hash: &truckbed_auth::hash_token(&token),
            email: to,
            expires_at: now_ms() + ms(ttl),
        },
        ms(RESEND_AFTER),
        cap,
    )
    .await?
    else {
        return Ok(LinkEmail::Recent);
    };
    let server = &state.server_name;
    let (subject, body) = match purpose {
        EmailPurpose::ResetPassword => (
            format!("Reset your {server} password"),
            format!(
                "Hi {display_name},\n\n\
                 Someone asked to reset the password of your account on {server}. To choose a \
                 new one, open this link within an hour:\n\n{link}\n\n\
                 If it wasn't you, ignore this email: your password stays the same.\n"
            ),
        ),
        EmailPurpose::VerifyEmail => (
            format!("Confirm your email address for {server}"),
            format!(
                "Hi {display_name},\n\n\
                 To confirm this is your email address on {server}, open this link within two \
                 days:\n\n{link}\n\n\
                 If you didn't ask for this, ignore this email.\n"
            ),
        ),
    };
    let email = OutgoingEmail {
        to: to.to_owned(),
        subject,
        body,
    };
    let state = state.clone();
    tokio::spawn(async move {
        let sent = send(&state, email).await;
        let recorded = match &sent {
            Ok(()) => accounts::email_token_sent(&state.db, id).await,
            Err(_) => accounts::drop_email_token(&state.db, id).await,
        };
        if let Err(e) = recorded {
            tracing::warn!(user_id, "recording how a link's email went failed: {e}");
        }
        sent.map(|()| LinkEmail::Sent)
    })
    .await
    .map_err(ApiError::internal)?
}

/// Sends a password reset link, unless the account got one in the last few minutes, for
/// someone whose role holds `cap` (the account's owner: [`Permissions::ALL`]): 403 when the
/// account's role has more.
pub async fn send_reset_link(
    state: &AppState,
    user_id: i64,
    display_name: &str,
    to: &str,
    cap: Permissions,
) -> ApiResult<LinkEmail> {
    send_link(
        state,
        user_id,
        display_name,
        to,
        EmailPurpose::ResetPassword,
        cap,
    )
    .await
}

/// Sends a confirmation link, unless one went to this address in the last few minutes.
pub async fn send_verify_link(
    state: &AppState,
    user_id: i64,
    display_name: &str,
    to: &str,
) -> ApiResult<LinkEmail> {
    send_link(
        state,
        user_id,
        display_name,
        to,
        EmailPurpose::VerifyEmail,
        Permissions::ALL,
    )
    .await
}

/// Tells an account's earlier address that it was changed, so that someone whose session was
/// taken over learns of it. Sent in the background: the change doesn't wait for it, and a
/// failure is only logged.
pub fn notify_address_changed(state: &AppState, display_name: &str, old: &str) {
    if state.accounts.policy().smtp.is_none() {
        return;
    }
    let server = &state.server_name;
    let email = OutgoingEmail {
        to: old.to_owned(),
        subject: format!("Your email address on {server} was changed"),
        body: format!(
            "Hi {display_name},\n\n\
             The email address of your account on {server} was changed or removed. Password \
             reset links don't come to this address any more.\n\n\
             If it wasn't you, change your password and tell the server's owner.\n"
        ),
    };
    let state = state.clone();
    // `send` logs why it failed.
    tokio::spawn(async move { send(&state, email).await });
}

pub fn invite_email(
    server: &str,
    from: &str,
    link: &str,
    days: u32,
    note: &str,
) -> (String, String) {
    let note = if note.trim().is_empty() {
        String::new()
    } else {
        format!("\n{from} added: \"{}\"\n", note.trim())
    };
    (
        format!("You're invited to {server}"),
        format!(
            "Hi,\n\n\
             {from} invited you to watch movies and shows on {server}. To create your \
             account, open this link within {days} day{s}:\n\n{link}\n{note}\n\
             If you weren't expecting this, ignore this email.\n",
            s = if days == 1 { "" } else { "s" }
        ),
    )
}

pub fn test_email(server: &str) -> (String, String) {
    (
        format!("Test email from {server}"),
        format!(
            "This is a test email from {server}. Email is set up correctly: password resets, \
             confirmations and invitations can be sent.\n"
        ),
    )
}
