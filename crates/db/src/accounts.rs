//! Account extras: invite links, one-time email links, authenticator-app (TOTP)
//! secrets with recovery codes, and passkeys. Tokens and codes are stored as hashes only.

use sqlx::{AssertSqlSafe, FromRow};

use truckbed_core::model::{LibraryAccess, Permissions};

use crate::roles::{self, RoleRef};
use crate::{Db, DbError, Refusal, Result, now_ms, parse_enum, users};

// ---------------------------------------------------------------------------------------
// Invites

#[derive(Debug, Clone, PartialEq)]
pub struct Invite {
    pub id: i64,
    pub created_by: Option<i64>,
    pub email: Option<String>,
    pub note: String,
    /// The role its accounts get.
    pub role_id: i64,
    /// Where its accounts' libraries come from.
    pub library_access: LibraryAccess,
    /// The library list its accounts get as their own. A deleted library leaves it.
    pub library_ids: Vec<i64>,
    pub max_uses: i64,
    pub uses: i64,
    pub created_at: i64,
    pub expires_at: i64,
}

impl Invite {
    /// Can still be used to create an account.
    pub fn usable(&self) -> bool {
        self.uses < self.max_uses && self.expires_at > now_ms()
    }
}

pub struct NewInvite<'a> {
    pub token_hash: &'a [u8],
    pub created_by: i64,
    pub email: Option<&'a str>,
    pub note: &'a str,
    pub role: RoleRef,
    pub library_access: LibraryAccess,
    pub library_ids: &'a [i64],
    pub max_uses: i64,
    pub expires_at: i64,
}

#[derive(FromRow)]
struct InviteRow {
    id: i64,
    created_by: Option<i64>,
    email: Option<String>,
    note: String,
    role_id: i64,
    library_access: String,
    /// A JSON array.
    library_ids: String,
    max_uses: i64,
    uses: i64,
    created_at: i64,
    expires_at: i64,
}

impl TryFrom<InviteRow> for Invite {
    type Error = DbError;

    fn try_from(r: InviteRow) -> Result<Self> {
        Ok(Self {
            id: r.id,
            created_by: r.created_by,
            email: r.email,
            note: r.note,
            role_id: r.role_id,
            library_access: parse_enum(&r.library_access)?,
            library_ids: serde_json::from_str(&r.library_ids)
                .map_err(|e| DbError::Corrupt(format!("invite {}'s libraries: {e}", r.id)))?,
            max_uses: r.max_uses,
            uses: r.uses,
            created_at: r.created_at,
            expires_at: r.expires_at,
        })
    }
}

const INVITE_COLUMNS: &str = "id, created_by, email, note, role_id, library_access,
    (SELECT json_group_array(library_id) FROM
        (SELECT library_id FROM invite_library_access
         WHERE invite_id = invites.id ORDER BY library_id)) AS library_ids,
    max_uses, uses, created_at, expires_at";

/// Creates an invite for someone whose role holds `cap`. Refused when the invite's role
/// doesn't exist or has a permission or a settings area beyond `cap`, when a library isn't
/// one, and when it gives a library list to a role that always sees every library.
pub async fn create_invite(db: &Db, new: &NewInvite<'_>, cap: Permissions) -> Result<i64> {
    let mut tx = db.pool().begin_with("BEGIN IMMEDIATE").await?;
    let role = roles::resolve(&mut tx, new.role)
        .await?
        .ok_or(Refusal::RoleNotFound)?;
    if !cap.covers(role.manages.permissions()?) {
        return Err(Refusal::Escalation(
            "you can't invite into a role with a permission or settings area your own role \
             doesn't have",
        )
        .into());
    }
    if role.manages.full_library_access()? && new.library_access != LibraryAccess::Role {
        return Err(Refusal::FullAccessRole.into());
    }
    roles::check_libraries(&mut tx, new.library_ids).await?;
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO invites (token_hash, created_by, email, note, role_id, library_access,
             max_uses, created_at, expires_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?) RETURNING id",
    )
    .bind(new.token_hash)
    .bind(new.created_by)
    .bind(new.email)
    .bind(new.note)
    .bind(role.id)
    .bind(new.library_access.as_str())
    .bind(new.max_uses)
    .bind(now_ms())
    .bind(new.expires_at)
    .fetch_one(&mut *tx)
    .await?;
    for library_id in new.library_ids {
        sqlx::query(
            "INSERT OR IGNORE INTO invite_library_access (invite_id, library_id) VALUES (?, ?)",
        )
        .bind(id)
        .bind(library_id)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(id)
}

/// Every invite, newest first (used up and expired ones too, until deleted).
pub async fn list_invites(db: &Db) -> Result<Vec<Invite>> {
    let rows: Vec<InviteRow> = sqlx::query_as(AssertSqlSafe(format!(
        "SELECT {INVITE_COLUMNS} FROM invites ORDER BY created_at DESC, id DESC"
    )))
    .fetch_all(db.pool())
    .await?;
    rows.into_iter().map(TryInto::try_into).collect()
}

pub async fn get_invite(db: &Db, id: i64) -> Result<Option<Invite>> {
    let row: Option<InviteRow> = sqlx::query_as(AssertSqlSafe(format!(
        "SELECT {INVITE_COLUMNS} FROM invites WHERE id = ?"
    )))
    .bind(id)
    .fetch_optional(db.pool())
    .await?;
    row.map(TryInto::try_into).transpose()
}

/// The invite for a link token, usable or not.
pub async fn find_invite(db: &Db, token_hash: &[u8]) -> Result<Option<Invite>> {
    let row: Option<InviteRow> = sqlx::query_as(AssertSqlSafe(format!(
        "SELECT {INVITE_COLUMNS} FROM invites WHERE token_hash = ?"
    )))
    .bind(token_hash)
    .fetch_optional(db.pool())
    .await?;
    row.map(TryInto::try_into).transpose()
}

/// Counts one use of an invite, if it's still usable. `false` when it isn't (used up,
/// expired, deleted): the caller must not create the account. Runs inside the transaction
/// that creates the account ([`crate::users::create_signup`]), so a failed creation gives
/// the use back.
pub(crate) async fn use_invite(conn: &mut sqlx::SqliteConnection, id: i64) -> Result<bool> {
    let result = sqlx::query(
        "UPDATE invites SET uses = uses + 1 WHERE id = ? AND uses < max_uses AND expires_at > ?",
    )
    .bind(id)
    .bind(now_ms())
    .execute(conn)
    .await?;
    Ok(result.rows_affected() > 0)
}

pub async fn delete_invite(db: &Db, id: i64) -> Result<bool> {
    let result = sqlx::query("DELETE FROM invites WHERE id = ?")
        .bind(id)
        .execute(db.pool())
        .await?;
    Ok(result.rows_affected() > 0)
}

// ---------------------------------------------------------------------------------------
// One-time email links

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EmailPurpose {
    VerifyEmail,
    ResetPassword,
}

impl EmailPurpose {
    fn as_str(self) -> &'static str {
        match self {
            Self::VerifyEmail => "verify_email",
            Self::ResetPassword => "reset_password",
        }
    }
}

#[derive(Debug, Clone, PartialEq, FromRow)]
pub struct EmailToken {
    pub id: i64,
    pub user_id: i64,
    pub email: String,
    pub created_at: i64,
    pub expires_at: i64,
}

/// A link about to be emailed.
pub struct NewEmailToken<'a> {
    pub user_id: i64,
    pub purpose: EmailPurpose,
    pub token_hash: &'a [u8],
    /// Where the link goes.
    pub email: &'a str,
    pub expires_at: i64,
}

/// Stores a link's token before its email is sent, for someone whose role holds `cap` (the
/// account's owner: [`Permissions::ALL`]). `None`, with nothing stored, when one like it went
/// out (or is being sent) less than `resend_after_ms` ago: a password reset for this account,
/// or a confirmation of this address for this account. Refused when the account's role has a
/// permission or a settings area beyond `cap`. The checks and the insert are one transaction,
/// so requests at the same moment send one email.
///
/// Say how sending went with [`email_token_sent`] or [`drop_email_token`].
pub async fn claim_email_token(
    db: &Db,
    new: &NewEmailToken<'_>,
    resend_after_ms: i64,
    cap: Permissions,
) -> Result<Option<i64>> {
    let now = now_ms();
    let mut tx = db.pool().begin_with("BEGIN IMMEDIATE").await?;
    users::in_reach(&mut tx, new.user_id, cap).await?;
    let id = sqlx::query_scalar(
        "INSERT INTO email_tokens (user_id, purpose, token_hash, email, created_at, expires_at)
         SELECT ?1, ?2, ?3, ?4, ?5, ?6
         WHERE NOT EXISTS (SELECT 1 FROM email_tokens
             WHERE user_id = ?1 AND purpose = ?2 AND created_at > ?7
                 AND (?8 OR email = ?4 COLLATE NOCASE))
         RETURNING id",
    )
    .bind(new.user_id)
    .bind(new.purpose.as_str())
    .bind(new.token_hash)
    .bind(new.email)
    .bind(now)
    .bind(new.expires_at)
    .bind(now - resend_after_ms)
    .bind(new.purpose == EmailPurpose::ResetPassword)
    .fetch_optional(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(id)
}

/// The email with this link went out: the earlier links it replaces stop working. A
/// confirmation link to another address stays: it confirms nothing unless the account has that
/// address, and it counts for that address's limit.
pub async fn email_token_sent(db: &Db, id: i64) -> Result<()> {
    sqlx::query(
        "DELETE FROM email_tokens WHERE id IN (
             SELECT old.id FROM email_tokens old JOIN email_tokens sent
                 ON old.user_id = sent.user_id AND old.purpose = sent.purpose AND old.id < sent.id
             WHERE sent.id = ?1 AND (?2 = sent.purpose OR old.email = sent.email COLLATE NOCASE))",
    )
    .bind(id)
    .bind(EmailPurpose::ResetPassword.as_str())
    .execute(db.pool())
    .await?;
    Ok(())
}

/// The email with this link couldn't be sent: it doesn't count as one that was.
pub async fn drop_email_token(db: &Db, id: i64) -> Result<()> {
    sqlx::query("DELETE FROM email_tokens WHERE id = ?")
        .bind(id)
        .execute(db.pool())
        .await?;
    Ok(())
}

/// Whether a link token is valid for this purpose. It stays.
pub async fn email_token_valid(db: &Db, purpose: EmailPurpose, token_hash: &[u8]) -> Result<bool> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM email_tokens
             WHERE token_hash = ? AND purpose = ? AND expires_at > ?)",
    )
    .bind(token_hash)
    .bind(purpose.as_str())
    .bind(now_ms())
    .fetch_one(db.pool())
    .await?)
}

/// Uses up a link token: returns it (and deletes it) when it's valid for this purpose. A
/// used reset link takes the account's other reset links with it.
async fn take_token(
    conn: &mut sqlx::SqliteConnection,
    purpose: EmailPurpose,
    token_hash: &[u8],
) -> Result<Option<EmailToken>> {
    let token: Option<EmailToken> = sqlx::query_as(
        "DELETE FROM email_tokens WHERE token_hash = ? AND purpose = ? AND expires_at > ?
         RETURNING id, user_id, email, created_at, expires_at",
    )
    .bind(token_hash)
    .bind(purpose.as_str())
    .bind(now_ms())
    .fetch_optional(&mut *conn)
    .await?;
    if let Some(token) = &token
        && purpose == EmailPurpose::ResetPassword
    {
        end_reset_links(conn, token.user_id).await?;
    }
    Ok(token)
}

/// Ends every reset link of an account. Runs inside the transaction that gives it a new
/// password or another address.
pub(crate) async fn end_reset_links(conn: &mut sqlx::SqliteConnection, user_id: i64) -> Result<()> {
    sqlx::query("DELETE FROM email_tokens WHERE user_id = ? AND purpose = ?")
        .bind(user_id)
        .bind(EmailPurpose::ResetPassword.as_str())
        .execute(conn)
        .await?;
    Ok(())
}

/// What a confirmation link did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ConfirmedAddress {
    pub user_id: i64,
    /// The account couldn't sign in until its address was confirmed.
    pub was_waiting: bool,
}

/// Uses up a confirmation link and marks its address confirmed, in one step. `None`, with
/// the account as it was, when the link isn't valid or went to an address the account
/// doesn't have.
pub async fn confirm_address(db: &Db, token_hash: &[u8]) -> Result<Option<ConfirmedAddress>> {
    let mut tx = db.pool().begin_with("BEGIN IMMEDIATE").await?;
    let Some(token) = take_token(&mut tx, EmailPurpose::VerifyEmail, token_hash).await? else {
        return Ok(None);
    };
    let was_waiting: Option<bool> = sqlx::query_scalar(
        "SELECT awaiting_email FROM users WHERE id = ? AND email = ? COLLATE NOCASE",
    )
    .bind(token.user_id)
    .bind(&token.email)
    .fetch_optional(&mut *tx)
    .await?;
    if was_waiting.is_some() {
        sqlx::query(
            "UPDATE users SET email_verified = 1, awaiting_email = 0, updated_at = ? WHERE id = ?",
        )
        .bind(now_ms())
        .bind(token.user_id)
        .execute(&mut *tx)
        .await?;
    }
    // A refused link is used up as well.
    tx.commit().await?;
    Ok(was_waiting.map(|was_waiting| ConfirmedAddress {
        user_id: token.user_id,
        was_waiting,
    }))
}

/// Uses up a reset link and sets the account's password with it, in one step. Following the
/// link proves the address it went to, so that counts as confirmed. Returns the account;
/// `None`, with its password as it was, when the link isn't valid or went to an address the
/// account doesn't have.
pub async fn reset_password(
    db: &Db,
    token_hash: &[u8],
    password_hash: &str,
) -> Result<Option<i64>> {
    let mut tx = db.pool().begin_with("BEGIN IMMEDIATE").await?;
    let Some(token) = take_token(&mut tx, EmailPurpose::ResetPassword, token_hash).await? else {
        return Ok(None);
    };
    let result = sqlx::query(
        "UPDATE users SET password_hash = ?, email_verified = 1, awaiting_email = 0, updated_at = ?
         WHERE id = ? AND email = ? COLLATE NOCASE",
    )
    .bind(password_hash)
    .bind(now_ms())
    .bind(token.user_id)
    .bind(&token.email)
    .execute(&mut *tx)
    .await?;
    // A refused link is used up as well.
    tx.commit().await?;
    Ok((result.rows_affected() > 0).then_some(token.user_id))
}

pub async fn delete_expired_email_tokens(db: &Db) -> Result<u64> {
    let result = sqlx::query("DELETE FROM email_tokens WHERE expires_at <= ?")
        .bind(now_ms())
        .execute(db.pool())
        .await?;
    Ok(result.rows_affected())
}

// ---------------------------------------------------------------------------------------
// Authenticator app (TOTP) and recovery codes

#[derive(Debug, Clone, PartialEq, FromRow)]
pub struct Totp {
    pub secret: Vec<u8>,
    pub enabled_at: Option<i64>,
    pub last_step: i64,
}

/// Starts (or restarts) setting up an authenticator: stores a new secret, not enabled yet.
/// Refused (`false`) when one is already enabled.
pub async fn begin_totp(db: &Db, user_id: i64, secret: &[u8]) -> Result<bool> {
    let result = sqlx::query(
        "INSERT INTO user_totp (user_id, secret, created_at) VALUES (?, ?, ?)
         ON CONFLICT (user_id) DO UPDATE SET secret = excluded.secret,
             created_at = excluded.created_at, last_step = 0
         WHERE user_totp.enabled_at IS NULL",
    )
    .bind(user_id)
    .bind(secret)
    .bind(now_ms())
    .execute(db.pool())
    .await?;
    Ok(result.rows_affected() > 0)
}

pub async fn totp(db: &Db, user_id: i64) -> Result<Option<Totp>> {
    Ok(
        sqlx::query_as("SELECT secret, enabled_at, last_step FROM user_totp WHERE user_id = ?")
            .bind(user_id)
            .fetch_optional(db.pool())
            .await?,
    )
}

/// Records that the code for `step` was used, so it can't be used again. `false` if that
/// step (or a later one) was already used: a replay.
pub async fn use_totp_step(db: &Db, user_id: i64, step: i64) -> Result<bool> {
    let result =
        sqlx::query("UPDATE user_totp SET last_step = ? WHERE user_id = ? AND last_step < ?")
            .bind(step)
            .bind(user_id)
            .bind(step)
            .execute(db.pool())
            .await?;
    Ok(result.rows_affected() > 0)
}

/// Turns on a pending authenticator and replaces the recovery codes.
pub async fn enable_totp(db: &Db, user_id: i64, recovery_hashes: &[Vec<u8>]) -> Result<bool> {
    let mut tx = db.pool().begin().await?;
    let result =
        sqlx::query("UPDATE user_totp SET enabled_at = ? WHERE user_id = ? AND enabled_at IS NULL")
            .bind(now_ms())
            .bind(user_id)
            .execute(&mut *tx)
            .await?;
    if result.rows_affected() == 0 {
        return Ok(false);
    }
    replace_recovery_codes_tx(&mut tx, user_id, recovery_hashes).await?;
    tx.commit().await?;
    Ok(true)
}

/// Removes the authenticator and its recovery codes.
pub async fn disable_totp(db: &Db, user_id: i64) -> Result<bool> {
    let mut tx = db.pool().begin().await?;
    let result = sqlx::query("DELETE FROM user_totp WHERE user_id = ?")
        .bind(user_id)
        .execute(&mut *tx)
        .await?;
    sqlx::query("DELETE FROM recovery_codes WHERE user_id = ?")
        .bind(user_id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(result.rows_affected() > 0)
}

async fn replace_recovery_codes_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    user_id: i64,
    hashes: &[Vec<u8>],
) -> Result<()> {
    sqlx::query("DELETE FROM recovery_codes WHERE user_id = ?")
        .bind(user_id)
        .execute(&mut **tx)
        .await?;
    for hash in hashes {
        sqlx::query("INSERT OR IGNORE INTO recovery_codes (user_id, code_hash) VALUES (?, ?)")
            .bind(user_id)
            .bind(hash)
            .execute(&mut **tx)
            .await?;
    }
    Ok(())
}

pub async fn replace_recovery_codes(db: &Db, user_id: i64, hashes: &[Vec<u8>]) -> Result<()> {
    let mut tx = db.pool().begin().await?;
    replace_recovery_codes_tx(&mut tx, user_id, hashes).await?;
    tx.commit().await?;
    Ok(())
}

/// Uses up a recovery code. `false` if it isn't one of the user's unused codes.
pub async fn use_recovery_code(db: &Db, user_id: i64, hash: &[u8]) -> Result<bool> {
    let result = sqlx::query(
        "UPDATE recovery_codes SET used_at = ? WHERE user_id = ? AND code_hash = ? AND used_at IS NULL",
    )
    .bind(now_ms())
    .bind(user_id)
    .bind(hash)
    .execute(db.pool())
    .await?;
    Ok(result.rows_affected() > 0)
}

/// Unused recovery codes left.
pub async fn recovery_codes_left(db: &Db, user_id: i64) -> Result<i64> {
    Ok(sqlx::query_scalar(
        "SELECT COUNT(*) FROM recovery_codes WHERE user_id = ? AND used_at IS NULL",
    )
    .bind(user_id)
    .fetch_one(db.pool())
    .await?)
}

// ---------------------------------------------------------------------------------------
// Passkeys

#[derive(Debug, Clone, PartialEq, FromRow)]
pub struct Passkey {
    pub id: i64,
    pub user_id: i64,
    pub credential_id: Vec<u8>,
    pub rp_id: String,
    pub name: String,
    /// The WebAuthn library's JSON for the credential.
    pub credential: String,
    pub created_at: i64,
    pub last_used_at: Option<i64>,
}

const PASSKEY_COLUMNS: &str =
    "id, user_id, credential_id, rp_id, name, credential, created_at, last_used_at";

pub async fn add_passkey(
    db: &Db,
    user_id: i64,
    credential_id: &[u8],
    rp_id: &str,
    name: &str,
    credential: &str,
) -> Result<i64> {
    Ok(sqlx::query_scalar(
        "INSERT INTO passkeys (user_id, credential_id, rp_id, name, credential, created_at)
         VALUES (?, ?, ?, ?, ?, ?) RETURNING id",
    )
    .bind(user_id)
    .bind(credential_id)
    .bind(rp_id)
    .bind(name)
    .bind(credential)
    .bind(now_ms())
    .fetch_one(db.pool())
    .await?)
}

/// A user's passkeys, oldest first.
pub async fn passkeys(db: &Db, user_id: i64) -> Result<Vec<Passkey>> {
    Ok(sqlx::query_as(AssertSqlSafe(format!(
        "SELECT {PASSKEY_COLUMNS} FROM passkeys WHERE user_id = ? ORDER BY created_at, id"
    )))
    .bind(user_id)
    .fetch_all(db.pool())
    .await?)
}

pub async fn passkey_by_credential(db: &Db, credential_id: &[u8]) -> Result<Option<Passkey>> {
    Ok(sqlx::query_as(AssertSqlSafe(format!(
        "SELECT {PASSKEY_COLUMNS} FROM passkeys WHERE credential_id = ?"
    )))
    .bind(credential_id)
    .fetch_optional(db.pool())
    .await?)
}

/// After a sign-in: the updated credential (counter) and when it was used.
pub async fn passkey_used(db: &Db, id: i64, credential: Option<&str>) -> Result<()> {
    sqlx::query(
        "UPDATE passkeys SET last_used_at = ?, credential = COALESCE(?, credential) WHERE id = ?",
    )
    .bind(now_ms())
    .bind(credential)
    .bind(id)
    .execute(db.pool())
    .await?;
    Ok(())
}

pub async fn rename_passkey(db: &Db, user_id: i64, id: i64, name: &str) -> Result<bool> {
    let result = sqlx::query("UPDATE passkeys SET name = ? WHERE id = ? AND user_id = ?")
        .bind(name)
        .bind(id)
        .bind(user_id)
        .execute(db.pool())
        .await?;
    Ok(result.rows_affected() > 0)
}

pub async fn delete_passkey(db: &Db, user_id: i64, id: i64) -> Result<bool> {
    let result = sqlx::query("DELETE FROM passkeys WHERE id = ? AND user_id = ?")
        .bind(id)
        .bind(user_id)
        .execute(db.pool())
        .await?;
    Ok(result.rows_affected() > 0)
}

/// Removes every second sign-in step of a user (admin reset for a lost device), for someone
/// whose role holds `cap`; `false` when there is no such account. Refused when its role has a
/// permission or a settings area beyond `cap`.
pub async fn reset_mfa(db: &Db, user_id: i64, cap: Permissions) -> Result<bool> {
    let mut tx = db.pool().begin_with("BEGIN IMMEDIATE").await?;
    if !users::in_reach(&mut tx, user_id, cap).await? {
        return Ok(false);
    }
    for sql in [
        "DELETE FROM user_totp WHERE user_id = ?",
        "DELETE FROM recovery_codes WHERE user_id = ?",
        "DELETE FROM passkeys WHERE user_id = ?",
    ] {
        sqlx::query(sql).bind(user_id).execute(&mut *tx).await?;
    }
    tx.commit().await?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support;
    use truckbed_core::model::{BuiltinRole, LibraryKind};

    /// Counts one use of an invite on a connection of its own, returned at once.
    async fn use_once(db: &Db, id: i64) -> bool {
        let mut conn = db.pool().acquire().await.unwrap();
        use_invite(&mut conn, id).await.unwrap()
    }

    /// The migration that gives invites library rows (0026) keeps the libraries that exist,
    /// and repairs invites into a role that always sees every library.
    #[tokio::test]
    async fn invites_from_before_library_rows_keep_their_libraries() {
        let options = "sqlite::memory:"
            .parse::<sqlx::sqlite::SqliteConnectOptions>()
            .unwrap()
            .foreign_keys(true);
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(options)
            .await
            .unwrap();
        let before = sqlx::migrate::Migrator {
            migrations: crate::MIGRATOR
                .iter()
                .filter(|m| m.version < 26)
                .cloned()
                .collect::<Vec<_>>()
                .into(),
            ..sqlx::migrate::Migrator::DEFAULT
        };
        before.run(&pool).await.unwrap();
        for statement in [
            "INSERT INTO libraries (id, name, kind, created_at, updated_at) VALUES
                (2, 'Shows', 'shows', 1, 1), (3, 'Kids', 'movies', 1, 1)",
            "INSERT INTO roles (id, name, manage_libraries, created_at, updated_at)
             VALUES (9, 'Curators', 1, 1, 1)",
            "INSERT INTO invites (id, token_hash, role_id, library_access, library_ids, created_at, expires_at)
             SELECT 1, x'0a', id, 'own', '[3,1,2,3]', 1, 9999999999999 FROM roles WHERE builtin = 'default'",
            "INSERT INTO invites (id, token_hash, role_id, library_access, library_ids, created_at, expires_at)
             VALUES (2, x'0b', 9, 'role_plus', '[2]', 1, 9999999999999), (3, x'0c', 9, 'role', 'x', 1, 1)",
        ] {
            sqlx::query(statement).execute(&pool).await.unwrap();
        }
        crate::MIGRATOR.run(&pool).await.unwrap();
        let db = Db { pool };
        let invites = list_invites(&db).await.unwrap();
        let access: Vec<_> = invites
            .iter()
            .map(|i| (i.id, i.library_access, i.library_ids.clone()))
            .collect();
        assert_eq!(
            access,
            [
                (3, LibraryAccess::Role, vec![]),
                (2, LibraryAccess::Role, vec![2]),
                (1, LibraryAccess::Own, vec![2, 3]),
            ]
        );
    }

    #[tokio::test]
    async fn invites_are_used_up_and_expire() {
        let db = test_support::db().await;
        let admin = test_support::user(&db, "admin", BuiltinRole::Admin).await;
        test_support::user(&db, "owner", BuiltinRole::Admin).await;
        let films = test_support::library(&db, LibraryKind::Movies).await;
        let shows = test_support::library(&db, LibraryKind::Shows).await;
        let default_role = roles::builtin(&db, BuiltinRole::Default).await.unwrap().id;
        let id = create_invite(
            &db,
            &NewInvite {
                token_hash: b"tok",
                created_by: admin,
                email: Some("friend@example.com"),
                note: "for Sam",
                role: BuiltinRole::Default.into(),
                library_access: LibraryAccess::Own,
                library_ids: &[films, shows],
                max_uses: 2,
                expires_at: now_ms() + 60_000,
            },
            Permissions::ALL,
        )
        .await
        .unwrap();
        let invite = find_invite(&db, b"tok").await.unwrap().unwrap();
        assert_eq!(invite.library_ids, [films, shows]);
        assert_eq!(invite.library_access, LibraryAccess::Own);
        assert_eq!(invite.role_id, default_role);
        assert!(invite.usable());
        assert!(use_once(&db, id).await);
        assert!(get_invite(&db, id).await.unwrap().unwrap().usable());
        assert!(use_once(&db, id).await);
        assert!(!use_once(&db, id).await, "used up");
        assert!(!get_invite(&db, id).await.unwrap().unwrap().usable());

        let old = create_invite(
            &db,
            &NewInvite {
                token_hash: b"old",
                created_by: admin,
                email: None,
                note: "",
                role: RoleRef::Id(default_role),
                library_access: LibraryAccess::Role,
                library_ids: &[],
                max_uses: 1,
                expires_at: now_ms() - 1,
            },
            Permissions::ALL,
        )
        .await
        .unwrap();
        assert!(!use_once(&db, old).await, "expired");

        // An invite can't name a missing role or library, reach past the cap, or give the
        // Admin role a library list.
        let attempt = |role: RoleRef, access: LibraryAccess, libraries: &'static [i64], cap| {
            let db = db.clone();
            async move {
                let e = create_invite(
                    &db,
                    &NewInvite {
                        token_hash: b"no",
                        created_by: admin,
                        email: None,
                        note: "",
                        role,
                        library_access: access,
                        library_ids: libraries,
                        max_uses: 1,
                        expires_at: now_ms() + 60_000,
                    },
                    cap,
                )
                .await
                .unwrap_err();
                match e {
                    DbError::Refused(r) => r,
                    other => panic!("expected a refusal, got {other}"),
                }
            }
        };
        let all = Permissions::ALL;
        assert_eq!(
            attempt(RoleRef::Id(9999), LibraryAccess::Role, &[], all).await,
            Refusal::RoleNotFound
        );
        assert_eq!(
            attempt(
                BuiltinRole::Default.into(),
                LibraryAccess::Own,
                &[9999],
                all
            )
            .await,
            Refusal::UnknownLibrary(9999)
        );
        assert!(matches!(
            attempt(
                BuiltinRole::Admin.into(),
                LibraryAccess::Role,
                &[],
                Permissions::NONE
            )
            .await,
            Refusal::Escalation(_)
        ));
        assert_eq!(
            attempt(BuiltinRole::Admin.into(), LibraryAccess::Own, &[], all).await,
            Refusal::FullAccessRole
        );
        assert_eq!(list_invites(&db).await.unwrap().len(), 2);
        users::delete(&db, admin).await.unwrap();
        assert_eq!(
            get_invite(&db, id).await.unwrap().unwrap().created_by,
            None,
            "kept after its creator is deleted"
        );
        assert!(delete_invite(&db, id).await.unwrap());
        assert!(find_invite(&db, b"tok").await.unwrap().is_none());
    }

    /// Claims a link to `email` with `token` as its hash; none of the earlier ones is recent.
    async fn claim(
        db: &Db,
        user_id: i64,
        purpose: EmailPurpose,
        token: &str,
        email: &str,
        resend_after_ms: i64,
    ) -> Option<i64> {
        claim_email_token(
            db,
            &NewEmailToken {
                user_id,
                purpose,
                token_hash: token.as_bytes(),
                email,
                expires_at: now_ms() + 60_000,
            },
            resend_after_ms,
            Permissions::ALL,
        )
        .await
        .unwrap()
    }

    async fn take(db: &Db, purpose: EmailPurpose, token: &str) -> Option<EmailToken> {
        let mut tx = db.pool().begin().await.unwrap();
        let taken = take_token(&mut tx, purpose, token.as_bytes()).await;
        tx.commit().await.unwrap();
        taken.unwrap()
    }

    #[tokio::test]
    async fn email_tokens_are_single_use_and_replace_older_ones() {
        use EmailPurpose::{ResetPassword, VerifyEmail};
        let db = test_support::db().await;
        let user = test_support::user(&db, "sam", BuiltinRole::Default).await;
        // No link is recent: the limit is in the next test.
        let claim =
            async |purpose, token: &str| claim(&db, user, purpose, token, "s@x", -1).await.unwrap();
        claim(ResetPassword, "a").await;
        let b = claim(ResetPassword, "b").await;
        claim(VerifyEmail, "v").await;
        email_token_sent(&db, b).await.unwrap();
        assert_eq!(
            take(&db, ResetPassword, "a").await,
            None,
            "replaced by the newer link"
        );
        assert_eq!(take(&db, VerifyEmail, "b").await, None, "wrong purpose");
        // One that couldn't be sent replaces nothing.
        let failed = claim(ResetPassword, "c").await;
        drop_email_token(&db, failed).await.unwrap();
        claim(ResetPassword, "being sent").await;
        let token = take(&db, ResetPassword, "b").await.unwrap();
        assert_eq!((token.user_id, token.email.as_str()), (user, "s@x"));
        for gone in ["b", "c", "being sent"] {
            assert_eq!(take(&db, ResetPassword, gone).await, None, "{gone}");
        }
        assert!(take(&db, VerifyEmail, "v").await.is_some());

        claim(VerifyEmail, "old").await;
        sqlx::query("UPDATE email_tokens SET expires_at = 1")
            .execute(db.pool())
            .await
            .unwrap();
        assert_eq!(take(&db, VerifyEmail, "old").await, None, "expired");
        assert_eq!(delete_expired_email_tokens(&db).await.unwrap(), 1);
    }

    #[tokio::test]
    async fn a_link_goes_out_once_per_window() {
        use EmailPurpose::{ResetPassword, VerifyEmail};
        let db = test_support::db().await;
        let sam = test_support::user(&db, "sam", BuiltinRole::Default).await;
        let eve = test_support::user(&db, "eve", BuiltinRole::Default).await;
        let mut n = 0;
        let mut claim = async |user, purpose, email: &str| {
            n += 1;
            claim(&db, user, purpose, &format!("t{n}"), email, 60_000).await
        };
        // Confirmations: per address. A sent one keeps the others' limits.
        assert!(claim(sam, VerifyEmail, "typo@x").await.is_some());
        let right = claim(sam, VerifyEmail, "sam@x").await.unwrap();
        email_token_sent(&db, right).await.unwrap();
        assert_eq!(claim(sam, VerifyEmail, "TYPO@x").await, None);
        assert_eq!(claim(sam, VerifyEmail, "sam@x").await, None);
        assert!(claim(eve, VerifyEmail, "sam@x").await.is_some());
        // Resets: per account.
        let reset = claim(sam, ResetPassword, "sam@x").await.unwrap();
        assert_eq!(claim(sam, ResetPassword, "other@x").await, None);
        drop_email_token(&db, reset).await.unwrap();
        assert!(claim(sam, ResetPassword, "other@x").await.is_some());
    }

    #[tokio::test]
    async fn totp_recovery_codes_and_passkeys() {
        let db = test_support::db().await;
        let user = test_support::user(&db, "riley", BuiltinRole::Default).await;
        assert!(begin_totp(&db, user, b"secret1").await.unwrap());
        assert!(
            begin_totp(&db, user, b"secret2").await.unwrap(),
            "restart setup"
        );
        assert!(!users::get(&db, user).await.unwrap().unwrap().has_mfa());
        assert!(
            enable_totp(&db, user, &[b"c1".to_vec(), b"c2".to_vec()])
                .await
                .unwrap()
        );
        assert!(!enable_totp(&db, user, &[]).await.unwrap(), "already on");
        assert!(
            !begin_totp(&db, user, b"other").await.unwrap(),
            "can't replace"
        );
        let totp = totp(&db, user).await.unwrap().unwrap();
        assert_eq!(totp.secret, b"secret2");
        assert!(users::get(&db, user).await.unwrap().unwrap().totp_enabled);

        assert!(use_totp_step(&db, user, 100).await.unwrap());
        assert!(!use_totp_step(&db, user, 100).await.unwrap(), "replay");
        assert!(!use_totp_step(&db, user, 99).await.unwrap(), "older step");

        assert_eq!(recovery_codes_left(&db, user).await.unwrap(), 2);
        assert!(use_recovery_code(&db, user, b"c1").await.unwrap());
        assert!(!use_recovery_code(&db, user, b"c1").await.unwrap());
        assert_eq!(recovery_codes_left(&db, user).await.unwrap(), 1);

        let id = add_passkey(&db, user, b"cred", "truckbed.example", "Phone", "{}")
            .await
            .unwrap();
        assert!(
            add_passkey(&db, user, b"cred", "truckbed.example", "Dup", "{}")
                .await
                .unwrap_err()
                .is_unique_violation()
        );
        assert_eq!(users::get(&db, user).await.unwrap().unwrap().passkeys, 1);
        passkey_used(&db, id, Some("{\"n\":1}")).await.unwrap();
        let key = passkey_by_credential(&db, b"cred").await.unwrap().unwrap();
        assert_eq!(key.credential, "{\"n\":1}");
        assert!(key.last_used_at.is_some());
        let other = test_support::user(&db, "eve", BuiltinRole::Default).await;
        assert!(!rename_passkey(&db, other, id, "Mine").await.unwrap());
        assert!(rename_passkey(&db, user, id, "Pixel").await.unwrap());
        assert!(!delete_passkey(&db, other, id).await.unwrap(), "not eve's");

        assert!(reset_mfa(&db, user, Permissions::ALL).await.unwrap());
        let after = users::get(&db, user).await.unwrap().unwrap();
        assert!(!after.has_mfa());
        assert_eq!(recovery_codes_left(&db, user).await.unwrap(), 0);
        assert!(disable_totp(&db, user).await.is_ok());
    }
}
