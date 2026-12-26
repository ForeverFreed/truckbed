//! `users` and `user_library_access`.
//!
//! Writes that depend on stored state (the last-admin guard, what an account's role allows,
//! whether a role exists) read and write inside one `BEGIN IMMEDIATE` transaction.

use sqlx::{AssertSqlSafe, FromRow, Sqlite, Transaction};
use truckbed_core::model::{BuiltinRole, LibraryAccess, Permission, Permissions, SettingsArea};

use crate::roles::{self, ManagesRow, RoleRef, manages_columns};
use crate::{Db, DbError, Refusal, Result, now_ms, parse_enum};

#[derive(Debug, Clone, PartialEq)]
pub struct User {
    pub id: i64,
    pub username: String,
    pub display_name: String,
    /// The account's role.
    pub role_id: i64,
    pub role_name: String,
    /// Which built-in role that is, if it is one.
    pub builtin: Option<BuiltinRole>,
    /// What the role lets the user manage.
    pub permissions: Permissions,
    /// The role shows file details (size, bitrate, codecs).
    pub file_details: bool,
    /// The role gives its accounts playlists.
    pub playlists: bool,
    /// Where the libraries come from: the role, the role plus `own_library_ids`, or only
    /// `own_library_ids`.
    pub library_access: LibraryAccess,
    /// The user's own library list, whether or not `library_access` uses it.
    pub own_library_ids: Vec<i64>,
    /// What the user can see, after combining the role and `library_access`: every library
    /// (including ones added later)...
    pub all_libraries: bool,
    /// ...or these, sorted. Only meaningful when `all_libraries` is false.
    pub library_ids: Vec<i64>,
    pub disabled: bool,
    pub created_at: i64,
    /// The account's last signed-in request (written at most once a minute) or sign-in;
    /// `None` if it was never used. Signing its devices out keeps it.
    pub last_active_at: Option<i64>,
    /// When the profile picture was last set; `None` without one. Doubles as its version.
    pub avatar_at: Option<i64>,
    /// Address for password resets and invitations.
    pub email: Option<String>,
    /// The owner of `email` confirmed it (or an admin set it).
    pub email_verified: bool,
    /// An authenticator app is set up (two-step sign-in).
    pub totp_enabled: bool,
    /// Number of registered passkeys.
    pub passkeys: i64,
    /// Signed up and hasn't confirmed their email address yet: can't sign in.
    pub awaiting_email: bool,
}

impl User {
    /// In the built-in Admin role.
    pub fn is_admin(&self) -> bool {
        self.builtin == Some(BuiltinRole::Admin)
    }

    /// The user's role holds this permission.
    pub fn can(&self, permission: Permission) -> bool {
        self.permissions.has(permission)
    }

    /// The user's role holds this part of the server's settings.
    pub fn holds(&self, area: SettingsArea) -> bool {
        self.permissions.settings.has(area)
    }

    pub fn can_access_library(&self, library_id: i64) -> bool {
        self.all_libraries || self.library_ids.contains(&library_id)
    }

    /// Signing in takes more than a password: an authenticator app or a passkey is set up.
    pub fn has_mfa(&self) -> bool {
        self.totp_enabled || self.passkeys > 0
    }
}

#[derive(Debug, Clone)]
pub struct NewUser {
    pub username: String,
    pub display_name: String,
    pub password_hash: String,
    pub role: RoleRef,
    pub library_access: LibraryAccess,
    /// The user's own library list.
    pub library_ids: Vec<i64>,
    pub email: Option<String>,
    pub email_verified: bool,
}

/// Fields to change; `None` leaves a field as is. A new password, or another address than the
/// account has, ends its reset links.
#[derive(Debug, Clone, Default)]
pub struct UserUpdate {
    pub display_name: Option<String>,
    pub password_hash: Option<String>,
    pub role: Option<RoleRef>,
    /// Left out while the role changes to one with full library access, it becomes
    /// [`LibraryAccess::Role`].
    pub library_access: Option<LibraryAccess>,
    /// Replaces the user's own library list.
    pub library_ids: Option<Vec<i64>>,
    pub disabled: Option<bool>,
    /// `Some(None)` removes the address. A changed address is unverified unless
    /// `email_verified` says otherwise.
    pub email: Option<Option<String>>,
    pub email_verified: Option<bool>,
    /// Whether the account waits for its owner to confirm their email address before it
    /// can sign in.
    pub awaiting_email: Option<bool>,
}

#[derive(FromRow)]
struct UserRow {
    id: i64,
    username: String,
    display_name: String,
    role_id: i64,
    role_name: String,
    role_all_libraries: bool,
    file_details: bool,
    playlists: bool,
    #[sqlx(flatten)]
    manages: ManagesRow,
    library_access: String,
    disabled: bool,
    created_at: i64,
    last_active_at: Option<i64>,
    avatar_at: Option<i64>,
    email: Option<String>,
    email_verified: bool,
    totp_enabled: bool,
    passkeys: i64,
    awaiting_email: bool,
}

/// A user row with its role's settings, read in one query.
const SELECT: &str = concat!(
    "SELECT users.id, users.username, users.display_name, users.role_id,
    r.name AS role_name, r.all_libraries AS role_all_libraries, r.file_details,
    r.playlists, ",
    manages_columns!("r"),
    ", users.library_access, users.disabled, users.created_at, users.last_active_at,
    (SELECT updated_at FROM user_avatars a WHERE a.user_id = users.id) AS avatar_at,
    users.email, users.email_verified,
    EXISTS (SELECT 1 FROM user_totp t WHERE t.user_id = users.id AND t.enabled_at IS NOT NULL)
        AS totp_enabled,
    (SELECT COUNT(*) FROM passkeys p WHERE p.user_id = users.id) AS passkeys,
    users.awaiting_email
    FROM users JOIN roles r ON r.id = users.role_id"
);

async fn hydrate(db: &Db, row: UserRow) -> Result<User> {
    let permissions = row.manages.permissions()?;
    let builtin = row.manages.builtin()?;
    let library_access: LibraryAccess = parse_enum(&row.library_access)?;
    let own_library_ids: Vec<i64> = sqlx::query_scalar(
        "SELECT library_id FROM user_library_access WHERE user_id = ? ORDER BY library_id",
    )
    .bind(row.id)
    .fetch_all(db.pool())
    .await?;
    let full = roles::full_library_access(builtin, permissions);
    // The role's list is only read when it decides something.
    let role_library_ids: Vec<i64> =
        if full || row.role_all_libraries || library_access == LibraryAccess::Own {
            Vec::new()
        } else {
            sqlx::query_scalar("SELECT library_id FROM role_library_access WHERE role_id = ?")
                .bind(row.role_id)
                .fetch_all(db.pool())
                .await?
        };
    let (all_libraries, library_ids) = roles::effective_access(
        full,
        row.role_all_libraries,
        &role_library_ids,
        library_access,
        &own_library_ids,
    );
    Ok(User {
        id: row.id,
        username: row.username,
        display_name: row.display_name,
        role_id: row.role_id,
        role_name: row.role_name,
        builtin,
        permissions,
        file_details: row.file_details,
        playlists: row.playlists,
        library_access,
        own_library_ids,
        all_libraries,
        library_ids,
        disabled: row.disabled,
        created_at: row.created_at,
        last_active_at: row.last_active_at,
        avatar_at: row.avatar_at,
        email: row.email,
        email_verified: row.email_verified,
        totp_enabled: row.totp_enabled,
        passkeys: row.passkeys,
        awaiting_email: row.awaiting_email,
    })
}

async fn replace_own_libraries(
    tx: &mut Transaction<'_, Sqlite>,
    user_id: i64,
    ids: &[i64],
) -> Result<()> {
    roles::check_libraries(tx, ids).await?;
    sqlx::query("DELETE FROM user_library_access WHERE user_id = ?")
        .bind(user_id)
        .execute(&mut **tx)
        .await?;
    for library_id in ids {
        sqlx::query(
            "INSERT OR IGNORE INTO user_library_access (user_id, library_id) VALUES (?, ?)",
        )
        .bind(user_id)
        .bind(library_id)
        .execute(&mut **tx)
        .await?;
    }
    Ok(())
}

/// Creates an account, with nothing held back: for sign-up and tests.
pub async fn create(db: &Db, new: &NewUser) -> Result<i64> {
    create_as(db, new, Permissions::ALL).await
}

/// Creates an account for someone whose role holds `cap`: a role with a permission or a
/// settings area beyond it is refused, and so is a library list for a role that always sees
/// every library.
pub async fn create_as(db: &Db, new: &NewUser, cap: Permissions) -> Result<i64> {
    let mut tx = db.pool().begin_with("BEGIN IMMEDIATE").await?;
    let id = insert(&mut tx, new, cap, false).await?;
    tx.commit().await?;
    Ok(id)
}

/// Creates the server's first account. `None`, with nothing written, when any account
/// exists already.
pub async fn create_first(db: &Db, new: &NewUser) -> Result<Option<i64>> {
    let mut tx = db.pool().begin_with("BEGIN IMMEDIATE").await?;
    let any: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM users)")
        .fetch_one(&mut *tx)
        .await?;
    if any {
        return Ok(None);
    }
    let id = insert(&mut tx, new, Permissions::ALL, false).await?;
    tx.commit().await?;
    Ok(Some(id))
}

/// What a sign-up adds to creating an account.
#[derive(Debug, Clone, Copy, Default)]
pub struct Signup {
    /// The invite followed: one of its uses is counted with the account, or the account
    /// isn't created ([`Refusal::InviteUnusable`]).
    pub invite_id: Option<i64>,
    /// The account waits for its owner to confirm their email address.
    pub awaiting_email: bool,
}

/// Creates an account by sign-up: the invite's use and the account are written together.
pub async fn create_signup(db: &Db, new: &NewUser, signup: Signup) -> Result<i64> {
    let mut tx = db.pool().begin_with("BEGIN IMMEDIATE").await?;
    if let Some(invite) = signup.invite_id
        && !crate::accounts::use_invite(&mut tx, invite).await?
    {
        return Err(Refusal::InviteUnusable.into());
    }
    let id = insert(&mut tx, new, Permissions::ALL, signup.awaiting_email).await?;
    tx.commit().await?;
    Ok(id)
}

/// Inserts an account inside the caller's transaction, under `cap` (see [`create_as`]).
async fn insert(
    tx: &mut Transaction<'_, Sqlite>,
    new: &NewUser,
    cap: Permissions,
    awaiting_email: bool,
) -> Result<i64> {
    let now = now_ms();
    let role = roles::resolve(tx, new.role)
        .await?
        .ok_or(Refusal::RoleNotFound)?;
    if !cap.covers(role.manages.permissions()?) {
        return Err(Refusal::Escalation(
            "you can't give an account a role with a permission or settings area your own role \
             doesn't have",
        )
        .into());
    }
    if role.manages.full_library_access()? && new.library_access != LibraryAccess::Role {
        return Err(Refusal::FullAccessRole.into());
    }
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO users (username, display_name, password_hash, role_id, library_access,
             email, email_verified, awaiting_email, created_at, updated_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?) RETURNING id",
    )
    .bind(&new.username)
    .bind(&new.display_name)
    .bind(&new.password_hash)
    .bind(role.id)
    .bind(new.library_access.as_str())
    .bind(&new.email)
    .bind(new.email.is_some() && new.email_verified)
    .bind(awaiting_email)
    .bind(now)
    .bind(now)
    .fetch_one(&mut **tx)
    .await
    .map_err(|e| match e {
        sqlx::Error::Database(d) if d.is_unique_violation() => {
            DbError::from(if d.message().contains("email") {
                Refusal::EmailTaken
            } else {
                Refusal::UsernameTaken
            })
        }
        e => e.into(),
    })?;
    replace_own_libraries(tx, id, &new.library_ids).await?;
    Ok(id)
}

pub async fn get(db: &Db, id: i64) -> Result<Option<User>> {
    let row: Option<UserRow> =
        sqlx::query_as(AssertSqlSafe(format!("{SELECT} WHERE users.id = ?")))
            .bind(id)
            .fetch_optional(db.pool())
            .await?;
    match row {
        Some(row) => Ok(Some(hydrate(db, row).await?)),
        None => Ok(None),
    }
}

/// The user plus their password hash, for login. Username matching is case-insensitive.
pub async fn get_for_login(db: &Db, username: &str) -> Result<Option<(User, String)>> {
    let row: Option<(i64, String)> =
        sqlx::query_as("SELECT id, password_hash FROM users WHERE username = ?")
            .bind(username)
            .fetch_optional(db.pool())
            .await?;
    let Some((id, hash)) = row else {
        return Ok(None);
    };
    Ok(get(db, id).await?.map(|user| (user, hash)))
}

/// The user with this (verified or not) email address, case-insensitive.
pub async fn find_by_email(db: &Db, email: &str) -> Result<Option<User>> {
    let id: Option<i64> = sqlx::query_scalar("SELECT id FROM users WHERE email = ?")
        .bind(email)
        .fetch_optional(db.pool())
        .await?;
    match id {
        Some(id) => get(db, id).await,
        None => Ok(None),
    }
}

/// The user passkeys know by this handle.
pub async fn find_by_webauthn_id(db: &Db, handle: &str) -> Result<Option<User>> {
    let id: Option<i64> = sqlx::query_scalar("SELECT id FROM users WHERE webauthn_id = ?")
        .bind(handle)
        .fetch_optional(db.pool())
        .await?;
    match id {
        Some(id) => get(db, id).await,
        None => Ok(None),
    }
}

/// The user's passkey handle, set to `new` if they have none yet. Returns the stored one.
pub async fn webauthn_id(db: &Db, id: i64, new: &str) -> Result<String> {
    sqlx::query("UPDATE users SET webauthn_id = ? WHERE id = ? AND webauthn_id IS NULL")
        .bind(new)
        .bind(id)
        .execute(db.pool())
        .await?;
    Ok(
        sqlx::query_scalar("SELECT webauthn_id FROM users WHERE id = ?")
            .bind(id)
            .fetch_one(db.pool())
            .await?,
    )
}

pub async fn password_hash(db: &Db, id: i64) -> Result<Option<String>> {
    Ok(
        sqlx::query_scalar("SELECT password_hash FROM users WHERE id = ?")
            .bind(id)
            .fetch_optional(db.pool())
            .await?,
    )
}

pub async fn list(db: &Db) -> Result<Vec<User>> {
    hydrate_all(
        db,
        sqlx::query_as(AssertSqlSafe(format!(
            "{SELECT} ORDER BY users.username COLLATE NOCASE"
        )))
        .fetch_all(db.pool())
        .await?,
    )
    .await
}

/// The accounts inactive for at least `months` calendar months (UTC) before `now`: last
/// active at or before that point, or, never active, made at or before it.
pub async fn list_inactive(db: &Db, months: u32, now: i64) -> Result<Vec<User>> {
    hydrate_all(
        db,
        sqlx::query_as(AssertSqlSafe(format!(
            "{SELECT}
             WHERE COALESCE(users.last_active_at, users.created_at)
                 <= CAST(strftime('%s', ? / 1000, 'unixepoch', ?) AS INTEGER) * 1000 + ? % 1000
             ORDER BY users.username COLLATE NOCASE"
        )))
        .bind(now)
        .bind(format!("-{months} months"))
        .bind(now)
        .fetch_all(db.pool())
        .await?,
    )
    .await
}

async fn hydrate_all(db: &Db, rows: Vec<UserRow>) -> Result<Vec<User>> {
    let mut users = Vec::with_capacity(rows.len());
    for row in rows {
        users.push(hydrate(db, row).await?);
    }
    Ok(users)
}

pub async fn count(db: &Db) -> Result<i64> {
    Ok(sqlx::query_scalar("SELECT COUNT(*) FROM users")
        .fetch_one(db.pool())
        .await?)
}

/// What the guards read about an account before it changes.
#[derive(FromRow)]
struct Guarded {
    disabled: bool,
    email: Option<String>,
    #[sqlx(flatten)]
    manages: ManagesRow,
}

async fn guarded(tx: &mut Transaction<'_, Sqlite>, id: i64) -> Result<Option<Guarded>> {
    Ok(sqlx::query_as(concat!(
        "SELECT users.disabled, users.email, ",
        manages_columns!("r"),
        " FROM users JOIN roles r ON r.id = users.role_id WHERE users.id = ?"
    ))
    .bind(id)
    .fetch_optional(&mut **tx)
    .await?)
}

/// Why nobody acts on an account that can do more than they can.
pub const OUT_OF_REACH: &str =
    "this account's role has a permission or settings area your own role doesn't have";

/// Whether account `id` exists, for a write about it by someone whose role holds `cap`.
/// Refused when the account's role has a permission or a settings area beyond `cap`. Runs
/// inside the write's own transaction, begun `IMMEDIATE`: the role can't change in between.
pub(crate) async fn in_reach(
    tx: &mut Transaction<'_, Sqlite>,
    id: i64,
    cap: Permissions,
) -> Result<bool> {
    match guarded(tx, id).await? {
        None => Ok(false),
        Some(account) if cap.covers(account.manages.permissions()?) => Ok(true),
        Some(_) => Err(Refusal::Escalation(OUT_OF_REACH).into()),
    }
}

/// Fails with [`Refusal::LastAdmin`] unless an enabled account other than `id` is in the
/// built-in Admin role. Runs inside the transaction that then takes `id` out of that set.
async fn another_admin_stays(tx: &mut Transaction<'_, Sqlite>, id: i64) -> Result<()> {
    let another: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM users JOIN roles r ON r.id = users.role_id
             WHERE r.builtin = 'admin' AND users.disabled = 0 AND users.id <> ?)",
    )
    .bind(id)
    .fetch_one(&mut **tx)
    .await?;
    if another {
        Ok(())
    } else {
        Err(Refusal::LastAdmin.into())
    }
}

/// Changes an account, with nothing held back but the last-admin guard: for the account's
/// own profile and for tests. `false` when there is no such account.
pub async fn update(db: &Db, id: i64, update: &UserUpdate) -> Result<bool> {
    update_as(db, id, update, Permissions::ALL).await
}

/// Changes an account for someone whose role holds `cap`; `false` when there is no such
/// account. Refused, with nothing changed:
/// * when the account's role, or the role it would get, has a permission or a settings area
///   beyond `cap`;
/// * when it would leave no enabled account in the built-in Admin role;
/// * when it gives a library list to an account whose role always sees every library.
pub async fn update_as(db: &Db, id: i64, update: &UserUpdate, cap: Permissions) -> Result<bool> {
    let mut tx = db.pool().begin_with("BEGIN IMMEDIATE").await?;
    let Some(existing) = guarded(&mut tx, id).await? else {
        return Ok(false);
    };
    if !cap.covers(existing.manages.permissions()?) {
        return Err(Refusal::Escalation(
            "you can't change an account whose role has a permission or settings area your own \
             role doesn't have",
        )
        .into());
    }
    let is_admin = existing.manages.builtin()? == Some(BuiltinRole::Admin);
    let new_role = match update.role {
        Some(role) => Some(
            roles::resolve(&mut tx, role)
                .await?
                .ok_or(Refusal::RoleNotFound)?,
        ),
        None => None,
    };
    let (admin_after, full_after) = match &new_role {
        Some(role) => {
            if !cap.covers(role.manages.permissions()?) {
                return Err(Refusal::Escalation(
                    "you can't give an account a role with a permission or settings area your \
                     own role doesn't have",
                )
                .into());
            }
            (
                role.manages.builtin()? == Some(BuiltinRole::Admin),
                role.manages.full_library_access()?,
            )
        }
        None => (is_admin, existing.manages.full_library_access()?),
    };
    let disabled_after = update.disabled.unwrap_or(existing.disabled);
    if is_admin && !existing.disabled && (!admin_after || disabled_after) {
        another_admin_stays(&mut tx, id).await?;
    }
    let library_access = match update.library_access {
        Some(mode) if full_after && mode != LibraryAccess::Role => {
            return Err(Refusal::FullAccessRole.into());
        }
        Some(mode) => Some(mode),
        None if full_after && new_role.is_some() => Some(LibraryAccess::Role),
        None => None,
    };
    sqlx::query(
        "UPDATE users SET
            display_name  = COALESCE(?, display_name),
            password_hash = COALESCE(?, password_hash),
            role_id       = COALESCE(?, role_id),
            library_access = COALESCE(?, library_access),
            disabled      = COALESCE(?, disabled),
            email_verified = CASE
                WHEN ? THEN COALESCE(?, 0)
                ELSE COALESCE(?, email_verified) END,
            email         = CASE WHEN ? THEN ? ELSE email END,
            awaiting_email = COALESCE(?, awaiting_email),
            updated_at    = ?
         WHERE id = ?",
    )
    .bind(&update.display_name)
    .bind(&update.password_hash)
    .bind(new_role.as_ref().map(|r| r.id))
    .bind(library_access.map(LibraryAccess::as_str))
    .bind(update.disabled)
    .bind(update.email.is_some())
    .bind(update.email_verified)
    .bind(update.email_verified)
    .bind(update.email.is_some())
    .bind(update.email.clone().flatten())
    .bind(update.awaiting_email)
    .bind(now_ms())
    .bind(id)
    .execute(&mut *tx)
    .await
    .map_err(|e| match e {
        sqlx::Error::Database(d) if d.is_unique_violation() => DbError::from(Refusal::EmailTaken),
        e => e.into(),
    })?;
    // A reset link was for the password there was, at the address there was.
    let lower = |address: &Option<String>| address.as_deref().map(str::to_ascii_lowercase);
    let new_address = update
        .email
        .as_ref()
        .is_some_and(|new| lower(new) != lower(&existing.email));
    if update.password_hash.is_some() || new_address {
        crate::accounts::end_reset_links(&mut tx, id).await?;
    }
    if let Some(library_ids) = &update.library_ids {
        replace_own_libraries(&mut tx, id, library_ids).await?;
    }
    tx.commit().await?;
    Ok(true)
}

/// A user's profile picture (JPEG) and when it was set.
pub async fn avatar(db: &Db, id: i64) -> Result<Option<(Vec<u8>, i64)>> {
    Ok(
        sqlx::query_as("SELECT image, updated_at FROM user_avatars WHERE user_id = ?")
            .bind(id)
            .fetch_optional(db.pool())
            .await?,
    )
}

/// Sets (`Some`) or removes (`None`) a user's profile picture.
pub async fn set_avatar(db: &Db, id: i64, image: Option<&[u8]>) -> Result<()> {
    match image {
        Some(image) => {
            sqlx::query(
                "INSERT INTO user_avatars (user_id, image, updated_at) VALUES (?, ?, ?)
                 ON CONFLICT (user_id) DO UPDATE SET image = excluded.image,
                     updated_at = excluded.updated_at",
            )
            .bind(id)
            .bind(image)
            .bind(now_ms())
            .execute(db.pool())
            .await?;
        }
        None => {
            sqlx::query("DELETE FROM user_avatars WHERE user_id = ?")
                .bind(id)
                .execute(db.pool())
                .await?;
        }
    }
    Ok(())
}

/// Deletes an account, with nothing held back but the last-admin guard. `false` when there
/// is no such account.
pub async fn delete(db: &Db, id: i64) -> Result<bool> {
    delete_as(db, id, Permissions::ALL).await
}

/// Deletes an account for someone whose role holds `cap`; `false` when there is no such
/// account. Refused when its role has a permission or a settings area beyond `cap`, and when it
/// is the last enabled account in the built-in Admin role.
pub async fn delete_as(db: &Db, id: i64, cap: Permissions) -> Result<bool> {
    let mut tx = db.pool().begin_with("BEGIN IMMEDIATE").await?;
    let Some(existing) = guarded(&mut tx, id).await? else {
        return Ok(false);
    };
    if !cap.covers(existing.manages.permissions()?) {
        return Err(Refusal::Escalation(
            "you can't delete an account whose role has a permission or settings area your own \
             role doesn't have",
        )
        .into());
    }
    if existing.manages.builtin()? == Some(BuiltinRole::Admin) && !existing.disabled {
        another_admin_stays(&mut tx, id).await?;
    }
    sqlx::query("DELETE FROM users WHERE id = ?")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support;
    use truckbed_core::model::{LibraryKind, SettingsAreas};

    #[tokio::test]
    async fn sign_up_uses_the_invite_with_the_account() {
        let db = test_support::db().await;
        let admin = test_support::user(&db, "admin", BuiltinRole::Admin).await;
        let invite = crate::accounts::create_invite(
            &db,
            &crate::accounts::NewInvite {
                token_hash: b"tok",
                created_by: admin,
                email: None,
                note: "",
                role: BuiltinRole::Default.into(),
                library_access: LibraryAccess::Role,
                library_ids: &[],
                max_uses: 1,
                expires_at: now_ms() + 60_000,
            },
            Permissions::ALL,
        )
        .await
        .unwrap();
        let signup = Signup {
            invite_id: Some(invite),
            awaiting_email: true,
        };
        let uses = |db: Db| async move {
            crate::accounts::get_invite(&db, invite)
                .await
                .unwrap()
                .unwrap()
                .uses
        };

        // A taken username creates nothing and leaves the invite's use.
        let taken = create_signup(&db, &test_support::new_user("admin"), signup).await;
        assert!(matches!(
            taken.unwrap_err(),
            DbError::Refused(Refusal::UsernameTaken)
        ));
        assert_eq!(uses(db.clone()).await, 0);

        let id = create_signup(&db, &test_support::new_user("sam"), signup)
            .await
            .unwrap();
        assert!(get(&db, id).await.unwrap().unwrap().awaiting_email);
        assert_eq!(uses(db.clone()).await, 1);

        // Used up: no account.
        let refused = create_signup(&db, &test_support::new_user("kim"), signup).await;
        assert!(matches!(
            refused,
            Err(DbError::Refused(Refusal::InviteUnusable))
        ));
        assert_eq!(count(&db).await.unwrap(), 2);
    }

    #[tokio::test]
    async fn only_the_first_account_is_created_first() {
        let db = test_support::db().await;
        let first = create_first(&db, &test_support::new_user("one")).await;
        assert!(first.unwrap().is_some());
        let second = create_first(&db, &test_support::new_user("two")).await;
        assert_eq!(second.unwrap(), None);
        assert_eq!(count(&db).await.unwrap(), 1);
    }

    #[tokio::test]
    async fn create_get_update_delete() {
        let db = test_support::db().await;
        let lib = test_support::library(&db, LibraryKind::Movies).await;
        let id = create(
            &db,
            &NewUser {
                display_name: "Alice A".into(),
                password_hash: "h1".into(),
                library_access: LibraryAccess::Own,
                library_ids: vec![lib],
                ..test_support::new_user("Alice")
            },
        )
        .await
        .unwrap();

        let user = get(&db, id).await.unwrap().unwrap();
        assert_eq!(user.library_ids, vec![lib]);
        assert!(user.can_access_library(lib));
        assert!(!user.can_access_library(lib + 1));

        let (by_name, hash) = get_for_login(&db, "alice").await.unwrap().unwrap();
        assert_eq!(by_name.id, id, "username lookup is case-insensitive");
        assert_eq!(hash, "h1");

        let dup = create(
            &db,
            &NewUser {
                ..test_support::new_user("ALICE")
            },
        )
        .await
        .unwrap_err();
        assert!(matches!(dup, DbError::Refused(Refusal::UsernameTaken)));

        assert!(
            update(
                &db,
                id,
                &UserUpdate {
                    display_name: Some("Al".into()),
                    library_ids: Some(vec![]),
                    ..Default::default()
                },
            )
            .await
            .unwrap()
        );
        let user = get(&db, id).await.unwrap().unwrap();
        assert_eq!(user.display_name, "Al");
        assert!(user.library_ids.is_empty());
        assert_eq!(
            user.builtin,
            Some(BuiltinRole::Default),
            "untouched field kept"
        );
        assert_eq!(
            user.library_access,
            LibraryAccess::Own,
            "untouched field kept"
        );

        assert_eq!(user.avatar_at, None);
        set_avatar(&db, id, Some(b"jpeg")).await.unwrap();
        let (bytes, at) = avatar(&db, id).await.unwrap().unwrap();
        assert_eq!(bytes, b"jpeg");
        assert_eq!(get(&db, id).await.unwrap().unwrap().avatar_at, Some(at));
        set_avatar(&db, id, None).await.unwrap();
        assert!(avatar(&db, id).await.unwrap().is_none());
        set_avatar(&db, id, Some(b"again")).await.unwrap();

        // Email: set unverified, verify, remove; unique across users.
        update(
            &db,
            id,
            &UserUpdate {
                email: Some(Some("al@example.com".into())),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        let user = get(&db, id).await.unwrap().unwrap();
        assert_eq!(user.email.as_deref(), Some("al@example.com"));
        assert!(!user.email_verified);
        assert_eq!(
            find_by_email(&db, "AL@example.com")
                .await
                .unwrap()
                .unwrap()
                .id,
            id
        );
        update(
            &db,
            id,
            &UserUpdate {
                email_verified: Some(true),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert!(get(&db, id).await.unwrap().unwrap().email_verified);
        let other = test_support::user(&db, "bob", BuiltinRole::Default).await;
        let taken = update(
            &db,
            other,
            &UserUpdate {
                email: Some(Some("Al@Example.com".into())),
                ..Default::default()
            },
        )
        .await
        .unwrap_err();
        assert!(matches!(taken, DbError::Refused(Refusal::EmailTaken)));
        update(
            &db,
            id,
            &UserUpdate {
                email: Some(None),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        let user = get(&db, id).await.unwrap().unwrap();
        assert_eq!(user.email, None);
        assert!(!user.email_verified, "removing the address unverifies");
        assert!(!user.has_mfa());
        assert!(!user.awaiting_email);
        update(
            &db,
            id,
            &UserUpdate {
                awaiting_email: Some(true),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert!(get(&db, id).await.unwrap().unwrap().awaiting_email);
        let handle = webauthn_id(&db, id, "first").await.unwrap();
        assert_eq!(handle, "first");
        assert_eq!(
            webauthn_id(&db, id, "second").await.unwrap(),
            "first",
            "kept"
        );
        assert_eq!(
            find_by_webauthn_id(&db, "first").await.unwrap().unwrap().id,
            id
        );

        assert!(delete(&db, other).await.unwrap());
        assert!(delete(&db, id).await.unwrap());
        assert!(get(&db, id).await.unwrap().is_none());
        assert!(
            avatar(&db, id).await.unwrap().is_none(),
            "deleted with the user"
        );
    }

    fn refusal(e: DbError) -> Refusal {
        match e {
            DbError::Refused(r) => r,
            other => panic!("expected a refusal, got {other}"),
        }
    }

    async fn role(db: &Db, name: &str, permissions: Permissions, libraries: Option<&[i64]>) -> i64 {
        roles::create(
            db,
            &roles::NewRole {
                name: name.into(),
                all_libraries: libraries.is_none(),
                library_ids: libraries.unwrap_or_default().to_vec(),
                file_details: false,
                permissions,
                themes: Default::default(),
                languages: Default::default(),
                playlists: false,
                remote_streams: 0,
            },
            Permissions::ALL,
        )
        .await
        .unwrap()
    }

    #[tokio::test]
    async fn access_comes_from_the_role_and_the_library_mode() {
        let db = test_support::db().await;
        let a = test_support::library(&db, LibraryKind::Movies).await;
        let b = test_support::library(&db, LibraryKind::Movies).await;
        let c = test_support::library(&db, LibraryKind::Shows).await;
        let kids = role(&db, "Kids", Permissions::NONE, Some(&[a])).await;
        let id = create(
            &db,
            &NewUser {
                role: RoleRef::Id(kids),
                library_ids: vec![b],
                ..test_support::new_user("kid")
            },
        )
        .await
        .unwrap();

        // The role's libraries; the user's own list is stored but not used.
        let user = get(&db, id).await.unwrap().unwrap();
        assert_eq!((user.role_id, user.role_name.as_str()), (kids, "Kids"));
        assert_eq!(user.builtin, None);
        assert!(!user.file_details && !user.playlists && !user.permissions.any());
        assert_eq!(user.library_access, LibraryAccess::Role);
        assert_eq!(
            (user.all_libraries, user.library_ids.as_slice()),
            (false, &[a][..])
        );
        assert_eq!(user.own_library_ids, [b]);

        let mode = |mode| UserUpdate {
            library_access: Some(mode),
            ..Default::default()
        };
        update(&db, id, &mode(LibraryAccess::RolePlus))
            .await
            .unwrap();
        let user = get(&db, id).await.unwrap().unwrap();
        assert_eq!(
            (user.all_libraries, user.library_ids.as_slice()),
            (false, &[a, b][..])
        );
        assert!(user.can_access_library(b) && !user.can_access_library(c));

        update(&db, id, &mode(LibraryAccess::Own)).await.unwrap();
        let user = get(&db, id).await.unwrap().unwrap();
        assert_eq!(
            (user.all_libraries, user.library_ids.as_slice()),
            (false, &[b][..])
        );

        // The role's list changing reaches users on it, not users on their own list.
        let grow = roles::RoleUpdate {
            library_ids: Some(vec![a, c]),
            ..Default::default()
        };
        roles::update(&db, kids, &grow, Permissions::ALL)
            .await
            .unwrap();
        assert_eq!(get(&db, id).await.unwrap().unwrap().library_ids, [b]);
        update(&db, id, &mode(LibraryAccess::RolePlus))
            .await
            .unwrap();
        assert_eq!(get(&db, id).await.unwrap().unwrap().library_ids, [a, b, c]);
        let everything = roles::RoleUpdate {
            all_libraries: Some(true),
            ..Default::default()
        };
        roles::update(&db, kids, &everything, Permissions::ALL)
            .await
            .unwrap();
        let user = get(&db, id).await.unwrap().unwrap();
        assert!(user.all_libraries && user.can_access_library(c + 100));

        // A deleted library leaves both lists.
        crate::libraries::delete(&db, b).await.unwrap();
        assert!(
            get(&db, id)
                .await
                .unwrap()
                .unwrap()
                .own_library_ids
                .is_empty()
        );

        // A library that doesn't exist is refused, and nothing changes.
        let e = update(
            &db,
            id,
            &UserUpdate {
                display_name: Some("Changed".into()),
                library_ids: Some(vec![a, 9999]),
                ..Default::default()
            },
        )
        .await
        .unwrap_err();
        assert_eq!(refusal(e), Refusal::UnknownLibrary(9999));
        assert_eq!(get(&db, id).await.unwrap().unwrap().display_name, "kid");
        let e = create(
            &db,
            &NewUser {
                role: RoleRef::Id(9999),
                ..test_support::new_user("nobody")
            },
        )
        .await
        .unwrap_err();
        assert_eq!(refusal(e), Refusal::RoleNotFound);
        assert!(get_for_login(&db, "nobody").await.unwrap().is_none());
    }

    #[tokio::test]
    async fn roles_that_see_everything_take_no_library_list() {
        let db = test_support::db().await;
        let lib = test_support::library(&db, LibraryKind::Movies).await;
        let librarians = role(
            &db,
            "Librarians",
            Permissions::from_list(&[Permission::ManageLibraries]),
            Some(&[]),
        )
        .await;
        for role in [
            RoleRef::Builtin(BuiltinRole::Admin),
            RoleRef::Id(librarians),
        ] {
            let e = create(
                &db,
                &NewUser {
                    role,
                    library_access: LibraryAccess::Own,
                    ..test_support::new_user("x")
                },
            )
            .await
            .unwrap_err();
            assert_eq!(refusal(e), Refusal::FullAccessRole, "{role:?}");
        }
        let id = create(
            &db,
            &NewUser {
                library_access: LibraryAccess::Own,
                library_ids: vec![lib],
                ..test_support::new_user("sam")
            },
        )
        .await
        .unwrap();
        assert!(!get(&db, id).await.unwrap().unwrap().all_libraries);

        // Moved into such a role, the user sees everything and the mode goes back to the
        // role's; naming another mode in the same change is refused.
        let e = update(
            &db,
            id,
            &UserUpdate {
                role: Some(RoleRef::Id(librarians)),
                library_access: Some(LibraryAccess::RolePlus),
                ..Default::default()
            },
        )
        .await
        .unwrap_err();
        assert_eq!(refusal(e), Refusal::FullAccessRole);
        update(
            &db,
            id,
            &UserUpdate {
                role: Some(RoleRef::Id(librarians)),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        let user = get(&db, id).await.unwrap().unwrap();
        assert!(
            user.all_libraries,
            "a role that manages libraries sees them all"
        );
        assert_eq!(user.library_access, LibraryAccess::Role);
        let e = update(
            &db,
            id,
            &UserUpdate {
                library_access: Some(LibraryAccess::Own),
                ..Default::default()
            },
        )
        .await
        .unwrap_err();
        assert_eq!(refusal(e), Refusal::FullAccessRole);

        // A role that starts managing libraries pulls its users' modes back too.
        let other = create(
            &db,
            &NewUser {
                library_access: LibraryAccess::Own,
                ..test_support::new_user("pat")
            },
        )
        .await
        .unwrap();
        let default_role = get(&db, other).await.unwrap().unwrap().role_id;
        let grant = roles::RoleUpdate {
            permissions: Some(vec![Permission::ManageLibraries]),
            ..Default::default()
        };
        roles::update(&db, default_role, &grant, Permissions::ALL)
            .await
            .unwrap();
        let user = get(&db, other).await.unwrap().unwrap();
        assert!(user.all_libraries);
        assert_eq!(user.library_access, LibraryAccess::Role);
    }

    #[tokio::test]
    async fn the_last_enabled_admin_stays() {
        let db = test_support::db().await;
        let ada = test_support::user(&db, "ada", BuiltinRole::Admin).await;
        let user = test_support::user(&db, "bob", BuiltinRole::Default).await;
        let demote = UserUpdate {
            role: Some(BuiltinRole::Default.into()),
            ..Default::default()
        };
        let disable = UserUpdate {
            disabled: Some(true),
            ..Default::default()
        };

        for change in [&demote, &disable] {
            let e = update(&db, ada, change).await.unwrap_err();
            assert_eq!(refusal(e), Refusal::LastAdmin, "{change:?}");
        }
        let e = delete(&db, ada).await.unwrap_err();
        assert_eq!(refusal(e), Refusal::LastAdmin);
        let still = get(&db, ada).await.unwrap().unwrap();
        assert!(still.is_admin() && !still.disabled);
        // Changes that keep her an enabled admin go through.
        let rename = UserUpdate {
            display_name: Some("Ada L".into()),
            role: Some(BuiltinRole::Admin.into()),
            disabled: Some(false),
            ..Default::default()
        };
        assert!(update(&db, ada, &rename).await.unwrap());

        // A disabled second admin doesn't count.
        let grace = test_support::user(&db, "grace", BuiltinRole::Admin).await;
        assert!(update(&db, grace, &disable).await.unwrap());
        let e = update(&db, ada, &demote).await.unwrap_err();
        assert_eq!(refusal(e), Refusal::LastAdmin);
        // ...and can be deleted or demoted herself, being no enabled admin.
        assert!(update(&db, grace, &demote).await.unwrap());

        // With a second enabled admin, one of the two can go, not both.
        let promote = UserUpdate {
            role: Some(BuiltinRole::Admin.into()),
            ..Default::default()
        };
        assert!(update(&db, user, &promote).await.unwrap());
        assert!(update(&db, ada, &demote).await.unwrap());
        let e = delete(&db, user).await.unwrap_err();
        assert_eq!(refusal(e), Refusal::LastAdmin);
        assert!(
            !update(&db, 9999, &demote).await.unwrap(),
            "no such account"
        );
        assert!(!delete(&db, 9999).await.unwrap());
    }

    #[tokio::test]
    async fn a_cap_stops_changes_beyond_it() {
        let db = test_support::db().await;
        let users_only = Permissions::from_list(&[Permission::ManageUsers]);
        let ops = role(
            &db,
            "Ops",
            Permissions {
                settings: SettingsAreas::ALL,
                ..Permissions::NONE
            },
            None,
        )
        .await;
        let helpers = role(&db, "Helpers", users_only, None).await;
        test_support::user(&db, "ada", BuiltinRole::Admin).await;
        let admin = test_support::user(&db, "grace", BuiltinRole::Admin).await;
        let op = create(
            &db,
            &NewUser {
                role: RoleRef::Id(ops),
                ..test_support::new_user("op")
            },
        )
        .await
        .unwrap();
        let plain = test_support::user(&db, "bob", BuiltinRole::Default).await;

        // Creating into a role beyond the cap.
        for role in [RoleRef::Id(ops), RoleRef::Builtin(BuiltinRole::Admin)] {
            let new = NewUser {
                role,
                ..test_support::new_user("new")
            };
            let e = create_as(&db, &new, users_only).await.unwrap_err();
            assert!(matches!(refusal(e), Refusal::Escalation(_)), "{role:?}");
        }
        assert!(get_for_login(&db, "new").await.unwrap().is_none());

        // Giving an account a role beyond the cap.
        for role in [RoleRef::Id(ops), RoleRef::Builtin(BuiltinRole::Admin)] {
            let change = UserUpdate {
                role: Some(role),
                ..Default::default()
            };
            let e = update_as(&db, plain, &change, users_only)
                .await
                .unwrap_err();
            assert!(matches!(refusal(e), Refusal::Escalation(_)), "{role:?}");
        }
        assert_eq!(
            get(&db, plain).await.unwrap().unwrap().builtin,
            Some(BuiltinRole::Default)
        );

        // Touching an account whose role is beyond the cap, in any way.
        for target in [op, admin] {
            for change in [
                UserUpdate {
                    display_name: Some("Renamed".into()),
                    ..Default::default()
                },
                UserUpdate {
                    password_hash: Some("stolen".into()),
                    ..Default::default()
                },
                UserUpdate {
                    disabled: Some(true),
                    ..Default::default()
                },
                UserUpdate {
                    role: Some(BuiltinRole::Default.into()),
                    ..Default::default()
                },
            ] {
                let e = update_as(&db, target, &change, users_only)
                    .await
                    .unwrap_err();
                assert!(
                    matches!(refusal(e), Refusal::Escalation(_)),
                    "{target}: {change:?}"
                );
            }
            let e = delete_as(&db, target, users_only).await.unwrap_err();
            assert!(matches!(refusal(e), Refusal::Escalation(_)));
        }
        assert_eq!(password_hash(&db, op).await.unwrap().as_deref(), Some("x"));
        assert!(!get(&db, admin).await.unwrap().unwrap().disabled);

        // Within the cap it works.
        let change = UserUpdate {
            role: Some(RoleRef::Id(helpers)),
            ..Default::default()
        };
        assert!(update_as(&db, plain, &change, users_only).await.unwrap());
        assert_eq!(
            get(&db, plain).await.unwrap().unwrap().permissions,
            users_only
        );
        assert!(delete_as(&db, plain, users_only).await.unwrap());
    }

    /// The inactive filter counts calendar months back from a fixed clock, includes an account
    /// last active exactly at the cut-off, and counts a never-used account from its creation.
    #[tokio::test]
    async fn inactive_accounts_by_month_boundaries() {
        // 2026-07-15T12:00:00.250Z, and the same moment 3, 6 and 12 months before.
        const NOW: i64 = 1_784_116_800_250;
        const MONTHS_3: i64 = 1_776_254_400_250;
        const MONTHS_6: i64 = 1_768_478_400_250;
        const MONTHS_12: i64 = 1_752_580_800_250;
        let db = test_support::db().await;
        let account = async |name: &str, created_at: i64, last_active_at: Option<i64>| {
            let id = create(&db, &test_support::new_user(name)).await.unwrap();
            sqlx::query("UPDATE users SET created_at = ?, last_active_at = ? WHERE id = ?")
                .bind(created_at)
                .bind(last_active_at)
                .bind(id)
                .execute(db.pool())
                .await
                .unwrap();
        };
        account("at-cutoff", MONTHS_12 - 1, Some(MONTHS_3)).await;
        account("just-after", MONTHS_12 - 1, Some(MONTHS_3 + 1)).await;
        account("never-old", MONTHS_6 - 1, None).await;
        account("never-new", MONTHS_3 + 1, None).await;
        account("never-at-cutoff", MONTHS_3, None).await;
        account("year-old", MONTHS_12 - 86_400_000, Some(MONTHS_12)).await;
        account(
            "old-but-active",
            MONTHS_12 - 86_400_000,
            Some(NOW - 86_400_000),
        )
        .await;

        let names = async |months: u32| {
            list_inactive(&db, months, NOW)
                .await
                .unwrap()
                .into_iter()
                .map(|u| u.username)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            names(3).await,
            ["at-cutoff", "never-at-cutoff", "never-old", "year-old"]
        );
        assert_eq!(names(6).await, ["never-old", "year-old"]);
        assert_eq!(names(12).await, ["year-old"]);
        assert_eq!(
            list(&db).await.unwrap().len(),
            7,
            "the full list is unfiltered"
        );
        let user = get_for_login(&db, "year-old").await.unwrap().unwrap().0;
        assert_eq!(user.last_active_at, Some(MONTHS_12));
    }
}
