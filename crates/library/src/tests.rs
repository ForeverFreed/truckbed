//! Scans of a real folder into an in-memory database: what happens to titles, and to
//! everyone's watch state, when files go, come back or change.

#[cfg(unix)]
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;
#[cfg(unix)]
use std::time::Duration;

use truckbed_core::events::Event;
use truckbed_core::model::{BuiltinRole, ItemKind, LibraryAccess, LibraryKind, MatchSource};
use truckbed_db::filter::ListQuery;
use truckbed_db::items::{self, ItemSummary};
use truckbed_db::user_data::{self, UserItemData};
use truckbed_db::{Db, libraries, matches, media, playlists, sqlx, users};
use truckbed_events::EventBus;

use crate::scan::{self, Found, FoundFile, Plan, PlannedMovie, ScanReport};
use crate::{LibraryManager, NoMetadata, ScanOptions};

struct Fixture {
    dir: tempfile::TempDir,
    db: Db,
    events: truckbed_events::Receiver,
    manager: LibraryManager,
    library: i64,
    user: i64,
}

/// Stands in for an ffprobe that runs and refuses every file: this test binary, which exits
/// with an error for options it doesn't know.
pub(crate) fn refusing_ffprobe() -> String {
    std::env::current_exe()
        .unwrap()
        .to_string_lossy()
        .into_owned()
}

/// Writes a shell script to stand in for ffprobe. A shell of its own writes it: a file this
/// process had open for writing could still be open in a child another test is starting, and
/// can't be run until it isn't.
#[cfg(unix)]
pub(crate) fn ffprobe_script(dir: &Path, script: &str) -> String {
    let path = dir.join("ffprobe");
    let status = std::process::Command::new("sh")
        .args([
            "-c",
            "printf '#!/bin/sh\\n%s\\n' \"$1\" > \"$0\" && chmod 755 \"$0\"",
        ])
        .arg(&path)
        .arg(script)
        .status()
        .unwrap();
    assert!(status.success());
    path.to_string_lossy().into_owned()
}

impl Fixture {
    /// A manager over the same library that runs `ffprobe`.
    fn with_ffprobe(&self, ffprobe: impl Into<String>) -> LibraryManager {
        LibraryManager::new(
            self.db.clone(),
            EventBus::default(),
            ScanOptions {
                ffprobe_path: ffprobe.into(),
                ..Default::default()
            },
            Arc::new(NoMetadata),
        )
    }

    /// `(files waiting to be analyzed, files that ffprobe refused)`.
    async fn analysis(&self) -> (usize, u64) {
        (
            media::files_needing_probe(&self.db, self.library)
                .await
                .unwrap()
                .len(),
            media::probe_error_count(&self.db, self.library)
                .await
                .unwrap(),
        )
    }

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

/// A folder the scan can't read says nothing about the files in it. Here it is a link to
/// the folder above it, which a walk refuses to follow.
#[cfg(unix)]
#[tokio::test]
async fn a_folder_that_cannot_be_read_hides_nothing() {
    let mut f = Fixture::new(LibraryKind::Movies).await;
    f.add(ALIEN);
    f.add(BRAZIL);
    f.scan().await;
    let (alien, brazil) = (f.item_of(ALIEN).await, f.item_of(BRAZIL).await);
    let state = f.watch(alien).await;

    let folder = f.path("Alien (1979)");
    std::fs::remove_dir_all(&folder).unwrap();
    std::os::unix::fs::symlink(f.dir.path(), &folder).unwrap();
    let events = f.scan().await;
    assert_eq!(changes(&events), (vec![], vec![]));
    assert_eq!(f.missing().await, Vec::<i64>::new());
    assert!(!f.file_missing(ALIEN).await);
    assert_eq!(f.listed().await, [alien, brazil]);
    assert_eq!(f.watched(alien).await, state);

    // Readable again and empty: the scan looked, and the file isn't there.
    std::fs::remove_file(&folder).unwrap();
    std::fs::create_dir(&folder).unwrap();
    f.scan().await;
    assert_eq!(f.missing().await, [alien]);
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

/// A library folder inside another, as a library from before overlaps were refused can have:
/// the inner one's share is gone, and the outer one, which is fine, doesn't speak for it.
#[tokio::test]
async fn an_unavailable_folder_inside_another_is_left_alone() {
    let mut f = Fixture::new(LibraryKind::Movies).await;
    let inner = f.path("share");
    sqlx::query("INSERT INTO library_paths (library_id, path) VALUES (?, ?)")
        .bind(f.library)
        .bind(inner.to_string_lossy().into_owned())
        .execute(f.db.pool())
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

#[tokio::test]
async fn a_better_copy_of_an_episode_is_the_same_episode() {
    let mut f = Fixture::new(LibraryKind::Shows).await;
    let (old, new) = (
        "Show/Season 1/Show - S01E01 HDTV.mkv",
        "Show/Season 1/Show - S01E01 WEBDL.mkv",
    );
    f.add(old);
    f.add("Show/Season 1/Show - S01E02 HDTV.mkv");
    f.scan().await;
    let episode = f.item_of(old).await;
    let state = f.watch(episode).await;

    std::fs::rename(f.path(old), f.path(new)).unwrap();
    let events = f.scan().await;
    assert_eq!(f.item_of(new).await, episode);
    assert_eq!(f.watched(episode).await, state);
    assert_eq!(changes(&events), (vec![], vec![]));
    assert!(f.file_missing(old).await && !f.file_missing(new).await);
    assert_eq!(f.missing().await, Vec::<i64>::new());
    let files = media::files_for_item(&f.db, episode).await.unwrap();
    assert_eq!(files.len(), 1, "the old copy isn't offered");
}

#[tokio::test]
async fn a_movie_keeps_its_identity_when_its_folder_gains_and_loses_a_file() {
    let mut f = Fixture::new(LibraryKind::Movies).await;
    let second = "Alien (1979)/Alien (1979) - 2160p.mkv";
    f.add(ALIEN);
    f.add(BRAZIL);
    f.scan().await;
    let alien = f.item_of(ALIEN).await;
    let state = f.watch(alien).await;

    f.add(second);
    let events = f.scan().await;
    assert_eq!(f.item_of(ALIEN).await, alien);
    let other = f.item_of(second).await;
    assert_ne!(other, alien);
    assert_eq!(changes(&events), (vec![other], vec![]));
    assert_eq!(f.watched(alien).await, state);

    f.remove(second);
    let events = f.scan().await;
    assert_eq!(f.item_of(ALIEN).await, alien);
    assert_eq!(f.watched(alien).await, state);
    assert_eq!(changes(&events), (vec![], vec![]));
    assert_eq!(f.missing().await, [other]);
    assert!(f.listed().await.contains(&alien));
}

/// A database whose episodes are all known by their path: the first scan gives them their
/// numbered identities and keeps every one of them.
#[tokio::test]
async fn episodes_known_by_their_path_are_carried_over() {
    let mut f = Fixture::new(LibraryKind::Shows).await;
    let files = [
        "Show/Season 1/Show - S01E01.mkv",
        "Show/Season 1/Show - S01E02-E03.mkv",
        "Show/Season 1/Show - Making of.mkv",
        "Show/Season 2/Episode 1.mkv",
        "Loose - S01E01.mkv",
        // Two claims of one number.
        "Show/Season 2/Show - S02E05 a.mkv",
        "Show/Season 2/Show - S02E05 b.mkv",
    ];
    for file in files {
        f.add(file);
    }
    f.scan().await;
    sqlx::query(
        "UPDATE items SET identity = 'episode:' ||
             (SELECT path FROM media_files f WHERE f.item_id = items.id)
         WHERE kind = 'episode'",
    )
    .execute(f.db.pool())
    .await
    .unwrap();
    let stored = async || -> Vec<(i64, String)> {
        sqlx::query_as("SELECT id, identity FROM items ORDER BY id")
            .fetch_all(f.db.pool())
            .await
            .unwrap()
    };
    let mut before = Vec::new();
    for file in files {
        let id = f.item_of(file).await;
        before.push((file, id, f.watch(id).await));
    }
    let old = stored().await;

    f.manager.scan(f.library, false).await.unwrap();
    for (file, id, state) in before {
        assert_eq!(f.item_of(file).await, id, "{file}");
        assert_eq!(f.watched(id).await, state, "{file}");
    }
    let new = stored().await;
    assert_eq!(
        new.iter().map(|(id, _)| id).collect::<Vec<_>>(),
        old.iter().map(|(id, _)| id).collect::<Vec<_>>()
    );
    let series = format!("series:{}", f.path("Show").to_string_lossy());
    let renamed: Vec<&str> = new
        .iter()
        .filter(|row| !old.contains(row))
        .map(|(_, identity)| identity.as_str())
        .collect();
    assert_eq!(renamed.len(), 4, "{new:?}");
    for number in ["1:1", "1:2", "2:1"] {
        assert!(
            renamed.contains(&format!("episode:{series}:{number}").as_str()),
            "{number}: {renamed:?}"
        );
    }

    f.manager.scan(f.library, false).await.unwrap();
    assert_eq!(stored().await, new, "a second scan changes nothing");
}

#[tokio::test]
async fn two_files_that_claim_one_number_stay_two_titles() {
    let mut f = Fixture::new(LibraryKind::Shows).await;
    let (a, b) = (
        "Show/Season 1/Show - S01E01 HDTV.mkv",
        "Show/Season 1/Show - S01E01 WEBDL.mkv",
    );
    f.add("Show/Season 1/Show - S01E02.mkv");
    f.add(a);
    f.scan().await;
    let first = f.item_of(a).await;
    let state = f.watch(first).await;

    // The second copy arrives while the first is there.
    f.add(b);
    let events = f.scan().await;
    let second = f.item_of(b).await;
    assert_ne!(first, second);
    assert_eq!(f.item_of(a).await, first);
    assert_eq!(changes(&events), (vec![second], vec![]));
    assert_eq!(changes(&f.scan().await), (vec![], vec![]));

    // The first copy goes: the second is the episode, and keeps its own item.
    f.remove(a);
    f.scan().await;
    assert_eq!(f.item_of(b).await, second);
    assert_eq!(f.missing().await, [first]);

    // Back again: both are who they were.
    f.add(a);
    f.scan().await;
    assert_eq!((f.item_of(a).await, f.item_of(b).await), (first, second));
    assert_eq!(f.missing().await, Vec::<i64>::new());
    assert_eq!(f.watched(first).await, state);
}

/// An episode whose old copy was replaced has the rows of both files. When the old copy is
/// back beside the new one, both titles could be that item: the first by path gets it.
#[tokio::test]
async fn of_two_titles_with_one_items_files_the_first_gets_it() {
    let mut f = Fixture::new(LibraryKind::Shows).await;
    let (a, b) = (
        "Show/Season 1/Show - S01E01 HDTV.mkv",
        "Show/Season 1/Show - S01E01 WEBDL.mkv",
    );
    f.add("Show/Season 1/Show - S01E02.mkv");
    f.add(b);
    f.scan().await;
    let episode = f.item_of(b).await;
    let state = f.watch(episode).await;
    std::fs::rename(f.path(b), f.path(a)).unwrap();
    f.scan().await;
    assert_eq!(f.item_of(a).await, episode);

    f.add(b);
    let events = f.scan().await;
    assert_eq!(f.item_of(a).await, episode);
    let other = f.item_of(b).await;
    assert_ne!(other, episode);
    assert_eq!(changes(&events), (vec![other], vec![]));
    assert_eq!(f.watched(episode).await, state);
    assert_eq!(changes(&f.scan().await), (vec![], vec![]), "and it settles");
    assert_eq!(f.item_of(a).await, episode);
}

/// An item the scan finds under its own identity isn't given to another title that has one
/// of its former files.
#[tokio::test]
async fn an_item_that_is_still_found_is_not_taken_over() {
    let mut f = Fixture::new(LibraryKind::Movies).await;
    let folder = |name: &str| format!("Alien (1979)/{name}.mkv");
    let (a, b, c) = (folder("Alien A"), folder("Alien B"), folder("Alien C"));
    f.add(&a);
    f.scan().await;
    let alien = f.item_of(&a).await;
    // B takes A's place, then C makes it a folder of two movies.
    std::fs::rename(f.path(&a), f.path(&b)).unwrap();
    f.scan().await;
    f.add(&c);
    f.scan().await;
    assert_eq!(f.item_of(&b).await, alien);
    let state = f.watch(alien).await;

    f.add(&a);
    f.scan().await;
    assert_eq!(f.item_of(&b).await, alien);
    assert_ne!(f.item_of(&a).await, alien);
    assert_eq!(f.watched(alien).await, state);
}

#[tokio::test]
async fn an_ffprobe_that_does_not_start_stores_nothing() {
    let mut f = Fixture::new(LibraryKind::Movies).await;
    f.add(ALIEN);
    f.add(BRAZIL);
    f.scan().await;
    f.with_ffprobe("/nonexistent/ffprobe")
        .analyse_pending()
        .await
        .unwrap();
    assert_eq!(f.analysis().await, (2, 0), "both still wait");

    // Fixed, it reads what waited.
    #[cfg(unix)]
    {
        let bin = tempfile::tempdir().unwrap();
        let working = ffprobe_script(
            bin.path(),
            r#"echo '{"streams":[{"index":0,"codec_type":"video","codec_name":"h264"}],"format":{"format_name":"matroska","duration":"60.0"}}'"#,
        );
        f.with_ffprobe(working).analyse_pending().await.unwrap();
        assert_eq!(f.analysis().await, (0, 0));
        let alien = f.item_of(ALIEN).await;
        let files = media::files_for_item(&f.db, alien).await.unwrap();
        assert_eq!(files[0].duration_ms, Some(60_000));
    }
}

#[tokio::test]
async fn a_refused_file_is_tried_again_when_all_metadata_is_refreshed() {
    let mut f = Fixture::new(LibraryKind::Movies).await;
    f.add(ALIEN);
    f.scan().await;
    f.with_ffprobe(refusing_ffprobe())
        .analyse_pending()
        .await
        .unwrap();
    assert_eq!(f.analysis().await, (0, 1), "ffprobe's verdict is stored");
    f.scan().await;
    assert_eq!(f.analysis().await, (0, 1), "and holds");
    f.manager.scan(f.library, true).await.unwrap();
    assert_eq!(f.analysis().await, (1, 0));
}

#[tokio::test]
async fn a_file_that_cannot_be_opened_is_not_refused() {
    let mut f = Fixture::new(LibraryKind::Movies).await;
    f.add(ALIEN);
    f.scan().await;
    // The disk goes away between the scan and the analysis.
    f.remove(ALIEN);
    f.with_ffprobe(refusing_ffprobe())
        .analyse_pending()
        .await
        .unwrap();
    assert_eq!(f.analysis().await, (1, 0));
}

/// The index worker tries a file that fails for now once per scan, and is idle in between.
#[cfg(unix)]
#[tokio::test]
async fn a_file_that_fails_for_now_is_tried_once_per_scan() {
    let mut f = Fixture::new(LibraryKind::Movies).await;
    f.add(ALIEN);
    f.add(BRAZIL);
    // Notes each run, then is killed before it says anything about the file.
    let bin = tempfile::tempdir().unwrap();
    let ffprobe = ffprobe_script(bin.path(), "echo run >> \"$0.log\"; kill -9 $$");
    let runs = || {
        std::fs::read_to_string(bin.path().join("ffprobe.log"))
            .unwrap_or_default()
            .lines()
            .count()
    };
    // Paused until the first scan is done, so no pass of the worker overlaps it.
    f.manager.set_index_paused(true).await.unwrap();
    f.manager = LibraryManager::start(
        f.db.clone(),
        EventBus::default(),
        ScanOptions {
            ffprobe_path: ffprobe,
            ..Default::default()
        },
        Arc::new(NoMetadata),
    );
    tokio::time::timeout(Duration::from_secs(10), async {
        while !f.manager.index_status().paused {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("the worker never read that it's paused");
    let idle_after = async |manager: &LibraryManager, expected: usize| {
        tokio::time::timeout(Duration::from_secs(10), async {
            while runs() < expected || manager.index_status().phase.is_some() {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("{} runs of ffprobe, expected {expected}", runs()));
        assert_eq!(runs(), expected);
    };
    for expected in [2, 4, 6] {
        f.scan().await;
        f.manager.set_index_paused(false).await.unwrap();
        idle_after(&f.manager, expected).await;
    }
    assert_eq!(f.analysis().await, (2, 0));

    // Scans of another library say nothing about these files.
    let folder = tempfile::tempdir().unwrap();
    std::fs::write(folder.path().join("Clue (1985).mkv"), b"not a video").unwrap();
    let other = libraries::create(
        &f.db,
        "Other",
        LibraryKind::Movies,
        &[folder.path().to_string_lossy().into_owned()],
    )
    .await
    .unwrap();
    for expected in [7, 8] {
        f.manager.scan(other, false).await.unwrap();
        idle_after(&f.manager, expected).await;
    }
}

/// An episode is missing and still holds its number, two copies of it arrive in one scan and
/// one of them goes again: the copy that is left is its own title under that number, and no
/// title loses its watch state.
#[tokio::test]
async fn a_new_copy_takes_the_number_of_a_missing_episode_and_keeps_its_own_state() {
    let mut f = Fixture::new(LibraryKind::Shows).await;
    let [old, a, b] =
        ["HDTV", "BluRay", "WEBDL"].map(|tag| format!("Show/Season 1/Show - S01E01 {tag}.mkv"));
    f.add("Show/Season 1/Show - S01E02.mkv");
    f.add(&old);
    f.scan().await;
    let first = f.item_of(&old).await;
    f.remove(&old);
    f.scan().await;
    assert_eq!(f.missing().await, [first]);

    f.add(&a);
    f.add(&b);
    f.scan().await;
    let (second, third) = (f.item_of(&a).await, f.item_of(&b).await);
    let mut states = Vec::new();
    for (item, position) in [(first, 300_000), (second, 400_000), (third, 500_000)] {
        user_data::set_progress(&f.db, f.user, item, position, Some(1_000_000))
            .await
            .unwrap();
        states.push((item, f.watched(item).await));
    }

    f.remove(&a);
    let events = f.scan().await;
    assert_eq!(f.item_of(&b).await, third, "the copy stays its own title");
    assert_eq!(changes(&events), (vec![], vec![]), "nothing is deleted");
    assert_eq!(f.missing().await, [first, second]);
    assert_eq!(changes(&f.scan().await), (vec![], vec![]), "and it settles");
    for (item, state) in &states {
        assert_eq!(f.watched(*item).await, *state, "{item}");
    }

    // Each file that comes back is the title it was.
    f.add(&old);
    f.scan().await;
    assert_eq!(f.item_of(&old).await, first);
    assert_eq!(f.item_of(&b).await, third);
    f.add(&a);
    let events = f.scan().await;
    assert_eq!(changes(&events), (vec![], vec![]));
    assert_eq!(f.item_of(&a).await, second);
    assert_eq!(f.missing().await, Vec::<i64>::new());
    for (item, state) in &states {
        assert_eq!(f.watched(*item).await, *state, "{item}");
    }
}

/// The same for a movie folder, whose only file is the folder's movie.
#[tokio::test]
async fn a_new_file_takes_the_folder_of_a_missing_movie_and_keeps_its_own_state() {
    let mut f = Fixture::new(LibraryKind::Movies).await;
    let [old, a, b] = ["old", "a", "b"].map(|name| format!("Alien (1979)/Alien {name}.mkv"));
    f.add(BRAZIL);
    f.add(&old);
    f.scan().await;
    let first = f.item_of(&old).await;
    let before = f.watch(first).await;
    f.remove(&old);
    f.scan().await;
    f.add(&a);
    f.add(&b);
    f.scan().await;
    let third = f.item_of(&b).await;
    let state = f.watch(third).await;

    f.remove(&a);
    let events = f.scan().await;
    assert_eq!(f.item_of(&b).await, third);
    assert_eq!(changes(&events), (vec![], vec![]));
    assert_eq!(f.watched(third).await, state);
    assert_eq!(f.watched(first).await, before);
}

/// Two titles whose files become one title's (here two loose movies that turn out to be the
/// pieces of one): the title that is left without a file is hidden like one whose file is
/// gone, and is back with its state when the files are two titles again.
#[tokio::test]
async fn a_title_whose_file_joins_another_title_is_hidden_not_deleted() {
    const DAY: i64 = 86_400_000;
    let f = Fixture::new(LibraryKind::Movies).await;
    let root = f.dir.path();
    let files = [f.path("One.mkv"), f.path("Two.mkv")];
    let movie = |name: &str, files: &[PathBuf]| PlannedMovie {
        identity: format!("movie:{name}"),
        title: name.into(),
        year: None,
        ids: Default::default(),
        path: root.to_string_lossy().into_owned(),
        files: files
            .iter()
            .map(|path| FoundFile {
                path: path.clone(),
                size: 1,
                mtime_ms: 1,
                subtitles: vec![],
            })
            .collect(),
    };
    let bus = EventBus::default();
    let settle = async |movies: Vec<PlannedMovie>, now: i64| {
        let plan = Plan {
            movies,
            series: vec![],
        };
        let mut found = Found::default();
        let mut report = ScanReport::default();
        scan::apply(&f.db, &bus, f.library, &plan, &mut found.seen, &mut report)
            .await
            .unwrap();
        scan::mark_missing(&f.db, &bus, f.library, &found, now, &mut report)
            .await
            .unwrap();
        report.removed
    };
    let apart = || vec![movie("One", &files[..1]), movie("Two", &files[1..])];
    let joined = || vec![movie("One", &files)];

    assert_eq!(settle(apart(), 0).await, 0);
    let (one, two) = (f.item_of("One.mkv").await, f.item_of("Two.mkv").await);
    let state = f.watch(two).await;
    assert_eq!(settle(joined(), DAY).await, 0, "not deleted at once");
    assert_eq!(f.item_of("Two.mkv").await, one);
    assert_eq!(f.missing().await, [two]);

    assert_eq!(settle(apart(), 2 * DAY).await, 0);
    assert_eq!(f.item_of("Two.mkv").await, two);
    assert_eq!(f.watched(two).await, state);
    assert_eq!(f.missing().await, Vec::<i64>::new());

    assert_eq!(settle(joined(), 3 * DAY).await, 0);
    assert_eq!(settle(joined(), 33 * DAY).await, 0, "30 days: kept");
    assert_eq!(settle(joined(), 33 * DAY + 1).await, 1);
    assert_eq!(f.listed().await, [one]);
}

/// A folder taken out of a library is treated like files that vanished: hidden, back with
/// their watch state when the folder is, and deleted after 30 days. A folder that is still
/// the library's and can't be reached keeps its titles.
#[tokio::test]
async fn a_folder_taken_out_of_a_library_hides_its_titles_until_it_is_back() {
    let f = Fixture::new(LibraryKind::Movies).await;
    let (alien, brazil, clue) = (
        "one/Alien (1979)/Alien (1979).mkv",
        "two/Brazil (1985)/Brazil (1985).mkv",
        "three/Clue (1985)/Clue (1985).mkv",
    );
    let folders = async |names: &[&str]| {
        let paths: Vec<String> = names
            .iter()
            .map(|n| f.dir.path().join(n).to_string_lossy().into_owned())
            .collect();
        assert!(
            libraries::update(&f.db, f.library, None, Some(&paths))
                .await
                .unwrap()
        );
    };
    folders(&["one", "two", "three"]).await;
    for file in [alien, brazil, clue] {
        f.add(file);
    }
    f.manager.scan(f.library, false).await.unwrap();
    let (first, second, third) = (
        f.item_of(alien).await,
        f.item_of(brazil).await,
        f.item_of(clue).await,
    );
    let state = f.watch(second).await;

    // "two" is taken out while the share behind "three" is away.
    std::fs::rename(f.path("three"), f.path("away")).unwrap();
    folders(&["one", "three"]).await;
    f.manager.scan(f.library, false).await.unwrap();
    assert_eq!(f.listed().await, [first, third]);
    assert_eq!(f.missing().await, [second], "hidden, not deleted");
    assert!(f.file_missing(brazil).await && !f.file_missing(clue).await);
    assert_eq!(f.watched(second).await, state);

    folders(&["one", "two", "three"]).await;
    f.manager.scan(f.library, false).await.unwrap();
    assert_eq!(f.listed().await, [first, second, third]);
    assert_eq!(f.item_of(brazil).await, second);
    assert_eq!(f.watched(second).await, state);

    // Taken out for good, and scanned again more than 30 days later.
    folders(&["one", "three"]).await;
    f.manager.scan(f.library, false).await.unwrap();
    for table in ["media_files", "items"] {
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "UPDATE {table} SET missing_since = missing_since - 31 * 86400000"
        )))
        .execute(f.db.pool())
        .await
        .unwrap();
    }
    let report = f.manager.scan(f.library, false).await.unwrap();
    assert_eq!(report.removed, 1);
    assert_eq!(f.listed().await, [first, third]);
    assert_eq!(f.missing().await, Vec::<i64>::new());
}

/// Episodes whose numbers were misread and are read right now: each keeps its item and its
/// watch state, takes its number, and is looked up again, because what was fetched for it
/// is another episode's.
#[tokio::test]
async fn an_episode_with_another_number_is_looked_up_again() {
    let f = Fixture::new(LibraryKind::Shows).await;
    let (five, six, fine, loose) = (
        "Mob Psycho 100/Season 1/Mob Psycho 100 - 05.mkv",
        "Mob Psycho 100/Season 1/Mob Psycho 100 - 06.mkv",
        "Mob Psycho 100/Season 2/Mob Psycho 100 - S02E01.mkv",
        "the_show_s01e02.mkv",
    );
    for file in [five, six, fine, loose] {
        f.add(file);
    }
    f.manager.scan(f.library, false).await.unwrap();
    let mut items_before = Vec::new();
    for file in [five, six, fine, loose] {
        let item = f.item_of(file).await;
        items_before.push((file, item, f.watch(item).await));
        // As fetched for the number it was read as.
        let metadata = items::ItemMetadata {
            title: Some("The Hundredth".into()),
            overview: Some("Another story.".into()),
            premiere_date: Some("2016-07-11".into()),
            ..Default::default()
        };
        items::set_metadata(&f.db, item, &metadata).await.unwrap();
    }
    let show = items::ancestors(&f.db, f.item_of(loose).await)
        .await
        .unwrap()[1]
        .id;
    assert_eq!(
        items::get(&f.db, show).await.unwrap().unwrap().title,
        "the show"
    );
    for (file, number) in [(five, Some(100)), (six, Some(100)), (loose, None)] {
        sqlx::query("UPDATE items SET identity = ?, index_number = ? WHERE id = ?")
            .bind(format!("episode:{}", f.path(file).to_string_lossy()))
            .bind(number)
            .bind(f.item_of(file).await)
            .execute(f.db.pool())
            .await
            .unwrap();
    }
    sqlx::query("UPDATE items SET identity = identity || ' s01e02' WHERE id = ?")
        .bind(show)
        .execute(f.db.pool())
        .await
        .unwrap();

    f.manager.scan(f.library, false).await.unwrap();
    for (file, item, state) in &items_before {
        assert_eq!(f.item_of(file).await, *item, "{file}");
        assert_eq!(f.watched(*item).await, *state, "{file}");
        let read = items::get(&f.db, *item).await.unwrap().unwrap();
        let (number, title) = match *file {
            f if f == five => (5, "Episode 5"),
            f if f == six => (6, "Episode 6"),
            f if f == loose => (2, "Episode 2"),
            _ => (1, "The Hundredth"),
        };
        assert_eq!(
            (read.index_number, read.title.as_str()),
            (Some(number), title)
        );
        let fetched = *file == fine;
        assert_eq!(read.metadata_refreshed_at.is_some(), fetched, "{file}");
        assert_eq!(read.overview.is_some(), fetched, "{file}");
        assert_eq!(read.premiere_date.is_some(), fetched, "{file}");
    }
    let shows = items::list_by_kind(&f.db, f.library, ItemKind::Series)
        .await
        .unwrap();
    assert_eq!(shows.len(), 2, "the misnamed series is gone: {shows:?}");
    assert_eq!(f.missing().await, Vec::<i64>::new());
}

/// A library from when every `Part N` was a piece of a split movie: the one title of three
/// movies stays the first one's, the others are new, and a sequel that went by the first
/// movie's name is looked up by its own.
#[tokio::test]
async fn movies_that_were_taken_for_pieces_come_apart() {
    let f = Fixture::new(LibraryKind::Movies).await;
    let godfather = ["", " Part 2", " Part 3"].map(|part| format!("The Godfather{part}.mkv"));
    let dune = "Dune Part 2.mkv";
    for file in godfather.iter().map(String::as_str).chain([dune]) {
        f.add(file);
    }
    f.manager.scan(f.library, false).await.unwrap();
    let (first, sequel) = (f.item_of(&godfather[0]).await, f.item_of(dune).await);
    let states = (f.watch(first).await, f.watch(sequel).await);
    // As the old rule left it.
    for file in &godfather[1..] {
        let item = f.item_of(file).await;
        sqlx::query("UPDATE media_files SET item_id = ? WHERE item_id = ?")
            .bind(first)
            .bind(item)
            .execute(f.db.pool())
            .await
            .unwrap();
        sqlx::query("DELETE FROM items WHERE id = ?")
            .bind(item)
            .execute(f.db.pool())
            .await
            .unwrap();
    }
    sqlx::query("UPDATE items SET identity = ?, title = 'Dune' WHERE id = ?")
        .bind(format!("movie:{}", f.path("Dune").to_string_lossy()))
        .bind(sequel)
        .execute(f.db.pool())
        .await
        .unwrap();
    for (item, id) in [(first, "238"), (sequel, "841")] {
        let metadata = items::ItemMetadata {
            overview: Some("Fetched.".into()),
            ..Default::default()
        };
        items::set_metadata(&f.db, item, &metadata).await.unwrap();
        items::set_external_id(&f.db, item, "tmdb", id)
            .await
            .unwrap();
    }

    let report = f.manager.scan(f.library, false).await.unwrap();
    assert_eq!((report.added, report.removed), (2, 0));
    assert_eq!(f.item_of(&godfather[0]).await, first);
    assert_eq!(f.item_of(dune).await, sequel);
    assert_eq!((f.watched(first).await, f.watched(sequel).await), states);
    assert_eq!(f.listed().await.len(), 4);
    let read = async |id| items::get(&f.db, id).await.unwrap().unwrap();
    assert_eq!(read(first).await.overview.as_deref(), Some("Fetched."));
    let dune = read(sequel).await;
    assert_eq!((dune.title.as_str(), dune.overview), ("Dune Part 2", None));
    assert_eq!(dune.metadata_refreshed_at, None);
    assert_eq!(items::external_ids(&f.db, sequel).await.unwrap(), vec![]);
}

/// The title, the year and the ids in the names on disk are kept beside what a title shows,
/// whatever it was matched with, and follow the names.
#[tokio::test]
async fn a_scan_stores_the_name_on_disk_beside_the_title() {
    let mut f = Fixture::new(LibraryKind::Movies).await;
    let first = "Blade Runner 2049 (2017)/Blade Runner [tmdbid-335984] [imdbid-tt1856101].mkv";
    f.add(first);
    f.scan().await;
    let item = f.item_of(first).await;
    let stored = async || matches::get(&f.db, item).await.unwrap().unwrap();
    let new = stored().await;
    assert_eq!(new.scan_title, "Blade Runner 2049");
    assert_eq!(new.scan_year, Some(2017));
    let ids = [("imdb", "tt1856101"), ("tmdb", "335984")].map(|(p, v)| (p.into(), v.into()));
    assert_eq!(new.name_ids, ids.into());
    assert_eq!(new.ids, matches::Ids::new(), "nothing was looked up");

    // Matched with the wrong film.
    let wrong = items::ItemMetadata {
        title: Some("Blade Runner".into()),
        year: Some(1982),
        ..Default::default()
    };
    items::set_metadata(&f.db, item, &wrong).await.unwrap();
    // Another name for the file in the same folder: the same title.
    let second = "Blade Runner 2049 (2017)/Blade Runner [tmdbid-1].mkv";
    f.remove(first);
    f.add(second);
    f.manager.scan(f.library, false).await.unwrap();
    assert_eq!(f.item_of(second).await, item);
    let shown = items::get(&f.db, item).await.unwrap().unwrap();
    assert_eq!(
        (shown.title.as_str(), shown.year),
        ("Blade Runner", Some(1982))
    );
    let now = stored().await;
    assert_eq!(now.scan_title, "Blade Runner 2049");
    assert_eq!(now.scan_year, Some(2017));
    assert_eq!(now.name_ids, [("tmdb".into(), "1".into())].into());

    let mut f = Fixture::new(LibraryKind::Shows).await;
    f.add("Show (2015) {tvdb-280619}/Season 01/Show - S01E02 - The Big Empty.mkv");
    f.scan().await;
    let names = async |kind| {
        let all = items::list_by_kind(&f.db, f.library, kind).await.unwrap();
        matches::get(&f.db, all[0].id).await.unwrap().unwrap()
    };
    let show = names(ItemKind::Series).await;
    assert_eq!(show.name_ids, [("tvdb".into(), "280619".into())].into());
    assert_eq!(
        (show.scan_title.as_str(), show.scan_year),
        ("Show", Some(2015))
    );
    assert_eq!(names(ItemKind::Season).await.scan_title, "Season 1");
    assert_eq!(names(ItemKind::Episode).await.scan_title, "The Big Empty");
}

/// Scans leave a title's match alone: the pick, the entry's ids and its texts. A title whose
/// name on disk became another one loses the entry, and keeps the pick.
#[tokio::test]
async fn a_scan_keeps_a_pick_and_the_entrys_ids() {
    let mut f = Fixture::new(LibraryKind::Movies).await;
    let film = "Heat (1995) [tmdbid-1]/Heat.mkv";
    let dune = "Dune Part 2.mkv";
    f.add(film);
    f.add(dune);
    f.scan().await;
    let entry = [("imdb", "tt0113277"), ("tmdb", "949")].map(|(p, v)| (p.into(), v.into()));
    let picked = matches::NewMatch {
        pick: matches::PickChange::Set {
            provider: "tmdb",
            value: "949",
        },
        source: Some(MatchSource::Hand),
        ids: &entry.into(),
        another: true,
        metadata: Some(&items::ItemMetadata {
            title: Some("Picked".into()),
            ..Default::default()
        }),
    };
    let (film, dune) = (f.item_of(film).await, f.item_of(dune).await);
    for item in [film, dune] {
        matches::set(&f.db, item, &picked).await.unwrap().unwrap();
    }
    f.scan().await;
    for item in [film, dune] {
        let stored = matches::get(&f.db, item).await.unwrap().unwrap();
        assert_eq!(stored.pick, Some(("tmdb".into(), "949".into())));
        assert_eq!(stored.ids, *picked.ids);
        assert_eq!(stored.source, Some(MatchSource::Hand));
        assert_eq!(
            items::get(&f.db, item).await.unwrap().unwrap().title,
            "Picked"
        );
    }

    // As when a sequel went by the first movie's name.
    sqlx::query("UPDATE items SET identity = ? WHERE id = ?")
        .bind(format!("movie:{}", f.path("Dune").to_string_lossy()))
        .bind(dune)
        .execute(f.db.pool())
        .await
        .unwrap();
    f.scan().await;
    let stored = matches::get(&f.db, dune).await.unwrap().unwrap();
    assert_eq!(stored.ids, matches::Ids::new());
    assert_eq!(stored.pick, Some(("tmdb".into(), "949".into())));
    assert_eq!(stored.source, Some(MatchSource::Hand));
}

/// Pieces that arrive out of order are titles of their own until they are complete. The
/// title the others join keeps its item, and nobody's watch state is deleted.
#[tokio::test]
async fn pieces_become_one_movie_when_they_are_complete() {
    let mut f = Fixture::new(LibraryKind::Movies).await;
    let [one, two, three] = [1, 2, 3].map(|n| format!("Epic Part {n}.mkv"));
    f.add(&two);
    f.add(&three);
    f.scan().await;
    let (second, third) = (f.item_of(&two).await, f.item_of(&three).await);
    assert_ne!(second, third);
    let states = (f.watch(second).await, f.watch(third).await);

    f.add(&one);
    let events = f.scan().await;
    assert_eq!(changes(&events), (vec![], vec![]));
    for file in [&one, &two, &three] {
        assert_eq!(f.item_of(file).await, second, "{file}");
    }
    let whole = items::get(&f.db, second).await.unwrap().unwrap();
    assert_eq!(whole.title, "Epic");
    assert_eq!(f.missing().await, [third]);
    assert_eq!((f.watched(second).await, f.watched(third).await), states);

    f.remove(&one);
    f.scan().await;
    assert_eq!(f.item_of(&three).await, third);
    assert_eq!(f.listed().await, [second, third]);
    assert_eq!((f.watched(second).await, f.watched(third).await), states);
}

/// Playing files the index hasn't reached: ffprobe runs once for everyone who waits for one
/// file, and at most `probe_concurrency` times at once, the index's own runs included.
#[cfg(unix)]
#[tokio::test]
async fn analyses_share_their_runs_and_a_limit() {
    let mut f = Fixture::new(LibraryKind::Movies).await;
    for n in 0..5 {
        f.add(&format!("Movie {n}.mkv"));
    }
    f.scan().await;
    // Notes how many runs there are when it starts, itself included, and takes its time.
    let bin = tempfile::tempdir().unwrap();
    std::fs::create_dir(bin.path().join("running")).unwrap();
    let ffprobe = ffprobe_script(
        bin.path(),
        r#"here=$(dirname "$0"); : > "$here/running/$$"
ls "$here/running" | wc -l >> "$0.log"; sleep 0.2; rm "$here/running/$$"
echo '{"streams":[{"index":0,"codec_type":"video","codec_name":"h264"}],"format":{"format_name":"matroska","duration":"60.0"}}'"#,
    );
    let manager = f.with_ffprobe(ffprobe);
    let files = media::files_needing_probe(&f.db, f.library).await.unwrap();
    assert_eq!(files.len(), 5);
    let mut viewers = tokio::task::JoinSet::new();
    for file in files.iter().flat_map(|file| std::iter::repeat_n(file, 4)) {
        let (manager, file) = (manager.clone(), file.clone());
        viewers.spawn(async move { manager.analyse_now(&file).await });
    }
    manager.analyse_pending().await.unwrap();
    for result in viewers.join_all().await {
        result.unwrap();
    }
    let log = std::fs::read_to_string(bin.path().join("ffprobe.log")).unwrap();
    let running: Vec<usize> = log.lines().map(|l| l.trim().parse().unwrap()).collect();
    assert_eq!(running.len(), 5, "one run for each file: {running:?}");
    let limit = ScanOptions::default().probe_concurrency;
    assert!(running.iter().all(|n| *n <= limit), "{running:?}");
    assert_eq!(f.analysis().await, (0, 0));
}

/// Files are analyzed and stored at the same time without waiting for each other, even with
/// the one database connection these tests have.
#[tokio::test]
async fn analyses_do_not_block_each_other() {
    let mut f = Fixture::new(LibraryKind::Movies).await;
    for n in 0..60 {
        f.add(&format!("Movie {n}.mkv"));
    }
    f.scan().await;
    f.with_ffprobe(refusing_ffprobe())
        .analyse_pending()
        .await
        .unwrap();
    assert_eq!(f.analysis().await, (0, 60));
}
