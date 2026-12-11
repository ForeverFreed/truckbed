//! Walking library folders and syncing what's on disk into the database.
//!
//! Split in two so the interesting part is testable without a database:
//! [`plan`] turns a list of files into movies / series / seasons / episodes, and
//! [`apply`] writes a plan to the database and removes what disappeared.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use truckbed_core::events::Event;
use truckbed_core::model::{ItemKind, LibraryKind};
use truckbed_db::items::{self, FileChange, NewExternalSubtitle, ScannedItem};
use truckbed_db::{Db, DbError};
use truckbed_events::EventBus;

use crate::naming::{self, NameIds};

/// A video file found on disk.
#[derive(Debug, Clone, PartialEq)]
pub struct FoundFile {
    pub path: PathBuf,
    pub size: u64,
    pub mtime_ms: i64,
    /// Sidecar subtitles next to the video.
    pub subtitles: Vec<NewExternalSubtitle>,
}

/// Result of walking one library root.
#[derive(Debug, Default)]
pub struct Walk {
    pub files: Vec<FoundFile>,
    pub errors: Vec<String>,
}

/// Walks `root` (following symlinks; loops are detected) and collects video files with their
/// sidecar subtitles. Blocking: call from `spawn_blocking`.
///
/// Paths are stored as text, so a folder, video or subtitle whose name isn't valid Unicode
/// (UTF-8 on Unix, UTF-16 on Windows) is skipped with an error saying so: stored with its
/// invalid bytes replaced, it couldn't be opened again.
pub fn walk(root: &Path) -> Walk {
    let mut walk = Walk::default();
    let mut videos = Vec::new();
    let mut subtitles: HashMap<PathBuf, Vec<PathBuf>> = HashMap::new();
    let mut unreadable_names = Vec::new();

    let entries = walkdir::WalkDir::new(root)
        .follow_links(true)
        .into_iter()
        .filter_entry(|e| {
            if e.depth() == 0 {
                return true;
            }
            if e.file_name().to_str().is_none() {
                let hidden = e.file_name().to_string_lossy().starts_with('.');
                let wanted = !hidden
                    && (e.file_type().is_dir()
                        || naming::has_extension(e.path(), naming::VIDEO_EXTENSIONS)
                        || naming::has_extension(e.path(), naming::SUBTITLE_EXTENSIONS));
                if wanted {
                    unreadable_names.push(format!(
                        "{}: skipped, its name isn't valid Unicode; rename it to add it",
                        e.path().display()
                    ));
                }
                return false;
            }
            !naming::is_ignored(e.path())
        });
    for entry in entries {
        let entry = match entry {
            Ok(entry) => entry,
            Err(e) => {
                walk.errors.push(e.to_string());
                continue;
            }
        };
        if !entry.file_type().is_file() {
            continue;
        }
        let path = entry.path();
        if naming::has_extension(path, naming::VIDEO_EXTENSIONS) {
            match entry.metadata() {
                Ok(meta) => {
                    let mtime_ms = meta
                        .modified()
                        .ok()
                        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(0));
                    videos.push((path.to_path_buf(), meta.len(), mtime_ms));
                }
                Err(e) => walk.errors.push(format!("{}: {e}", path.display())),
            }
        } else if naming::has_extension(path, naming::SUBTITLE_EXTENSIONS)
            && let Some(dir) = path.parent()
        {
            subtitles
                .entry(dir.to_path_buf())
                .or_default()
                .push(path.to_path_buf());
        }
    }

    for (path, size, mtime_ms) in videos {
        let stem = file_stem(&path);
        let sidecars = path
            .parent()
            .and_then(|dir| subtitles.get(dir))
            .map(|subs| {
                subs.iter()
                    .filter_map(|sub| {
                        let tags = naming::parse_subtitle_tags(&stem, &file_stem(sub))?;
                        Some(NewExternalSubtitle {
                            path: sub.to_string_lossy().into_owned(),
                            codec: extension(sub),
                            language: tags.language,
                            is_forced: tags.forced,
                            is_hearing_impaired: tags.hearing_impaired,
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        walk.files.push(FoundFile {
            path,
            size,
            mtime_ms,
            subtitles: sidecars,
        });
    }
    walk.files.sort_by(|a, b| a.path.cmp(&b.path));
    walk.errors.extend(unreadable_names);
    walk
}

fn file_stem(path: &Path) -> String {
    path.file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn extension(path: &Path) -> String {
    path.extension()
        .map(|s| s.to_string_lossy().to_lowercase())
        .unwrap_or_default()
}

fn path_string(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

// ---- planning -----------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub struct PlannedMovie {
    pub identity: String,
    pub title: String,
    pub year: Option<i32>,
    pub ids: NameIds,
    pub path: String,
    pub files: Vec<FoundFile>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PlannedSeries {
    pub identity: String,
    pub title: String,
    pub year: Option<i32>,
    pub ids: NameIds,
    pub path: Option<String>,
    pub seasons: BTreeMap<i32, PlannedSeason>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PlannedSeason {
    pub number: i32,
    pub path: Option<String>,
    pub episodes: Vec<PlannedEpisode>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PlannedEpisode {
    pub title: String,
    pub number: Option<i32>,
    pub number_end: Option<i32>,
    pub file: FoundFile,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Plan {
    pub movies: Vec<PlannedMovie>,
    pub series: Vec<PlannedSeries>,
}

/// Organizes the files found under `root` according to the library kind.
pub fn plan(kind: LibraryKind, root: &Path, files: Vec<FoundFile>) -> Plan {
    match kind {
        LibraryKind::Movies => Plan {
            movies: plan_movies(root, files),
            series: vec![],
        },
        LibraryKind::Shows => Plan {
            movies: vec![],
            series: plan_shows(root, files),
        },
    }
}

fn plan_movies(root: &Path, files: Vec<FoundFile>) -> Vec<PlannedMovie> {
    let mut by_dir: BTreeMap<PathBuf, Vec<FoundFile>> = BTreeMap::new();
    for file in files {
        let dir = file.path.parent().unwrap_or(root).to_path_buf();
        by_dir.entry(dir).or_default().push(file);
    }

    let mut movies = Vec::new();
    for (dir, files) in by_dir {
        let bases: HashSet<String> = files
            .iter()
            .map(|f| naming::split_part(&file_stem(&f.path)).0.to_lowercase())
            .collect();
        let folder_movie = dir != root && bases.len() == 1;
        if folder_movie {
            let folder = naming::parse_title(&file_name(&dir));
            let from_file = naming::parse_title(&naming::split_part(&file_stem(&files[0].path)).0);
            let use_folder =
                !folder.title.is_empty() && (folder.year.is_some() || from_file.year.is_none());
            let chosen = if use_folder { &folder } else { &from_file };
            movies.push(PlannedMovie {
                identity: format!("movie:{}", path_string(&dir)),
                title: chosen.title.clone(),
                year: chosen.year.or(from_file.year),
                ids: merge_ids(&folder.ids, &from_file.ids),
                path: path_string(&dir),
                files,
            });
        } else {
            // Loose files, or a folder of unrelated movies: one movie per file (parts of
            // the same movie still group by their shared base name).
            let mut groups: BTreeMap<String, Vec<FoundFile>> = BTreeMap::new();
            for file in files {
                let base = naming::split_part(&file_stem(&file.path)).0;
                groups.entry(base).or_default().push(file);
            }
            for (base, files) in groups {
                let parsed = naming::parse_title(&base);
                let title = if parsed.title.is_empty() {
                    base.clone()
                } else {
                    parsed.title
                };
                movies.push(PlannedMovie {
                    identity: format!("movie:{}", path_string(&dir.join(&base))),
                    title,
                    year: parsed.year,
                    ids: parsed.ids,
                    path: path_string(&dir),
                    files,
                });
            }
        }
    }
    movies
}

fn merge_ids(a: &NameIds, b: &NameIds) -> NameIds {
    NameIds {
        tmdb: a.tmdb.clone().or_else(|| b.tmdb.clone()),
        imdb: a.imdb.clone().or_else(|| b.imdb.clone()),
        tvdb: a.tvdb.clone().or_else(|| b.tvdb.clone()),
    }
}

fn plan_shows(root: &Path, files: Vec<FoundFile>) -> Vec<PlannedSeries> {
    let mut series: BTreeMap<String, PlannedSeries> = BTreeMap::new();
    for file in files {
        let relative = file
            .path
            .strip_prefix(root)
            .unwrap_or(&file.path)
            .to_path_buf();
        let components: Vec<String> = relative
            .components()
            .map(|c| c.as_os_str().to_string_lossy().into_owned())
            .collect();
        let parsed = naming::parse_episode(&file_stem(&file.path));

        // Series folder = first folder below the root. Files directly in the root name
        // their series in the file name ("Show - S01E01.mkv").
        let (identity, title, year, ids, series_path) = if components.len() >= 2 {
            let dir = root.join(&components[0]);
            let p = naming::parse_title(&components[0]);
            (
                format!("series:{}", path_string(&dir)),
                p.title,
                p.year,
                p.ids,
                Some(path_string(&dir)),
            )
        } else {
            let name = parsed
                .series
                .clone()
                .unwrap_or_else(|| naming::parse_title(&file_stem(&file.path)).title);
            let p = naming::parse_title(&name);
            (
                format!("series:{}#{}", path_string(root), p.title.to_lowercase()),
                p.title,
                p.year,
                p.ids,
                None,
            )
        };

        // Season: from the numbering, else from the nearest season-like folder, else 1.
        let middle = if components.len() > 2 {
            &components[1..components.len() - 1]
        } else {
            &[][..]
        };
        let season_dir = middle
            .iter()
            .enumerate()
            .rev()
            .find_map(|(i, name)| naming::parse_season_dir(name).map(|n| (i, n)));
        let season_number = parsed.season.or(season_dir.map(|(_, n)| n)).unwrap_or(1);
        let season_path = match season_dir {
            Some((i, _)) => Some(path_string(
                &root.join(components[..=i + 1].iter().collect::<PathBuf>()),
            )),
            None => series_path.clone(),
        };

        let entry = series
            .entry(identity.clone())
            .or_insert_with(|| PlannedSeries {
                identity,
                title,
                year,
                ids,
                path: series_path,
                seasons: BTreeMap::new(),
            });
        let season = entry
            .seasons
            .entry(season_number)
            .or_insert_with(|| PlannedSeason {
                number: season_number,
                path: season_path,
                episodes: vec![],
            });
        let title = parsed
            .title
            .clone()
            .unwrap_or_else(|| match parsed.episode {
                Some(n) => format!("Episode {n}"),
                None => file_stem(&file.path),
            });
        season.episodes.push(PlannedEpisode {
            title,
            number: parsed.episode,
            number_end: parsed.episode_end,
            file,
        });
    }
    series.into_values().collect()
}

// ---- applying -----------------------------------------------------------------------------

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct ScanReport {
    pub added: u64,
    pub updated: u64,
    pub removed: u64,
    pub failed: u64,
    /// Ids of items created by this scan (for metadata lookup).
    pub new_items: Vec<i64>,
    /// Files new or changed since the last scan (to probe).
    pub changed_files: Vec<i64>,
}

/// Writes a plan for library `library_id`. `seen` collects the paths of every file in the
/// plan, for [`remove_missing`].
///
/// Each movie, and each series with its seasons and episodes, is written in one transaction.
/// What a title adds to `report` and `seen`, and its `item_added` events, follow its commit.
/// An error stops the scan there: the titles before it stay written, and nothing of the title
/// that failed is.
pub async fn apply(
    db: &Db,
    bus: &EventBus,
    library_id: i64,
    plan: &Plan,
    seen: &mut HashSet<String>,
    report: &mut ScanReport,
) -> Result<(), DbError> {
    for movie in &plan.movies {
        let mut title = Title::begin(db).await?;
        let id = title
            .upsert(ScannedItem {
                library_id,
                parent_id: None,
                kind: ItemKind::Movie,
                identity: &movie.identity,
                title: &movie.title,
                year: movie.year,
                index_number: None,
                index_number_end: None,
                path: Some(&movie.path),
            })
            .await?;
        title.store_ids(id, &movie.ids).await?;
        for file in &movie.files {
            title.store_file(id, file).await?;
        }
        title.commit(bus, seen, report).await?;
    }

    for series in &plan.series {
        let mut title = Title::begin(db).await?;
        let series_id = title
            .upsert(ScannedItem {
                library_id,
                parent_id: None,
                kind: ItemKind::Series,
                identity: &series.identity,
                title: &series.title,
                year: series.year,
                index_number: None,
                index_number_end: None,
                path: series.path.as_deref(),
            })
            .await?;
        title.store_ids(series_id, &series.ids).await?;
        for season in series.seasons.values() {
            let identity = format!("season:{}:{}", series.identity, season.number);
            let name = if season.number == 0 {
                "Specials".to_owned()
            } else {
                format!("Season {}", season.number)
            };
            let season_id = title
                .upsert(ScannedItem {
                    library_id,
                    parent_id: Some(series_id),
                    kind: ItemKind::Season,
                    identity: &identity,
                    title: &name,
                    year: None,
                    index_number: Some(season.number),
                    index_number_end: None,
                    path: season.path.as_deref(),
                })
                .await?;
            for episode in &season.episodes {
                let identity = format!("episode:{}", path_string(&episode.file.path));
                let dir = episode.file.path.parent().map(path_string);
                let episode_id = title
                    .upsert(ScannedItem {
                        library_id,
                        parent_id: Some(season_id),
                        kind: ItemKind::Episode,
                        identity: &identity,
                        title: &episode.title,
                        year: None,
                        index_number: episode.number,
                        index_number_end: episode.number_end,
                        path: dir.as_deref(),
                    })
                    .await?;
                title.store_file(episode_id, &episode.file).await?;
            }
        }
        title.commit(bus, seen, report).await?;
    }
    Ok(())
}

/// One title's writes in progress, and what they will add to the scan's report, its seen
/// paths and its events once they are committed.
struct Title {
    batch: items::ScanBatch,
    added: Vec<Event>,
    new_items: Vec<i64>,
    changed_files: Vec<i64>,
    updated: u64,
    seen: Vec<String>,
}

impl Title {
    async fn begin(db: &Db) -> Result<Self, DbError> {
        Ok(Self {
            batch: items::ScanBatch::begin(db).await?,
            added: Vec::new(),
            new_items: Vec::new(),
            changed_files: Vec::new(),
            updated: 0,
            seen: Vec::new(),
        })
    }

    async fn upsert(&mut self, item: ScannedItem<'_>) -> Result<i64, DbError> {
        let (id, created) = self.batch.upsert_scanned(&item).await?;
        if created {
            self.new_items.push(id);
            self.added.push(Event::ItemAdded {
                item_id: id,
                library_id: item.library_id,
                kind: item.kind,
            });
        }
        Ok(id)
    }

    async fn store_ids(&mut self, item_id: i64, ids: &NameIds) -> Result<(), DbError> {
        for (provider, value) in [
            ("tmdb", &ids.tmdb),
            ("imdb", &ids.imdb),
            ("tvdb", &ids.tvdb),
        ] {
            if let Some(value) = value {
                self.batch.set_external_id(item_id, provider, value).await?;
            }
        }
        Ok(())
    }

    async fn store_file(&mut self, item_id: i64, file: &FoundFile) -> Result<(), DbError> {
        let path = path_string(&file.path);
        let size = i64::try_from(file.size).unwrap_or(i64::MAX);
        let (file_id, change) = self
            .batch
            .upsert_file(item_id, &path, size, file.mtime_ms)
            .await?;
        match change {
            FileChange::Added => self.changed_files.push(file_id),
            FileChange::Modified => {
                self.updated += 1;
                self.changed_files.push(file_id);
            }
            FileChange::Unchanged => {}
        }
        self.batch
            .set_external_subtitles(file_id, &file.subtitles)
            .await?;
        self.seen.push(path);
        Ok(())
    }

    /// Commits the title, then counts it and announces its new items.
    async fn commit(
        self,
        bus: &EventBus,
        seen: &mut HashSet<String>,
        report: &mut ScanReport,
    ) -> Result<(), DbError> {
        self.batch.commit().await?;
        report.added += self.new_items.len() as u64;
        report.new_items.extend(self.new_items);
        report.updated += self.updated;
        report.changed_files.extend(self.changed_files);
        seen.extend(self.seen);
        for event in self.added {
            bus.publish(event);
        }
        Ok(())
    }
}

/// Deletes files that are gone from disk, then items left without files.
///
/// Only files under `available_roots` are considered: if a root is unreachable (NFS share
/// down, USB disk unplugged) its items are kept rather than wiped from the library.
pub async fn remove_missing(
    db: &Db,
    bus: &EventBus,
    library_id: i64,
    available_roots: &[PathBuf],
    seen: &HashSet<String>,
    report: &mut ScanReport,
) -> Result<(), DbError> {
    for (file_id, path) in items::library_file_paths(db, library_id).await? {
        let under_available_root = available_roots
            .iter()
            .any(|r| Path::new(&path).starts_with(r));
        if under_available_root && !seen.contains(&path) {
            items::delete_file(db, file_id).await?;
        }
    }
    for item_id in items::delete_empty(db, library_id).await? {
        report.removed += 1;
        bus.publish(Event::ItemRemoved {
            item_id,
            library_id,
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(path: &str) -> FoundFile {
        FoundFile {
            path: PathBuf::from(path),
            size: 1,
            mtime_ms: 1,
            subtitles: vec![],
        }
    }

    #[test]
    fn movies_from_folders_loose_files_and_parts() {
        let root = Path::new("/m");
        let movies = plan_movies(
            root,
            vec![
                file("/m/Alien (1979)/Alien.1979.1080p.mkv"),
                file("/m/Heat.1995.mkv"),
                file("/m/Kill Bill (2003)/Kill Bill cd1.mkv"),
                file("/m/Kill Bill (2003)/Kill Bill cd2.mkv"),
                file("/m/Collection/Rocky (1976).mkv"),
                file("/m/Collection/Rocky II (1979).mkv"),
                file("/m/Movie Without Year/movie.mkv"),
            ],
        );
        let summary: Vec<_> = movies
            .iter()
            .map(|m| (m.title.as_str(), m.year, m.files.len()))
            .collect();
        assert_eq!(
            summary,
            vec![
                ("Heat", Some(1995), 1),
                ("Alien", Some(1979), 1),
                ("Rocky", Some(1976), 1),
                ("Rocky II", Some(1979), 1),
                ("Kill Bill", Some(2003), 2),
                ("Movie Without Year", None, 1),
            ]
        );
        assert_eq!(movies[1].identity, "movie:/m/Alien (1979)");
        // Built with the platform's separator, like the scanner (`\` on Windows).
        let rocky = Path::new("/m/Collection").join("Rocky (1976)");
        assert_eq!(movies[2].identity, format!("movie:{}", rocky.display()));
    }

    #[test]
    fn shows_with_and_without_season_folders() {
        let root = Path::new("/tv");
        let series = plan_shows(
            root,
            vec![
                file("/tv/The Expanse (2015)/Season 01/The Expanse - S01E02 - The Big Empty.mkv"),
                file("/tv/The Expanse (2015)/Season 01/The Expanse - S01E01.mkv"),
                file("/tv/The Expanse (2015)/Specials/The Expanse - S00E01.mkv"),
                file("/tv/The Expanse (2015)/Season 2/Episode 3.mkv"),
                file("/tv/Flat Show/S03E04.mkv"),
                file("/tv/Loose Show - S01E05.mkv"),
            ],
        );
        let names: Vec<_> = series.iter().map(|s| (s.title.as_str(), s.year)).collect();
        assert_eq!(
            names,
            vec![
                ("Loose Show", None),
                ("Flat Show", None),
                ("The Expanse", Some(2015))
            ]
        );

        let expanse = &series[2];
        assert_eq!(
            expanse.seasons.keys().copied().collect::<Vec<_>>(),
            vec![0, 1, 2]
        );
        let s1 = &expanse.seasons[&1];
        let s1_dir = Path::new("/tv")
            .join("The Expanse (2015)")
            .join("Season 01");
        assert_eq!(s1.path.as_deref(), Some(&*s1_dir.to_string_lossy()));
        let titles: Vec<_> = s1
            .episodes
            .iter()
            .map(|e| (e.number, e.title.as_str()))
            .collect();
        assert!(titles.contains(&(Some(2), "The Big Empty")));
        assert!(titles.contains(&(Some(1), "Episode 1")));
        assert_eq!(
            expanse.seasons[&2].episodes[0].number,
            Some(3),
            "season from folder"
        );

        assert_eq!(
            series[1].seasons.keys().copied().collect::<Vec<_>>(),
            vec![3]
        );
        assert_eq!(series[0].path, None, "series named by file in root");
    }

    #[test]
    fn walk_finds_videos_and_sidecars_and_skips_extras() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let movie = root.join("Alien (1979)");
        std::fs::create_dir_all(movie.join("Featurettes")).unwrap();
        for name in [
            "Alien (1979).mkv",
            "Alien (1979).en.srt",
            "Alien (1979).de.forced.srt",
            "Alien (1979)-sample.mkv",
            "notes.txt",
        ] {
            std::fs::write(movie.join(name), b"x").unwrap();
        }
        std::fs::write(movie.join("Featurettes/Making Of.mkv"), b"x").unwrap();
        std::fs::write(root.join(".hidden.mkv"), b"x").unwrap();

        let walk = walk(root);
        assert!(walk.errors.is_empty());
        assert_eq!(walk.files.len(), 1, "{:?}", walk.files);
        let subs = &walk.files[0].subtitles;
        assert_eq!(subs.len(), 2);
        let forced: Vec<_> = subs
            .iter()
            .filter(|s| s.is_forced)
            .map(|s| s.language.as_deref())
            .collect();
        assert_eq!(forced, vec![Some("ger")]);
    }

    #[cfg(unix)]
    #[test]
    fn walk_skips_names_that_are_not_unicode() {
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt;

        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let bad = |name: &[u8]| root.join(OsStr::from_bytes(name));
        std::fs::write(root.join("Heat (1995).mkv"), b"x").unwrap();
        std::fs::write(bad(b"Al\xffen (1979).mkv"), b"x").unwrap();
        std::fs::write(bad(b"Heat (1995).\xff.srt"), b"x").unwrap();
        std::fs::create_dir(bad(b"Ran \xfe (1985)")).unwrap();
        std::fs::write(bad(b"Ran \xfe (1985)").join("Ran (1985).mkv"), b"x").unwrap();
        // Not a video or a subtitle, or hidden: of no interest, so no warning.
        std::fs::write(bad(b"notes \xff.txt"), b"x").unwrap();
        std::fs::create_dir(bad(b".cache \xff")).unwrap();

        let walk = walk(root);
        let names: Vec<_> = walk.files.iter().map(|f| f.path.clone()).collect();
        assert_eq!(names, [root.join("Heat (1995).mkv")]);
        assert!(walk.files[0].subtitles.is_empty());
        assert_eq!(walk.errors.len(), 3, "{:?}", walk.errors);
        assert!(
            walk.errors
                .iter()
                .all(|e| e.contains("isn't valid Unicode")),
            "{:?}",
            walk.errors
        );
    }

    /// A database that refuses to store a file whose path names "Broken", standing in for
    /// any write that fails partway through a title. Returns it with a library to scan into.
    async fn refusing_db(kind: LibraryKind, root: &str) -> (Db, i64) {
        let db = Db::in_memory().await.unwrap();
        let library = truckbed_db::libraries::create(&db, "Library", kind, &[root.into()])
            .await
            .unwrap();
        truckbed_db::sqlx::query(
            "CREATE TRIGGER refuse_broken BEFORE INSERT ON media_files
             WHEN NEW.path LIKE '%Broken%' BEGIN SELECT RAISE(ABORT, 'refused'); END",
        )
        .execute(db.pool())
        .await
        .unwrap();
        (db, library)
    }

    async fn stored_titles(db: &Db) -> Vec<String> {
        truckbed_db::sqlx::query_scalar("SELECT title FROM items ORDER BY id")
            .fetch_all(db.pool())
            .await
            .unwrap()
    }

    fn added_items(rx: &mut truckbed_events::Receiver) -> Vec<i64> {
        std::iter::from_fn(|| rx.try_recv().ok())
            .filter_map(|e| match *e {
                Event::ItemAdded { item_id, .. } => Some(item_id),
                _ => None,
            })
            .collect()
    }

    #[tokio::test]
    async fn a_movie_is_written_whole_or_not_at_all() {
        let (db, library) = refusing_db(LibraryKind::Movies, "/m").await;
        let bus = EventBus::default();
        let mut rx = bus.subscribe();
        let alpha = "/m/Alpha (2001)/Alpha.mkv";
        let plan = plan(
            LibraryKind::Movies,
            Path::new("/m"),
            vec![
                file(alpha),
                file("/m/Broken (2002)/Broken.mkv"),
                file("/m/Gamma (2003)/Gamma.mkv"),
            ],
        );
        let order: Vec<_> = plan.movies.iter().map(|m| m.title.as_str()).collect();
        assert_eq!(order, ["Alpha", "Broken", "Gamma"], "the plan's order");

        let mut seen = HashSet::new();
        let mut report = ScanReport::default();
        let e = apply(&db, &bus, library, &plan, &mut seen, &mut report)
            .await
            .unwrap_err();
        assert!(e.to_string().contains("refused"), "{e}");

        assert_eq!(
            stored_titles(&db).await,
            ["Alpha"],
            "the title before the failure stays, and nothing of the one that failed"
        );
        assert_eq!(report.added, 1);
        assert_eq!(report.new_items.len(), 1);
        assert_eq!(report.changed_files.len(), 1);
        assert_eq!(seen, HashSet::from([path_string(Path::new(alpha))]));
        assert_eq!(
            added_items(&mut rx),
            report.new_items,
            "only committed items are announced"
        );
    }

    #[tokio::test]
    async fn a_series_is_written_whole_or_not_at_all() {
        let (db, library) = refusing_db(LibraryKind::Shows, "/tv").await;
        let bus = EventBus::default();
        let mut rx = bus.subscribe();
        let plan = plan(
            LibraryKind::Shows,
            Path::new("/tv"),
            vec![
                file("/tv/Show/Season 01/Show - S01E01.mkv"),
                file("/tv/Show/Season 01/Show - S01E02 - Broken.mkv"),
            ],
        );
        assert_eq!(plan.series.len(), 1);

        let mut seen = HashSet::new();
        let mut report = ScanReport::default();
        let e = apply(&db, &bus, library, &plan, &mut seen, &mut report)
            .await
            .unwrap_err();
        assert!(e.to_string().contains("refused"), "{e}");
        assert_eq!(stored_titles(&db).await, Vec::<String>::new());
        assert_eq!(report, ScanReport::default());
        assert!(seen.is_empty());
        assert_eq!(added_items(&mut rx), Vec::<i64>::new());

        // Without the refusal the whole series is written, and announced, in one go.
        truckbed_db::sqlx::query("DROP TRIGGER refuse_broken")
            .execute(db.pool())
            .await
            .unwrap();
        apply(&db, &bus, library, &plan, &mut seen, &mut report)
            .await
            .unwrap();
        assert_eq!(
            stored_titles(&db).await,
            ["Show", "Season 1", "Episode 1", "Broken"]
        );
        assert_eq!(report.added, 4);
        assert_eq!(report.changed_files.len(), 2);
        assert_eq!(added_items(&mut rx), report.new_items);
    }
}
