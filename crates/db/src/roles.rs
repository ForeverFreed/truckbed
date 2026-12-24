//! `roles`, `role_library_access` and `role_settings_areas`: the named roles accounts are in.
//!
//! Every write that depends on what is stored (a role's current permissions, whether it is
//! built in, whether accounts still use it) reads and writes inside one `BEGIN IMMEDIATE`
//! transaction, so two requests can't both pass a check that only one of them may pass.

use sqlx::{AssertSqlSafe, FromRow, Sqlite, Transaction};
use truckbed_core::language::LanguageDefaults;
use truckbed_core::model::{
    BuiltinRole, LibraryAccess, Permissions, SettingsArea, SettingsAreas, SubtitleMode,
};
use truckbed_core::theme::{ThemeId, ThemePolicy};

use crate::{Db, DbError, Refusal, Result, now_ms, parse_enum};

/// A role, as stored.
#[derive(Debug, Clone, PartialEq)]
pub struct Role {
    pub id: i64,
    pub name: String,
    /// Which built-in role this is; `None` for a role an admin made.
    pub builtin: Option<BuiltinRole>,
    /// Every library, including ones added later.
    pub all_libraries: bool,
    /// The role's libraries; only meaningful when `all_libraries` is false.
    pub library_ids: Vec<i64>,
    /// Its users see file details (size, bitrate, codecs).
    pub file_details: bool,
    pub permissions: Permissions,
    /// Whether its users choose their own theme, and from which.
    pub themes: ThemePolicy,
    /// Default audio and subtitle languages for its accounts; each `None` for no default.
    pub languages: LanguageDefaults,
    /// Its users have playlists.
    pub playlists: bool,
    /// How many remote playbacks one of its accounts may run at once; 0 for no limit.
    pub remote_streams: u32,
    /// Accounts in the role.
    pub user_count: i64,
    pub created_at: i64,
}

impl Role {
    /// See [`full_library_access`].
    pub fn full_library_access(&self) -> bool {
        full_library_access(self.builtin, self.permissions)
    }
}

/// Roles whose users always see every library, whatever the role's or the user's library
/// settings say: the built-in Admin role, and any role that manages libraries.
pub fn full_library_access(builtin: Option<BuiltinRole>, permissions: Permissions) -> bool {
    builtin == Some(BuiltinRole::Admin) || permissions.manage_libraries
}

/// What a user (or an invite's account) can see: `(all libraries, library ids)`. The ids are
/// sorted and only meaningful when the flag is false.
pub fn effective_access(
    role_full_access: bool,
    role_all_libraries: bool,
    role_library_ids: &[i64],
    mode: LibraryAccess,
    own_library_ids: &[i64],
) -> (bool, Vec<i64>) {
    if role_full_access {
        return (true, Vec::new());
    }
    let mut ids = match mode {
        LibraryAccess::Role | LibraryAccess::RolePlus if role_all_libraries => {
            return (true, Vec::new());
        }
        LibraryAccess::Role => role_library_ids.to_vec(),
        LibraryAccess::RolePlus => [role_library_ids, own_library_ids].concat(),
        LibraryAccess::Own => own_library_ids.to_vec(),
    };
    ids.sort_unstable();
    ids.dedup();
    (false, ids)
}

/// Names a role by id, or one of the built-in roles without knowing its id.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RoleRef {
    Id(i64),
    Builtin(BuiltinRole),
}

impl From<BuiltinRole> for RoleRef {
    fn from(builtin: BuiltinRole) -> Self {
        Self::Builtin(builtin)
    }
}

impl From<truckbed_core::model::Role> for RoleRef {
    /// The two-value role of older requests: `admin` is the built-in Admin role, `user` the
    /// default role.
    fn from(role: truckbed_core::model::Role) -> Self {
        match role {
            truckbed_core::model::Role::Admin => Self::Builtin(BuiltinRole::Admin),
            truckbed_core::model::Role::User => Self::Builtin(BuiltinRole::Default),
        }
    }
}

#[derive(Debug, Clone)]
pub struct NewRole {
    pub name: String,
    pub all_libraries: bool,
    pub library_ids: Vec<i64>,
    pub file_details: bool,
    pub permissions: Permissions,
    pub themes: ThemePolicy,
    /// Languages are stored as given: the caller hands in canonical codes.
    pub languages: LanguageDefaults,
    pub playlists: bool,
    pub remote_streams: u32,
}

/// Fields to change; `None` leaves a field as is.
#[derive(Debug, Clone, Default)]
pub struct RoleUpdate {
    pub name: Option<String>,
    pub all_libraries: Option<bool>,
    pub library_ids: Option<Vec<i64>>,
    pub file_details: Option<bool>,
    /// Replaces the role's permissions, its settings areas included.
    pub permissions: Option<Permissions>,
    /// Replaces the role's settings areas alone; it wins over those in `permissions`.
    pub settings_areas: Option<SettingsAreas>,
    /// Replaces the whole theme policy, its list included.
    pub themes: Option<ThemePolicy>,
    /// Replaces all three language defaults.
    pub languages: Option<LanguageDefaults>,
    pub playlists: Option<bool>,
    pub remote_streams: Option<u32>,
}

impl RoleUpdate {
    /// Changes something other than the name.
    fn changes_access(&self) -> bool {
        self.all_libraries.is_some()
            || self.library_ids.is_some()
            || self.file_details.is_some()
            || self.permissions.is_some()
            || self.settings_areas.is_some()
            || self.themes.is_some()
            || self.languages.is_some()
            || self.playlists.is_some()
            || self.remote_streams.is_some()
    }
}

#[derive(FromRow)]
pub(crate) struct RoleRow {
    pub id: i64,
    pub name: String,
    pub all_libraries: bool,
    pub file_details: bool,
    #[sqlx(flatten)]
    pub manages: ManagesRow,
    pub choose_theme: bool,
    pub all_themes: bool,
    pub audio_language: Option<String>,
    pub subtitle_language: Option<String>,
    pub subtitle_mode: Option<String>,
    pub playlists: bool,
    pub remote_streams: u32,
    pub created_at: i64,
}

/// Which built-in role a role is, and what it lets its accounts manage: the columns
/// [`manages_columns`] selects.
#[derive(FromRow)]
pub(crate) struct ManagesRow {
    builtin: Option<String>,
    manage_users: bool,
    manage_libraries: bool,
    manage_plugins: bool,
    /// The role's `role_settings_areas`, separated by commas; `None` without any.
    settings_areas: Option<String>,
}

/// The columns of a [`ManagesRow`], for a query in which the `roles` table is called `$roles`.
/// The settings areas are read with the row, so a role is never seen half changed. The
/// permission columns are named after [`Permission`]'s strings (a test holds them to it).
macro_rules! manages_columns {
    ($roles:literal) => {
        concat!(
            $roles,
            ".builtin, ",
            $roles,
            ".manage_users, ",
            $roles,
            ".manage_libraries, ",
            $roles,
            ".manage_plugins, (SELECT group_concat(area) FROM role_settings_areas \
             WHERE role_id = ",
            $roles,
            ".id) AS settings_areas"
        )
    };
}
pub(crate) use manages_columns;

impl ManagesRow {
    pub fn builtin(&self) -> Result<Option<BuiltinRole>> {
        self.builtin.as_deref().map(parse_enum).transpose()
    }

    pub fn permissions(&self) -> Result<Permissions> {
        // The Admin role holds every area, one added later included, so none is stored.
        let settings = if self.builtin()? == Some(BuiltinRole::Admin) {
            SettingsAreas::ALL
        } else {
            let names = self.settings_areas.iter().flat_map(|list| list.split(','));
            let areas: Vec<SettingsArea> = names.map(parse_enum).collect::<Result<_>>()?;
            SettingsAreas::from_list(&areas)
        };
        Ok(Permissions {
            manage_users: self.manage_users,
            manage_libraries: self.manage_libraries,
            manage_plugins: self.manage_plugins,
            settings,
        })
    }

    pub fn full_library_access(&self) -> Result<bool> {
        Ok(full_library_access(self.builtin()?, self.permissions()?))
    }
}

impl RoleRow {
    pub fn languages(&self) -> Result<LanguageDefaults> {
        Ok(LanguageDefaults {
            audio_language: self.audio_language.clone(),
            subtitle_language: self.subtitle_language.clone(),
            subtitle_mode: self
                .subtitle_mode
                .as_deref()
                .map(parse_enum::<SubtitleMode>)
                .transpose()?,
        })
    }
}

const COLUMNS: &str = concat!(
    "id, name, all_libraries, file_details, ",
    manages_columns!("roles"),
    ", choose_theme, all_themes, audio_language, subtitle_language, subtitle_mode, playlists, \
     remote_streams, created_at"
);

/// The role a [`RoleRef`] names, read inside the caller's transaction.
pub(crate) async fn resolve(
    tx: &mut Transaction<'_, Sqlite>,
    role: RoleRef,
) -> Result<Option<RoleRow>> {
    let (id, builtin) = match role {
        RoleRef::Id(id) => (Some(id), None),
        RoleRef::Builtin(b) => (None, Some(b.as_str())),
    };
    Ok(sqlx::query_as(AssertSqlSafe(format!(
        "SELECT {COLUMNS} FROM roles WHERE id = ? OR builtin = ?"
    )))
    .bind(id)
    .bind(builtin)
    .fetch_optional(&mut **tx)
    .await?)
}

/// Fails with [`Refusal::UnknownLibrary`] unless every id is a library.
pub(crate) async fn check_libraries(tx: &mut Transaction<'_, Sqlite>, ids: &[i64]) -> Result<()> {
    for id in ids {
        let known: bool =
            sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM libraries WHERE id = ?)")
                .bind(id)
                .fetch_one(&mut **tx)
                .await?;
        if !known {
            return Err(Refusal::UnknownLibrary(*id).into());
        }
    }
    Ok(())
}

async fn library_ids(db: &Db, role_id: i64) -> Result<Vec<i64>> {
    Ok(sqlx::query_scalar(
        "SELECT library_id FROM role_library_access WHERE role_id = ? ORDER BY library_id",
    )
    .bind(role_id)
    .fetch_all(db.pool())
    .await?)
}

/// A role's theme list, sorted. Names that are no theme id are left out.
async fn theme_ids(db: &Db, role_id: i64) -> Result<Vec<ThemeId>> {
    let names: Vec<String> =
        sqlx::query_scalar("SELECT theme FROM role_themes WHERE role_id = ? ORDER BY theme")
            .bind(role_id)
            .fetch_all(db.pool())
            .await?;
    Ok(names.iter().filter_map(|name| name.parse().ok()).collect())
}

/// What a role lets its accounts do about themes; `None` when there is no such role.
pub async fn theme_policy(db: &Db, role_id: i64) -> Result<Option<ThemePolicy>> {
    let row: Option<(bool, bool)> =
        sqlx::query_as("SELECT choose_theme, all_themes FROM roles WHERE id = ?")
            .bind(role_id)
            .fetch_optional(db.pool())
            .await?;
    match row {
        Some((choose, all)) => Ok(Some(ThemePolicy {
            choose,
            all,
            ids: theme_ids(db, role_id).await?,
        })),
        None => Ok(None),
    }
}

/// How many remote playbacks one account of the role may run at once (0: no limit); `None`
/// when there is no such role. The built-in Admin role has no limit.
pub async fn remote_streams(db: &Db, role_id: i64) -> Result<Option<u32>> {
    Ok(sqlx::query_scalar(
        "SELECT CASE WHEN builtin = 'admin' THEN 0 ELSE remote_streams END
         FROM roles WHERE id = ?",
    )
    .bind(role_id)
    .fetch_optional(db.pool())
    .await?)
}

/// A role's default languages; `None` when there is no such role.
pub async fn languages(db: &Db, role_id: i64) -> Result<Option<LanguageDefaults>> {
    let row: Option<(Option<String>, Option<String>, Option<String>)> = sqlx::query_as(
        "SELECT audio_language, subtitle_language, subtitle_mode FROM roles WHERE id = ?",
    )
    .bind(role_id)
    .fetch_optional(db.pool())
    .await?;
    row.map(|(audio_language, subtitle_language, mode)| {
        Ok(LanguageDefaults {
            audio_language,
            subtitle_language,
            subtitle_mode: mode.as_deref().map(parse_enum).transpose()?,
        })
    })
    .transpose()
}

async fn hydrate(db: &Db, row: RoleRow) -> Result<Role> {
    let user_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM users WHERE role_id = ?")
        .bind(row.id)
        .fetch_one(db.pool())
        .await?;
    Ok(Role {
        builtin: row.manages.builtin()?,
        languages: row.languages()?,
        permissions: row.manages.permissions()?,
        library_ids: library_ids(db, row.id).await?,
        themes: ThemePolicy {
            choose: row.choose_theme,
            all: row.all_themes,
            ids: theme_ids(db, row.id).await?,
        },
        id: row.id,
        name: row.name,
        all_libraries: row.all_libraries,
        file_details: row.file_details,
        playlists: row.playlists,
        remote_streams: row.remote_streams,
        user_count,
        created_at: row.created_at,
    })
}

/// Every role: the built-in ones first (Admin, then the default role), then by name.
pub async fn list(db: &Db) -> Result<Vec<Role>> {
    let rows: Vec<RoleRow> = sqlx::query_as(AssertSqlSafe(format!(
        "SELECT {COLUMNS} FROM roles
         ORDER BY CASE builtin WHEN 'admin' THEN 0 WHEN 'default' THEN 1 ELSE 2 END,
             name COLLATE NOCASE"
    )))
    .fetch_all(db.pool())
    .await?;
    let mut roles = Vec::with_capacity(rows.len());
    for row in rows {
        roles.push(hydrate(db, row).await?);
    }
    Ok(roles)
}

pub async fn get(db: &Db, id: i64) -> Result<Option<Role>> {
    let row: Option<RoleRow> = sqlx::query_as(AssertSqlSafe(format!(
        "SELECT {COLUMNS} FROM roles WHERE id = ?"
    )))
    .bind(id)
    .fetch_optional(db.pool())
    .await?;
    match row {
        Some(row) => Ok(Some(hydrate(db, row).await?)),
        None => Ok(None),
    }
}

/// One of the built-in roles.
pub async fn builtin(db: &Db, which: BuiltinRole) -> Result<Role> {
    let row: RoleRow = sqlx::query_as(AssertSqlSafe(format!(
        "SELECT {COLUMNS} FROM roles WHERE builtin = ?"
    )))
    .bind(which.as_str())
    .fetch_one(db.pool())
    .await?;
    hydrate(db, row).await
}

fn name_conflict(name: &str) -> impl FnOnce(sqlx::Error) -> DbError + '_ {
    move |e| match e {
        sqlx::Error::Database(d) if d.is_unique_violation() => {
            DbError::Conflict(format!("role name `{name}`"))
        }
        e => e.into(),
    }
}

async fn replace_libraries(
    tx: &mut Transaction<'_, Sqlite>,
    role_id: i64,
    ids: &[i64],
) -> Result<()> {
    check_libraries(tx, ids).await?;
    sqlx::query("DELETE FROM role_library_access WHERE role_id = ?")
        .bind(role_id)
        .execute(&mut **tx)
        .await?;
    for library_id in ids {
        sqlx::query(
            "INSERT OR IGNORE INTO role_library_access (role_id, library_id) VALUES (?, ?)",
        )
        .bind(role_id)
        .bind(library_id)
        .execute(&mut **tx)
        .await?;
    }
    Ok(())
}

/// Fails with [`Refusal::UnknownTheme`] unless every id is a theme.
async fn check_themes(tx: &mut Transaction<'_, Sqlite>, ids: &[ThemeId]) -> Result<()> {
    for id in ids {
        let known = match id {
            ThemeId::Builtin(_) => true,
            ThemeId::Custom(custom) => {
                sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM themes WHERE id = ?)")
                    .bind(custom)
                    .fetch_one(&mut **tx)
                    .await?
            }
        };
        if !known {
            return Err(Refusal::UnknownTheme(*id).into());
        }
    }
    Ok(())
}

async fn replace_themes(
    tx: &mut Transaction<'_, Sqlite>,
    role_id: i64,
    ids: &[ThemeId],
) -> Result<()> {
    check_themes(tx, ids).await?;
    sqlx::query("DELETE FROM role_themes WHERE role_id = ?")
        .bind(role_id)
        .execute(&mut **tx)
        .await?;
    for id in ids {
        sqlx::query("INSERT OR IGNORE INTO role_themes (role_id, theme) VALUES (?, ?)")
            .bind(role_id)
            .bind(id.to_string())
            .execute(&mut **tx)
            .await?;
    }
    Ok(())
}

/// Replaces a role's stored settings areas. Not for the built-in Admin role, which has none
/// stored.
async fn replace_settings_areas(
    tx: &mut Transaction<'_, Sqlite>,
    role_id: i64,
    areas: SettingsAreas,
) -> Result<()> {
    sqlx::query("DELETE FROM role_settings_areas WHERE role_id = ?")
        .bind(role_id)
        .execute(&mut **tx)
        .await?;
    for area in areas.list() {
        sqlx::query("INSERT INTO role_settings_areas (role_id, area) VALUES (?, ?)")
            .bind(role_id)
            .bind(area.as_str())
            .execute(&mut **tx)
            .await?;
    }
    Ok(())
}

/// Creates a role. `cap` is what the person creating it holds: a role with a permission or a
/// settings area beyond it is refused.
pub async fn create(db: &Db, new: &NewRole, cap: Permissions) -> Result<i64> {
    if !cap.covers(new.permissions) {
        return Err(Refusal::Escalation(
            "you can't give a role a permission or settings area your own role doesn't have",
        )
        .into());
    }
    let now = now_ms();
    let mut tx = db.pool().begin_with("BEGIN IMMEDIATE").await?;
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO roles (name, all_libraries, file_details, manage_users, manage_libraries,
             manage_plugins, choose_theme, all_themes, audio_language,
             subtitle_language, subtitle_mode, playlists, remote_streams, created_at, updated_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?) RETURNING id",
    )
    .bind(&new.name)
    .bind(new.all_libraries)
    .bind(new.file_details)
    .bind(new.permissions.manage_users)
    .bind(new.permissions.manage_libraries)
    .bind(new.permissions.manage_plugins)
    .bind(new.themes.choose)
    .bind(new.themes.all)
    .bind(&new.languages.audio_language)
    .bind(&new.languages.subtitle_language)
    .bind(new.languages.subtitle_mode.map(SubtitleMode::as_str))
    .bind(new.playlists)
    .bind(new.remote_streams)
    .bind(now)
    .bind(now)
    .fetch_one(&mut *tx)
    .await
    .map_err(name_conflict(&new.name))?;
    replace_settings_areas(&mut tx, id, new.permissions.settings).await?;
    replace_libraries(&mut tx, id, &new.library_ids).await?;
    replace_themes(&mut tx, id, &new.themes.ids).await?;
    tx.commit().await?;
    Ok(id)
}

/// Changes a role; `false` when there is no such role. Refused when the role holds, or would
/// get, a permission or a settings area beyond `cap` (what the person changing it holds), and
/// when anything but the name of the built-in Admin role would change.
pub async fn update(db: &Db, id: i64, update: &RoleUpdate, cap: Permissions) -> Result<bool> {
    let mut tx = db.pool().begin_with("BEGIN IMMEDIATE").await?;
    let Some(existing) = resolve(&mut tx, RoleRef::Id(id)).await? else {
        return Ok(false);
    };
    let builtin = existing.manages.builtin()?;
    let held = existing.manages.permissions()?;
    if !cap.covers(held) {
        return Err(Refusal::Escalation(
            "you can't change a role that has a permission or settings area your own role \
             doesn't have",
        )
        .into());
    }
    if builtin == Some(BuiltinRole::Admin) && update.changes_access() {
        return Err(Refusal::AdminRoleFixed.into());
    }
    let mut permissions = update.permissions.unwrap_or(held);
    if let Some(areas) = update.settings_areas {
        permissions.settings = areas;
    }
    if !cap.covers(permissions) {
        return Err(Refusal::Escalation(
            "you can't give a role a permission or settings area your own role doesn't have",
        )
        .into());
    }
    sqlx::query(
        "UPDATE roles SET
            name = COALESCE(?, name),
            all_libraries = COALESCE(?, all_libraries),
            file_details = COALESCE(?, file_details),
            manage_users = ?, manage_libraries = ?, manage_plugins = ?,
            choose_theme = COALESCE(?, choose_theme),
            all_themes = COALESCE(?, all_themes),
            playlists = COALESCE(?, playlists),
            remote_streams = COALESCE(?, remote_streams),
            updated_at = ?
         WHERE id = ?",
    )
    .bind(&update.name)
    .bind(update.all_libraries)
    .bind(update.file_details)
    .bind(permissions.manage_users)
    .bind(permissions.manage_libraries)
    .bind(permissions.manage_plugins)
    .bind(update.themes.as_ref().map(|t| t.choose))
    .bind(update.themes.as_ref().map(|t| t.all))
    .bind(update.playlists)
    .bind(update.remote_streams)
    .bind(now_ms())
    .bind(id)
    .execute(&mut *tx)
    .await
    .map_err(name_conflict(update.name.as_deref().unwrap_or_default()))?;
    if permissions.settings != held.settings {
        replace_settings_areas(&mut tx, id, permissions.settings).await?;
    }
    if let Some(ids) = &update.library_ids {
        replace_libraries(&mut tx, id, ids).await?;
    }
    if let Some(themes) = &update.themes {
        replace_themes(&mut tx, id, &themes.ids).await?;
    }
    if let Some(languages) = &update.languages {
        sqlx::query(
            "UPDATE roles SET audio_language = ?, subtitle_language = ?, subtitle_mode = ?
             WHERE id = ?",
        )
        .bind(&languages.audio_language)
        .bind(&languages.subtitle_language)
        .bind(languages.subtitle_mode.map(SubtitleMode::as_str))
        .bind(id)
        .execute(&mut *tx)
        .await?;
    }
    if full_library_access(builtin, permissions) {
        // Its users see every library, so a list of their own has nothing to add. The same
        // for the accounts its invites make, which would be refused with one.
        for sql in [
            "UPDATE users SET library_access = 'role' WHERE role_id = ?",
            "UPDATE invites SET library_access = 'role' WHERE role_id = ?",
        ] {
            sqlx::query(sql).bind(id).execute(&mut *tx).await?;
        }
    }
    tx.commit().await?;
    Ok(true)
}

/// Deletes a role; `false` when there is no such role. Refused for the built-in roles, for a
/// role accounts or invites still use, and for one with a permission or a settings area beyond
/// `cap`.
pub async fn delete(db: &Db, id: i64, cap: Permissions) -> Result<bool> {
    let mut tx = db.pool().begin_with("BEGIN IMMEDIATE").await?;
    let Some(existing) = resolve(&mut tx, RoleRef::Id(id)).await? else {
        return Ok(false);
    };
    if existing.manages.builtin()?.is_some() {
        return Err(Refusal::BuiltinRole.into());
    }
    if !cap.covers(existing.manages.permissions()?) {
        return Err(Refusal::Escalation(
            "you can't delete a role that has a permission or settings area your own role \
             doesn't have",
        )
        .into());
    }
    let in_use: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM users WHERE role_id = ?1)
             OR EXISTS (SELECT 1 FROM invites WHERE role_id = ?1)",
    )
    .bind(id)
    .fetch_one(&mut *tx)
    .await?;
    if in_use {
        return Err(Refusal::RoleInUse.into());
    }
    sqlx::query("DELETE FROM roles WHERE id = ?")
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
    use truckbed_core::model::{LibraryKind, Permission};

    fn refusal(e: DbError) -> Refusal {
        match e {
            DbError::Refused(r) => r,
            other => panic!("expected a refusal, got {other}"),
        }
    }

    fn new_role(name: &str, permissions: Permissions) -> NewRole {
        NewRole {
            name: name.into(),
            all_libraries: true,
            library_ids: vec![],
            file_details: true,
            permissions,
            themes: ThemePolicy::default(),
            languages: LanguageDefaults::default(),
            playlists: true,
            remote_streams: 0,
        }
    }

    #[tokio::test]
    async fn the_schema_has_a_column_for_every_permission() {
        let db = test_support::db().await;
        let columns: Vec<String> =
            sqlx::query_scalar("SELECT name FROM pragma_table_info('roles')")
                .fetch_all(db.pool())
                .await
                .unwrap();
        for permission in Permission::ALL {
            // `manage_settings` stands for every settings area, which have a table.
            assert_eq!(
                columns.iter().any(|c| c == permission.as_str()),
                *permission != Permission::ManageSettings,
                "`{permission}`: {columns:?}"
            );
        }
        let manage = columns.iter().filter(|c| c.starts_with("manage_")).count();
        assert_eq!(manage, Permission::ALL.len() - 1, "{columns:?}");
    }

    #[tokio::test]
    async fn a_new_database_has_the_two_builtin_roles() {
        let db = test_support::db().await;
        let roles = list(&db).await.unwrap();
        assert_eq!(roles.len(), 2);
        let admin = &roles[0];
        assert_eq!(admin.builtin, Some(BuiltinRole::Admin));
        assert_eq!(admin.name, "Admin");
        assert_eq!(admin.permissions, Permissions::ALL);
        assert!(admin.all_libraries && admin.file_details);
        let default = &roles[1];
        assert_eq!(default.builtin, Some(BuiltinRole::Default));
        assert_eq!(default.name, "User");
        assert_eq!(default.permissions, Permissions::NONE);
        assert!(default.all_libraries && default.file_details);
        assert_eq!(builtin(&db, BuiltinRole::Admin).await.unwrap().id, admin.id);
    }

    #[tokio::test]
    async fn create_update_list_delete() {
        let db = test_support::db().await;
        let lib = test_support::library(&db, LibraryKind::Movies).await;
        let id = create(
            &db,
            &NewRole {
                name: "Kids".into(),
                all_libraries: false,
                library_ids: vec![lib],
                file_details: false,
                permissions: Permissions::NONE,
                themes: ThemePolicy::default(),
                languages: LanguageDefaults::default(),
                playlists: false,
                remote_streams: 2,
            },
            Permissions::ALL,
        )
        .await
        .unwrap();
        let role = get(&db, id).await.unwrap().unwrap();
        assert_eq!(role.name, "Kids");
        assert_eq!(role.remote_streams, 2);
        assert_eq!(remote_streams(&db, id).await.unwrap(), Some(2));
        assert_eq!(remote_streams(&db, id + 100).await.unwrap(), None);
        assert_eq!(role.builtin, None);
        assert_eq!(role.library_ids, vec![lib]);
        assert!(!role.all_libraries && !role.file_details && !role.playlists);
        assert_eq!(role.user_count, 0);

        let dup = create(&db, &new_role("kids", Permissions::NONE), Permissions::ALL)
            .await
            .unwrap_err();
        assert!(dup.is_unique_violation(), "names are unique, any case");
        let unknown = create(
            &db,
            &NewRole {
                library_ids: vec![lib + 100],
                ..new_role("Other", Permissions::NONE)
            },
            Permissions::ALL,
        )
        .await
        .unwrap_err();
        assert_eq!(refusal(unknown), Refusal::UnknownLibrary(lib + 100));
        assert_eq!(
            list(&db).await.unwrap().len(),
            3,
            "the refused role isn't there"
        );

        assert!(
            update(
                &db,
                id,
                &RoleUpdate {
                    name: Some("Children".into()),
                    library_ids: Some(vec![]),
                    permissions: Some(Permissions::from_list(&[Permission::ManagePlugins])),
                    ..Default::default()
                },
                Permissions::ALL,
            )
            .await
            .unwrap()
        );
        let role = get(&db, id).await.unwrap().unwrap();
        assert_eq!(role.name, "Children");
        assert!(role.library_ids.is_empty());
        assert_eq!(role.permissions.list(), [Permission::ManagePlugins]);
        assert!(!role.file_details, "untouched field kept");
        let taken = update(
            &db,
            id,
            &RoleUpdate {
                name: Some("ADMIN".into()),
                ..Default::default()
            },
            Permissions::ALL,
        )
        .await
        .unwrap_err();
        assert!(taken.is_unique_violation());
        assert!(
            !update(&db, id + 100, &RoleUpdate::default(), Permissions::ALL)
                .await
                .unwrap()
        );

        let names: Vec<String> = list(&db)
            .await
            .unwrap()
            .into_iter()
            .map(|r| r.name)
            .collect();
        assert_eq!(names, ["Admin", "User", "Children"]);

        // In use by an account, then by an invite: both refuse the delete.
        let user = crate::users::create(
            &db,
            &crate::users::NewUser {
                role: RoleRef::Id(id),
                ..test_support::new_user("kid")
            },
        )
        .await
        .unwrap();
        assert_eq!(get(&db, id).await.unwrap().unwrap().user_count, 1);
        let in_use = delete(&db, id, Permissions::ALL).await.unwrap_err();
        assert_eq!(refusal(in_use), Refusal::RoleInUse);
        assert!(crate::users::delete(&db, user).await.unwrap());
        let admin = test_support::user(&db, "admin", truckbed_core::model::Role::Admin).await;
        let invite = crate::accounts::create_invite(
            &db,
            &crate::accounts::NewInvite {
                token_hash: b"tok",
                created_by: admin,
                email: None,
                note: "",
                role: RoleRef::Id(id),
                library_access: LibraryAccess::Role,
                library_ids: &[],
                max_uses: 1,
                expires_at: now_ms() + 60_000,
            },
            Permissions::ALL,
        )
        .await
        .unwrap();
        let in_use = delete(&db, id, Permissions::ALL).await.unwrap_err();
        assert_eq!(refusal(in_use), Refusal::RoleInUse);
        assert!(crate::accounts::delete_invite(&db, invite).await.unwrap());

        assert!(delete(&db, id, Permissions::ALL).await.unwrap());
        assert!(get(&db, id).await.unwrap().is_none());
        assert!(!delete(&db, id, Permissions::ALL).await.unwrap());
    }

    #[tokio::test]
    async fn a_role_carries_its_default_languages() {
        let db = test_support::db().await;
        for role in list(&db).await.unwrap() {
            assert_eq!(role.languages, LanguageDefaults::default(), "{}", role.name);
        }
        let set = LanguageDefaults {
            audio_language: Some("jpn".into()),
            subtitle_language: Some("eng".into()),
            subtitle_mode: Some(SubtitleMode::AudioDiffers),
        };
        let id = create(
            &db,
            &NewRole {
                languages: set.clone(),
                ..new_role("Anime", Permissions::NONE)
            },
            Permissions::ALL,
        )
        .await
        .unwrap();
        assert_eq!(get(&db, id).await.unwrap().unwrap().languages, set);
        assert_eq!(languages(&db, id).await.unwrap(), Some(set.clone()));
        assert_eq!(languages(&db, id + 100).await.unwrap(), None);

        // A change to something else leaves them; a change to them replaces all three.
        let rename = RoleUpdate {
            name: Some("Films".into()),
            ..RoleUpdate::default()
        };
        assert!(update(&db, id, &rename, Permissions::ALL).await.unwrap());
        assert_eq!(get(&db, id).await.unwrap().unwrap().languages, set);
        let some = LanguageDefaults {
            subtitle_mode: Some(SubtitleMode::Off),
            ..LanguageDefaults::default()
        };
        let change = RoleUpdate {
            languages: Some(some.clone()),
            ..RoleUpdate::default()
        };
        assert!(update(&db, id, &change, Permissions::ALL).await.unwrap());
        assert_eq!(get(&db, id).await.unwrap().unwrap().languages, some);

        // The built-in Admin role takes only a new name.
        let admin = builtin(&db, BuiltinRole::Admin).await.unwrap().id;
        let e = update(&db, admin, &change, Permissions::ALL)
            .await
            .unwrap_err();
        assert_eq!(refusal(e), Refusal::AdminRoleFixed);
    }

    #[tokio::test]
    async fn a_role_carries_its_theme_policy() {
        use truckbed_core::model::BuiltinTheme;
        use truckbed_core::theme::ThemeColors;

        let db = test_support::db().await;
        // The roles a server starts with let their accounts pick any theme.
        for role in list(&db).await.unwrap() {
            assert_eq!(role.themes, ThemePolicy::default(), "{}", role.name);
        }
        let colors: ThemeColors = serde_json::from_value(serde_json::json!({
            "bg": "#000000", "surface1": "#000000", "surface2": "#000000", "surface3": "#000000",
            "border": "#808080", "text1": "#ffffff", "text2": "#ffffff", "text3": "#ffffff",
            "accent": "#e8a23a", "accentHover": "#f0b358", "onAccent": "#141414",
            "accentText": "#e8a23a",
            "success": "#4caf7a", "warning": "#d9a441", "danger": "#e05a4f",
            "dangerText": "#ec6e64", "info": "#5b9bd5",
        }))
        .unwrap();
        let custom = ThemeId::Custom(crate::themes::create(&db, "Mine", &colors).await.unwrap());

        let some = ThemePolicy {
            choose: true,
            all: false,
            ids: vec![
                BuiltinTheme::Light.into(),
                custom,
                BuiltinTheme::Light.into(),
            ],
        };
        let id = create(
            &db,
            &NewRole {
                themes: some.clone(),
                ..new_role("Kids", Permissions::NONE)
            },
            Permissions::ALL,
        )
        .await
        .unwrap();
        let stored = get(&db, id).await.unwrap().unwrap().themes;
        assert!(stored.choose && !stored.all);
        assert_eq!(
            stored.ids,
            [custom, BuiltinTheme::Light.into()],
            "listed once each, sorted by name"
        );
        assert_eq!(theme_policy(&db, id).await.unwrap(), Some(stored));
        assert_eq!(theme_policy(&db, id + 100).await.unwrap(), None);

        let unknown = create(
            &db,
            &NewRole {
                themes: ThemePolicy {
                    ids: vec![ThemeId::Custom(999)],
                    ..some.clone()
                },
                ..new_role("Other", Permissions::NONE)
            },
            Permissions::ALL,
        )
        .await
        .unwrap_err();
        assert_eq!(
            refusal(unknown),
            Refusal::UnknownTheme(ThemeId::Custom(999))
        );

        // A change replaces the whole policy; a change to something else leaves it.
        let fixed = ThemePolicy {
            choose: false,
            all: true,
            ids: vec![],
        };
        let change = RoleUpdate {
            themes: Some(fixed.clone()),
            ..RoleUpdate::default()
        };
        assert!(update(&db, id, &change, Permissions::ALL).await.unwrap());
        assert_eq!(get(&db, id).await.unwrap().unwrap().themes, fixed);
        let rename = RoleUpdate {
            name: Some("Children".into()),
            ..RoleUpdate::default()
        };
        assert!(update(&db, id, &rename, Permissions::ALL).await.unwrap());
        assert_eq!(get(&db, id).await.unwrap().unwrap().themes, fixed);

        // The built-in Admin role's accounts always choose.
        let admin = builtin(&db, BuiltinRole::Admin).await.unwrap().id;
        let e = update(&db, admin, &change, Permissions::ALL)
            .await
            .unwrap_err();
        assert_eq!(refusal(e), Refusal::AdminRoleFixed);
    }

    #[tokio::test]
    async fn builtin_roles_stay() {
        let db = test_support::db().await;
        let admin = builtin(&db, BuiltinRole::Admin).await.unwrap();
        let default = builtin(&db, BuiltinRole::Default).await.unwrap();
        for role in [&admin, &default] {
            let e = delete(&db, role.id, Permissions::ALL).await.unwrap_err();
            assert_eq!(refusal(e), Refusal::BuiltinRole);
        }
        // The Admin role: its name changes, nothing else does.
        assert!(
            update(
                &db,
                admin.id,
                &RoleUpdate {
                    name: Some("Owner".into()),
                    ..Default::default()
                },
                Permissions::ALL,
            )
            .await
            .unwrap()
        );
        for change in [
            RoleUpdate {
                permissions: Some(Permissions::NONE),
                ..Default::default()
            },
            RoleUpdate {
                file_details: Some(false),
                ..Default::default()
            },
            RoleUpdate {
                all_libraries: Some(false),
                ..Default::default()
            },
            RoleUpdate {
                library_ids: Some(vec![]),
                ..Default::default()
            },
            RoleUpdate {
                playlists: Some(false),
                ..Default::default()
            },
            RoleUpdate {
                remote_streams: Some(1),
                ..Default::default()
            },
        ] {
            let e = update(&db, admin.id, &change, Permissions::ALL)
                .await
                .unwrap_err();
            assert_eq!(refusal(e), Refusal::AdminRoleFixed, "{change:?}");
        }
        let after = builtin(&db, BuiltinRole::Admin).await.unwrap();
        assert_eq!(after.name, "Owner");
        assert_eq!(after.permissions, Permissions::ALL);
        assert!(after.playlists);
        assert!(default.playlists, "a new server's roles have playlists");
        assert_eq!(
            (after.remote_streams, default.remote_streams),
            (0, 0),
            "no remote stream limit"
        );
        assert_eq!(remote_streams(&db, after.id).await.unwrap(), Some(0));
        // The default role can be edited.
        assert!(
            update(
                &db,
                default.id,
                &RoleUpdate {
                    file_details: Some(false),
                    playlists: Some(false),
                    remote_streams: Some(3),
                    ..Default::default()
                },
                Permissions::ALL,
            )
            .await
            .unwrap()
        );
        let default = builtin(&db, BuiltinRole::Default).await.unwrap();
        assert!(!default.file_details && !default.playlists);
        assert_eq!(default.remote_streams, 3);
    }

    #[tokio::test]
    async fn a_cap_stops_roles_beyond_it() {
        let db = test_support::db().await;
        let users_only = Permissions::from_list(&[Permission::ManageUsers]);
        let settings = Permissions::from_list(&[Permission::ManageSettings]);

        let e = create(&db, &new_role("Ops", settings), users_only)
            .await
            .unwrap_err();
        assert!(matches!(refusal(e), Refusal::Escalation(_)));
        let ops = create(&db, &new_role("Ops", settings), Permissions::ALL)
            .await
            .unwrap();
        let helpers = create(&db, &new_role("Helpers", users_only), users_only)
            .await
            .unwrap();

        // A role beyond the cap can't be touched, not even to rename or reduce it.
        for change in [
            RoleUpdate {
                name: Some("Renamed".into()),
                ..Default::default()
            },
            RoleUpdate {
                permissions: Some(Permissions::NONE),
                ..Default::default()
            },
        ] {
            let e = update(&db, ops, &change, users_only).await.unwrap_err();
            assert!(matches!(refusal(e), Refusal::Escalation(_)), "{change:?}");
        }
        let e = delete(&db, ops, users_only).await.unwrap_err();
        assert!(matches!(refusal(e), Refusal::Escalation(_)));
        // A role within the cap can't be raised beyond it.
        let e = update(
            &db,
            helpers,
            &RoleUpdate {
                permissions: Some(Permissions::ALL),
                ..Default::default()
            },
            users_only,
        )
        .await
        .unwrap_err();
        assert!(matches!(refusal(e), Refusal::Escalation(_)));
        assert_eq!(get(&db, ops).await.unwrap().unwrap().permissions, settings);
        assert_eq!(
            get(&db, helpers).await.unwrap().unwrap().permissions,
            users_only
        );
        assert!(delete(&db, helpers, users_only).await.unwrap());
    }

    /// A settings area stops at the cap like a permission does: in a role that has it, and in
    /// one that would get it.
    #[tokio::test]
    async fn a_cap_stops_settings_areas_beyond_it() {
        let db = test_support::db().await;
        let with = |areas: &[SettingsArea]| Permissions {
            settings: SettingsAreas::from_list(areas),
            ..Permissions::NONE
        };
        let email = with(&[SettingsArea::Email]);
        let both = with(&[SettingsArea::Email, SettingsArea::SignIn]);
        let e = create(&db, &new_role("Both", both), email)
            .await
            .unwrap_err();
        assert!(matches!(refusal(e), Refusal::Escalation(_)));
        let beyond = create(&db, &new_role("Both", both), both).await.unwrap();
        let within = create(&db, &new_role("Email", email), email).await.unwrap();

        let areas = |areas: SettingsAreas| RoleUpdate {
            settings_areas: Some(areas),
            ..Default::default()
        };
        let rename = RoleUpdate {
            name: Some("Renamed".into()),
            ..Default::default()
        };
        for (id, change) in [
            (within, areas(both.settings)),
            (beyond, areas(SettingsAreas::NONE)),
            (beyond, rename),
        ] {
            let e = update(&db, id, &change, email).await.unwrap_err();
            assert!(matches!(refusal(e), Refusal::Escalation(_)), "{change:?}");
        }
        let e = delete(&db, beyond, email).await.unwrap_err();
        assert!(matches!(refusal(e), Refusal::Escalation(_)));
        assert_eq!(get(&db, beyond).await.unwrap().unwrap().permissions, both);
        assert_eq!(get(&db, within).await.unwrap().unwrap().permissions, email);

        // The areas alone, then with the permissions: the list of areas wins.
        assert!(
            update(&db, within, &areas(both.settings), both)
                .await
                .unwrap()
        );
        assert_eq!(get(&db, within).await.unwrap().unwrap().permissions, both);
        let change = RoleUpdate {
            permissions: Some(Permissions::from_list(&[Permission::ManageSettings])),
            ..areas(email.settings)
        };
        assert!(
            update(&db, within, &change, Permissions::ALL)
                .await
                .unwrap()
        );
        assert_eq!(get(&db, within).await.unwrap().unwrap().permissions, email);
    }

    /// Someone who holds one area sets a role's list while an admin adds another to it. In
    /// either order the admin's stays: it comes last, or it puts the role out of reach.
    #[tokio::test(flavor = "multi_thread")]
    async fn an_area_added_at_the_same_moment_is_not_taken_away() {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("truckbed.db")).await.unwrap();
        let email = SettingsAreas::from_list(&[SettingsArea::Email]);
        let both = SettingsAreas::from_list(&[SettingsArea::Email, SettingsArea::SignIn]);
        let helper = Permissions {
            settings: email,
            ..Permissions::NONE
        };
        let set = |areas| RoleUpdate {
            settings_areas: Some(areas),
            ..Default::default()
        };
        for round in 0..40 {
            let new = new_role(&format!("Role {round}"), Permissions::NONE);
            let id = create(&db, &new, Permissions::ALL).await.unwrap();
            let run = |areas, cap| {
                let db = db.clone();
                tokio::spawn(async move { update(&db, id, &set(areas), cap).await })
            };
            let (theirs, admins) = (run(email, helper), run(both, Permissions::ALL));
            assert!(admins.await.unwrap().unwrap());
            if let Err(e) = theirs.await.unwrap() {
                assert!(matches!(refusal(e), Refusal::Escalation(_)));
            }
            let role = get(&db, id).await.unwrap().unwrap();
            assert_eq!(role.permissions.settings, both, "round {round}");
        }
        db.close().await;
    }

    #[test]
    fn effective_access_combines_the_role_and_the_users_list() {
        use LibraryAccess::{Own, Role, RolePlus};
        struct Case {
            full: bool,
            all: bool,
            role_ids: &'static [i64],
            mode: LibraryAccess,
            own: &'static [i64],
            want: (bool, &'static [i64]),
        }
        let case = |full, all, role_ids, mode, own, want| Case {
            full,
            all,
            role_ids,
            mode,
            own,
            want,
        };
        let cases = [
            case(false, true, &[], Role, &[5], (true, &[])),
            case(false, true, &[], RolePlus, &[5], (true, &[])),
            case(false, true, &[], Own, &[5, 2], (false, &[2, 5])),
            case(false, false, &[3, 1], Role, &[5], (false, &[1, 3])),
            case(
                false,
                false,
                &[3, 1],
                RolePlus,
                &[5, 3],
                (false, &[1, 3, 5]),
            ),
            case(false, false, &[3, 1], Own, &[], (false, &[])),
            case(true, false, &[3], Own, &[5], (true, &[])),
            case(true, false, &[3], Role, &[], (true, &[])),
        ];
        for Case {
            full,
            all,
            role_ids,
            mode,
            own,
            want: (want_all, want_ids),
        } in cases
        {
            assert_eq!(
                effective_access(full, all, role_ids, mode, own),
                (want_all, want_ids.to_vec()),
                "full {full}, all {all}, role {role_ids:?}, {mode}, own {own:?}"
            );
        }
    }
}
