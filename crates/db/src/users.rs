//! `users` and `user_library_access`.

use sqlx::{AssertSqlSafe, FromRow};
use truckbed_core::model::Role;

use crate::{Db, DbError, Result, now_ms, parse_enum};

#[derive(Debug, Clone, PartialEq)]
pub struct User {
    pub id: i64,
    pub username: String,
    pub display_name: String,
    pub role: Role,
    pub all_libraries: bool,
    /// Explicit grants; only meaningful when `all_libraries` is false.
    pub library_ids: Vec<i64>,
    pub disabled: bool,
    pub created_at: i64,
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
    pub fn is_admin(&self) -> bool {
        self.role == Role::Admin
    }

    /// Admins and `all_libraries` users see every library.
    pub fn can_access_library(&self, library_id: i64) -> bool {
        self.is_admin() || self.all_libraries || self.library_ids.contains(&library_id)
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
    pub role: Role,
    pub all_libraries: bool,
    pub library_ids: Vec<i64>,
    pub email: Option<String>,
    pub email_verified: bool,
}

/// Fields to change; `None` leaves a field as is.
#[derive(Debug, Clone, Default)]
pub struct UserUpdate {
    pub display_name: Option<String>,
    pub password_hash: Option<String>,
    pub role: Option<Role>,
    pub all_libraries: Option<bool>,
    pub library_ids: Option<Vec<i64>>,
    pub disabled: Option<bool>,
    /// `Some(None)` removes the address. A changed address is unverified unless
    /// `email_verified` says otherwise.
    pub email: Option<Option<String>>,
    pub email_verified: Option<bool>,
}

#[derive(FromRow)]
struct UserRow {
    id: i64,
    username: String,
    display_name: String,
    role: String,
    all_libraries: bool,
    disabled: bool,
    created_at: i64,
    avatar_at: Option<i64>,
    email: Option<String>,
    email_verified: bool,
    totp_enabled: bool,
    passkeys: i64,
    awaiting_email: bool,
}

const COLUMNS: &str = "id, username, display_name, role, all_libraries, disabled, created_at,
    (SELECT updated_at FROM user_avatars a WHERE a.user_id = users.id) AS avatar_at,
    email, email_verified,
    EXISTS (SELECT 1 FROM user_totp t WHERE t.user_id = users.id AND t.enabled_at IS NOT NULL)
        AS totp_enabled,
    (SELECT COUNT(*) FROM passkeys p WHERE p.user_id = users.id) AS passkeys, awaiting_email";

async fn hydrate(db: &Db, row: UserRow) -> Result<User> {
    let library_ids: Vec<i64> = sqlx::query_scalar(
        "SELECT library_id FROM user_library_access WHERE user_id = ? ORDER BY library_id",
    )
    .bind(row.id)
    .fetch_all(db.pool())
    .await?;
    Ok(User {
        id: row.id,
        username: row.username,
        display_name: row.display_name,
        role: parse_enum(&row.role)?,
        all_libraries: row.all_libraries,
        library_ids,
        disabled: row.disabled,
        created_at: row.created_at,
        avatar_at: row.avatar_at,
        email: row.email,
        email_verified: row.email_verified,
        totp_enabled: row.totp_enabled,
        passkeys: row.passkeys,
        awaiting_email: row.awaiting_email,
    })
}

pub async fn create(db: &Db, new: &NewUser) -> Result<i64> {
    let now = now_ms();
    let mut tx = db.pool().begin().await?;
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO users (username, display_name, password_hash, role, all_libraries, email,
             email_verified, created_at, updated_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?) RETURNING id",
    )
    .bind(&new.username)
    .bind(&new.display_name)
    .bind(&new.password_hash)
    .bind(new.role.as_str())
    .bind(new.all_libraries)
    .bind(&new.email)
    .bind(new.email.is_some() && new.email_verified)
    .bind(now)
    .bind(now)
    .fetch_one(&mut *tx)
    .await
    .map_err(|e| match e {
        sqlx::Error::Database(d) if d.is_unique_violation() => {
            if d.message().contains("email") {
                DbError::Conflict("email address".into())
            } else {
                DbError::Conflict(format!("username `{}`", new.username))
            }
        }
        e => e.into(),
    })?;
    for library_id in &new.library_ids {
        sqlx::query(
            "INSERT OR IGNORE INTO user_library_access (user_id, library_id) VALUES (?, ?)",
        )
        .bind(id)
        .bind(library_id)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(id)
}

pub async fn get(db: &Db, id: i64) -> Result<Option<User>> {
    let row: Option<UserRow> = sqlx::query_as(AssertSqlSafe(format!(
        "SELECT {COLUMNS} FROM users WHERE id = ?"
    )))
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

/// Marks an account as waiting for its owner to confirm their email address (or not).
pub async fn set_awaiting_email(db: &Db, id: i64, awaiting: bool) -> Result<()> {
    sqlx::query("UPDATE users SET awaiting_email = ? WHERE id = ?")
        .bind(awaiting)
        .bind(id)
        .execute(db.pool())
        .await?;
    Ok(())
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
    let rows: Vec<UserRow> = sqlx::query_as(AssertSqlSafe(format!(
        "SELECT {COLUMNS} FROM users ORDER BY username COLLATE NOCASE"
    )))
    .fetch_all(db.pool())
    .await?;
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

/// Enabled admins. Used to refuse removing the last one.
pub async fn count_active_admins(db: &Db) -> Result<i64> {
    Ok(
        sqlx::query_scalar("SELECT COUNT(*) FROM users WHERE role = 'admin' AND disabled = 0")
            .fetch_one(db.pool())
            .await?,
    )
}

pub async fn update(db: &Db, id: i64, update: &UserUpdate) -> Result<bool> {
    let mut tx = db.pool().begin().await?;
    let result = sqlx::query(
        "UPDATE users SET
            display_name  = COALESCE(?, display_name),
            password_hash = COALESCE(?, password_hash),
            role          = COALESCE(?, role),
            all_libraries = COALESCE(?, all_libraries),
            disabled      = COALESCE(?, disabled),
            email_verified = CASE
                WHEN ? THEN COALESCE(?, 0)
                ELSE COALESCE(?, email_verified) END,
            email         = CASE WHEN ? THEN ? ELSE email END,
            updated_at    = ?
         WHERE id = ?",
    )
    .bind(&update.display_name)
    .bind(&update.password_hash)
    .bind(update.role.map(Role::as_str))
    .bind(update.all_libraries)
    .bind(update.disabled)
    .bind(update.email.is_some())
    .bind(update.email_verified)
    .bind(update.email_verified)
    .bind(update.email.is_some())
    .bind(update.email.clone().flatten())
    .bind(now_ms())
    .bind(id)
    .execute(&mut *tx)
    .await
    .map_err(|e| match e {
        sqlx::Error::Database(d) if d.is_unique_violation() => {
            DbError::Conflict("email address".into())
        }
        e => e.into(),
    })?;
    if result.rows_affected() == 0 {
        return Ok(false);
    }
    if let Some(library_ids) = &update.library_ids {
        sqlx::query("DELETE FROM user_library_access WHERE user_id = ?")
            .bind(id)
            .execute(&mut *tx)
            .await?;
        for library_id in library_ids {
            sqlx::query(
                "INSERT OR IGNORE INTO user_library_access (user_id, library_id) VALUES (?, ?)",
            )
            .bind(id)
            .bind(library_id)
            .execute(&mut *tx)
            .await?;
        }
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

pub async fn delete(db: &Db, id: i64) -> Result<bool> {
    let result = sqlx::query("DELETE FROM users WHERE id = ?")
        .bind(id)
        .execute(db.pool())
        .await?;
    Ok(result.rows_affected() > 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support;
    use truckbed_core::model::LibraryKind;

    #[tokio::test]
    async fn create_get_update_delete() {
        let db = test_support::db().await;
        let lib = test_support::library(&db, LibraryKind::Movies).await;
        let id = create(
            &db,
            &NewUser {
                username: "Alice".into(),
                display_name: "Alice A".into(),
                password_hash: "h1".into(),
                role: Role::User,
                all_libraries: false,
                library_ids: vec![lib],
                email: None,
                email_verified: false,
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
                username: "ALICE".into(),
                display_name: "x".into(),
                password_hash: "x".into(),
                role: Role::User,
                all_libraries: true,
                library_ids: vec![],
                email: None,
                email_verified: false,
            },
        )
        .await
        .unwrap_err();
        assert!(dup.is_unique_violation());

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
        assert_eq!(user.role, Role::User, "untouched field kept");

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
        let other = test_support::user(&db, "bob", Role::User).await;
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
        assert!(taken.is_unique_violation());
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
        set_awaiting_email(&db, id, true).await.unwrap();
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
        assert_eq!(count_active_admins(&db).await.unwrap(), 0);
        assert!(delete(&db, id).await.unwrap());
        assert!(get(&db, id).await.unwrap().is_none());
        assert!(
            avatar(&db, id).await.unwrap().is_none(),
            "deleted with the user"
        );
    }
}
