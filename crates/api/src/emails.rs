//! The emails the server sends, and the one-time links in them. Plain text, server English
//! (like the settings help; localized later).

use std::time::Duration;

use truckbed_auth::mail::{MailError, OutgoingEmail};
use truckbed_db::accounts::{self, EmailPurpose};
use truckbed_db::now_ms;

use crate::error::{ApiError, ApiResult};
use crate::state::AppState;

/// Reset links work for an hour.
pub const RESET_TTL: Duration = Duration::from_secs(3600);
/// Confirmation links work for two days.
pub const VERIFY_TTL: Duration = Duration::from_secs(2 * 86_400);
/// At most one confirmation email per account in this time, however often someone asks.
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

/// Creates a one-time link for `purpose` and emails it. Returns whether it was sent.
async fn send_link(
    state: &AppState,
    user_id: i64,
    display_name: &str,
    to: &str,
    purpose: EmailPurpose,
) -> ApiResult<bool> {
    let policy = state.accounts.policy();
    let (path, ttl) = match purpose {
        EmailPurpose::ResetPassword => ("/reset-password", RESET_TTL),
        EmailPurpose::VerifyEmail => ("/verify-email", VERIFY_TTL),
    };
    let token = truckbed_auth::new_token();
    let Some(link) = policy.link(&format!("{path}?token={token}")) else {
        return Ok(false);
    };
    if policy.smtp.is_none() {
        return Ok(false);
    }
    accounts::create_email_token(
        &state.db,
        user_id,
        purpose,
        &truckbed_auth::hash_token(&token),
        to,
        now_ms() + ms(ttl),
    )
    .await?;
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
    send(
        state,
        OutgoingEmail {
            to: to.to_owned(),
            subject,
            body,
        },
    )
    .await?;
    Ok(true)
}

pub async fn send_reset_link(
    state: &AppState,
    user_id: i64,
    display_name: &str,
    to: &str,
) -> ApiResult<bool> {
    send_link(
        state,
        user_id,
        display_name,
        to,
        EmailPurpose::ResetPassword,
    )
    .await
}

/// Sends a confirmation link unless one went out in the last few minutes.
pub async fn send_verify_link(
    state: &AppState,
    user_id: i64,
    display_name: &str,
    to: &str,
) -> ApiResult<bool> {
    if let Some(at) =
        accounts::last_email_token_at(&state.db, user_id, EmailPurpose::VerifyEmail).await?
        && now_ms() - at < ms(RESEND_AFTER)
    {
        return Ok(true);
    }
    send_link(state, user_id, display_name, to, EmailPurpose::VerifyEmail).await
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
