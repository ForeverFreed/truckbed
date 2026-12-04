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

pub async fn count(db: &Db, user_id: i64) -> Result<i64> {
    Ok(
        sqlx::query_scalar("SELECT COUNT(*) FROM smart_views WHERE user_id = ?")
            .bind(user_id)
            .fetch_one(db.pool())
            .await?,
    )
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

/// Adds a view at the end of the user's list.
pub async fn create(
    db: &Db,
    user_id: i64,
    library_id: i64,
    name: &str,
    query: &str,
) -> Result<SmartView> {
    let now = now_ms();
    Ok(sqlx::query_as(AssertSqlSafe(format!(
        "INSERT INTO smart_views (user_id, library_id, name, query, position, created_at, updated_at)
         VALUES (?, ?, ?, ?, (SELECT COALESCE(MAX(position), -1) + 1 FROM smart_views WHERE user_id = ?), ?, ?)
         RETURNING {COLUMNS}"
    )))
    .bind(user_id)
    .bind(library_id)
    .bind(name)
    .bind(query)
    .bind(user_id)
    .bind(now)
    .bind(now)
    .fetch_one(db.pool())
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
    use truckbed_core::model::{LibraryKind, Role};

    use super::*;
    use crate::test_support;

    #[tokio::test]
    async fn views_are_per_user_in_order_and_go_with_their_library() {
        let db = test_support::db().await;
        let a = test_support::user(&db, "a", Role::User).await;
        let b = test_support::user(&db, "b", Role::User).await;
        let lib = test_support::library(&db, LibraryKind::Movies).await;

        let first = create(&db, a, lib, "Unwatched 4K", "{}").await.unwrap();
        let second = create(&db, a, lib, "Short ones", "{}").await.unwrap();
        create(&db, b, lib, "B's", "{}").await.unwrap();
        assert_eq!((first.position, second.position), (0, 1));
        let mine: Vec<_> = list(&db, a)
            .await
            .unwrap()
            .into_iter()
            .map(|v| v.name)
            .collect();
        assert_eq!(mine, ["Unwatched 4K", "Short ones"]);
        assert_eq!(count(&db, a).await.unwrap(), 2);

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
        assert_eq!(count(&db, a).await.unwrap(), 1);

        // Deleting the library deletes its views.
        crate::libraries::delete(&db, lib).await.unwrap();
        assert!(list(&db, a).await.unwrap().is_empty());
    }
}
