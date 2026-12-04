//! Example plugin: metadata from Wikidata (docs/plugins.md).
//!
//! Finds the item by an id the server already knows (IMDb, TMDB, TVDB) with one SPARQL
//! query, or else by searching for the title and checking the kind and year. Then reads the
//! entity's statements: ids, original title, release date, running time, genres, studios or
//! network, poster and logo. Movies and shows only; Wikidata has little on episodes.

use serde::Deserialize;
use serde_json::Value;
use truckbed_plugin_sdk::{
    Image, ImageKind, ItemMetadata, LookupQuery, MediaKind, Plugin, export_plugin, http,
    serde_json, settings,
};

#[derive(Deserialize)]
struct Settings {
    images: bool,
    api_url: String,
    sparql_url: String,
    commons_url: String,
}

/// Instance-of (P31) classes that count as a film or a show.
const FILMS: &[&str] = &[
    "Q11424",    // film
    "Q24869",    // feature film
    "Q202866",   // animated film
    "Q24862",    // short film
    "Q506240",   // television film
    "Q17517379", // animated short film
    "Q93204",    // documentary film
    "Q226730",   // silent film
];
const SHOWS: &[&str] = &[
    "Q5398426",   // television series
    "Q581714",    // animated television series
    "Q117467246", // animated television series (newer item)
    "Q1259759",   // miniseries
    "Q15416",     // television program
    "Q526877",    // web series
    "Q63952888",  // anime television series
];

struct Wikidata;

impl Plugin for Wikidata {
    const MANIFEST: &'static str = include_str!("../plugin.json");

    fn lookup(query: LookupQuery) -> Result<Option<ItemMetadata>, String> {
        let s: Settings = settings()?;
        let show = match query.kind {
            MediaKind::Movie => false,
            MediaKind::Series => true,
            MediaKind::Season | MediaKind::Episode => return Ok(None),
        };
        let lang = query
            .language
            .split('-')
            .next()
            .unwrap_or("en")
            .to_lowercase();
        let Some(entity) = find(&s, &query, show, &lang)? else {
            return Ok(None);
        };
        Ok(Some(describe(&s, &entity, show, &lang)?))
    }
}

fn get_json(url: &str) -> Result<Value, String> {
    let response = http::get(url, &[("accept", "application/json")])?;
    if !response.is_success() {
        return Err(format!("Wikidata answered HTTP {}", response.status));
    }
    response.json()
}

/// Statement values of `property`, best rank first, deprecated ones left out.
fn claims<'a>(entity: &'a Value, property: &str) -> Vec<&'a Value> {
    let mut found: Vec<&Value> = entity["claims"][property]
        .as_array()
        .map(|a| a.iter().collect())
        .unwrap_or_default();
    found.retain(|c| c["rank"] != "deprecated");
    found.sort_by_key(|c| if c["rank"] == "preferred" { 0 } else { 1 });
    found
        .into_iter()
        .map(|c| &c["mainsnak"]["datavalue"]["value"])
        .filter(|v| !v.is_null())
        .collect()
}

fn strings(entity: &Value, property: &str) -> Vec<String> {
    claims(entity, property)
        .into_iter()
        .filter_map(|v| v.as_str().map(str::to_owned))
        .collect()
}

fn entity_ids(entity: &Value, property: &str) -> Vec<String> {
    claims(entity, property)
        .into_iter()
        .filter_map(|v| v["id"].as_str().map(str::to_owned))
        .collect()
}

fn label(entity: &Value, lang: &str) -> Option<String> {
    [lang, "en", "mul"]
        .iter()
        .find_map(|l| entity["labels"][*l]["value"].as_str())
        .map(str::to_owned)
}

/// A Wikidata time (`+2008-05-30T00:00:00Z`, precision 9 = year, 11 = day).
fn date(value: &Value) -> Option<(i32, Option<String>)> {
    let time = value["time"].as_str()?.trim_start_matches('+');
    let year: i32 = time.get(..4)?.parse().ok()?;
    let precision = value["precision"].as_i64().unwrap_or(0);
    let day = (precision >= 11)
        .then(|| time.get(..10).map(str::to_owned))
        .flatten();
    Some((year, day))
}

/// Ids are letters and digits; anything else can't be put into a query.
fn safe(id: &str) -> Option<&str> {
    let id = id.trim();
    (!id.is_empty() && id.len() <= 32 && id.chars().all(|c| c.is_ascii_alphanumeric()))
        .then_some(id)
}

fn find(s: &Settings, q: &LookupQuery, show: bool, lang: &str) -> Result<Option<Value>, String> {
    let id = |name: &str| {
        q.ids
            .iter()
            .find(|(k, _)| k == name)
            .and_then(|(_, v)| safe(v))
    };
    if let Some(qid) = id("wikidata") {
        return entities(s, &[qid.to_owned()], lang).map(|mut e| e.pop());
    }
    // By an id we know: one SPARQL query.
    let mut patterns = Vec::new();
    if let Some(imdb) = id("imdb") {
        patterns.push(format!("{{ ?item wdt:P345 \"{imdb}\" }}"));
    }
    if let Some(tmdb) = id("tmdb") {
        let property = if show { "P4983" } else { "P4947" };
        patterns.push(format!("{{ ?item wdt:{property} \"{tmdb}\" }}"));
    }
    if let (true, Some(tvdb)) = (show, id("tvdb")) {
        patterns.push(format!("{{ ?item wdt:P4835 \"{tvdb}\" }}"));
    }
    if !patterns.is_empty() {
        let sparql = format!(
            "SELECT ?item WHERE {{ {} }} LIMIT 1",
            patterns.join(" UNION ")
        );
        let url = format!(
            "{}?format=json&query={}",
            s.sparql_url,
            http::encode(&sparql)
        );
        let found = get_json(&url)?;
        let qid = found["results"]["bindings"][0]["item"]["value"]
            .as_str()
            .and_then(|uri| uri.rsplit('/').next())
            .and_then(safe)
            .map(str::to_owned);
        if let Some(qid) = qid {
            return entities(s, &[qid], lang).map(|mut e| e.pop());
        }
    }
    // By title: search, then keep the first candidate of the right kind and year.
    if q.title.trim().is_empty() {
        return Ok(None);
    }
    let url = format!(
        "{}?action=wbsearchentities&format=json&type=item&limit=10&language={}&uselang={}&search={}",
        s.api_url,
        http::encode(lang),
        http::encode(lang),
        http::encode(q.title.trim())
    );
    let found = get_json(&url)?;
    let candidates: Vec<String> = found["search"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|c| c["id"].as_str().and_then(safe).map(str::to_owned))
                .collect()
        })
        .unwrap_or_default();
    if candidates.is_empty() {
        return Ok(None);
    }
    let classes = if show { SHOWS } else { FILMS };
    let entities = entities(s, &candidates, lang)?;
    Ok(entities.into_iter().find(|e| {
        let right_kind = entity_ids(e, "P31")
            .iter()
            .any(|c| classes.contains(&c.as_str()));
        let years: Vec<i32> = claims(e, "P577")
            .into_iter()
            .chain(claims(e, "P580"))
            .filter_map(|v| date(v).map(|(y, _)| y))
            .collect();
        let right_year = match q.year {
            Some(year) => years.iter().any(|y| (y - year).abs() <= 1),
            None => true,
        };
        right_kind && right_year
    }))
}

/// Entities by id, in the order asked for (labels in `lang`, English, multilingual).
fn entities(s: &Settings, ids: &[String], lang: &str) -> Result<Vec<Value>, String> {
    let url = format!(
        "{}?action=wbgetentities&format=json&props=labels%7Cdescriptions%7Cclaims&languages={}%7Cen%7Cmul&ids={}",
        s.api_url,
        http::encode(lang),
        http::encode(&ids.join("|"))
    );
    let found = get_json(&url)?;
    Ok(ids
        .iter()
        .filter_map(|id| found["entities"].get(id))
        .filter(|e| e.get("missing").is_none())
        .cloned()
        .collect())
}

/// Labels of up to 50 entities (genres, studios).
fn labels(s: &Settings, ids: &[String], lang: &str) -> Result<Vec<String>, String> {
    if ids.is_empty() {
        return Ok(vec![]);
    }
    let ids: Vec<String> = ids.iter().take(50).cloned().collect();
    let url = format!(
        "{}?action=wbgetentities&format=json&props=labels&languages={}%7Cen%7Cmul&ids={}",
        s.api_url,
        http::encode(lang),
        http::encode(&ids.join("|"))
    );
    let found = get_json(&url)?;
    Ok(ids
        .iter()
        .filter_map(|id| label(&found["entities"][id], lang))
        .collect())
}

/// "science fiction film" → "Science fiction" (English genre labels name the medium too).
fn genre_name(label: &str) -> String {
    let mut name = label.trim();
    for suffix in [
        " film",
        " television series",
        " TV series",
        " series",
        " television program",
    ] {
        if let Some(stripped) = name.strip_suffix(suffix) {
            name = stripped;
            break;
        }
    }
    let mut chars = name.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

fn describe(s: &Settings, e: &Value, show: bool, lang: &str) -> Result<ItemMetadata, String> {
    let mut ids = Vec::new();
    if let Some(qid) = e["id"].as_str() {
        ids.push(("wikidata".to_owned(), qid.to_owned()));
    }
    for (provider, property) in [
        ("imdb", "P345"),
        ("tmdb", if show { "P4983" } else { "P4947" }),
        ("tvdb", "P4835"),
    ] {
        if let Some(value) = strings(e, property).into_iter().next() {
            ids.push((provider.to_owned(), value));
        }
    }

    let original_title = claims(e, "P1476")
        .into_iter()
        .find_map(|v| v["text"].as_str().map(str::to_owned));
    // The earliest release (publication date; for shows also the start time).
    let mut dates: Vec<(i32, Option<String>)> = claims(e, "P577")
        .into_iter()
        .chain(claims(e, "P580"))
        .filter_map(date)
        .collect();
    dates.sort();
    let (year, premiere_date) = match dates.first() {
        Some((year, day)) => (Some(*year), day.clone()),
        None => (None, None),
    };
    let runtime_minutes = claims(e, "P2047").into_iter().find_map(|v| {
        let amount: f64 = v["amount"].as_str()?.trim_start_matches('+').parse().ok()?;
        let unit = v["unit"].as_str()?.rsplit('/').next()?;
        let minutes = match unit {
            "Q7727" => amount,         // minute
            "Q11574" => amount / 60.0, // second
            "Q25235" => amount * 60.0, // hour
            _ => return None,
        };
        (minutes >= 1.0).then(|| minutes.round() as u32)
    });

    let genres: Vec<String> = labels(s, &entity_ids(e, "P136"), lang)?
        .iter()
        .map(|l| genre_name(l))
        .filter(|g| !g.is_empty())
        .collect();
    let company_property = if show { "P449" } else { "P272" };
    let studios = labels(s, &entity_ids(e, company_property), lang)?;

    let mut images = Vec::new();
    if s.images {
        let file_url = |file: &str| {
            format!(
                "{}/wiki/Special:FilePath/{}?width=1000",
                s.commons_url.trim_end_matches('/'),
                http::encode(&file.replace(' ', "_"))
            )
        };
        if let Some(poster) = strings(e, "P3383").into_iter().next() {
            images.push(Image {
                kind: ImageKind::Poster,
                url: file_url(&poster),
            });
        }
        if let Some(logo) = strings(e, "P154").into_iter().next() {
            images.push(Image {
                kind: ImageKind::Logo,
                url: file_url(&logo),
            });
        }
    }

    Ok(ItemMetadata {
        ids,
        title: label(e, lang),
        original_title,
        overview: None,
        tagline: None,
        premiere_date,
        year,
        runtime_minutes,
        community_rating: None,
        official_rating: None,
        genres,
        studios,
        images,
    })
}

export_plugin!(Wikidata);
