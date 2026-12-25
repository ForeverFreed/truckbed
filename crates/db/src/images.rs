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

/// Images whose placeholder color hasn't been computed yet: `(item_id, kind, path)`.
pub async fn images_without_color(db: &Db, limit: i64) -> Result<Vec<(i64, ImageKind, String)>> {
    let rows: Vec<(i64, String, String)> = sqlx::query_as(
        "SELECT item_id, kind, path FROM item_images WHERE color IS NULL ORDER BY item_id LIMIT ?",
    )
    .bind(limit)
    .fetch_all(db.pool())
    .await?;
    rows.into_iter()
        .map(|(id, kind, path)| Ok((id, parse_enum(&kind)?, path)))
        .collect()
}

/// Stores an image's placeholder color. An empty string marks an image that couldn't be
/// read, so it isn't retried on every pass.
pub async fn set_image_color(db: &Db, item_id: i64, kind: ImageKind, color: &str) -> Result<()> {
    sqlx::query("UPDATE item_images SET color = ? WHERE item_id = ? AND kind = ?")
        .bind(color)
        .bind(item_id)
        .bind(kind.as_str())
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
        assert_eq!(images_without_color(&db, 10).await.unwrap().len(), 1);
        set_image_color(&db, id, ImageKind::Poster, "#102030")
            .await
            .unwrap();
        assert!(images_without_color(&db, 10).await.unwrap().is_empty());
        assert_eq!(
            image(&db, id, ImageKind::Poster)
                .await
                .unwrap()
                .unwrap()
                .color
                .as_deref(),
            Some("#102030")
        );
        set_image(&db, id, ImageKind::Poster, "/p.jpg", "tmdb")
            .await
            .unwrap();
        assert_eq!(
            images_without_color(&db, 10).await.unwrap().len(),
            1,
            "re-set image is recomputed"
        );
    }
}
