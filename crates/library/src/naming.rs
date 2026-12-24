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

/// `true` for hidden entries, NAS metadata folders, extras folders and sample files.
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
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .map(str::to_lowercase)
        .unwrap_or_default();
    // "movie-sample.mkv", "sample.mkv", "movie.sample.mkv"; also "-trailer" extras.
    let suffixes = [
        "sample",
        "trailer",
        "featurette",
        "behindthescenes",
        "deleted",
        "interview",
        "scene",
        "short",
        "extra",
    ];
    suffixes.iter().any(|s| {
        stem == *s
            || stem.ends_with(&format!("-{s}"))
            || stem.ends_with(&format!(".{s}"))
            || stem.ends_with(&format!("_{s}"))
    })
}

/// Provider ids embedded in a name.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NameIds {
    pub tmdb: Option<String>,
    pub imdb: Option<String>,
    pub tvdb: Option<String>,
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
    Regex::new(r"(?i)[\s._-]*[\[(]?(?:cd|dvd|disc|disk|part|pt)[\s._-]*(\d{1,2})[\])]?$").unwrap()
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
    if let Some(m) = years(&s).filter(|m| m.start() > 0).last() {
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

/// The years in a name, in order. Two years share the separator between them, so each search
/// starts right behind the year before it.
fn years(s: &str) -> impl Iterator<Item = regex::Match<'_>> {
    let mut at = 0;
    std::iter::from_fn(move || {
        let year = YEAR.captures_at(s, at)?.get(1)?;
        at = year.end();
        Some(year)
    })
}

fn clean(s: &str) -> String {
    let trimmed = s.trim_matches(|c: char| c.is_whitespace() || "-_.([".contains(c));
    MULTI_SPACE.replace_all(trimmed, " ").trim().to_owned()
}

/// Multi-part suffix (`cd1`, `part 2`, `disc1`), stripped from a file stem.
pub fn split_part(stem: &str) -> (String, Option<u32>) {
    match PART.captures(stem) {
        Some(cap) => {
            let base = stem[..cap.get(0).unwrap().start()].to_owned();
            (base, cap[1].parse().ok())
        }
        None => (stem.to_owned(), None),
    }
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

static SXXEXX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\bs(\d{1,4})[\s._-]*e(\d{1,4})(?:(?:[\s._-]*-?[\s._-]*e|-)(\d{1,4}))?")
        .unwrap()
});
static NXNN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(\d{1,2})x(\d{2,3})(?:-?(?:\d{1,2}x)?(\d{2,3}))?\b").unwrap()
});
static EPISODE_WORD: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\b(?:episode|ep|e)[\s._-]*(\d{1,4})\b").unwrap());
static BARE_NUMBER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?:^|[\s._-])(\d{1,4})(?:$|[\s._\-\[(])").unwrap());

/// Reads season/episode numbering from an episode's file stem.
pub fn parse_episode(stem: &str) -> ParsedEpisode {
    let caps = SXXEXX.captures(stem).or_else(|| NXNN.captures(stem));
    if let Some(cap) = caps {
        let whole = cap.get(0).unwrap();
        let series = parse_title(&stem[..whole.start()]).title;
        let title = parse_title(&stem[whole.end()..]).title;
        let episode = cap[2].parse().ok();
        let episode_end = cap
            .get(3)
            .and_then(|m| m.as_str().parse().ok())
            .filter(|end| Some(*end) > episode);
        return ParsedEpisode {
            series: Some(series).filter(|s| !s.is_empty()),
            season: cap[1].parse().ok(),
            episode,
            episode_end,
            title: Some(title).filter(|t| !t.is_empty()),
        };
    }
    // "Episode 12", "E12" or a bare number ("Show - 012 - Title"): season from the folder.
    let numbered = EPISODE_WORD.captures(stem).or_else(|| {
        BARE_NUMBER
            .captures_iter(stem)
            .find(|c| !matches!(c[1].parse::<i32>(), Ok(1900..=2100)) && c[1].len() <= 3)
    });
    if let Some(cap) = numbered {
        let m = cap.get(1).unwrap();
        let after = parse_title(&stem[m.end()..]).title;
        return ParsedEpisode {
            series: None,
            season: None,
            episode: m.as_str().parse().ok(),
            episode_end: None,
            title: Some(after).filter(|t| !t.is_empty()),
        };
    }
    ParsedEpisode {
        series: None,
        season: None,
        episode: None,
        episode_end: None,
        title: Some(parse_title(stem).title).filter(|t| !t.is_empty()),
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
        assert_eq!(split_part("Kill Bill cd1"), ("Kill Bill".into(), Some(1)));
        assert_eq!(
            split_part("Movie (2000) - Part 2"),
            ("Movie (2000)".into(), Some(2))
        );
        assert_eq!(split_part("Apollo 13"), ("Apollo 13".into(), None));
        assert!(is_ignored(Path::new("/m/Alien-sample.mkv")));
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
