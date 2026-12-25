//! `themes` and `appearance`: custom themes and the server's theme.
//!
//! What names a theme (the server's theme, a role's list, a person's preference) may outlive
//! it: readers settle such a name with [`ThemeChoice::settled`] instead of failing.

use sqlx::FromRow;
use truckbed_core::model::ColorScheme;
use truckbed_core::theme::{ThemeChoice, ThemeColors, ThemeId};

use crate::{Db, DbError, Refusal, Result, now_ms};

/// The most custom themes a server keeps.
pub const MAX_CUSTOM_THEMES: i64 = 50;

/// A custom theme, as stored.
#[derive(Debug, Clone, PartialEq)]
pub struct CustomTheme {
    pub id: i64,
    pub name: String,
    pub colors: ThemeColors,
    pub created_at: i64,
}

impl CustomTheme {
    pub fn theme_id(&self) -> ThemeId {
        ThemeId::Custom(self.id)
    }
}

#[derive(FromRow)]
struct ThemeRow {
    id: i64,
    name: String,
    colors: String,
    created_at: i64,
}

impl TryFrom<ThemeRow> for CustomTheme {
    type Error = DbError;

    fn try_from(row: ThemeRow) -> Result<Self> {
        let colors = serde_json::from_str(&row.colors)
            .map_err(|e| DbError::Corrupt(format!("theme {}'s colors: {e}", row.id)))?;
        Ok(Self {
            id: row.id,
            name: row.name,
            colors,
            created_at: row.created_at,
        })
    }
}

fn name_conflict(name: &str) -> impl FnOnce(sqlx::Error) -> DbError + '_ {
    move |e| match e {
        sqlx::Error::Database(d) if d.is_unique_violation() => {
            DbError::Conflict(format!("theme name `{name}`"))
        }
        e => e.into(),
    }
}

fn colors_json(colors: &ThemeColors) -> Result<String> {
    serde_json::to_string(colors).map_err(|e| DbError::Corrupt(e.to_string()))
}

/// Every custom theme, by name.
pub async fn list(db: &Db) -> Result<Vec<CustomTheme>> {
    let rows: Vec<ThemeRow> = sqlx::query_as(
        "SELECT id, name, colors, created_at FROM themes ORDER BY name COLLATE NOCASE",
    )
    .fetch_all(db.pool())
    .await?;
    rows.into_iter().map(TryInto::try_into).collect()
}

pub async fn get(db: &Db, id: i64) -> Result<Option<CustomTheme>> {
    let row: Option<ThemeRow> =
        sqlx::query_as("SELECT id, name, colors, created_at FROM themes WHERE id = ?")
            .bind(id)
            .fetch_optional(db.pool())
            .await?;
    row.map(TryInto::try_into).transpose()
}

/// Whether each theme is dark or light, for [`ThemeChoice::settled`] and
/// [`ThemeChoice::problem`]: `None` for a theme that doesn't exist.
pub fn scheme_in(custom: &[CustomTheme]) -> impl Fn(ThemeId) -> Option<ColorScheme> + '_ {
    move |id| match id {
        ThemeId::Builtin(theme) => Some(theme.scheme()),
        ThemeId::Custom(id) => custom
            .iter()
            .find(|t| t.id == id)
            .map(|t| t.colors.scheme()),
    }
}

/// Adds a custom theme and returns its id. Refused at [`MAX_CUSTOM_THEMES`]; the count and
/// the insert are one statement.
pub async fn create(db: &Db, name: &str, colors: &ThemeColors) -> Result<i64> {
    let now = now_ms();
    let id: Option<i64> = sqlx::query_scalar(
        "INSERT INTO themes (name, colors, created_at, updated_at)
         SELECT ?, ?, ?, ? WHERE (SELECT COUNT(*) FROM themes) < ?
         RETURNING id",
    )
    .bind(name)
    .bind(colors_json(colors)?)
    .bind(now)
    .bind(now)
    .bind(MAX_CUSTOM_THEMES)
    .fetch_optional(db.pool())
    .await
    .map_err(name_conflict(name))?;
    id.ok_or_else(|| Refusal::TooManyThemes.into())
}

/// Changes a custom theme's name, colors or both; `false` when there is no such theme.
pub async fn update(
    db: &Db,
    id: i64,
    name: Option<&str>,
    colors: Option<&ThemeColors>,
) -> Result<bool> {
    let colors = colors.map(colors_json).transpose()?;
    let done = sqlx::query(
        "UPDATE themes SET name = COALESCE(?, name), colors = COALESCE(?, colors), updated_at = ?
         WHERE id = ?",
    )
    .bind(name)
    .bind(colors)
    .bind(now_ms())
    .bind(id)
    .execute(db.pool())
    .await
    .map_err(name_conflict(name.unwrap_or_default()))?;
    Ok(done.rows_affected() > 0)
}

/// Deletes a custom theme and takes it off every role's list; `false` when there is no such
/// theme. The server's theme and people's preferences may still name it: they read as the
/// default theme from then on.
pub async fn delete(db: &Db, id: i64) -> Result<bool> {
    let mut tx = db.pool().begin_with("BEGIN IMMEDIATE").await?;
    let done = sqlx::query("DELETE FROM themes WHERE id = ?")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    sqlx::query("DELETE FROM role_themes WHERE theme = ?")
        .bind(ThemeId::Custom(id).to_string())
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(done.rows_affected() > 0)
}

/// The server's theme, as saved. A name that isn't a theme id reads as the default.
pub async fn appearance(db: &Db) -> Result<ThemeChoice> {
    let (match_device, theme, dark_theme, light_theme): (bool, String, String, String) =
        sqlx::query_as(
            "SELECT match_device, theme, dark_theme, light_theme FROM appearance WHERE id = 1",
        )
        .fetch_one(db.pool())
        .await?;
    let default = ThemeChoice::default();
    Ok(ThemeChoice {
        match_device,
        theme: theme.parse().unwrap_or(default.theme),
        dark_theme: dark_theme.parse().unwrap_or(default.dark_theme),
        light_theme: light_theme.parse().unwrap_or(default.light_theme),
    })
}

pub async fn set_appearance(db: &Db, choice: &ThemeChoice) -> Result<()> {
    sqlx::query(
        "UPDATE appearance SET match_device = ?, theme = ?, dark_theme = ?, light_theme = ?
         WHERE id = 1",
    )
    .bind(choice.match_device)
    .bind(choice.theme.to_string())
    .bind(choice.dark_theme.to_string())
    .bind(choice.light_theme.to_string())
    .execute(db.pool())
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::roles::{self, NewRole};
    use crate::test_support;
    use truckbed_core::model::{BuiltinTheme, Permissions};
    use truckbed_core::theme::ThemePolicy;

    fn colors(bg: &str, text: &str) -> ThemeColors {
        ThemeColors {
            bg: bg.into(),
            surface1: bg.into(),
            surface2: bg.into(),
            surface3: bg.into(),
            border: "#808080".into(),
            text1: text.into(),
            text2: text.into(),
            text3: text.into(),
            accent: "#e8a23a".into(),
            accent_hover: "#f0b358".into(),
            on_accent: "#141414".into(),
            accent_text: "#e8a23a".into(),
            success: "#4caf7a".into(),
            warning: "#d9a441".into(),
            danger: "#e05a4f".into(),
            danger_text: "#ec6e64".into(),
            info: "#5b9bd5".into(),
        }
    }

    #[tokio::test]
    async fn create_list_update_delete() {
        let db = test_support::db().await;
        assert!(list(&db).await.unwrap().is_empty());
        let night = create(&db, "Night", &colors("#000000", "#ffffff"))
            .await
            .unwrap();
        let day = create(&db, "day", &colors("#ffffff", "#000000"))
            .await
            .unwrap();
        let themes = list(&db).await.unwrap();
        assert_eq!(
            themes.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(),
            ["day", "Night"],
            "by name, whatever the case"
        );
        assert_eq!(get(&db, night).await.unwrap().unwrap().name, "Night");
        assert_eq!(get(&db, night + 100).await.unwrap(), None);

        let scheme = scheme_in(&themes);
        assert_eq!(scheme(ThemeId::Custom(night)), Some(ColorScheme::Dark));
        assert_eq!(scheme(ThemeId::Custom(day)), Some(ColorScheme::Light));
        assert_eq!(scheme(ThemeId::Custom(day + 100)), None);
        assert_eq!(scheme(BuiltinTheme::Light.into()), Some(ColorScheme::Light));

        let dup = create(&db, "NIGHT", &colors("#000000", "#ffffff"))
            .await
            .unwrap_err();
        assert!(dup.is_unique_violation(), "names are unique, any case");
        let dup = update(&db, day, Some("night"), None).await.unwrap_err();
        assert!(dup.is_unique_violation());

        assert!(update(&db, day, Some("Noon"), None).await.unwrap());
        let noon = get(&db, day).await.unwrap().unwrap();
        assert_eq!(noon.name, "Noon");
        assert_eq!(noon.colors, colors("#ffffff", "#000000"), "colors kept");
        let gray = colors("#eeeeee", "#111111");
        assert!(update(&db, day, None, Some(&gray)).await.unwrap());
        let noon = get(&db, day).await.unwrap().unwrap();
        assert_eq!((noon.name.as_str(), &noon.colors), ("Noon", &gray));
        assert!(!update(&db, day + 100, Some("x"), None).await.unwrap());

        assert!(delete(&db, day).await.unwrap());
        assert!(!delete(&db, day).await.unwrap());
        assert_eq!(list(&db).await.unwrap().len(), 1);
    }

    #[tokio::test]
    async fn a_deleted_themes_id_is_not_used_again_and_leaves_role_lists() {
        let db = test_support::db().await;
        let first = create(&db, "One", &colors("#000000", "#ffffff"))
            .await
            .unwrap();
        let role = roles::create(
            &db,
            &NewRole {
                name: "Kids".into(),
                all_libraries: true,
                library_ids: vec![],
                file_details: true,
                permissions: Permissions::NONE,
                themes: ThemePolicy {
                    choose: true,
                    all: false,
                    ids: vec![ThemeId::Custom(first), BuiltinTheme::Light.into()],
                },
                languages: Default::default(),
                playlists: true,
                remote_streams: 0,
            },
            Permissions::ALL,
        )
        .await
        .unwrap();
        assert!(delete(&db, first).await.unwrap());
        let second = create(&db, "Two", &colors("#000000", "#ffffff"))
            .await
            .unwrap();
        assert!(second > first, "{second} names a new theme, not {first}");
        assert_eq!(
            roles::get(&db, role).await.unwrap().unwrap().themes.ids,
            [BuiltinTheme::Light.into()]
        );
    }

    #[tokio::test]
    async fn the_count_is_capped() {
        let db = test_support::db().await;
        for n in 0..MAX_CUSTOM_THEMES {
            create(&db, &format!("Theme {n}"), &colors("#000000", "#ffffff"))
                .await
                .unwrap();
        }
        let over = create(&db, "One more", &colors("#000000", "#ffffff"))
            .await
            .unwrap_err();
        assert!(
            matches!(over, DbError::Refused(Refusal::TooManyThemes)),
            "{over}"
        );
        assert_eq!(list(&db).await.unwrap().len() as i64, MAX_CUSTOM_THEMES);
    }

    #[tokio::test]
    async fn the_servers_theme_starts_as_the_default_and_is_saved() {
        let db = test_support::db().await;
        assert_eq!(appearance(&db).await.unwrap(), ThemeChoice::default());
        let pair = ThemeChoice {
            match_device: true,
            theme: BuiltinTheme::Midnight.into(),
            dark_theme: BuiltinTheme::Aurora.into(),
            light_theme: ThemeId::Custom(4),
        };
        set_appearance(&db, &pair).await.unwrap();
        assert_eq!(appearance(&db).await.unwrap(), pair);

        // A name that is no theme reads as the default, the light theme's as the default light one.
        for gone in ["fjord", "paper", "neon"] {
            for (column, others) in [
                ("theme", "dark_theme = 'midnight', light_theme = 'custom-4'"),
                ("dark_theme", "theme = 'midnight', light_theme = 'custom-4'"),
                ("light_theme", "theme = 'midnight', dark_theme = 'midnight'"),
            ] {
                sqlx::query(sqlx::AssertSqlSafe(format!(
                    "UPDATE appearance SET {column} = '{gone}', {others}"
                )))
                .execute(db.pool())
                .await
                .unwrap();
                let midnight = ThemeId::Builtin(BuiltinTheme::Midnight);
                let mut expected = ThemeChoice {
                    match_device: true,
                    theme: midnight,
                    dark_theme: midnight,
                    light_theme: ThemeId::Custom(4),
                };
                match column {
                    "theme" => expected.theme = ThemeId::DEFAULT,
                    "dark_theme" => expected.dark_theme = ThemeId::DEFAULT,
                    _ => expected.light_theme = ThemeId::DEFAULT_LIGHT,
                }
                assert_eq!(
                    appearance(&db).await.unwrap(),
                    expected,
                    "{column} = {gone}"
                );
            }
        }
        set_appearance(&db, &pair).await.unwrap();
        sqlx::query("UPDATE appearance SET theme = 'neon', light_theme = ''")
            .execute(db.pool())
            .await
            .unwrap();
        assert_eq!(
            appearance(&db).await.unwrap(),
            ThemeChoice {
                match_device: true,
                dark_theme: BuiltinTheme::Aurora.into(),
                ..ThemeChoice::default()
            }
        );
    }
}
