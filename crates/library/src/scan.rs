//! Walking library folders and syncing what's on disk into the database.
//!
//! Split in two so the interesting part is testable without a database:
//! [`plan`] turns a list of files into movies / series / seasons / episodes, and
//! [`apply`] writes a plan to the database. [`mark_missing`] then deals with what disappeared
//! (docs/decisions.md#a-scan-never-deletes-at-once).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, UNIX_EPOCH};

use truckbed_core::events::Event;
use truckbed_core::model::{ItemKind, LibraryKind};
use truckbed_db::items::{self, ScannedItem};
use truckbed_db::media::{self, FileChange, NewExternalSubtitle};
use truckbed_db::{Db, DbError};
use truckbed_events::EventBus;

use crate::naming::{self, NameIds};

/// Days a file stays missing before a scan that still doesn't find it deletes it.
pub const MISSING_GRACE_DAYS: i64 = 30;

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
    /// The folder isn't one, or reading it failed.
    pub unreadable: bool,
    /// The folders and files below it that couldn't be read. Whether the files stored under
    /// them are still there isn't known.
    pub unread: Vec<PathBuf>,
}

impl Walk {
    /// Whether what the walk found can be trusted: not when the folder couldn't be read, nor
    /// when no video is left in it although the library has files there (`has_files`): a
    /// share that isn't mounted leaves its empty mount point behind.
    pub fn available(&self, has_files: bool) -> bool {
        !self.unreadable && (!self.files.is_empty() || !has_files)
    }
}

/// [`Walk::available`] without the whole walk: stops at the first video. After `within` a
/// folder that answers but showed none so far counts as available. Blocking: call from
/// `spawn_blocking`.
pub fn folder_available(root: &Path, has_files: bool, within: Duration) -> bool {
    if !has_files {
        return std::fs::read_dir(root).is_ok();
    }
    if !root.is_dir() {
        return false;
    }
    let started = Instant::now();
    let entries = walkdir::WalkDir::new(root)
        .follow_links(true)
        .into_iter()
        .filter_entry(|e| e.depth() == 0 || !naming::is_ignored(e.path()));
    for entry in entries {
        match entry {
            Ok(e) if is_video(&e) => return true,
            Err(e) if is_of_root(&e) => return false,
            _ if started.elapsed() > within => return true,
            _ => {}
        }
    }
    false
}

fn is_video(entry: &walkdir::DirEntry) -> bool {
    entry.file_type().is_file() && naming::has_extension(entry.path(), naming::VIDEO_EXTENSIONS)
}

/// Whether a walk's error is about reading the folder it started at. An error while listing
/// a folder has no path and the depth of the entries in it.
fn is_of_root(e: &walkdir::Error) -> bool {
    e.depth() == 0 || (e.depth() == 1 && e.path().is_none())
}

/// Walks `root` (following symlinks; loops are detected) and collects video files with their
/// sidecar subtitles. Blocking: call from `spawn_blocking`.
///
/// Paths are stored as text, so a folder, video or subtitle whose name isn't valid Unicode
/// (UTF-8 on Unix, UTF-16 on Windows) is skipped with an error saying so: stored with its
/// invalid bytes replaced, it couldn't be opened again.
pub fn walk(root: &Path) -> Walk {
    let mut walk = Walk::default();
    if !root.is_dir() {
        walk.unreadable = true;
        return walk;
    }
    let mut videos: BTreeMap<PathBuf, Vec<(PathBuf, u64, i64)>> = BTreeMap::new();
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
            let ignored = naming::is_ignored(e.path());
            if ignored && is_video(e) {
                tracing::debug!(path = %e.path().display(), "skipped by its name");
            }
            !ignored
        });
    for entry in entries {
        let entry = match entry {
            Ok(entry) => entry,
            Err(e) => {
                walk.unreadable |= is_of_root(&e);
                // An error while listing a folder doesn't say which one: nothing below the
                // root is known then.
                walk.unread.push(e.path().unwrap_or(root).to_path_buf());
                walk.errors.push(e.to_string());
                continue;
            }
        };
        if !entry.file_type().is_file() {
            continue;
        }
        let path = entry.path();
        if is_video(&entry) {
            match entry.metadata() {
                Ok(meta) => {
                    let mtime_ms = meta
                        .modified()
                        .ok()
                        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(0));
                    videos
                        .entry(path.parent().unwrap_or(root).to_path_buf())
                        .or_default()
                        .push((path.to_path_buf(), meta.len(), mtime_ms));
                }
                Err(e) => {
                    walk.unread.push(path.to_path_buf());
                    walk.errors.push(format!("{}: {e}", path.display()));
                }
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

    for folder in videos.values_mut() {
        naming::main_videos(folder, |(path, ..)| path);
    }
    for (path, size, mtime_ms) in videos.into_values().flatten() {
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
    /// The series, season and number, so another copy of the episode is the same title. The
    /// file's path when the name gives no number, or when several files of the season claim
    /// the same one: names are misread, so an equal number alone doesn't make two files one
    /// episode.
    pub identity: String,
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
        let stems: Vec<String> = files.iter().map(|f| file_stem(&f.path)).collect();
        let names = naming::movie_names(&stems);
        let bases: HashSet<String> = names.iter().map(|name| name.to_lowercase()).collect();
        let folder_movie = dir != root && bases.len() == 1;
        if folder_movie {
            let folder = naming::parse_title(&file_name(&dir));
            let from_file = naming::parse_title(&names[0]);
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
            // Loose files, or a folder of unrelated movies: one movie per file (the pieces
            // of one movie still group by the name they share).
            let mut groups: BTreeMap<String, Vec<FoundFile>> = BTreeMap::new();
            for (name, file) in names.into_iter().zip(files) {
                groups.entry(name).or_default().push(file);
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
            identity: format!("episode:{}", path_string(&file.path)),
            title,
            number: parsed.episode,
            number_end: parsed.episode_end,
            file,
        });
    }
    for series in series.values_mut() {
        for season in series.seasons.values_mut() {
            let mut claims: HashMap<i32, usize> = HashMap::new();
            for number in season.episodes.iter().filter_map(|e| e.number) {
                *claims.entry(number).or_default() += 1;
            }
            for episode in &mut season.episodes {
                if let Some(number) = episode.number.filter(|n| claims.get(n) == Some(&1)) {
                    episode.identity =
                        format!("episode:{}:{}:{number}", series.identity, season.number);
                }
            }
        }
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

/// What a scan's walks found, for [`mark_missing`].
#[derive(Debug, Default)]
pub struct Found {
    /// The path of every video.
    pub seen: HashSet<String>,
    /// The library's folders that couldn't be walked ([`Walk::available`]), and what couldn't
    /// be read below the others ([`Walk::unread`]).
    pub unavailable: Vec<PathBuf>,
}

/// Writes a plan for library `library_id`. `seen` collects the paths of every file in the
/// plan ([`Found::seen`]).
///
/// A title follows its file: a movie or episode whose identity is new, but whose file is
/// stored already, is the item the file belongs to under a new identity
/// ([`items::ScanBatch::follow_file`]).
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
    let planned: HashSet<&str> = plan
        .movies
        .iter()
        .map(|m| m.identity.as_str())
        .chain(
            plan.series
                .iter()
                .flat_map(|s| s.seasons.values())
                .flat_map(|s| &s.episodes)
                .map(|e| e.identity.as_str()),
        )
        .collect();
    for movie in &plan.movies {
        let mut title = Title::begin(db).await?;
        let paths: Vec<String> = movie.files.iter().map(|f| path_string(&f.path)).collect();
        let id = title
            .upsert_playable(
                &paths,
                &planned,
                ScannedItem {
                    library_id,
                    parent_id: None,
                    kind: ItemKind::Movie,
                    identity: &movie.identity,
                    title: &movie.title,
                    year: movie.year,
                    index_number: None,
                    index_number_end: None,
                    path: Some(&movie.path),
                },
            )
            .await?;
        title.batch.set_name_ids(id, movie.ids.iter()).await?;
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
        title
            .batch
            .set_name_ids(series_id, series.ids.iter())
            .await?;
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
                let paths = [path_string(&episode.file.path)];
                let dir = episode.file.path.parent().map(path_string);
                let episode_id = title
                    .upsert_playable(
                        &paths,
                        &planned,
                        ScannedItem {
                            library_id,
                            parent_id: Some(season_id),
                            kind: ItemKind::Episode,
                            identity: &episode.identity,
                            title: &episode.title,
                            year: None,
                            index_number: episode.number,
                            index_number_end: episode.number_end,
                            path: dir.as_deref(),
                        },
                    )
                    .await?;
                title.store_file(episode_id, &episode.file).await?;
            }
        }
        title.commit(bus, seen, report).await?;
    }
    Ok(())
}

/// Whether a movie that went by the identity `former` was looked up under another title than
/// `identity` gives it: both name it by its files in the same folder, and the names say
/// different titles. A movie that was its whole folder stays the movie it is.
fn is_another_movie(former: &str, identity: &str) -> bool {
    let (Some(former), Some(identity)) = (
        former.strip_prefix("movie:").map(Path::new),
        identity.strip_prefix("movie:").map(Path::new),
    ) else {
        return false;
    };
    let title = |path: &Path| {
        let parsed = naming::parse_title(&file_name(path));
        (parsed.title, parsed.year)
    };
    former.parent() == identity.parent() && title(former) != title(identity)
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

    /// [`Self::upsert`] of a movie or an episode, whose files are at `paths`. `planned` are
    /// the identities of all the movies and episodes in the plan.
    async fn upsert_playable(
        &mut self,
        paths: &[String],
        planned: &HashSet<&str>,
        item: ScannedItem<'_>,
    ) -> Result<i64, DbError> {
        let followed = self.batch.follow_file(&item, paths, planned).await?;
        if let Some((id, former)) = followed
            && is_another_movie(&former, item.identity)
        {
            self.batch.forget_metadata(id).await?;
        }
        self.upsert(item).await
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

/// Marks the files that are gone from disk as missing at `now` (Unix ms) and deletes those
/// missing for more than [`MISSING_GRACE_DAYS`], then hides the titles without a file on disk
/// and deletes the ones without a file row.
///
/// Under a folder of the library that is unreachable (NFS share down, USB disk unplugged) or
/// couldn't be read, nothing changes. Every other file the scan didn't find is gone, one
/// under a folder that was taken out of the library too.
pub async fn mark_missing(
    db: &Db,
    bus: &EventBus,
    library_id: i64,
    found: &Found,
    now: i64,
    report: &mut ScanReport,
) -> Result<(), DbError> {
    let unknown = |path: &str| {
        found
            .unavailable
            .iter()
            .any(|folder| Path::new(path).starts_with(folder))
    };
    let vanished: Vec<i64> = media::library_file_paths(db, library_id)
        .await?
        .into_iter()
        .filter(|(_, path)| !found.seen.contains(path) && !unknown(path))
        .map(|(id, _)| id)
        .collect();
    if !vanished.is_empty() {
        tracing::info!(
            library_id,
            files = vanished.len(),
            "files missing from disk; each is deleted after {MISSING_GRACE_DAYS} days"
        );
    }
    let grace = MISSING_GRACE_DAYS * 86_400_000;
    for item_id in items::settle_missing(db, library_id, &vanished, now, grace).await? {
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

    /// `Part N` is a piece of a split movie only when the pieces are complete.
    #[test]
    fn part_numbers_are_pieces_or_part_of_the_title() {
        /// A folder's files, and the title, year and number of files of each movie in it.
        type Case<'a> = (&'a [&'a str], &'a [(&'a str, Option<i32>, usize)]);
        let titles = |files: &[&str]| -> Vec<(String, Option<i32>, usize)> {
            let files = files.iter().map(|f| file(f)).collect();
            plan_movies(Path::new("/m"), files)
                .into_iter()
                .map(|m| (m.title, m.year, m.files.len()))
                .collect()
        };
        let cases: &[Case] = &[
            (
                &[
                    "/m/The Godfather.mkv",
                    "/m/The Godfather Part 2.mkv",
                    "/m/The Godfather Part 3.mkv",
                ],
                &[
                    ("The Godfather", None, 1),
                    ("The Godfather Part 2", None, 1),
                    ("The Godfather Part 3", None, 1),
                ],
            ),
            (
                &[
                    "/m/Trilogy/The.Godfather.mkv",
                    "/m/Trilogy/The.Godfather.Part.2.mkv",
                ],
                &[
                    ("The Godfather", None, 1),
                    ("The Godfather Part 2", None, 1),
                ],
            ),
            (
                &["/m/Saw.mkv", "/m/Saw Part 1.mkv", "/m/Saw Part 2.mkv"],
                &[
                    ("Saw", None, 1),
                    ("Saw Part 1", None, 1),
                    ("Saw Part 2", None, 1),
                ],
            ),
            (&["/m/Dune Part 2.mkv"], &[("Dune Part 2", None, 1)]),
            (&["/m/Dune Part 1.mkv"], &[("Dune Part 1", None, 1)]),
            (
                &["/m/Harry Potter and the Deathly Hallows Part 2 (2011).mkv"],
                &[("Harry Potter and the Deathly Hallows Part 2", Some(2011), 1)],
            ),
            (&["/m/Rampart 2.mkv"], &[("Rampart 2", None, 1)]),
            (&["/m/ABCD 1.mkv"], &[("ABCD 1", None, 1)]),
            (
                &["/m/Movie (2000) - part1.mkv", "/m/Movie (2000) - part2.mkv"],
                &[("Movie", Some(2000), 2)],
            ),
            (
                &["/m/Movie (2000)/part1.mkv", "/m/Movie (2000)/part2.mkv"],
                &[("Movie", Some(2000), 2)],
            ),
            (
                &[
                    "/m/movie_[pt1].mkv",
                    "/m/movie_[pt2].mkv",
                    "/m/movie_[pt3].mkv",
                ],
                &[("movie", None, 3)],
            ),
            (
                &["/m/Movie (2000) - part1.mkv"],
                &[("Movie", Some(2000), 1)],
            ),
            // Discs are always pieces.
            (&["/m/Kill Bill cd1.mkv"], &[("Kill Bill", None, 1)]),
            (
                &["/m/Kill Bill (2003)/CD1.mkv", "/m/Kill Bill (2003)/CD2.mkv"],
                &[("Kill Bill", Some(2003), 2)],
            ),
        ];
        for (files, wanted) in cases {
            let wanted: Vec<_> = wanted
                .iter()
                .map(|(title, year, n)| ((*title).to_owned(), *year, *n))
                .collect();
            assert_eq!(titles(files), wanted, "{files:?}");
        }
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
        assert_eq!(
            series[1].seasons[&3].episodes[0].identity,
            format!(
                "episode:series:{}:3:4",
                Path::new("/tv").join("Flat Show").display()
            )
        );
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

    /// Titles end in the words that mark extras, too. Only `-<word>` marks one, not in the
    /// name of an episode, and only beside the video it belongs to.
    #[test]
    fn a_title_that_ends_like_an_extra_is_found() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let found = [
            "The.Big.Short.2015.mkv",
            "The.Big.Short.mkv",
            "The_Interview.mkv",
            "Interview.with.the.Vampire.1994.mkv",
            "Deleted/Short.mkv",
            "The-Interview/the-interview.mkv",
            "Alien (1979)/Alien (1979).mkv",
            "Show/Show.S01E05.The.Interview.mkv",
            "Show/Show - S01E06 -Extra.mkv",
            "Show/Show 1x07-Short.mkv",
        ];
        let skipped = [
            "Alien (1979)/Alien (1979)-interview.mkv",
            "Alien (1979)/Alien (1979)-scene.mkv",
            "Alien (1979)/Alien (1979)-deleted.mkv",
            "Alien (1979)/extra.mkv",
            "Alien (1979)/Alien (1979)-short.mkv",
            "Alien (1979)/Alien (1979)-trailer.mkv",
            "Coming (2030)/Coming (2030)-trailer.mkv",
            // The video they belong to isn't there.
            "Brazil (1985)/Brazil (1985)-interview.mkv",
            "Clue/Clue-deleted.mkv",
        ];
        for name in found.iter().chain(&skipped) {
            let path = root.join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, b"x").unwrap();
        }
        let walk = walk(root);
        let mut wanted: Vec<PathBuf> = found.iter().map(|name| root.join(name)).collect();
        wanted.sort();
        let files: Vec<PathBuf> = walk.files.into_iter().map(|f| f.path).collect();
        assert_eq!(files, wanted);
        assert!(walk.errors.is_empty());
    }

    #[test]
    fn a_folder_without_its_videos_is_not_available() {
        let within = Duration::from_secs(60);
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("movies");
        let both = |has_files: bool| {
            let whole = walk(&root).available(has_files);
            assert_eq!(
                folder_available(&root, has_files, within),
                whole,
                "the quick check follows the scan's rule"
            );
            whole
        };
        assert!(!both(false) && !both(true), "no such folder");
        std::fs::write(&root, b"x").unwrap();
        assert!(!both(false) && !both(true), "a file");
        std::fs::remove_file(&root).unwrap();

        std::fs::create_dir(&root).unwrap();
        assert!(both(false), "empty, and so is the library");
        assert!(!both(true), "empty, but the library has files in it");
        std::fs::write(root.join("notes.txt"), b"x").unwrap();
        std::fs::write(root.join("sample.mkv"), b"x").unwrap();
        assert!(!both(true), "nothing a scan would add");
        std::fs::create_dir(root.join("Alien (1979)")).unwrap();
        std::fs::write(root.join("Alien (1979)/Alien.mkv"), b"x").unwrap();
        assert!(both(true) && both(false));
    }

    /// The folder itself failing to be read is told apart from something in it failing.
    #[test]
    fn only_the_folders_own_errors_make_it_unreadable() {
        let first_error = |root: &Path| {
            walkdir::WalkDir::new(root)
                .follow_links(true)
                .into_iter()
                .find_map(Result::err)
        };
        let dir = tempfile::tempdir().unwrap();
        assert!(first_error(dir.path()).is_none());
        let gone = first_error(&dir.path().join("gone")).unwrap();
        assert!(is_of_root(&gone), "{gone}");
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink("nowhere", dir.path().join("dangling")).unwrap();
            let inside = first_error(dir.path()).unwrap();
            assert!(!is_of_root(&inside), "{inside}");
            let walk = walk(dir.path());
            assert!(!walk.unreadable);
            assert_eq!(walk.errors.len(), 1, "{:?}", walk.errors);
        }
    }

    /// Writes a small file at each of `names` below `root`, in that order.
    fn add_files(root: &Path, names: &[&str]) {
        for name in names {
            let path = root.join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, b"x").unwrap();
        }
    }

    /// The videos a walk found, by their names below `root`.
    fn found(walk: &Walk, root: &Path) -> Vec<String> {
        walk.files
            .iter()
            .map(|f| path_string(f.path.strip_prefix(root).unwrap()))
            .collect()
    }

    /// The scan compares the size and the time with the stored ones to tell a changed file.
    #[test]
    fn a_video_has_the_size_and_time_the_file_system_gives() {
        let dir = tempfile::tempdir().unwrap();
        let video = std::fs::File::create(dir.path().join("Heat (1995).mkv")).unwrap();
        video.set_len(5_000_000).unwrap();
        video
            .set_modified(UNIX_EPOCH + Duration::from_millis(1_234_567_890_123))
            .unwrap();
        drop(video);
        let walk = walk(dir.path());
        assert_eq!(walk.files.len(), 1, "{:?}", walk.errors);
        assert_eq!(walk.files[0].size, 5_000_000);
        assert_eq!(walk.files[0].mtime_ms, 1_234_567_890_123);
    }

    #[test]
    fn a_video_given_as_the_folder_is_not_one() {
        let dir = tempfile::tempdir().unwrap();
        add_files(dir.path(), &["Heat (1995).mkv"]);
        let video = dir.path().join("Heat (1995).mkv");
        let walk = walk(&video);
        assert!(walk.unreadable);
        assert!(walk.files.is_empty(), "{:?}", walk.files);
        assert!(!folder_available(&video, true, Duration::from_secs(60)));
    }

    /// Btrfs and tmpfs list entries by when they were made, other file systems in an order of
    /// their own. A file's subtitles are stored as a set.
    #[test]
    fn the_order_a_folder_is_listed_in_changes_nothing() {
        let mut names = [
            "Alien (1979)/Alien (1979).de.srt",
            "Alien (1979)/Alien (1979).en.srt",
            "Alien (1979)/Alien (1979).fr.forced.srt",
            "Alien (1979)/Alien (1979).mkv",
            "Alien (1979)/Alien (1979)-trailer.mkv",
            "Alien (1979)/Extras/Making Of.mkv",
            "Kill Bill (2003)/Kill Bill cd1.mkv",
            "Kill Bill (2003)/Kill Bill cd2.mkv",
            "Show/Season 1/Show - S01E01.mkv",
            "Show/Season 1/Show - S01E02.mkv",
            "Show/Season 2/Show - S02E01.mkv",
            "Heat (1995).mkv",
        ];
        let walked = |names: &[&str]| {
            let dir = tempfile::tempdir().unwrap();
            add_files(dir.path(), names);
            let walk = walk(dir.path());
            assert!(walk.errors.is_empty(), "{:?}", walk.errors);
            let subtitles: Vec<Vec<String>> = walk
                .files
                .iter()
                .map(|f| {
                    let mut subs: Vec<_> = f
                        .subtitles
                        .iter()
                        .map(|s| file_name(Path::new(&s.path)))
                        .collect();
                    subs.sort();
                    subs
                })
                .collect();
            (found(&walk, dir.path()), subtitles)
        };
        let (videos, subtitles) = walked(&names);
        assert_eq!(videos.len(), 7, "{videos:?}");
        assert_eq!(subtitles[0].len(), 3, "{subtitles:?}");
        names.reverse();
        assert_eq!(walked(&names), (videos, subtitles));
    }

    /// A link into a folder it lies below is one error, and nothing is found through it.
    #[cfg(unix)]
    #[test]
    fn a_link_to_a_folder_above_it_is_reported_and_not_followed() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("movies");
        add_files(&root, &["Alien (1979)/Alien.mkv", "Heat (1995)/Heat.mkv"]);
        let mut links = [
            ("Alien (1979)/the library", ".."),
            ("Heat (1995)/its own folder", "."),
            ("above the library", ".."),
        ]
        .map(|(name, target)| {
            let link = root.join(name);
            std::os::unix::fs::symlink(target, &link).unwrap();
            link
        });
        links.sort();

        let mut walk = walk(&root);
        assert_eq!(
            found(&walk, &root),
            ["Alien (1979)/Alien.mkv", "Heat (1995)/Heat.mkv"]
        );
        assert!(!walk.unreadable);
        assert_eq!(walk.errors.len(), 3, "{:?}", walk.errors);
        for link in &links {
            let naming_it = walk
                .errors
                .iter()
                .filter(|e| e.contains(&path_string(link)));
            assert_eq!(naming_it.count(), 1, "{link:?}: {:?}", walk.errors);
        }
        walk.unread.sort();
        assert_eq!(walk.unread, links);
        assert!(folder_available(&root, true, Duration::from_secs(60)));
    }

    #[cfg(unix)]
    #[test]
    fn two_folders_that_link_to_each_other_are_walked_once_each_way() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        add_files(root, &["A/Alien (1979).mkv", "B/Brazil (1985).mkv"]);
        std::os::unix::fs::symlink("../B", root.join("A/b")).unwrap();
        std::os::unix::fs::symlink("../A", root.join("B/a")).unwrap();
        let mut walk = walk(root);
        assert_eq!(
            found(&walk, root),
            [
                "A/Alien (1979).mkv",
                "A/b/Brazil (1985).mkv",
                "B/Brazil (1985).mkv",
                "B/a/Alien (1979).mkv"
            ]
        );
        assert_eq!(walk.errors.len(), 2, "{:?}", walk.errors);
        walk.unread.sort();
        assert_eq!(walk.unread, [root.join("A/b/a"), root.join("B/a/b")]);
    }

    /// Videos keep the path they have below the library's folder, whatever it leads through.
    #[cfg(unix)]
    #[test]
    fn links_are_followed_and_a_dangling_one_costs_only_itself() {
        use std::os::unix::fs::symlink;

        let dir = tempfile::tempdir().unwrap();
        let disk = dir.path().join("disk");
        add_files(
            &disk,
            &[
                "library/Alien (1979)/Alien.mkv",
                "elsewhere/Brazil (1985)/Brazil.mkv",
                "elsewhere/Brazil (1985)/Brazil.en.srt",
            ],
        );
        std::fs::write(disk.join("heat"), b"four").unwrap();
        // The library's folder is a link itself, as one to a mounted disk is.
        let root = dir.path().join("movies");
        symlink("disk/library", &root).unwrap();
        symlink(disk.join("elsewhere"), root.join("Linked")).unwrap();
        symlink("../heat", root.join("Heat (1995).mkv")).unwrap();
        symlink("nowhere", root.join("Gone")).unwrap();
        symlink("nowhere.mkv", root.join("Gone (2000).mkv")).unwrap();

        let mut walk = walk(&root);
        assert_eq!(
            found(&walk, &root),
            [
                "Alien (1979)/Alien.mkv",
                "Heat (1995).mkv",
                "Linked/Brazil (1985)/Brazil.mkv"
            ]
        );
        assert_eq!(walk.files[1].size, 4, "of the file, not of the link");
        assert_eq!(walk.files[2].subtitles.len(), 1);
        assert!(!walk.unreadable);
        assert_eq!(walk.errors.len(), 2, "{:?}", walk.errors);
        assert!(
            walk.errors.iter().all(|e| e.contains("(os error 2)")),
            "each says why: {:?}",
            walk.errors
        );
        walk.unread.sort();
        assert_eq!(
            walk.unread,
            [root.join("Gone"), root.join("Gone (2000).mkv")]
        );
    }

    /// What `check` returns while none of `folders` can be read. `None` for root, whom a
    /// folder's mode doesn't keep out.
    #[cfg(unix)]
    fn while_locked<T>(folders: &[PathBuf], check: impl FnOnce() -> T) -> Option<T> {
        use std::os::unix::fs::PermissionsExt;

        let set_mode = |mode| {
            for folder in folders {
                std::fs::set_permissions(folder, std::fs::Permissions::from_mode(mode)).unwrap();
            }
        };
        set_mode(0o000);
        let result = std::fs::read_dir(&folders[0]).is_err().then(check);
        // The temporary folder can be deleted again.
        set_mode(0o755);
        if result.is_none() {
            eprintln!("skipped: root reads folders of any mode");
        }
        result
    }

    #[cfg(unix)]
    #[test]
    fn a_folder_inside_that_cannot_be_read_costs_only_itself() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        // Several, and made first, so the walk meets one before the video.
        let mut locked = ["Locked 1", "Locked 2", "Locked 3", "Locked 4"].map(|n| root.join(n));
        for folder in &locked {
            std::fs::create_dir(folder).unwrap();
        }
        // One the scan has no interest in isn't reported.
        let ignored = root.join("lost+found");
        std::fs::create_dir(&ignored).unwrap();
        add_files(root, &["Alien (1979)/Alien.mkv"]);

        let folders: Vec<_> = locked.iter().cloned().chain([ignored]).collect();
        let Some((mut walk, available)) = while_locked(&folders, || {
            let available = folder_available(root, true, Duration::from_secs(60));
            (walk(root), available)
        }) else {
            return;
        };
        assert!(!walk.unreadable);
        assert!(available, "the quick check follows the scan's rule");
        assert_eq!(found(&walk, root), ["Alien (1979)/Alien.mkv"]);
        walk.unread.sort();
        locked.sort();
        assert_eq!(walk.unread, locked);
        walk.errors.sort();
        assert_eq!(walk.errors.len(), 4, "{:?}", walk.errors);
        for (error, folder) in walk.errors.iter().zip(&locked) {
            assert!(error.contains(&path_string(folder)), "{error}");
            assert!(error.contains("(os error 13)"), "says why: {error}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_library_folder_that_cannot_be_read_is_not_available() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("movies");
        add_files(&root, &["Alien (1979).mkv"]);
        let Some((walk, available)) = while_locked(std::slice::from_ref(&root), || {
            let within = Duration::from_secs(60);
            let available = [false, true].map(|has| folder_available(&root, has, within));
            (walk(&root), available)
        }) else {
            return;
        };
        assert!(walk.unreadable);
        assert!(!walk.available(false) && !walk.available(true));
        assert_eq!(available, [false, false]);
        assert_eq!(walk.unread, [root]);
        assert_eq!(walk.errors.len(), 1, "{:?}", walk.errors);
        assert!(
            walk.errors[0].contains("(os error 13)"),
            "{:?}",
            walk.errors
        );
    }

    /// A folder that opens but can't be listed, like one on a share whose server went away:
    /// the `net` folder of a process that has ended and still waits to be collected.
    #[cfg(target_os = "linux")]
    struct Unlistable {
        process: std::process::Child,
        path: PathBuf,
    }

    #[cfg(target_os = "linux")]
    impl Unlistable {
        fn new() -> Self {
            let process = std::process::Command::new("true").spawn().unwrap();
            let path = PathBuf::from(format!("/proc/{}/net", process.id()));
            let this = Self { process, path };
            let deadline = Instant::now() + Duration::from_secs(30);
            while std::fs::read_dir(&this.path).unwrap().all(|e| e.is_ok()) {
                assert!(
                    Instant::now() < deadline,
                    "{} can still be listed",
                    this.path.display()
                );
                std::thread::sleep(Duration::from_millis(5));
            }
            this
        }
    }

    #[cfg(target_os = "linux")]
    impl Drop for Unlistable {
        fn drop(&mut self) {
            let _ = self.process.wait();
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_library_folder_that_cannot_be_listed_is_not_available() {
        let folder = Unlistable::new();
        let walk = walk(&folder.path);
        assert!(walk.unreadable);
        assert!(!walk.available(true) && !walk.available(false));
        assert!(!folder_available(
            &folder.path,
            true,
            Duration::from_secs(60)
        ));
        assert_eq!(walk.errors.len(), 1, "{:?}", walk.errors);
        assert!(
            walk.errors[0].contains("(os error 22)"),
            "{:?}",
            walk.errors
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_folder_inside_that_cannot_be_listed_costs_only_itself() {
        let folder = Unlistable::new();
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        // Several, and made first, so the walk meets one before the video.
        let links = ["Away 1", "Away 2", "Away 3", "Away 4"].map(|name| root.join(name));
        for link in &links {
            std::os::unix::fs::symlink(&folder.path, link).unwrap();
        }
        add_files(root, &["Alien (1979)/Alien.mkv"]);

        let walk = walk(root);
        assert!(!walk.unreadable);
        assert!(folder_available(root, true, Duration::from_secs(60)));
        assert_eq!(found(&walk, root), ["Alien (1979)/Alien.mkv"]);
        assert_eq!(walk.errors.len(), 4, "{:?}", walk.errors);
        for link in &links {
            assert!(
                walk.unread.iter().any(|unread| link.starts_with(unread)),
                "nothing is known about {link:?}: {:?}",
                walk.unread
            );
        }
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

    /// Missing files are kept for the grace period, then go, and their titles after them.
    #[tokio::test]
    async fn a_file_missing_for_over_30_days_is_deleted_with_its_title() {
        const DAY: i64 = 86_400_000;
        let db = Db::in_memory().await.unwrap();
        let root = Path::new("/tv");
        let library = truckbed_db::libraries::create(
            &db,
            "Shows",
            LibraryKind::Shows,
            &[root.to_string_lossy().into_owned()],
        )
        .await
        .unwrap();
        let bus = EventBus::default();
        let (one, two) = ("/tv/Show/Show - S01E01.mkv", "/tv/Show/Show - S01E02.mkv");
        let mut report = ScanReport::default();
        // A scan at `now` that finds `files`, or whose folder is unavailable (`None`).
        let scan = async |files: Option<&[&str]>, now: i64, report: &mut ScanReport| {
            let mut found = Found::default();
            match files {
                Some(files) => {
                    let files = files.iter().map(|f| file(f)).collect();
                    let plan = plan(LibraryKind::Shows, root, files);
                    apply(&db, &bus, library, &plan, &mut found.seen, report)
                        .await
                        .unwrap();
                }
                None => found.unavailable.push(root.into()),
            }
            mark_missing(&db, &bus, library, &found, now, report)
                .await
                .unwrap();
        };
        scan(Some(&[one, two]), 0, &mut report).await;
        assert_eq!(stored_titles(&db).await.len(), 4);
        let mut rx = bus.subscribe();

        scan(Some(&[two]), DAY, &mut report).await;
        scan(Some(&[two]), 31 * DAY, &mut report).await;
        assert_eq!(
            stored_titles(&db).await.len(),
            4,
            "30 days to the millisecond: kept"
        );
        scan(None, 100 * DAY, &mut report).await;
        assert_eq!(
            stored_titles(&db).await.len(),
            4,
            "a scan that couldn't look deletes nothing"
        );
        assert_eq!(report.removed, 0);

        scan(Some(&[two]), 31 * DAY + 1, &mut report).await;
        assert_eq!(
            stored_titles(&db).await,
            ["Show", "Season 1", "Episode 2"],
            "only the episode that was gone"
        );
        let files = media::library_file_paths(&db, library).await.unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(report.removed, 1);

        // The last episode takes its season and series along.
        scan(Some(&[]), 40 * DAY, &mut report).await;
        scan(Some(&[]), 71 * DAY, &mut report).await;
        assert_eq!(stored_titles(&db).await, Vec::<String>::new());
        assert_eq!(report.removed, 4);
        let removed = std::iter::from_fn(|| rx.try_recv().ok())
            .filter(|e| matches!(**e, Event::ItemRemoved { .. }))
            .count();
        assert_eq!(removed, 4);
    }
}
