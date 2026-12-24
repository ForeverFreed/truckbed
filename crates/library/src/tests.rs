//! Scans of a real folder into an in-memory database: what happens to titles, and to
//! everyone's watch state, when files go, come back or change.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use truckbed_core::events::Event;
use truckbed_core::model::{BuiltinRole, ItemKind, LibraryAccess, LibraryKind};
use truckbed_db::items::{self, ItemSummary, ListQuery};
use truckbed_db::user_data::{self, UserItemData};
use truckbed_db::{Db, libraries, playlists, sqlx, users};
use truckbed_events::EventBus;

use crate::{LibraryManager, NoMetadata, ScanOptions};

struct Fixture {
    dir: tempfile::TempDir,
    db: Db,
    events: truckbed_events::Receiver,
    manager: LibraryManager,
    library: i64,
    user: i64,
}

impl Fixture {
    /// A library over an empty folder, and an account to watch it with.
    async fn new(kind: LibraryKind) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::in_memory().await.unwrap();
        let bus = EventBus::default();
        let events = bus.subscribe();
        let library = libraries::create(
            &db,
            "Library",
            kind,
            &[dir.path().to_string_lossy().into_owned()],
        )
        .await
        .unwrap();
        let user = users::create(
            &db,
            &users::NewUser {
                username: "ada".into(),
                display_name: "Ada".into(),
                password_hash: "x".into(),
                role: BuiltinRole::Default.into(),
                library_access: LibraryAccess::Role,
                library_ids: vec![],
                email: None,
                email_verified: false,
            },
        )
        .await
        .unwrap();
        let manager = LibraryManager::new(
            db.clone(),
            bus,
            ScanOptions::default(),
            Arc::new(NoMetadata),
        );
        Self {
            dir,
            db,
            events,
            manager,
            library,
            user,
        }
    }

    fn path(&self, relative: &str) -> PathBuf {
        relative
            .split('/')
            .fold(self.dir.path().to_path_buf(), |path, part| path.join(part))
    }

    fn add(&self, relative: &str) {
        let path = self.path(relative);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, b"not a video").unwrap();
    }

    fn remove(&self, relative: &str) {
        std::fs::remove_file(self.path(relative)).unwrap();
    }

    /// Scans the library and returns the events it published.
    async fn scan(&mut self) -> Vec<Event> {
        self.manager.scan(self.library, false).await.unwrap();
        std::iter::from_fn(|| self.events.try_recv().ok())
            .map(|e| (*e).clone())
            .collect()
    }

    /// The item the file at `relative` belongs to.
    async fn item_of(&self, relative: &str) -> i64 {
        sqlx::query_scalar("SELECT item_id FROM media_files WHERE path = ?")
            .bind(self.path(relative).to_string_lossy().into_owned())
            .fetch_one(self.db.pool())
            .await
            .unwrap()
    }

    /// Whether the file at `relative` is marked missing.
    async fn file_missing(&self, relative: &str) -> bool {
        sqlx::query_scalar("SELECT missing_since IS NOT NULL FROM media_files WHERE path = ?")
            .bind(self.path(relative).to_string_lossy().into_owned())
            .fetch_one(self.db.pool())
            .await
            .unwrap()
    }

    /// Items marked missing, by id.
    async fn missing(&self) -> Vec<i64> {
        sqlx::query_scalar("SELECT id FROM items WHERE missing_since IS NOT NULL ORDER BY id")
            .fetch_all(self.db.pool())
            .await
            .unwrap()
    }

    /// Stops watching `item` partway, which is what a scan must not lose.
    async fn watch(&self, item: i64) -> UserItemData {
        user_data::set_progress(&self.db, self.user, item, 400_000, Some(1_000_000))
            .await
            .unwrap();
        self.watched(item).await
    }

    async fn watched(&self, item: i64) -> UserItemData {
        user_data::get(&self.db, self.user, item).await.unwrap()
    }

    /// The library's titles, as its page lists them.
    async fn listed(&self) -> Vec<i64> {
        let query = ListQuery {
            limit: 100,
            ..Default::default()
        };
        let (rows, total) = items::list_top_level(&self.db, self.library, self.user, &query)
            .await
            .unwrap();
        assert_eq!(total, rows.len() as i64);
        ids(&rows)
    }
}

fn ids(rows: &[ItemSummary]) -> Vec<i64> {
    rows.iter().map(|r| r.id).collect()
}

/// `(added, removed)` items among events.
fn changes(events: &[Event]) -> (Vec<i64>, Vec<i64>) {
    let mut changes = (vec![], vec![]);
    for event in events {
        match event {
            Event::ItemAdded { item_id, .. } => changes.0.push(*item_id),
            Event::ItemRemoved { item_id, .. } => changes.1.push(*item_id),
            _ => {}
        }
    }
    changes
}

const ALIEN: &str = "Alien (1979)/Alien (1979).mkv";
const BRAZIL: &str = "Brazil (1985)/Brazil (1985).mkv";

#[tokio::test]
async fn an_emptied_folder_changes_nothing() {
    let mut f = Fixture::new(LibraryKind::Movies).await;
    f.add(ALIEN);
    f.scan().await;
    let alien = f.item_of(ALIEN).await;
    let state = f.watch(alien).await;
    assert_eq!(state.position_ms, 400_000);
    let playlist = playlists::create(&f.db, f.user, "Weekend").await.unwrap();
    playlists::add(&f.db, f.user, playlist, &[alien], None)
        .await
        .unwrap();

    // An unmounted share: its mount point is there, with nothing in it.
    let elsewhere = tempfile::tempdir().unwrap();
    let away = elsewhere.path().join("Alien (1979)");
    std::fs::rename(f.path("Alien (1979)"), &away).unwrap();
    let events = f.scan().await;
    assert_eq!(f.listed().await, [alien], "the title stays");
    assert_eq!(f.watched(alien).await, state);
    assert!(!f.file_missing(ALIEN).await);
    assert_eq!(f.missing().await, Vec::<i64>::new());
    assert_eq!(changes(&events), (vec![], vec![]));
    assert_eq!(
        events.last(),
        Some(&Event::LibraryScanFailed {
            library_id: f.library,
            unavailable_folders: 1,
            error: None,
        })
    );
    let entries = playlists::entries(&f.db, playlist, f.user, None)
        .await
        .unwrap();
    assert_eq!(entries.len(), 1);

    // Files that aren't videos don't make it a library again.
    std::fs::write(f.path("lost.txt"), b"x").unwrap();
    f.scan().await;
    assert_eq!(f.listed().await, [alien]);

    std::fs::rename(&away, f.path("Alien (1979)")).unwrap();
    let events = f.scan().await;
    assert_eq!(changes(&events), (vec![], vec![]));
    assert!(!matches!(
        events.last(),
        Some(Event::LibraryScanFailed { .. })
    ));
    assert_eq!(f.item_of(ALIEN).await, alien);
}

#[tokio::test]
async fn a_deleted_file_hides_its_title_until_it_returns() {
    let mut f = Fixture::new(LibraryKind::Movies).await;
    f.add(ALIEN);
    f.add(BRAZIL);
    f.scan().await;
    let (alien, brazil) = (f.item_of(ALIEN).await, f.item_of(BRAZIL).await);
    let state = f.watch(alien).await;

    f.remove(ALIEN);
    let events = f.scan().await;
    assert_eq!(changes(&events), (vec![], vec![]), "hidden, not removed");
    assert_eq!(f.missing().await, [alien]);
    assert!(f.file_missing(ALIEN).await && !f.file_missing(BRAZIL).await);
    assert_eq!(f.watched(alien).await, state);
    assert_eq!(f.listed().await, [brazil]);
    let latest = items::latest(&f.db, f.user, None, 10).await.unwrap();
    assert_eq!(ids(&latest), [brazil]);
    let found = items::search(&f.db, f.user, None, "alien", 10)
        .await
        .unwrap();
    assert_eq!(ids(&found), Vec::<i64>::new());
    let resume = items::resume(&f.db, f.user, None, None, 10).await.unwrap();
    assert_eq!(ids(&resume), Vec::<i64>::new());
    assert!(
        items::summary(&f.db, alien, f.user)
            .await
            .unwrap()
            .is_none()
    );

    // Still gone at the next scan: the mark keeps the time it was made.
    let since = async || -> Option<i64> {
        sqlx::query_scalar("SELECT missing_since FROM items WHERE id = ?")
            .bind(alien)
            .fetch_one(f.db.pool())
            .await
            .unwrap()
    };
    let marked = since().await;
    f.manager.scan(f.library, false).await.unwrap();
    assert_eq!(since().await, marked);

    f.add(ALIEN);
    let events = f.scan().await;
    assert_eq!(changes(&events), (vec![], vec![]), "not announced as new");
    assert_eq!(f.item_of(ALIEN).await, alien);
    assert_eq!(f.missing().await, Vec::<i64>::new());
    assert!(!f.file_missing(ALIEN).await);
    assert_eq!(f.listed().await, [alien, brazil]);
    assert_eq!(f.watched(alien).await, state);
}

#[tokio::test]
async fn a_season_and_a_series_are_missing_when_all_of_them_is() {
    let mut f = Fixture::new(LibraryKind::Shows).await;
    let (one, two, special, other) = (
        "Show/Season 1/Show - S01E01.mkv",
        "Show/Season 1/Show - S01E02.mkv",
        "Show/Specials/Show - S00E01.mkv",
        "Severance/Season 1/Severance - S01E01.mkv",
    );
    for file in [one, two, special, other] {
        f.add(file);
    }
    f.scan().await;
    let e1 = f.item_of(one).await;
    let e2 = f.item_of(two).await;
    let extra = f.item_of(special).await;
    let parents = items::ancestors(&f.db, e1).await.unwrap();
    let (season, series) = (parents[0].id, parents[1].id);
    let specials = items::ancestors(&f.db, extra).await.unwrap()[0].id;
    assert_eq!(parents[1].kind, ItemKind::Series);
    let sorted = |mut ids: Vec<i64>| {
        ids.sort_unstable();
        ids
    };

    f.remove(one);
    f.scan().await;
    assert_eq!(f.missing().await, [e1]);
    let episodes = items::children(&f.db, season, f.user).await.unwrap();
    assert_eq!(episodes.len(), 1);
    assert_eq!(episodes[0].summary.id, e2);
    let row = items::summary(&f.db, season, f.user)
        .await
        .unwrap()
        .unwrap();
    assert_eq!((row.child_count, row.unplayed_count), (1, 1));

    f.remove(two);
    f.scan().await;
    assert_eq!(f.missing().await, sorted(vec![e1, e2, season]));

    f.remove(special);
    f.scan().await;
    assert_eq!(
        f.missing().await,
        sorted(vec![e1, e2, season, extra, specials, series])
    );
    assert!(!f.listed().await.contains(&series));

    f.add(two);
    f.scan().await;
    assert_eq!(f.missing().await, sorted(vec![e1, extra, specials]));
    assert!(f.listed().await.contains(&series));
}

/// A library folder inside another: the inner one's share is gone, and the outer one, which
/// is fine, doesn't speak for it.
#[tokio::test]
async fn an_unavailable_folder_inside_another_is_left_alone() {
    let mut f = Fixture::new(LibraryKind::Movies).await;
    let inner = f.path("share");
    let paths: Vec<String> = [f.dir.path(), Path::new(&inner)]
        .iter()
        .map(|p| p.to_string_lossy().into_owned())
        .collect();
    libraries::update(&f.db, f.library, None, Some(&paths))
        .await
        .unwrap();
    let shared = "share/Clue (1985)/Clue (1985).mkv";
    f.add(ALIEN);
    f.add(BRAZIL);
    f.add(shared);
    f.scan().await;
    let clue = f.item_of(shared).await;

    std::fs::remove_dir_all(f.path("share/Clue (1985)")).unwrap();
    f.remove(ALIEN);
    f.scan().await;
    assert!(!f.file_missing(shared).await);
    assert!(f.listed().await.contains(&clue));
    assert!(f.file_missing(ALIEN).await, "the outer folder's own file");
}
