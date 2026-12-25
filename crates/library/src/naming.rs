//! Interpreting file and folder names.
//!
//! Supported layouts (the common Kodi/Plex/*arr conventions):
//!
//! ```text
//! Movies/Alien (1979)/Alien (1979).mkv          movie folder (title + year from folder)
//! Movies/Alien.1979.1080p.BluRay.x264.mkv       loose file (title + year from file name)
//! Movies/Kill Bill (2003)/Kill Bill cd1.mkv     multi-part movie
//! Shows/The Expanse (2015)/Season 01/The Expanse - S01E02 - The Big Empty.mkv
//! Shows/The Expanse/Specials/The Expanse S00E01.mkv
//! Shows/The Expanse/S01E01-E02.mkv              multi-episode file, no season folder
//! ```
//!
//! Provider ids in names (`{tmdb-1234}`, `[tmdbid-1234]`, `{imdb-tt0078748}`) are extracted
//! so metadata matching can skip searching.

use std::collections::{BTreeSet, HashMap};
use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;

pub const VIDEO_EXTENSIONS: &[&str] = &[
    "mkv", "mp4", "m4v", "avi", "mov", "wmv", "ts", "m2ts", "mts", "mpg", "mpeg", "webm", "flv",
    "ogv", "3gp", "divx", "xvid",
];

pub const SUBTITLE_EXTENSIONS: &[&str] = &["srt", "ass", "ssa", "vtt"];

/// Folders whose contents are never treated as main features or episodes.
const IGNORED_DIRS: &[&str] = &[
    "extras",
    "featurettes",
    "behind the scenes",
    "deleted scenes",
    "interviews",
    "scenes",
    "shorts",
    "trailers",
    "other",
    "sample",
    "samples",
    "@eadir",
    "#recycle",
    "#snapshot",
    "lost+found",
    "$recycle.bin",
    "system volume information",
];

pub fn has_extension(path: &Path, list: &[&str]) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| list.iter().any(|x| x.eq_ignore_ascii_case(e)))
}

/// Endings of samples, trailers and bonus videos: `movie-sample.mkv`, `sample.mkv`,
/// `movie.trailer.mkv`.
const IGNORED_ENDINGS: &[&str] = &["sample", "trailer", "featurette", "behindthescenes"];

/// The endings of other extras (`movie-interview.mkv`), which are words that titles end in,
/// too: see [`main_videos`].
const EXTRA_ENDINGS: &[&str] = &["deleted", "interview", "scene", "short", "extra"];

/// `true` for hidden entries, NAS metadata folders, extras folders, samples, trailers, and
/// extras whose name says which video they belong to.
pub fn is_ignored(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
        return true;
    };
    let lower = name.to_lowercase();
    if lower.starts_with('.') {
        return true;
    }
    if IGNORED_DIRS.contains(&lower.as_str()) {
        return true;
    }
    let stem = lower_stem(path);
    IGNORED_ENDINGS.iter().any(|ending| {
        stem.strip_suffix(ending)
            .is_some_and(|rest| rest.is_empty() || rest.ends_with(['-', '.', '_']))
    }) || extra_of(path).is_some_and(|video| {
        // `Alien (1979)-interview`, or `Alien-interview` in the folder `Alien`.
        let video = parse_title(&video);
        let folder = path.parent().map(lower_name).unwrap_or_default();
        video.year.is_some()
            || (!video.title.is_empty() && video.title == parse_title(&folder).title)
    })
}

/// Leaves out the extras among a folder's `videos`. An extra is named like the video it
/// belongs to with `-<ending>` behind it, or by the ending alone. `The.Big.Short.mkv` is none,
/// nor is an episode by its number, nor a video without another one beside it.
pub fn main_videos<T>(videos: &mut Vec<T>, path: impl Fn(&T) -> &Path) {
    if videos.iter().all(|v| extra_of(path(v)).is_some()) {
        return;
    }
    videos.retain(|v| {
        let extra = extra_of(path(v)).is_some();
        if extra {
            tracing::debug!(path = %path(v).display(), "skipped as an extra of the video beside it");
        }
        !extra
    });
}

/// What a file named like an extra belongs to: its name without the ending, in lower case.
fn extra_of(path: &Path) -> Option<String> {
    let stem = lower_stem(path);
    let video = EXTRA_ENDINGS.iter().find_map(|ending| {
        let rest = stem.strip_suffix(ending)?;
        if rest.is_empty() {
            Some(rest)
        } else {
            rest.strip_suffix('-')
        }
    })?;
    if season_and_episode(&stem).is_some() || EPISODE_WORD.is_match(&stem) {
        return None;
    }
    Some(video.to_owned())
}

fn lower_stem(path: &Path) -> String {
    path.file_stem()
        .and_then(|s| s.to_str())
        .map(str::to_lowercase)
        .unwrap_or_default()
}

fn lower_name(path: &Path) -> String {
    path.file_name()
        .and_then(|s| s.to_str())
        .map(str::to_lowercase)
        .unwrap_or_default()
}

/// Provider ids embedded in a name.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NameIds {
    pub tmdb: Option<String>,
    pub imdb: Option<String>,
    pub tvdb: Option<String>,
}

impl NameIds {
    /// Each id there is, as `(provider, id)`.
    pub fn iter(&self) -> impl Iterator<Item = (&'static str, &str)> {
        [
            ("tmdb", &self.tmdb),
            ("imdb", &self.imdb),
            ("tvdb", &self.tvdb),
        ]
        .into_iter()
        .filter_map(|(provider, id)| Some((provider, id.as_deref()?)))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedTitle {
    pub title: String,
    pub year: Option<i32>,
    pub ids: NameIds,
}

static ID_TAG: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)[\[{(]\s*(tmdb|tmdbid|imdb|imdbid|tvdb|tvdbid)\s*[-=: ]\s*([a-z0-9]+)\s*[\]})]",
    )
    .unwrap()
});
static BRACKETS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\[[^\]]*\]|\{[^}]*\}").unwrap());
static YEAR: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?:^|[\s.(\[_-])((?:19|20)\d{2})(?:$|[\s.)\]_-])").unwrap());
static QUALITY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)(?:^|[\s.\[(_-])(2160p|1080p|1080i|720p|576p|480p|4k|uhd|bluray|blu-ray|bdrip|brrip|web-?dl|webrip|hdtv|dvdrip|remux|x264|x265|h\.?264|h\.?265|hevc|xvid|divx|hdr10|atmos|truehd|dts-hd|eac3|ddp5\.1|10bit|proper|repack|unrated)(?:$|[\s.\])_-])",
    )
    .unwrap()
});
static MULTI_SPACE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s{2,}").unwrap());
static PART: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(?:^|[\s._-]+[\[(]?|[\[(])(cd|dvd|disc|disk|part|pt)[\s._-]*(\d{1,2})[\])]?$")
        .unwrap()
});

fn extract_ids(name: &str) -> NameIds {
    let mut ids = NameIds::default();
    for cap in ID_TAG.captures_iter(name) {
        let value = cap[2].to_string();
        match cap[1].to_lowercase().as_str() {
            "tmdb" | "tmdbid" => ids.tmdb = Some(value),
            "imdb" | "imdbid" => ids.imdb = Some(value),
            _ => ids.tvdb = Some(value),
        }
    }
    ids
}

/// The provider ids in a text someone typed: the ones a folder of that name would have, or an
/// id alone without its brackets (`tmdbid-603`).
pub fn typed_ids(text: &str) -> NameIds {
    let ids = extract_ids(text);
    if ids != NameIds::default() {
        return ids;
    }
    extract_ids(&format!("[{}]", text.trim()))
}

/// Turns `Alien.1979.1080p.BluRay` or `Alien (1979) [tmdbid-348]` into ("Alien", 1979).
pub fn parse_title(name: &str) -> ParsedTitle {
    let ids = extract_ids(name);
    let mut s = ID_TAG.replace_all(name, " ").into_owned();
    s = BRACKETS.replace_all(&s, " ").into_owned();
    // Dots/underscores are separators only in scene-style names without spaces, so
    // "Mr. Robot" keeps its dot.
    if !s.contains(' ') || s.matches('.').count() > 2 {
        s = s.replace(['.', '_'], " ");
    }

    // The last plausible year wins: "2001 A Space Odyssey (1968)" → 1968.
    let mut year = None;
    let mut cut = s.len();
    if let Some(m) = matches(&YEAR, &s)
        .map(|(year, _)| year)
        .filter(|m| m.start() > 0)
        .last()
    {
        year = m.as_str().parse().ok();
        cut = m.start();
    }
    // Without a year, release tags mark where the title ends. With one, the title is
    // everything before the year ("Charlotte's Web (1973)" must keep "Web").
    if year.is_none()
        && let Some(m) = QUALITY.find(&s)
    {
        cut = m.start();
    }
    let title = clean(&s[..cut]);
    // "(1999)" alone: the year was the whole name. Names made only of release tags stay
    // empty; callers fall back to something else.
    let title = if title.is_empty() && year.is_some() {
        clean(&s)
    } else {
        title
    };
    ParsedTitle { title, year, ids }
}

/// What a pattern's first group finds in a name, in order, with its second group if it has
/// one. Neighbors share the separator between them, so each search starts right behind the
/// match before it.
fn matches<'a>(
    pattern: &'a Regex,
    s: &'a str,
) -> impl Iterator<Item = (regex::Match<'a>, Option<regex::Match<'a>>)> {
    let mut at = 0;
    std::iter::from_fn(move || {
        let found = pattern.captures_at(s, at)?;
        let first = found.get(1)?;
        at = first.end();
        Some((first, found.get(2)))
    })
}

fn clean(s: &str) -> String {
    let trimmed = s.trim_matches(|c: char| c.is_whitespace() || "-_.([".contains(c));
    MULTI_SPACE.replace_all(trimmed, " ").trim().to_owned()
}

/// The piece of a split movie that a file stem ends with.
struct Piece<'a> {
    /// What comes before it.
    base: &'a str,
    number: u32,
    /// `part 2`, which titles end in, too; `cd2` and `disc 2` only ever name a piece.
    is_part: bool,
}

fn piece(stem: &str) -> Option<Piece<'_>> {
    let cap = PART.captures(stem)?;
    Some(Piece {
        base: &stem[..cap.get(0)?.start()],
        number: cap[2].parse().ok()?,
        is_part: cap[1].to_lowercase().starts_with('p'),
    })
}

/// The name of the movie each of a folder's videos (`stems`) belongs to: the stem, without
/// the piece it ends with. `Part 2` names a piece only when the folder has every part from
/// the first on, under the same name, and no video by that name alone. Otherwise it is the
/// title's: `The Godfather Part 2` beside `The Godfather`.
pub fn movie_names(stems: &[String]) -> Vec<String> {
    let mut parts: HashMap<&str, BTreeSet<u32>> = HashMap::new();
    for piece in stems.iter().filter_map(|s| piece(s)).filter(|p| p.is_part) {
        parts.entry(piece.base).or_default().insert(piece.number);
    }
    parts.retain(|base, numbers| {
        numbers.len() > 1
            && numbers.iter().copied().eq(1..=numbers.len() as u32)
            && !stems.iter().any(|s| s == base)
    });
    stems
        .iter()
        .map(|stem| match piece(stem) {
            Some(piece) if !piece.is_part || parts.contains_key(piece.base) => {
                piece.base.to_owned()
            }
            _ => stem.clone(),
        })
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedEpisode {
    /// Series name, when it could be read from the file name (`Show - S01E02`).
    pub series: Option<String>,
    pub season: Option<i32>,
    pub episode: Option<i32>,
    pub episode_end: Option<i32>,
    /// Episode title after the numbering, if any.
    pub title: Option<String>,
}

/// `S01E02`, `s1 e2`, `_s01e02`. What precedes the `s` is no letter or digit.
static SXXEXX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)(?:^|[^\p{L}\p{N}])s(\d{1,4})[\s._-]*e(\d{1,4})").unwrap());
/// A further episode right behind an [`SXXEXX`]: `E03`, `-E03` (marked by its `e`) or `-03`.
static MORE_SXXEXX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^(?:([\s._-]*e)|-)(\d{1,4})").unwrap());
/// `3x07`, with the digits of a second episode when they follow directly (`3x0708`).
static NXNN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(?:^|[^\p{L}\p{N}])(\d{1,2})x(?:(\d{2,3})|(\d{2})(\d{2})|(\d{3})(\d{3}))(?:v\d)?(?:$|[^\p{L}\p{N}])")
        .unwrap()
});
/// A further episode right behind an [`NXNN`]: `-3x08` or `-08`.
static MORE_NXNN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^-(\d{1,2}x)?(\d{2,3})").unwrap());
static EPISODE_WORD: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(?:^|[^\p{L}\p{N}])(?:episode|ep|e)[\s._-]*(\d{1,4})(v\d)?(?:$|[^\p{L}\p{N}])")
        .unwrap()
});
static BARE_NUMBER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)(?:^|[\s._-])(\d{1,4})(v\d)?(?:$|[\s._\-\[(])").unwrap());
/// `v2` behind an episode's number: a corrected version of the file.
static VERSION: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^v\d(?:$|[^\p{L}\p{N}])").unwrap());
/// `2023.05.01`: the air date in the name of a daily show's episode.
static DATE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?:^|\P{N})((?:19|20)\d{2})[\s._-](0[1-9]|1[0-2])[\s._-](0[1-9]|[12]\d|3[01])(?:$|\P{N})",
    )
    .unwrap()
});
/// Sound channels: `5.1`, `2.0`.
static CHANNELS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?:^|\P{N})([257]\.[01])(?:$|\P{N})").unwrap());

/// How many episodes one file holds at most when its last one isn't marked with an `e` or
/// `x`: `S01E01-480` is no range.
const MAX_BARE_RANGE: i32 = 50;

/// Where a name's numbering is, and what it says.
struct Numbering {
    start: usize,
    end: usize,
    season: Option<i32>,
    episode: Option<i32>,
    last: Option<i32>,
}

/// A season and an episode together: `S01E02`, `3x07`, and the episodes that follow them in
/// the same file.
fn season_and_episode(stem: &str) -> Option<Numbering> {
    let (cap, more) = match SXXEXX.captures(stem) {
        Some(cap) => (cap, &MORE_SXXEXX),
        None => (NXNN.captures(stem)?, &MORE_NXNN),
    };
    let season = cap.get(1)?;
    let mut numbers = cap.iter().skip(2).flatten();
    let first = numbers.next()?;
    let episode: i32 = first.as_str().parse().ok()?;
    let mut last = episode;
    let mut end = first.end();
    if let Some(second) = numbers.next() {
        last = second.as_str().parse().ok()?;
        end = second.end();
    }
    while let Some(next) = more.captures(&stem[end..]) {
        let Some(n) = next[2].parse::<i32>().ok() else {
            break;
        };
        let rest = &stem[end + next[0].len()..];
        let marked = next.get(1).is_some();
        // `-1080p`, `-10bit` and `-5.1` are the release's tags.
        let possible = marked
            || (next[2].len() >= first.len()
                && n - last <= MAX_BARE_RANGE
                && (!rest.starts_with(char::is_alphanumeric) || VERSION.is_match(rest)));
        if !possible || n < last {
            break;
        }
        last = n;
        end += next[0].len();
    }
    if VERSION.is_match(&stem[end..]) {
        end += 2;
    }
    Some(Numbering {
        // The `s` belongs to the numbering; the digits of `3x07` begin it.
        start: if stem[..season.start()].ends_with(['s', 'S']) {
            season.start() - 1
        } else {
            season.start()
        },
        end,
        season: season.as_str().parse().ok(),
        episode: Some(episode),
        last: Some(last).filter(|last| *last > episode),
    })
}

/// An episode's number without its season: `Episode 12`, `E12`, or a number on its own.
fn episode_only(stem: &str) -> Option<Numbering> {
    let (number, end) = match EPISODE_WORD.captures(stem) {
        Some(cap) => {
            let number = cap.get(1)?;
            (number, cap.get(2).unwrap_or(number).end())
        }
        None => bare_number(stem)?,
    };
    Some(Numbering {
        start: number.start(),
        end,
        season: None,
        episode: number.as_str().parse().ok(),
        last: None,
    })
}

/// The number that is most likely the episode's among those standing on their own, and where
/// it ends. The names of shows and episodes have numbers too (`Mob Psycho 100 - 05`,
/// `01 - Room 101`), so in this order: one between dashes, one that starts with a zero, one
/// the name begins with, the last one.
fn bare_number(stem: &str) -> Option<(regex::Match<'_>, usize)> {
    struct Candidate<'a> {
        number: regex::Match<'a>,
        end: usize,
        padded: bool,
        /// Between dashes, brackets and the ends of the name.
        apart: bool,
        /// A number that pictures are measured in.
        picture: bool,
    }
    let blank = |c: char| c.is_whitespace() || c == '_';
    let channels: Vec<_> = matches(&CHANNELS, stem).map(|(m, _)| m.range()).collect();
    let mut found: Vec<Candidate> = matches(&BARE_NUMBER, stem)
        .filter(|(m, _)| !matches!(m.as_str().parse::<i32>(), Ok(1900..=2100)))
        .filter(|(m, _)| !channels.iter().any(|c| c.contains(&m.start())))
        .map(|(number, version)| {
            let end = version.unwrap_or(number).end();
            let before = &stem[..number.start()];
            let dash = before.trim_end_matches(blank);
            let after = stem[end..].trim_start_matches(blank);
            let spaced = after.len() < stem.len() - end;
            Candidate {
                number,
                end,
                padded: number.len() > 1 && number.as_str().starts_with('0'),
                apart: (dash.is_empty() || (dash.ends_with('-') && dash.len() < before.len()))
                    && (after.is_empty()
                        || after.starts_with(['[', '('])
                        || (spaced && after.starts_with('-'))),
                picture: matches!(number.as_str(), "480" | "576" | "720" | "1080" | "2160"),
            }
        })
        .collect();
    // Release tags follow the number: what comes after the first one is no episode.
    if let Some(tag) = QUALITY.find(stem)
        && found.iter().any(|c| c.number.start() < tag.start())
    {
        found.retain(|c| c.number.start() < tag.start());
    }
    if found.iter().any(|c| !c.picture) {
        found.retain(|c| !c.picture);
    } else {
        found.retain(|c| c.apart || c.number.len() < 4);
    }
    let best = found
        .iter()
        .find(|c| c.apart && c.padded)
        .or_else(|| found.iter().rfind(|c| c.apart))
        .or_else(|| found.iter().find(|c| c.padded))
        .or_else(|| found.iter().find(|c| c.number.start() == 0))
        .or_else(|| found.last())?;
    Some((best.number, best.end))
}

/// Reads season/episode numbering from an episode's file stem.
pub fn parse_episode(stem: &str) -> ParsedEpisode {
    let title_of = |name: &str| Some(parse_title(name).title).filter(|t| !t.is_empty());
    if let Some(n) = season_and_episode(stem) {
        return ParsedEpisode {
            series: title_of(&stem[..n.start]),
            season: n.season,
            episode: n.episode,
            episode_end: n.last,
            title: title_of(&stem[n.end..]),
        };
    }
    // "Episode 12", "E12" or a bare number ("Show - 012 - Title"): season from the folder.
    // The numbers of a date are none of these.
    let date = DATE.captures(stem);
    if date.is_none() || EPISODE_WORD.is_match(stem) {
        if let Some(n) = episode_only(stem) {
            return ParsedEpisode {
                series: None,
                season: None,
                episode: n.episode,
                episode_end: None,
                title: title_of(&stem[n.end..]),
            };
        }
    } else if let Some(cap) = date
        && let (Some(year), Some(day)) = (cap.get(1), cap.get(3))
    {
        // The date is the title, or starts it: episodes without a number sort by title.
        let date = format!("{}-{}-{}", &cap[1], &cap[2], &cap[3]);
        return ParsedEpisode {
            series: title_of(&stem[..year.start()]),
            season: None,
            episode: None,
            episode_end: None,
            title: Some(match title_of(&stem[day.end()..]) {
                Some(title) => format!("{date} {title}"),
                None => date,
            }),
        };
    }
    ParsedEpisode {
        series: None,
        season: None,
        episode: None,
        episode_end: None,
        title: title_of(stem),
    }
}

static SEASON_DIR: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^(?:season|series|staffel|saison|temporada|s)[\s._-]*(\d{1,4})\b").unwrap()
});

/// Season number of a season folder name: `Season 01` → 1, `Specials` → 0.
pub fn parse_season_dir(name: &str) -> Option<i32> {
    let lower = name.trim().to_lowercase();
    if lower == "specials" || lower == "extras specials" || lower == "season 0" {
        return Some(0);
    }
    SEASON_DIR
        .captures(name.trim())
        .and_then(|c| c[1].parse().ok())
}

/// Sidecar subtitle details from its name relative to the video stem:
/// `Movie.en.forced.srt` → (Some("eng"), forced, !sdh).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubtitleTags {
    pub language: Option<String>,
    pub forced: bool,
    pub hearing_impaired: bool,
}

pub fn parse_subtitle_tags(video_stem: &str, sub_stem: &str) -> Option<SubtitleTags> {
    let rest = sub_stem.strip_prefix(video_stem)?;
    if !(rest.is_empty() || rest.starts_with(['.', '_', '-', ' '])) {
        return None;
    }
    let mut tags = SubtitleTags {
        language: None,
        forced: false,
        hearing_impaired: false,
    };
    for token in rest.split(['.', '_', '-', ' ']).filter(|t| !t.is_empty()) {
        let lower = token.to_lowercase();
        match lower.as_str() {
            "forced" | "foreign" => tags.forced = true,
            "sdh" | "cc" | "hi" => tags.hearing_impaired = true,
            "default" => {}
            other => {
                if tags.language.is_none() {
                    tags.language = normalize_language(other);
                }
            }
        }
    }
    Some(tags)
}

/// ISO 639-2/B code for a language code in any form (`de`, `deu`, `pt-BR`) or an English
/// language name. Unknown → None.
pub fn normalize_language(input: &str) -> Option<String> {
    truckbed_core::language::canonical(input)
        .or_else(|| truckbed_core::language::by_english_name(input))
        .map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn movie_titles() {
        let cases = [
            ("Alien (1979)", "Alien", Some(1979)),
            ("Alien.1979.1080p.BluRay.x264-GROUP", "Alien", Some(1979)),
            ("The Matrix 1999 2160p UHD", "The Matrix", Some(1999)),
            (
                "2001 A Space Odyssey (1968)",
                "2001 A Space Odyssey",
                Some(1968),
            ),
            ("Blade Runner 2049 (2017)", "Blade Runner 2049", Some(2017)),
            (
                "Mr. Holland's Opus (1995)",
                "Mr. Holland's Opus",
                Some(1995),
            ),
            ("Heat [1080p]", "Heat", None),
            ("Amélie.2001.REMUX", "Amélie", Some(2001)),
            ("Some_Movie_720p", "Some Movie", None),
            ("Charlotte's Web (1973)", "Charlotte's Web", Some(1973)),
        ];
        for (input, title, year) in cases {
            let parsed = parse_title(input);
            assert_eq!(
                (parsed.title.as_str(), parsed.year),
                (title, year),
                "{input}"
            );
        }
    }

    /// Years next to each other: the last one is the release year, and the ones before it
    /// belong to the title.
    #[test]
    fn movie_titles_with_two_years() {
        let cases = [
            (
                "Blade.Runner.2049.2017.1080p",
                "Blade Runner 2049",
                Some(2017),
            ),
            (
                "Wonder.Woman.1984.2020.2160p",
                "Wonder Woman 1984",
                Some(2020),
            ),
            ("1917.2019.1080p", "1917", Some(2019)),
            ("2012.2009.1080p", "2012", Some(2009)),
            ("1917 (2019)", "1917", Some(2019)),
            ("Wonder Woman 1984 2020", "Wonder Woman 1984", Some(2020)),
            ("Death_Race_2000_1975_DVDRip", "Death Race 2000", Some(1975)),
            (
                "2001.A.Space.Odyssey.1968.2160p",
                "2001 A Space Odyssey",
                Some(1968),
            ),
            ("2012.1080p", "2012", None),
            ("1984", "1984", None),
        ];
        for (input, title, year) in cases {
            let parsed = parse_title(input);
            assert_eq!(
                (parsed.title.as_str(), parsed.year),
                (title, year),
                "{input}"
            );
        }
    }

    #[test]
    fn provider_ids_in_names() {
        let parsed = parse_title("Alien (1979) [tmdbid-348] {imdb-tt0078748}");
        assert_eq!(parsed.title, "Alien");
        assert_eq!(parsed.year, Some(1979));
        assert_eq!(parsed.ids.tmdb.as_deref(), Some("348"));
        assert_eq!(parsed.ids.imdb.as_deref(), Some("tt0078748"));
    }

    /// What someone types is an id in the forms a name on disk has, and in no other.
    #[test]
    fn an_id_is_read_with_and_without_brackets() {
        let read = |text: &str| -> Vec<(&str, String)> {
            let ids = typed_ids(text);
            ids.iter().map(|(p, v)| (p, v.to_owned())).collect()
        };
        for id in [
            "tmdbid-603",
            "tmdb-603",
            "TMDB: 603",
            "[tmdbid-603]",
            "{tmdb-603}",
            " (tmdbid=603) ",
            "The Matrix (1999) [tmdbid-603]",
        ] {
            assert_eq!(read(id), [("tmdb", "603".to_owned())], "{id}");
            // The same form in a folder's name.
            let named = parse_title(&format!("[{}]", id.trim()));
            if !id.contains(['[', '{', '(']) {
                assert_eq!(named.ids, typed_ids(id), "{id}");
            }
        }
        assert_eq!(read("imdbid-tt0133093"), [("imdb", "tt0133093".to_owned())]);
        assert_eq!(read("tvdb-81189"), [("tvdb", "81189".to_owned())]);
        assert_eq!(
            read("Alien [tmdbid-348] {imdb-tt0078748}"),
            [("tmdb", "348".to_owned()), ("imdb", "tt0078748".to_owned())]
        );
        for text in [
            "",
            "603",
            "tt0133093",
            "Blade Runner 2049",
            "The Matrix tmdbid-603",
            "tmdbid-603 The Matrix",
            "https://www.themoviedb.org/movie/603",
            "wikidata-Q83495",
        ] {
            assert_eq!(read(text), [], "{text}");
        }
    }

    #[test]
    fn episodes() {
        let e = parse_episode("The Expanse - S01E02 - The Big Empty");
        assert_eq!(e.series.as_deref(), Some("The Expanse"));
        assert_eq!(
            (e.season, e.episode, e.episode_end),
            (Some(1), Some(2), None)
        );
        assert_eq!(e.title.as_deref(), Some("The Big Empty"));

        let e = parse_episode("show.s02e05e06.720p.hdtv");
        assert_eq!(
            (e.season, e.episode, e.episode_end),
            (Some(2), Some(5), Some(6))
        );
        assert_eq!(e.series.as_deref(), Some("show"));
        assert_eq!(e.title, None);

        let e = parse_episode("S01E01-E03");
        assert_eq!((e.episode, e.episode_end), (Some(1), Some(3)));

        let e = parse_episode("Show 3x07 Title");
        assert_eq!((e.season, e.episode), (Some(3), Some(7)));

        let e = parse_episode("Episode 12 - Finale");
        assert_eq!((e.season, e.episode), (None, Some(12)));
        assert_eq!(e.title.as_deref(), Some("Finale"));

        let e = parse_episode("Anime Show - 012 [1080p]");
        assert_eq!(e.episode, Some(12));

        let e = parse_episode("Behind the music");
        assert_eq!(e.episode, None);
    }

    /// Real-world shaped names: `(name, season, episode, last episode, title)`.
    #[test]
    fn episode_numbering() {
        type Case = (
            &'static str,
            Option<i32>,
            Option<i32>,
            Option<i32>,
            Option<&'static str>,
        );
        let cases: &[Case] = &[
            // What follows a dash is a last episode only when it can be one.
            ("Show - S01E01 - 1080p", Some(1), Some(1), None, None),
            ("Show - S01E01-1080p", Some(1), Some(1), None, None),
            ("Show.S01E01-720p.WEB", Some(1), Some(1), None, None),
            ("Show S01E01-10bit", Some(1), Some(1), None, None),
            ("Show S01E02-5.1", Some(1), Some(2), None, Some("5 1")),
            ("Show S01E01-1080", Some(1), Some(1), None, Some("1080")),
            ("Show 1x01-480 WEB", Some(1), Some(1), None, Some("480 WEB")),
            ("Show S01E01-02", Some(1), Some(1), Some(2), None),
            ("Show.S01E09-10.1080p", Some(1), Some(9), Some(10), None),
            ("Show S01E01-E12", Some(1), Some(1), Some(12), None),
            (
                "Show S01E01 - E02 - Pilot",
                Some(1),
                Some(1),
                Some(2),
                Some("Pilot"),
            ),
            (
                "Show 1x01-1x02 Pilot",
                Some(1),
                Some(1),
                Some(2),
                Some("Pilot"),
            ),
            (
                "Show 1x01-02 Pilot",
                Some(1),
                Some(1),
                Some(2),
                Some("Pilot"),
            ),
            // Every further episode counts.
            ("Show.S01E01E02E03.720p", Some(1), Some(1), Some(3), None),
            ("Show S01E01-E02-E03", Some(1), Some(1), Some(3), None),
            (
                "Show S01E01-02-03 Trilogy",
                Some(1),
                Some(1),
                Some(3),
                Some("Trilogy"),
            ),
            // An underscore separates words.
            ("the_show_s01e02", Some(1), Some(2), None, None),
            (
                "the_show_s01e02_the_title",
                Some(1),
                Some(2),
                None,
                Some("the title"),
            ),
            (
                "the_show_1x02_the_title",
                Some(1),
                Some(2),
                None,
                Some("the title"),
            ),
            (
                "the_show_ep02_the_title",
                None,
                Some(2),
                None,
                Some("the title"),
            ),
            // A new version of a file.
            ("Show S01E05v2", Some(1), Some(5), None, None),
            ("[Group] Show - 05v2 [1080p]", None, Some(5), None, None),
            ("Show Episode 5v2", None, Some(5), None, None),
            // Numbers without a season: the episode is not a number of the show's name...
            ("Mob Psycho 100 - 05", None, Some(5), None, None),
            ("Mob.Psycho.100.05.1080p", None, Some(5), None, None),
            ("Mob Psycho 100 12", None, Some(12), None, None),
            ("24 - 12", None, Some(12), None, None),
            ("12 Monkeys - 05", None, Some(5), None, None),
            // ...nor of the episode's.
            (
                "Show - 012 - Title 2",
                None,
                Some(12),
                None,
                Some("Title 2"),
            ),
            ("01 - Room 101", None, Some(1), None, Some("Room 101")),
            ("01 - 1408", None, Some(1), None, Some("1408")),
            ("05 Room 101", None, Some(5), None, Some("Room 101")),
            ("12 Room 101", None, Some(12), None, Some("Room 101")),
            // Absolute numbers, which can look like a year or a picture size.
            ("One Piece - 1085", None, Some(1085), None, None),
            ("One Piece - 1085 [1080p]", None, Some(1085), None, None),
            ("One.Piece.1085.1080p", None, Some(1085), None, None),
            ("One Piece - 720 [1080p]", None, Some(720), None, None),
            ("One Piece - 1080", None, Some(1080), None, None),
            ("Space 1999 - 07", None, Some(7), None, None),
            ("Show 1999", None, None, None, Some("Show")),
            ("Show 1080", None, None, None, Some("Show 1080")),
            ("Show - 05 - 720", None, Some(5), None, Some("720")),
            // Not from the release's tags.
            (
                "Show.15.AAC.2.0.H.264",
                None,
                Some(15),
                None,
                Some("AAC 2 0 H 264"),
            ),
            ("Show 15 DTS 5.1", None, Some(15), None, Some("DTS 5.1")),
            // A date is no episode number.
            (
                "The Daily Show - 2023.05.01",
                None,
                None,
                None,
                Some("2023-05-01"),
            ),
            (
                "The.Daily.Show.2023.05.01.Some.Guest.1080p",
                None,
                None,
                None,
                Some("2023-05-01 Some Guest"),
            ),
            (
                "the_daily_show_2023_05_01",
                None,
                None,
                None,
                Some("2023-05-01"),
            ),
            ("The Daily Show 2023-05-01 E12", None, Some(12), None, None),
        ];
        let mut wrong = Vec::new();
        for (name, season, episode, end, title) in cases {
            let e = parse_episode(name);
            let read = (e.season, e.episode, e.episode_end, e.title.as_deref());
            if read != (*season, *episode, *end, *title) {
                wrong.push(format!("{name}: {read:?}"));
            }
        }
        assert!(wrong.is_empty(), "misread:\n{}", wrong.join("\n"));
        for (name, series) in [
            ("the_show_s01e02", "the show"),
            ("the_show_1x02", "the show"),
            ("The Daily Show - 2023.05.01", "The Daily Show"),
        ] {
            assert_eq!(parse_episode(name).series.as_deref(), Some(series));
        }
    }

    #[test]
    fn season_dirs() {
        assert_eq!(parse_season_dir("Season 01"), Some(1));
        assert_eq!(parse_season_dir("season 10"), Some(10));
        assert_eq!(parse_season_dir("S02"), Some(2));
        assert_eq!(parse_season_dir("Specials"), Some(0));
        assert_eq!(parse_season_dir("Staffel 3"), Some(3));
        assert_eq!(parse_season_dir("Bonus"), None);
    }

    #[test]
    fn parts_and_ignores() {
        let split = |stem| piece(stem).map(|p| (p.base, p.number));
        assert_eq!(split("Kill Bill cd1"), Some(("Kill Bill", 1)));
        assert_eq!(split("Movie (2000) - Part 2"), Some(("Movie (2000)", 2)));
        assert_eq!(split("Apollo 13"), None);
        for name in [
            "Alien-sample.mkv",
            "Alien.1979.sample.mkv",
            "alien_sample.mkv",
            "Show.S01E05.sample.mkv",
            "Sample.mkv",
            "Alien (1979)-trailer.mkv",
            "Alien.1979.Trailer.mkv",
            "Alien-featurette.mkv",
            "Alien-behindthescenes.mkv",
        ] {
            assert!(is_ignored(&Path::new("/m").join(name)), "{name}");
        }
        assert!(is_ignored(Path::new("/m/Extras")));
        assert!(is_ignored(Path::new("/m/.hidden.mkv")));
        assert!(!is_ignored(Path::new("/m/Alien (1979).mkv")));
        assert!(has_extension(Path::new("/m/a.MKV"), VIDEO_EXTENSIONS));
    }

    #[test]
    fn subtitle_sidecars() {
        let t = parse_subtitle_tags("Movie (2000)", "Movie (2000).en.forced").unwrap();
        assert_eq!(
            (t.language.as_deref(), t.forced, t.hearing_impaired),
            (Some("eng"), true, false)
        );
        let t = parse_subtitle_tags("Movie", "Movie.German.sdh").unwrap();
        assert_eq!(
            (t.language.as_deref(), t.hearing_impaired),
            (Some("ger"), true)
        );
        let t = parse_subtitle_tags("Movie", "Movie").unwrap();
        assert_eq!(t.language, None);
        assert!(
            parse_subtitle_tags("Movie", "Movies.en").is_none(),
            "different video"
        );
        assert_eq!(normalize_language("deu").as_deref(), Some("ger"));
    }
}
