//! Kodi-style `.nfo` files (`movie.nfo`, `tvshow.nfo`, `season.nfo`, `<episode>.nfo`).
//!
//! Only the commonly written fields are read. Unknown elements are ignored, and so is a
//! broken file: an NFO that is just a URL (a common shortcut) still yields its provider id.

use std::sync::LazyLock;

use regex::Regex;
use serde::Deserialize;

#[derive(Debug, Default, Deserialize)]
struct Raw {
    title: Option<String>,
    originaltitle: Option<String>,
    sorttitle: Option<String>,
    year: Option<String>,
    plot: Option<String>,
    outline: Option<String>,
    tagline: Option<String>,
    premiered: Option<String>,
    aired: Option<String>,
    releasedate: Option<String>,
    runtime: Option<String>,
    rating: Option<String>,
    ratings: Option<Ratings>,
    mpaa: Option<String>,
    #[serde(default)]
    genre: Vec<String>,
    #[serde(default)]
    studio: Vec<String>,
    #[serde(default)]
    uniqueid: Vec<UniqueId>,
    tmdbid: Option<String>,
    imdbid: Option<String>,
    imdb_id: Option<String>,
    tvdbid: Option<String>,
    id: Option<String>,
    season: Option<String>,
    episode: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
struct Ratings {
    #[serde(default)]
    rating: Vec<RatingEntry>,
}

#[derive(Debug, Default, Deserialize)]
struct RatingEntry {
    #[serde(rename = "@default")]
    default: Option<String>,
    value: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
struct UniqueId {
    #[serde(rename = "@type")]
    kind: Option<String>,
    #[serde(rename = "$text")]
    value: Option<String>,
}

/// What an NFO file says about an item.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Nfo {
    pub title: Option<String>,
    pub original_title: Option<String>,
    pub sort_title: Option<String>,
    pub year: Option<i32>,
    pub overview: Option<String>,
    pub tagline: Option<String>,
    pub premiere_date: Option<String>,
    pub runtime_minutes: Option<i64>,
    pub rating: Option<f64>,
    pub official_rating: Option<String>,
    pub genres: Vec<String>,
    pub studios: Vec<String>,
    pub tmdb_id: Option<String>,
    pub imdb_id: Option<String>,
    pub tvdb_id: Option<String>,
    pub season: Option<i32>,
    pub episode: Option<i32>,
}

fn non_empty(s: Option<String>) -> Option<String> {
    s.map(|s| s.trim().to_owned()).filter(|s| !s.is_empty())
}

static IMDB_IN_TEXT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b(tt\d{7,9})\b").unwrap());
static TMDB_IN_TEXT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"themoviedb\.org/(?:movie|tv)/(\d+)").unwrap());
static DATE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\d{4}-\d{2}-\d{2}").unwrap());

/// Parses NFO text. Never fails: unreadable XML falls back to scanning for ids.
pub fn parse(text: &str) -> Nfo {
    // Some tools prepend junk before the XML or append a URL after it.
    let xml_start = text.find('<').unwrap_or(0);
    let raw: Raw = quick_xml::de::from_str(&text[xml_start..]).unwrap_or_default();

    let mut nfo = Nfo {
        title: non_empty(raw.title),
        original_title: non_empty(raw.originaltitle),
        sort_title: non_empty(raw.sorttitle),
        year: raw.year.as_deref().and_then(|y| y.trim().parse().ok()),
        overview: non_empty(raw.plot).or_else(|| non_empty(raw.outline)),
        tagline: non_empty(raw.tagline),
        premiere_date: [raw.premiered, raw.aired, raw.releasedate]
            .into_iter()
            .flatten()
            .map(|d| d.trim().to_owned())
            .find(|d| DATE.is_match(d))
            .map(|d| d[..10].to_owned()),
        runtime_minutes: raw
            .runtime
            .as_deref()
            .and_then(|r| r.split_whitespace().next().and_then(|n| n.parse().ok()))
            .filter(|m| *m > 0),
        rating: raw
            .ratings
            .and_then(|r| {
                r.rating
                    .iter()
                    .find(|e| e.default.as_deref() == Some("true"))
                    .or(r.rating.first())
                    .and_then(|e| e.value.clone())
            })
            .or(raw.rating)
            .and_then(|r| r.trim().parse().ok())
            .filter(|r: &f64| (0.0..=10.0).contains(r) && *r > 0.0),
        official_rating: non_empty(raw.mpaa),
        genres: raw
            .genre
            .into_iter()
            .filter_map(|g| non_empty(Some(g)))
            .collect(),
        studios: raw
            .studio
            .into_iter()
            .filter_map(|s| non_empty(Some(s)))
            .collect(),
        tmdb_id: non_empty(raw.tmdbid),
        imdb_id: non_empty(raw.imdbid).or_else(|| non_empty(raw.imdb_id)),
        tvdb_id: non_empty(raw.tvdbid),
        season: raw.season.as_deref().and_then(|s| s.trim().parse().ok()),
        episode: raw.episode.as_deref().and_then(|e| e.trim().parse().ok()),
    };
    for id in raw.uniqueid {
        let value = non_empty(id.value);
        match id.kind.as_deref().map(str::to_lowercase).as_deref() {
            Some("tmdb") => nfo.tmdb_id = nfo.tmdb_id.take().or(value),
            Some("imdb") => nfo.imdb_id = nfo.imdb_id.take().or(value),
            Some("tvdb") => nfo.tvdb_id = nfo.tvdb_id.take().or(value),
            _ => {}
        }
    }
    // <id> is IMDb for movies in older files.
    if nfo.imdb_id.is_none() {
        nfo.imdb_id = non_empty(raw.id).filter(|id| id.starts_with("tt"));
    }
    if nfo.imdb_id.is_none() {
        nfo.imdb_id = IMDB_IN_TEXT.captures(text).map(|c| c[1].to_owned());
    }
    if nfo.tmdb_id.is_none() {
        nfo.tmdb_id = TMDB_IN_TEXT.captures(text).map(|c| c[1].to_owned());
    }
    nfo
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full_movie_nfo() {
        let nfo = parse(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes" ?>
<movie>
  <title>Alien</title>
  <originaltitle>Alien</originaltitle>
  <sorttitle>Alien 1</sorttitle>
  <ratings>
    <rating name="imdb" max="10"><value>8.5</value><votes>1</votes></rating>
    <rating name="themoviedb" max="10" default="true"><value>8.1</value></rating>
  </ratings>
  <plot>In space, no one can hear you scream.</plot>
  <tagline>Scream</tagline>
  <runtime>117</runtime>
  <mpaa>R</mpaa>
  <uniqueid type="imdb" default="true">tt0078748</uniqueid>
  <uniqueid type="tmdb">348</uniqueid>
  <genre>Horror</genre>
  <genre>Science Fiction</genre>
  <studio>Brandywine</studio>
  <premiered>1979-05-25</premiered>
  <year>1979</year>
  <actor><name>Sigourney Weaver</name></actor>
</movie>"#,
        );
        assert_eq!(nfo.title.as_deref(), Some("Alien"));
        assert_eq!(nfo.sort_title.as_deref(), Some("Alien 1"));
        assert_eq!(nfo.rating, Some(8.1), "default rating wins");
        assert_eq!(nfo.runtime_minutes, Some(117));
        assert_eq!(nfo.genres, vec!["Horror", "Science Fiction"]);
        assert_eq!(nfo.tmdb_id.as_deref(), Some("348"));
        assert_eq!(nfo.imdb_id.as_deref(), Some("tt0078748"));
        assert_eq!(nfo.premiere_date.as_deref(), Some("1979-05-25"));
        assert_eq!(nfo.year, Some(1979));
    }

    #[test]
    fn episode_nfo_with_legacy_fields() {
        let nfo = parse(
            "<episodedetails><title>Pilot</title><season>1</season><episode>1</episode>\
             <aired>2015-12-14</aired><rating>7.9</rating><runtime>44 min</runtime></episodedetails>",
        );
        assert_eq!((nfo.season, nfo.episode), (Some(1), Some(1)));
        assert_eq!(nfo.premiere_date.as_deref(), Some("2015-12-14"));
        assert_eq!(nfo.rating, Some(7.9));
        assert_eq!(nfo.runtime_minutes, Some(44));
    }

    #[test]
    fn url_only_and_garbage() {
        assert_eq!(
            parse("https://www.imdb.com/title/tt0078748/")
                .imdb_id
                .as_deref(),
            Some("tt0078748")
        );
        assert_eq!(
            parse("https://www.themoviedb.org/movie/348-alien")
                .tmdb_id
                .as_deref(),
            Some("348")
        );
        assert_eq!(parse("<movie><title>Broken"), Nfo::default());
    }
}
