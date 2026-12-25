//! `smart_views`: saved library views per user (DESIGN.md §10, Smart views in the sidebar).

use sqlx::{AssertSqlSafe, FromRow};

use crate::{Db, Result, now_ms};

#[derive(Debug, Clone, PartialEq, FromRow)]
pub struct SmartView {
    pub id: i64,
    pub user_id: i64,
    pub library_id: i64,
    pub name: String,
    /// The saved view as JSON (the API defines and validates it).
    pub query: String,
    pub position: i64,
    pub created_at: i64,
    pub updated_at: i64,
}

/// The most views one account keeps.
pub const MAX_VIEWS: i64 = 100;

const COLUMNS: &str = "id, user_id, library_id, name, query, position, created_at, updated_at";

/// A user's views, in sidebar order.
pub async fn list(db: &Db, user_id: i64) -> Result<Vec<SmartView>> {
    Ok(sqlx::query_as(AssertSqlSafe(format!(
        "SELECT {COLUMNS} FROM smart_views WHERE user_id = ? ORDER BY position, id"
    )))
    .bind(user_id)
    .fetch_all(db.pool())
    .await?)
}

/// One of the user's views (`None` for someone else's).
pub async fn get(db: &Db, user_id: i64, id: i64) -> Result<Option<SmartView>> {
    Ok(sqlx::query_as(AssertSqlSafe(format!(
        "SELECT {COLUMNS} FROM smart_views WHERE id = ? AND user_id = ?"
    )))
    .bind(id)
    .bind(user_id)
    .fetch_optional(db.pool())
    .await?)
}

/// Adds a view at the end of the user's list. `None` when the user already keeps
/// [`MAX_VIEWS`]: the count and the insert are one statement.
pub async fn create(
    db: &Db,
    user_id: i64,
    library_id: i64,
    name: &str,
    query: &str,
) -> Result<Option<SmartView>> {
    let now = now_ms();
    Ok(sqlx::query_as(AssertSqlSafe(format!(
        "INSERT INTO smart_views (user_id, library_id, name, query, position, created_at, updated_at)
         SELECT ?1, ?2, ?3, ?4,
             (SELECT COALESCE(MAX(position), -1) + 1 FROM smart_views WHERE user_id = ?1), ?5, ?5
         WHERE (SELECT COUNT(*) FROM smart_views WHERE user_id = ?1) < ?6
         RETURNING {COLUMNS}"
    )))
    .bind(user_id)
    .bind(library_id)
    .bind(name)
    .bind(query)
    .bind(now)
    .bind(MAX_VIEWS)
    .fetch_optional(db.pool())
    .await?)
}

/// Renames a view and replaces what it shows. `None` when it isn't the user's.
pub async fn update(
    db: &Db,
    user_id: i64,
    id: i64,
    name: &str,
    query: &str,
) -> Result<Option<SmartView>> {
    Ok(sqlx::query_as(AssertSqlSafe(format!(
        "UPDATE smart_views SET name = ?, query = ?, updated_at = ?
         WHERE id = ? AND user_id = ? RETURNING {COLUMNS}"
    )))
    .bind(name)
    .bind(query)
    .bind(now_ms())
    .bind(id)
    .bind(user_id)
    .fetch_optional(db.pool())
    .await?)
}

/// `false` when there was no such view of the user's.
pub async fn delete(db: &Db, user_id: i64, id: i64) -> Result<bool> {
    let done = sqlx::query("DELETE FROM smart_views WHERE id = ? AND user_id = ?")
        .bind(id)
        .bind(user_id)
        .execute(db.pool())
        .await?;
    Ok(done.rows_affected() > 0)
}

#[cfg(test)]
mod tests {
    use truckbed_core::model::{BuiltinRole, LibraryKind};

    use super::*;
    use crate::test_support;

    #[tokio::test]
    async fn views_are_per_user_in_order_and_go_with_their_library() {
        let db = test_support::db().await;
        let a = test_support::user(&db, "a", BuiltinRole::Default).await;
        let b = test_support::user(&db, "b", BuiltinRole::Default).await;
        let lib = test_support::library(&db, LibraryKind::Movies).await;

        let first = create(&db, a, lib, "Unwatched 4K", "{}")
            .await
            .unwrap()
            .unwrap();
        let second = create(&db, a, lib, "Short ones", "{}")
            .await
            .unwrap()
            .unwrap();
        create(&db, b, lib, "B's", "{}").await.unwrap();
        assert_eq!((first.position, second.position), (0, 1));
        let mine: Vec<_> = list(&db, a)
            .await
            .unwrap()
            .into_iter()
            .map(|v| v.name)
            .collect();
        assert_eq!(mine, ["Unwatched 4K", "Short ones"]);

        // Someone else's view can't be read, changed or deleted.
        assert!(get(&db, b, first.id).await.unwrap().is_none());
        assert!(update(&db, b, first.id, "x", "{}").await.unwrap().is_none());
        assert!(!delete(&db, b, first.id).await.unwrap());

        let renamed = update(&db, a, first.id, "4K to watch", r#"{"sort":"year"}"#)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(renamed.name, "4K to watch");
        assert_eq!(renamed.query, r#"{"sort":"year"}"#);
        assert!(delete(&db, a, second.id).await.unwrap());
        assert_eq!(list(&db, a).await.unwrap().len(), 1);

        // Full: refused, whoever else has room.
        for n in 1..MAX_VIEWS {
            let view = create(&db, a, lib, &format!("v{n}"), "{}").await.unwrap();
            assert!(view.is_some(), "{n}");
        }
        assert_eq!(create(&db, a, lib, "Over", "{}").await.unwrap(), None);
        assert!(create(&db, b, lib, "B's 2", "{}").await.unwrap().is_some());

        // Deleting the library deletes its views.
        crate::libraries::delete(&db, lib).await.unwrap();
        assert!(list(&db, a).await.unwrap().is_empty());
    }
}
