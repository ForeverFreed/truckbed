//! What a title (a movie or a series) is matched with: the entry at the metadata provider that
//! it is, where that came from, and what the names on disk say (docs/decisions.md, Fixing a
//! wrong match).

use std::collections::BTreeMap;

use truckbed_core::model::MatchSource;

use crate::items::{self, ItemMetadata};
use crate::{Db, Result, parse_enum};

/// A title's ids: provider (`tmdb`, `imdb`, `tvdb`, or one a plugin knows) to its id there.
pub type Ids = BTreeMap<String, String>;

/// What is stored about a title's match.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Match {
    /// The entry someone picked: provider and id. It stays until it is taken back.
    pub pick: Option<(String, String)>,
    /// The ids in the title's folder or file name.
    pub name_ids: Ids,
    /// The ids of the entry whose details the title shows.
    pub ids: Ids,
    /// Where that entry came from. `None`: there is none, or it isn't known.
    pub source: Option<MatchSource>,
    /// The title and the year in the folder or file name.
    pub scan_title: String,
    pub scan_year: Option<i32>,
}

/// What happens to a title's pick.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PickChange<'a> {
    Keep,
    Set { provider: &'a str, value: &'a str },
    Clear,
}

/// A title's match, to be stored.
#[derive(Debug, Clone, Copy)]
pub struct NewMatch<'a> {
    pub pick: PickChange<'a>,
    pub source: Option<MatchSource>,
    /// Added to the ids the title has, unless the entry is `another`: then they are its ids.
    pub ids: &'a Ids,
    /// It is another entry than the one the title shows: everything that one gave goes, for a
    /// series that of its seasons and episodes too.
    pub another: bool,
    /// The entry's texts. With them the title waits to be refreshed, for its artwork and what
    /// plugins add. `None`: the title shows this entry already.
    pub metadata: Option<&'a ItemMetadata>,
}

/// What storing another entry leaves to be done.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Stored {
    /// The files of the old entry's artwork: nothing uses them any more.
    pub artwork: Vec<String>,
    /// The seasons and episodes that wait to be looked up under the new entry, parents before
    /// children. Missing ones aren't among them: they wait until they are back.
    pub below: Vec<i64>,
}

/// A title's match; `None` when there is no such item.
pub async fn get(db: &Db, item_id: i64) -> Result<Option<Match>> {
    type Row = (
        Option<String>,
        String,
        Option<i32>,
        Option<String>,
        Option<String>,
    );
    let row: Option<Row> = sqlx::query_as(
        "SELECT i.match_source, COALESCE(i.scan_title, i.title), i.scan_year, p.provider, p.value
         FROM items i LEFT JOIN item_picks p ON p.item_id = i.id WHERE i.id = ?",
    )
    .bind(item_id)
    .fetch_optional(db.pool())
    .await?;
    let Some((source, scan_title, scan_year, provider, value)) = row else {
        return Ok(None);
    };
    let name_ids: Vec<(String, String)> =
        sqlx::query_as("SELECT provider, value FROM item_name_ids WHERE item_id = ?")
            .bind(item_id)
            .fetch_all(db.pool())
            .await?;
    Ok(Some(Match {
        pick: provider.zip(value),
        name_ids: name_ids.into_iter().collect(),
        ids: items::external_ids(db, item_id)
            .await?
            .into_iter()
            .collect(),
        source: source.as_deref().map(parse_enum).transpose()?,
        scan_title,
        scan_year,
    }))
}

/// Stores a title's match in one transaction. `None`: there is no such item any more, and
/// nothing was stored.
pub async fn set(db: &Db, item_id: i64, new: &NewMatch<'_>) -> Result<Option<Stored>> {
    let mut tx = db.pool().begin_with("BEGIN IMMEDIATE").await?;
    let there: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM items WHERE id = ?)")
        .bind(item_id)
        .fetch_one(&mut *tx)
        .await?;
    if !there {
        return Ok(None);
    }
    match new.pick {
        PickChange::Keep => {}
        PickChange::Set { provider, value } => {
            sqlx::query(
                "INSERT INTO item_picks (item_id, provider, value) VALUES (?, ?, ?)
                 ON CONFLICT (item_id) DO UPDATE
                 SET provider = excluded.provider, value = excluded.value",
            )
            .bind(item_id)
            .bind(provider)
            .bind(value)
            .execute(&mut *tx)
            .await?;
        }
        PickChange::Clear => {
            sqlx::query("DELETE FROM item_picks WHERE item_id = ?")
                .bind(item_id)
                .execute(&mut *tx)
                .await?;
        }
    }
    let mut stored = Stored::default();
    if new.another {
        (stored.artwork, stored.below) = items::forget_subtree_on(&mut tx, item_id).await?;
    }
    for (provider, value) in new.ids {
        items::set_external_id_on(&mut tx, item_id, provider, value).await?;
    }
    sqlx::query("UPDATE items SET match_source = ? WHERE id = ?")
        .bind(new.source.map(MatchSource::as_str))
        .bind(item_id)
        .execute(&mut *tx)
        .await?;
    if let Some(metadata) = new.metadata {
        items::set_metadata_on(&mut tx, item_id, metadata).await?;
        sqlx::query("UPDATE items SET metadata_wanted = 1 WHERE id = ?")
            .bind(item_id)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok(Some(stored))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::images::{images, set_image};
    use crate::items::{Item, clear_metadata_refreshed, needing_metadata, set_external_id};
    use crate::items::{set_metadata, upsert_scanned};
    use crate::test_support::{self, scanned};
    use crate::{playlists, user_data};
    use truckbed_core::model::{BuiltinRole, ImageKind, ItemKind, LibraryKind};

    fn ids(list: &[(&str, &str)]) -> Ids {
        list.iter()
            .map(|(p, v)| ((*p).to_owned(), (*v).to_owned()))
            .collect()
    }

    /// Everything an entry can give a title.
    fn every_text() -> ItemMetadata {
        ItemMetadata {
            title: Some("The Wrong One".into()),
            original_title: Some("Der Falsche".into()),
            sort_title: None,
            year: Some(1986),
            overview: Some("Wrong.".into()),
            tagline: Some("Wrong, too.".into()),
            premiere_date: Some("1986-01-01".into()),
            runtime_ms: Some(60_000),
            community_rating: Some(2.0),
            official_rating: Some("G".into()),
            genres: Some(vec!["Farce".into()]),
            studios: Some(vec!["Wrong Inc.".into()]),
        }
    }

    /// A title as a scan and a refresh leave it, with a downloaded poster and a local logo.
    async fn matched(db: &Db, item: &items::ScannedItem<'_>) -> i64 {
        let (id, _) = upsert_scanned(db, item).await.unwrap();
        set_metadata(db, id, &every_text()).await.unwrap();
        for (provider, value) in [("tmdb", "1"), ("imdb", "tt0000001"), ("probe", "p1")] {
            set_external_id(db, id, provider, value).await.unwrap();
        }
        for (kind, source) in [
            (ImageKind::Poster, "tmdb"),
            (ImageKind::Thumb, "plugin:probe"),
            (ImageKind::Logo, "local"),
        ] {
            let path = format!("/{id}/{}.jpg", kind.as_str());
            set_image(db, id, kind, &path, source).await.unwrap();
        }
        id
    }

    async fn read(db: &Db, id: i64) -> Item {
        items::get(db, id).await.unwrap().unwrap()
    }

    /// Nothing of [`every_text`] is left on an item.
    fn assert_bare(item: &Item) {
        let texts = [
            &item.original_title,
            &item.overview,
            &item.tagline,
            &item.premiere_date,
            &item.official_rating,
        ];
        assert_eq!(texts, [&None; 5], "{item:?}");
        assert_eq!((item.runtime_ms, item.community_rating), (None, None));
        assert!(item.genres.is_empty() && item.studios.is_empty());
    }

    async fn artwork(db: &Db, id: i64) -> Vec<ImageKind> {
        let all = images(db, id).await.unwrap();
        all.into_iter().map(|i| i.kind).collect()
    }

    /// A new pick takes the place of the one before it, and taking it back leaves none. An
    /// entry the title shows already changes nothing but where it came from.
    #[tokio::test]
    async fn a_title_has_one_pick() {
        let db = test_support::db().await;
        let lib = test_support::library(&db, LibraryKind::Movies).await;
        let id = matched(&db, &scanned(lib, ItemKind::Movie, "m", "Heat")).await;
        let (before, pictures) = (read(&db, id).await, artwork(&db, id).await);
        let none = Ids::new();
        let change = |pick, source| NewMatch {
            pick,
            source,
            ids: &none,
            another: false,
            metadata: None,
        };
        let stored = async || get(&db, id).await.unwrap().unwrap();
        assert_eq!((stored().await.pick, stored().await.source), (None, None));
        for value in ["1", "2"] {
            let provider = "tmdb";
            let new = change(PickChange::Set { provider, value }, Some(MatchSource::Hand));
            let left = set(&db, id, &new).await.unwrap();
            assert_eq!(left, Some(Stored::default()));
            let now = stored().await;
            assert_eq!(now.pick, Some((provider.to_owned(), value.to_owned())));
            assert_eq!(now.source, Some(MatchSource::Hand));
        }
        // Another source's word doesn't touch it.
        let new = change(PickChange::Keep, Some(MatchSource::Hand));
        set(&db, id, &new).await.unwrap();
        assert_eq!(stored().await.pick, Some(("tmdb".into(), "2".into())));

        let new = change(PickChange::Clear, Some(MatchSource::Search));
        set(&db, id, &new).await.unwrap();
        let now = stored().await;
        assert_eq!((now.pick, now.source), (None, Some(MatchSource::Search)));
        assert_eq!(
            now.ids,
            ids(&[("imdb", "tt0000001"), ("probe", "p1"), ("tmdb", "1")])
        );
        assert_eq!(read(&db, id).await, before);
        assert_eq!(artwork(&db, id).await, pictures);
        assert!(needing_metadata(&db, lib).await.unwrap().is_empty());
        assert_eq!(set(&db, 9_999, &new).await.unwrap(), None);
    }

    /// The column's list of words is the enum's.
    #[tokio::test]
    async fn every_source_is_stored() {
        let db = test_support::db().await;
        let lib = test_support::library(&db, LibraryKind::Movies).await;
        let (id, _) = upsert_scanned(&db, &scanned(lib, ItemKind::Movie, "m", "Heat"))
            .await
            .unwrap();
        for source in MatchSource::ALL {
            let new = NewMatch {
                pick: PickChange::Keep,
                source: Some(*source),
                ids: &Ids::new(),
                another: false,
                metadata: None,
            };
            set(&db, id, &new).await.unwrap();
            let stored = get(&db, id).await.unwrap().unwrap();
            assert_eq!(stored.source, Some(*source));
        }
    }

    /// Another entry's texts take the place of the old one's, and what it doesn't have is
    /// gone rather than left over. What people made and what is on disk stays.
    #[tokio::test]
    async fn another_entry_clears_what_the_old_one_gave() {
        let db = test_support::db().await;
        let user = test_support::user(&db, "u", BuiltinRole::Default).await;
        let lib = test_support::library(&db, LibraryKind::Movies).await;
        let item = items::ScannedItem {
            year: Some(1995),
            ..scanned(lib, ItemKind::Movie, "m", "Heat")
        };
        let id = matched(&db, &item).await;
        let other = matched(&db, &scanned(lib, ItemKind::Movie, "o", "Other")).await;
        user_data::set_played(&db, user, id, true).await.unwrap();
        let list = playlists::create(&db, user, "Mine").await.unwrap();
        playlists::add(&db, user, list, &[id], None).await.unwrap();

        let right = ItemMetadata {
            title: Some("The Right One".into()),
            overview: Some("Right.".into()),
            ..Default::default()
        };
        let new = NewMatch {
            pick: PickChange::Set {
                provider: "tmdb",
                value: "2",
            },
            source: Some(MatchSource::Hand),
            ids: &ids(&[("tmdb", "2")]),
            another: true,
            metadata: Some(&right),
        };
        let left = set(&db, id, &new).await.unwrap().unwrap();
        assert_eq!(
            left.artwork,
            [format!("/{id}/poster.jpg"), format!("/{id}/thumb.jpg")]
        );
        assert_eq!(left.below, Vec::<i64>::new());

        let now = read(&db, id).await;
        assert_eq!(now.title, "The Right One");
        assert_eq!(now.sort_title, items::sort_title("The Right One"));
        assert_eq!(now.overview.as_deref(), Some("Right."));
        assert_eq!(now.year, Some(1995), "the one in the name");
        let without_overview = Item {
            overview: None,
            ..now
        };
        assert_bare(&without_overview);
        assert_eq!(artwork(&db, id).await, [ImageKind::Logo]);
        assert_eq!(get(&db, id).await.unwrap().unwrap().ids, *new.ids);
        assert!(user_data::get(&db, user, id).await.unwrap().played);
        let holds: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM playlist_entries WHERE item_id = ?")
                .bind(id)
                .fetch_one(db.pool())
                .await
                .unwrap();
        assert_eq!(holds, 1);
        // Its artwork is still to come.
        let waiting = needing_metadata(&db, lib).await.unwrap();
        assert_eq!(waiting.iter().map(|i| i.id).collect::<Vec<_>>(), [id]);
        // A scan leaves its title alone meanwhile.
        upsert_scanned(&db, &item).await.unwrap();
        assert_eq!(read(&db, id).await.title, "The Right One");

        // An entry that says nothing: the name on disk is what is left.
        let nothing = NewMatch {
            pick: PickChange::Clear,
            source: None,
            ids: &Ids::new(),
            another: true,
            metadata: Some(&ItemMetadata::default()),
        };
        set(&db, id, &nothing).await.unwrap();
        let now = read(&db, id).await;
        assert_eq!((now.title.as_str(), now.year), ("Heat", Some(1995)));
        assert_bare(&now);
        let stored = get(&db, id).await.unwrap().unwrap();
        assert_eq!(
            (stored.pick, stored.ids, stored.source),
            (None, ids(&[]), None)
        );

        assert_eq!(read(&db, other).await.title, "The Wrong One");
        assert_eq!(artwork(&db, other).await.len(), 3);
    }

    /// Seasons and episodes follow their series: they go by their names on disk until they
    /// are looked up under the new entry, and wait for that.
    #[tokio::test]
    async fn another_entry_for_a_series_clears_its_seasons_and_episodes() {
        let db = test_support::db().await;
        let user = test_support::user(&db, "u", BuiltinRole::Default).await;
        let lib = test_support::library(&db, LibraryKind::Shows).await;
        let show = matched(&db, &scanned(lib, ItemKind::Series, "s", "Show")).await;
        let below = async |parent, kind, identity: &str, title: &str, number| {
            let item = items::ScannedItem {
                parent_id: Some(parent),
                index_number: Some(number),
                ..scanned(lib, kind, identity, title)
            };
            matched(&db, &item).await
        };
        let season = below(show, ItemKind::Season, "s1", "Season 1", 1).await;
        let one = below(season, ItemKind::Episode, "e1", "Pilot", 1).await;
        let away = below(season, ItemKind::Episode, "e2", "Away", 2).await;
        let other = matched(&db, &scanned(lib, ItemKind::Series, "o", "Other")).await;
        sqlx::query("UPDATE items SET missing_since = 5 WHERE id = ?")
            .bind(away)
            .execute(db.pool())
            .await
            .unwrap();
        user_data::set_played(&db, user, one, true).await.unwrap();

        let right = ItemMetadata {
            title: Some("The Right Show".into()),
            ..Default::default()
        };
        let new = NewMatch {
            pick: PickChange::Keep,
            source: Some(MatchSource::Nfo),
            ids: &ids(&[("tmdb", "2")]),
            another: true,
            metadata: Some(&right),
        };
        let left = set(&db, show, &new).await.unwrap().unwrap();
        assert_eq!(left.below, [season, one]);
        assert_eq!(left.artwork.len(), 8);

        for (id, title) in [(season, "Season 1"), (one, "Pilot"), (away, "Away")] {
            let now = read(&db, id).await;
            assert_eq!(now.title, title);
            assert_eq!(now.sort_title, items::sort_title(title));
            assert_bare(&now);
            assert_eq!(artwork(&db, id).await, [ImageKind::Logo], "{title}");
            assert_eq!(items::external_ids(&db, id).await.unwrap(), vec![]);
        }
        assert!(user_data::get(&db, user, one).await.unwrap().played);
        assert_eq!(read(&db, other).await.title, "The Wrong One");
        let waiting = needing_metadata(&db, lib).await.unwrap();
        let waiting: Vec<i64> = waiting.iter().map(|i| i.id).collect();
        assert_eq!(waiting, [show, season, one]);
        // Refreshing it by hand asks for the same ones.
        let asked = clear_metadata_refreshed(&db, show, true).await.unwrap();
        assert_eq!(asked, waiting);
    }
}
