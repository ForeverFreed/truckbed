//! The pictures of items (posters, backdrops, thumbs and logos) and their placeholder colors.

use truckbed_core::model::ImageKind;

use crate::{Db, Result, now_ms, parse_enum};

#[derive(Debug, Clone, PartialEq)]
pub struct Image {
    pub kind: ImageKind,
    pub path: String,
    pub source: String,
    pub updated_at: i64,
    /// `#rrggbb` placeholder color, once computed.
    pub color: Option<String>,
}

pub async fn set_image(
    db: &Db,
    item_id: i64,
    kind: ImageKind,
    path: &str,
    source: &str,
) -> Result<()> {
    sqlx::query(
        "INSERT INTO item_images (item_id, kind, path, source, updated_at) VALUES (?, ?, ?, ?, ?)
         ON CONFLICT (item_id, kind) DO UPDATE
         SET path = excluded.path, source = excluded.source, updated_at = excluded.updated_at,
             color = NULL",
    )
    .bind(item_id)
    .bind(kind.as_str())
    .bind(path)
    .bind(source)
    .bind(now_ms())
    .execute(db.pool())
    .await?;
    Ok(())
}

pub async fn images(db: &Db, item_id: i64) -> Result<Vec<Image>> {
    let rows: Vec<(String, String, String, i64, Option<String>)> = sqlx::query_as(
        "SELECT kind, path, source, updated_at, color FROM item_images WHERE item_id = ? ORDER BY kind",
    )
    .bind(item_id)
    .fetch_all(db.pool())
    .await?;
    rows.into_iter()
        .map(|(kind, path, source, updated_at, color)| {
            Ok(Image {
                kind: parse_enum(&kind)?,
                path,
                source,
                updated_at,
                color,
            })
        })
        .collect()
}

/// Images whose placeholder color hasn't been computed yet, each with the id of its item.
pub async fn images_without_color(db: &Db, limit: i64) -> Result<Vec<(i64, Image)>> {
    let rows: Vec<(i64, String, String, String, i64)> = sqlx::query_as(
        "SELECT item_id, kind, path, source, updated_at FROM item_images
         WHERE color IS NULL ORDER BY item_id LIMIT ?",
    )
    .bind(limit)
    .fetch_all(db.pool())
    .await?;
    rows.into_iter()
        .map(|(id, kind, path, source, updated_at)| {
            let image = Image {
                kind: parse_enum(&kind)?,
                path,
                source,
                updated_at,
                color: None,
            };
            Ok((id, image))
        })
        .collect()
}

/// Stores the placeholder color of an image as it was at `updated_at`: another one that took
/// its place since needs its own. An empty string marks an image that couldn't be read, so it
/// isn't retried on every pass.
pub async fn set_image_color(
    db: &Db,
    item_id: i64,
    kind: ImageKind,
    updated_at: i64,
    color: &str,
) -> Result<()> {
    sqlx::query(
        "UPDATE item_images SET color = ? WHERE item_id = ? AND kind = ? AND updated_at = ?",
    )
    .bind(color)
    .bind(item_id)
    .bind(kind.as_str())
    .bind(updated_at)
    .execute(db.pool())
    .await?;
    Ok(())
}

pub async fn image(db: &Db, item_id: i64, kind: ImageKind) -> Result<Option<Image>> {
    Ok(images(db, item_id)
        .await?
        .into_iter()
        .find(|i| i.kind == kind))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::items::upsert_scanned;
    use crate::test_support::{self, scanned};
    use truckbed_core::model::{ItemKind, LibraryKind};

    #[tokio::test]
    async fn image_colors_reset_when_the_image_changes() {
        let db = test_support::db().await;
        let lib = test_support::library(&db, LibraryKind::Movies).await;
        let (id, _) = upsert_scanned(&db, &scanned(lib, ItemKind::Movie, "m", "M"))
            .await
            .unwrap();
        set_image(&db, id, ImageKind::Poster, "/p.jpg", "local")
            .await
            .unwrap();
        let old = images_without_color(&db, 10).await.unwrap();
        assert_eq!(old.len(), 1);
        let (_, old) = &old[0];
        set_image_color(&db, id, old.kind, old.updated_at, "#102030")
            .await
            .unwrap();
        assert!(images_without_color(&db, 10).await.unwrap().is_empty());
        let color = async || {
            let poster = image(&db, id, ImageKind::Poster).await.unwrap();
            poster.unwrap().color
        };
        assert_eq!(color().await.as_deref(), Some("#102030"));
        set_image(&db, id, ImageKind::Poster, "/p.jpg", "tmdb")
            .await
            .unwrap();
        assert_eq!(
            images_without_color(&db, 10).await.unwrap().len(),
            1,
            "re-set image is recomputed"
        );
        // Set in another millisecond than the first.
        sqlx::query("UPDATE item_images SET updated_at = updated_at + 1")
            .execute(db.pool())
            .await
            .unwrap();
        // Computed from the first one, and only stored when the second is there.
        set_image_color(&db, id, old.kind, old.updated_at, "#102030")
            .await
            .unwrap();
        assert_eq!(color().await, None, "that is the old image's");
    }
}
