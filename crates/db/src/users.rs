//! `users` and `user_library_access`.

use nitrate_core::model::Role;
use sqlx::FromRow;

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
}

impl User {
    pub fn is_admin(&self) -> bool {
        self.role == Role::Admin
    }

    /// Admins and `all_libraries` users see every library.
    pub fn can_access_library(&self, library_id: i64) -> bool {
        self.is_admin() || self.all_libraries || self.library_ids.contains(&library_id)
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
}

const COLUMNS: &str = "id, username, display_name, role, all_libraries, disabled, created_at,
    (SELECT updated_at FROM user_avatars a WHERE a.user_id = users.id) AS avatar_at";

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
    })
}

pub async fn create(db: &Db, new: &NewUser) -> Result<i64> {
    let now = now_ms();
    let mut tx = db.pool().begin().await?;
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO users (username, display_name, password_hash, role, all_libraries, created_at, updated_at)
         VALUES (?, ?, ?, ?, ?, ?, ?) RETURNING id",
    )
    .bind(&new.username)
    .bind(&new.display_name)
    .bind(&new.password_hash)
    .bind(new.role.as_str())
    .bind(new.all_libraries)
    .bind(now)
    .bind(now)
    .fetch_one(&mut *tx)
    .await
    .map_err(|e| match e {
        sqlx::Error::Database(d) if d.is_unique_violation() => {
            DbError::Conflict(format!("username `{}`", new.username))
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
    let row: Option<UserRow> = sqlx::query_as(&format!("SELECT {COLUMNS} FROM users WHERE id = ?"))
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

pub async fn password_hash(db: &Db, id: i64) -> Result<Option<String>> {
    Ok(
        sqlx::query_scalar("SELECT password_hash FROM users WHERE id = ?")
            .bind(id)
            .fetch_optional(db.pool())
            .await?,
    )
}

pub async fn list(db: &Db) -> Result<Vec<User>> {
    let rows: Vec<UserRow> = sqlx::query_as(&format!(
        "SELECT {COLUMNS} FROM users ORDER BY username COLLATE NOCASE"
    ))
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
            updated_at    = ?
         WHERE id = ?",
    )
    .bind(&update.display_name)
    .bind(&update.password_hash)
    .bind(update.role.map(Role::as_str))
    .bind(update.all_libraries)
    .bind(update.disabled)
    .bind(now_ms())
    .bind(id)
    .execute(&mut *tx)
    .await?;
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
    use nitrate_core::model::LibraryKind;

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

        assert_eq!(count_active_admins(&db).await.unwrap(), 0);
        assert!(delete(&db, id).await.unwrap());
        assert!(get(&db, id).await.unwrap().is_none());
        assert!(
            avatar(&db, id).await.unwrap().is_none(),
            "deleted with the user"
        );
    }
}
