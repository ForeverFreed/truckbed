//! Example plugin: show, season and episode metadata from TheTVDB API v4, with the owner's
//! own API key (docs/plugins.md).
//!
//! The sign-in token lasts a month; it's kept in the plugin's storage and renewed after 25
//! days or when TheTVDB refuses it.

use std::time::{SystemTime, UNIX_EPOCH};

use serde::Deserialize;
use serde_json::{Value, json};
use truckbed_plugin_sdk::{
    Image, ImageKind, ItemMetadata, LookupQuery, MediaKind, Plugin, export_plugin, http, log,
    serde_json, settings, storage,
};

#[derive(Deserialize)]
struct Settings {
    api_key: String,
    pin: String,
    country: String,
    api_url: String,
}

const TOKEN_DAYS: u64 = 25;

struct Tvdb;

impl Plugin for Tvdb {
    const MANIFEST: &'static str = include_str!("../plugin.json");

    fn lookup(query: LookupQuery) -> Result<Option<ItemMetadata>, String> {
        let s: Settings = settings()?;
        if s.api_key.trim().is_empty() {
            return Err("no TheTVDB API key: add yours in the plugin's settings".into());
        }
        let api = Api { s: &s };
        match query.kind {
            MediaKind::Movie => Ok(None),
            MediaKind::Series => {
                let Some(id) = api.series_id(&query.ids, &query.title, query.year)? else {
                    return Ok(None);
                };
                api.series(id, &query.language).map(Some)
            }
            MediaKind::Season => {
                let (Some(id), Some(season)) = (
                    api.series_id(&query.series_ids, "", None)?,
                    query.season_number,
                ) else {
                    return Ok(None);
                };
                api.season(id, season)
            }
            MediaKind::Episode => {
                let (Some(id), Some(season), Some(episode)) = (
                    api.series_id(&query.series_ids, "", None)?,
                    query.season_number,
                    query.episode_number,
                ) else {
                    return Ok(None);
                };
                api.episode(id, season, episode, &query.language)
            }
        }
    }
}

struct Api<'a> {
    s: &'a Settings,
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

impl Api<'_> {
    fn url(&self, path: &str) -> String {
        format!("{}{path}", self.s.api_url.trim_end_matches('/'))
    }

    /// A sign-in token, from storage while it's fresh and for the same key.
    fn token(&self, renew: bool) -> Result<String, String> {
        // Which key the token is for (a hash, not the key), so a new key signs in again.
        let key_tag = fingerprint(&format!("{}\n{}", self.s.api_key.trim(), self.s.pin.trim()));
        if !renew
            && let Some(saved) = storage::get_string("token")
            && let Ok(saved) = serde_json::from_str::<Value>(&saved)
            && saved["key"] == key_tag.as_str()
            && saved["at"]
                .as_u64()
                .is_some_and(|at| now() - at < TOKEN_DAYS * 86_400)
            && let Some(token) = saved["token"].as_str()
        {
            return Ok(token.to_owned());
        }
        let mut body = json!({ "apikey": self.s.api_key.trim() });
        if !self.s.pin.trim().is_empty() {
            body["pin"] = json!(self.s.pin.trim());
        }
        let response = http::post_json(&self.url("/login"), &[], &body)?;
        if response.status == 401 {
            return Err("TheTVDB refused the API key (or PIN)".into());
        }
        if !response.is_success() {
            return Err(format!("TheTVDB sign-in answered HTTP {}", response.status));
        }
        let token = response.json::<Value>()?["data"]["token"]
            .as_str()
            .ok_or("TheTVDB sent no token")?
            .to_owned();
        let saved = json!({ "token": token, "at": now(), "key": key_tag });
        storage::set("token", saved.to_string().as_bytes())?;
        log::debug("signed in to TheTVDB");
        Ok(token)
    }

    /// GET `path`; `None` on 404. A refused token is renewed once.
    fn get(&self, path: &str) -> Result<Option<Value>, String> {
        let mut renew = false;
        loop {
            let auth = format!("Bearer {}", self.token(renew)?);
            let response = http::get(
                &self.url(path),
                &[("authorization", &auth), ("accept", "application/json")],
            )?;
            match response.status {
                200 => return Ok(Some(response.json::<Value>()?["data"].take())),
                404 => return Ok(None),
                401 if !renew => renew = true,
                status => return Err(format!("TheTVDB answered HTTP {status} for {path}")),
            }
        }
    }

    fn series_id(
        &self,
        ids: &[(String, String)],
        title: &str,
        year: Option<i32>,
    ) -> Result<Option<i64>, String> {
        let id = |name: &str| ids.iter().find(|(k, _)| k == name).map(|(_, v)| v.trim());
        if let Some(tvdb) = id("tvdb").and_then(|v| v.parse().ok()) {
            return Ok(Some(tvdb));
        }
        if let Some(imdb) = id("imdb").filter(|v| v.chars().all(|c| c.is_ascii_alphanumeric())) {
            let found = self.get(&format!("/search/remoteid/{imdb}"))?;
            if let Some(series) = found
                .as_ref()
                .and_then(Value::as_array)
                .and_then(|a| a.iter().find_map(|r| r["series"]["id"].as_i64()))
            {
                return Ok(Some(series));
            }
        }
        if title.trim().is_empty() {
            return Ok(None);
        }
        let mut path = format!(
            "/search?type=series&limit=5&query={}",
            http::encode(title.trim())
        );
        if let Some(year) = year {
            path.push_str(&format!("&year={year}"));
        }
        let found = self.get(&path)?;
        Ok(found
            .as_ref()
            .and_then(Value::as_array)
            .and_then(|a| a.first())
            .and_then(|r| r["tvdb_id"].as_str().or(r["id"].as_str()))
            .and_then(|id| id.trim_start_matches("series-").parse().ok()))
    }

    fn series(&self, id: i64, language: &str) -> Result<ItemMetadata, String> {
        let data = self
            .get(&format!("/series/{id}/extended?short=true"))?
            .ok_or("TheTVDB has no such series")?;
        let (title, overview) = self.translation(&format!("/series/{id}"), language)?;
        let mut ids = vec![("tvdb".to_owned(), id.to_string())];
        for remote in data["remoteIds"].as_array().into_iter().flatten() {
            let (Some(source), Some(value)) =
                (remote["sourceName"].as_str(), remote["id"].as_str())
            else {
                continue;
            };
            match source {
                "IMDB" => ids.push(("imdb".into(), value.into())),
                "TheMovieDB.com" => ids.push(("tmdb".into(), value.into())),
                _ => {}
            }
        }
        let rating = data["contentRatings"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|r| r["country"].as_str() == Some(self.s.country.trim()))
            .and_then(|r| r["name"].as_str())
            .map(str::to_owned);
        Ok(ItemMetadata {
            ids,
            title: title.or_else(|| text(&data["name"])),
            original_title: text(&data["name"]),
            overview: overview.or_else(|| text(&data["overview"])),
            tagline: None,
            premiere_date: text(&data["firstAired"]),
            year: text(&data["year"]).and_then(|y| y.parse().ok()),
            runtime_minutes: data["averageRuntime"].as_u64().map(|m| m as u32),
            community_rating: None,
            official_rating: rating,
            genres: names(&data["genres"]),
            studios: text(&data["originalNetwork"]["name"]).into_iter().collect(),
            images: image(ImageKind::Poster, &data["image"]),
        })
    }

    fn season(&self, id: i64, number: i32) -> Result<Option<ItemMetadata>, String> {
        let Some(data) = self.get(&format!("/series/{id}/extended?short=true"))? else {
            return Ok(None);
        };
        let season = data["seasons"].as_array().into_iter().flatten().find(|s| {
            s["number"].as_i64() == Some(i64::from(number))
                && s["type"]["type"].as_str().is_none_or(|t| t == "official")
        });
        let Some(season) = season else {
            return Ok(None);
        };
        Ok(Some(ItemMetadata {
            ids: vec![],
            title: None,
            original_title: None,
            overview: None,
            tagline: None,
            premiere_date: None,
            year: text(&season["year"]).and_then(|y| y.parse().ok()),
            runtime_minutes: None,
            community_rating: None,
            official_rating: None,
            genres: vec![],
            studios: vec![],
            images: image(ImageKind::Poster, &season["image"]),
        }))
    }

    fn episode(
        &self,
        id: i64,
        season: i32,
        episode: i32,
        language: &str,
    ) -> Result<Option<ItemMetadata>, String> {
        let path =
            format!("/series/{id}/episodes/default?page=0&season={season}&episodeNumber={episode}");
        let Some(data) = self.get(&path)? else {
            return Ok(None);
        };
        let Some(ep) = data["episodes"].as_array().and_then(|a| a.first()) else {
            return Ok(None);
        };
        let ep_id = ep["id"].as_i64();
        let (title, overview) = match ep_id {
            Some(ep_id) => self.translation(&format!("/episodes/{ep_id}"), language)?,
            None => (None, None),
        };
        Ok(Some(ItemMetadata {
            ids: ep_id
                .map(|i| ("tvdb".to_owned(), i.to_string()))
                .into_iter()
                .collect(),
            title: title.or_else(|| text(&ep["name"])),
            original_title: None,
            overview: overview.or_else(|| text(&ep["overview"])),
            tagline: None,
            premiere_date: text(&ep["aired"]),
            year: text(&ep["aired"]).and_then(|d| d.get(..4)?.parse().ok()),
            runtime_minutes: ep["runtime"].as_u64().filter(|m| *m > 0).map(|m| m as u32),
            community_rating: None,
            official_rating: None,
            genres: vec![],
            studios: vec![],
            images: image(ImageKind::Thumb, &ep["image"]),
        }))
    }

    /// Name and overview in the metadata language, when TheTVDB has them.
    fn translation(
        &self,
        base: &str,
        language: &str,
    ) -> Result<(Option<String>, Option<String>), String> {
        let Some(code) = language_code(language) else {
            return Ok((None, None));
        };
        Ok(match self.get(&format!("{base}/translations/{code}"))? {
            Some(t) => (text(&t["name"]), text(&t["overview"])),
            None => (None, None),
        })
    }
}

/// FNV-1a, as hex.
fn fingerprint(s: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for b in s.bytes() {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{hash:016x}")
}

fn text(v: &Value) -> Option<String> {
    v.as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

fn names(v: &Value) -> Vec<String> {
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(|g| text(&g["name"]))
        .collect()
}

fn image(kind: ImageKind, url: &Value) -> Vec<Image> {
    text(url)
        .filter(|u| u.starts_with("http"))
        .map(|url| Image { kind, url })
        .into_iter()
        .collect()
}

/// `en-US` → `eng`: TheTVDB's three-letter language codes.
fn language_code(language: &str) -> Option<&'static str> {
    let two = language.split('-').next()?.to_lowercase();
    Some(match two.as_str() {
        "en" => "eng",
        "de" => "deu",
        "fr" => "fra",
        "es" => "spa",
        "it" => "ita",
        "pt" => "por",
        "nl" => "nld",
        "sv" => "swe",
        "da" => "dan",
        "no" | "nb" => "nor",
        "fi" => "fin",
        "pl" => "pol",
        "cs" => "ces",
        "hu" => "hun",
        "ru" => "rus",
        "uk" => "ukr",
        "tr" => "tur",
        "el" => "ell",
        "he" => "heb",
        "ar" => "ara",
        "ja" => "jpn",
        "ko" => "kor",
        "zh" => "zho",
        _ => return None,
    })
}

export_plugin!(Tvdb);
