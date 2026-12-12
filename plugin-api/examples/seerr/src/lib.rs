//! Example plugin: Seerr's movies and shows in TruckBed's search, with a Request action, and a
//! Requests page with the viewer's own requests (docs/plugins.md).
//!
//! **Whose request.** The Seerr account whose name or email address matches the caller's
//! TruckBed username, ignoring case and spaces at the ends; exactly one must match. The plugin
//! files the request with the admin API key acting as that account (Seerr's `X-API-User`
//! header), so the account's own approval rules and quotas apply. Naming the account in the
//! body (`userId`) instead would charge its quota but approve the request as the key's admin.
//!
//! **Caches**, in the sandbox's memory (gone on a restart or a settings change): which Seerr
//! account a TruckBed name matched, for 5 minutes (a name that matches none, or several, is
//! looked up again on every call, so a new Seerr account works at once); and titles, years and
//! posters by TMDB id and language, which don't change.
//!
//! **Time.** A route call has 45 s and each fetch can take up to 30 s, so a fetch starts only in
//! the first 12 s of a call, and the first failed fetch ends the call with its message.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use serde::Deserialize;
use serde_json::{Value, json};
use truckbed_plugin_sdk::{Plugin, export_plugin, http, log, routes, serde_json, settings};

#[derive(Deserialize)]
struct Settings {
    url: String,
    api_key: String,
}

/// A fetch starts only this long into a call: plus the 30 s a fetch may take, that stays under
/// the 45 s a route call has.
const FETCH_WINDOW: Duration = Duration::from_secs(12);
/// How long a matched Seerr account is trusted before it's looked up again.
const ACCOUNT_TTL: Duration = Duration::from_secs(300);
/// Requests per page of `/requests`.
const PAGE_SIZE: u64 = 10;
/// Seerr's users per lookup. The lookup is narrowed to names containing the TruckBed name.
const USERS_TAKE: u64 = 1000;
/// Titles kept; the cache starts over when it's full.
const TITLES_MAX: usize = 2000;
const POSTER_BASE: &str = "https://image.tmdb.org/t/p/w342";
const PAGE: &str = include_str!("page.html");

const NOT_SET_UP: &str = "The Seerr plugin isn't set up yet: an admin needs to enter Seerr's address and API key in its settings.";
const UNREACHABLE: &str = "Couldn't reach Seerr. Try again later; if it keeps happening, an admin should check the Seerr plugin's address.";
const UNREADABLE: &str = "Seerr sent an answer that couldn't be read. Try again later.";
const KEY_REFUSED: &str =
    "Seerr refused the plugin's API key. An admin needs to check it in the plugin's settings.";
const TOO_SLOW: &str = "Seerr is answering too slowly. Try again in a moment.";

static ACCOUNTS: LazyLock<Mutex<HashMap<String, (Account, Instant)>>> =
    LazyLock::new(Default::default);
static TITLES: LazyLock<Mutex<HashMap<String, Title>>> = LazyLock::new(Default::default);

struct Seerr;

impl Plugin for Seerr {
    const MANIFEST: &'static str = include_str!("../plugin.json");

    fn handle(request: routes::Request) -> Result<routes::Response, String> {
        if request.path == "/page" {
            return Ok(routes::Response::html(PAGE));
        }
        let answer = Call::new(&request).and_then(|call| match request.path.as_str() {
            "/search" if request.method == "POST" => request_title(&call, &request),
            "/search" => search(&call, &request),
            "/requests" => requests(&call, &request),
            _ => Err(refuse(404, "not found")),
        });
        Ok(match answer {
            Ok(value) => routes::Response::json(200, &value),
            Err(r) => routes::Response::json(r.status, &json!({ "message": r.message })),
        })
    }
}

/// A non-2xx answer with a message for the viewer.
struct Refusal {
    status: u16,
    message: String,
}

type Answer<T> = Result<T, Refusal>;

fn refuse(status: u16, message: impl Into<String>) -> Refusal {
    Refusal {
        status,
        message: message.into(),
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Movie,
    Tv,
}

impl Kind {
    fn parse(s: &str) -> Option<Self> {
        match s {
            "movie" => Some(Self::Movie),
            "tv" => Some(Self::Tv),
            _ => None,
        }
    }

    /// Seerr's name, also the item ids' prefix (`movie-438631`, `tv-1396`).
    fn api(self) -> &'static str {
        match self {
            Self::Movie => "movie",
            Self::Tv => "tv",
        }
    }

    /// The kind in the `match` field and in `/requests`.
    fn name(self) -> &'static str {
        match self {
            Self::Movie => "movie",
            Self::Tv => "series",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Movie => "Movie",
            Self::Tv => "Series",
        }
    }
}

#[derive(Clone)]
struct Title {
    title: String,
    year: Option<String>,
    poster: Option<String>,
}

impl Title {
    /// From a search result or a movie's or show's details.
    fn from(kind: Kind, v: &Value) -> Option<Self> {
        let (title, date) = match kind {
            Kind::Movie => (&v["title"], &v["releaseDate"]),
            Kind::Tv => (&v["name"], &v["firstAirDate"]),
        };
        let title = text(title)?;
        let year = text(date)
            .and_then(|d| d.get(..4).map(str::to_owned))
            .filter(|y| y.bytes().all(|b| b.is_ascii_digit()));
        let poster = text(&v["posterPath"]).filter(|p| {
            p.starts_with('/')
                && p.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'/' | b'.' | b'_' | b'-'))
        });
        Some(Self {
            title,
            year,
            poster,
        })
    }
}

/// A slot item (docs/plugins.md, Slots). `media` is Seerr's `mediaInfo` (null when Seerr
/// doesn't know the title yet).
fn item(kind: Kind, tmdb: u64, t: &Title, media: &Value) -> Value {
    let subtitle = match &t.year {
        Some(year) => format!("{year} · {}", kind.label()),
        None => kind.label().to_owned(),
    };
    let mut item = json!({
        "id": format!("{}-{tmdb}", kind.api()),
        "title": t.title,
        "subtitle": subtitle,
        "match": { "kind": kind.name(), "ids": { "tmdb": tmdb.to_string() } },
    });
    if let Some(poster) = &t.poster {
        item["image"] = json!(format!("{POSTER_BASE}{poster}"));
    }
    let status = media["status"].as_i64();
    if let Some(words) = status.and_then(media_status) {
        item["status"] = json!(words);
    }
    // Not known to Seerr, unknown (1), deleted (7), or a series with seasons still missing (4):
    // a request asks for what isn't there yet.
    let requestable = match status {
        None | Some(1 | 7) => true,
        Some(4) => kind == Kind::Tv,
        _ => false,
    };
    if requestable {
        item["actions"] = json!([{ "id": "request", "label": "Request" }]);
    }
    item
}

/// Seerr's media status in words. 1 (unknown), 6 (blocklisted) and 7 (deleted) show none.
fn media_status(status: i64) -> Option<&'static str> {
    match status {
        2 => Some("Requested"),
        3 => Some("Processing"),
        4 => Some("Partially available"),
        5 => Some("Available"),
        _ => None,
    }
}

/// One route call: the settings, its language and its clock.
struct Call {
    base: String,
    api_key: String,
    language: String,
    started: Instant,
}

impl Call {
    fn new(request: &routes::Request) -> Answer<Self> {
        let s: Settings = settings().map_err(|e| {
            log::warn(&e);
            refuse(503, NOT_SET_UP)
        })?;
        let base = s.url.trim().trim_end_matches('/');
        if !(base.starts_with("http://") || base.starts_with("https://"))
            || s.api_key.trim().is_empty()
        {
            return Err(refuse(503, NOT_SET_UP));
        }
        Ok(Self {
            base: base.to_owned(),
            api_key: s.api_key.trim().to_owned(),
            language: language(request.header("accept-language")),
            started: Instant::now(),
        })
    }

    /// One request to Seerr's API (`path` below `/api/v1`), with the admin key, and acting as
    /// account `as_account` when given.
    fn send(
        &self,
        method: &str,
        path: &str,
        as_account: Option<i64>,
        body: Option<&Value>,
    ) -> Answer<http::Response> {
        if self.started.elapsed() >= FETCH_WINDOW {
            return Err(refuse(504, TOO_SLOW));
        }
        let mut headers = vec![
            ("x-api-key".to_owned(), self.api_key.clone()),
            ("accept".to_owned(), "application/json".to_owned()),
        ];
        if let Some(id) = as_account {
            headers.push(("x-api-user".to_owned(), id.to_string()));
        }
        if body.is_some() {
            headers.push(("content-type".to_owned(), "application/json".to_owned()));
        }
        http::send(&http::Request {
            method: method.into(),
            url: format!("{}/api/v1{path}", self.base),
            headers,
            body: body.map(|b| b.to_string().into_bytes()),
        })
        .map_err(|e| {
            log::warn(&format!("Seerr {method} {path}: {e}"));
            refuse(502, UNREACHABLE)
        })
    }

    /// GET `path` as the admin; anything but a 2xx JSON answer is a refusal.
    fn get(&self, path: &str) -> Answer<Value> {
        let response = self.send("GET", path, None, None)?;
        if !response.is_success() {
            return Err(failed(&response, path));
        }
        read(&response)
    }

    /// A title's name, year and poster, from the cache or Seerr's details.
    fn title(&self, kind: Kind, tmdb: u64) -> Answer<Title> {
        let key = format!("{}:{tmdb}:{}", kind.api(), self.language);
        if let Some(t) = TITLES.lock().unwrap().get(&key) {
            return Ok(t.clone());
        }
        let details = self.get(&format!(
            "/{}/{tmdb}?language={}",
            kind.api(),
            http::encode(&self.language)
        ))?;
        let t = Title::from(kind, &details).ok_or_else(|| refuse(502, UNREADABLE))?;
        let mut titles = TITLES.lock().unwrap();
        if titles.len() >= TITLES_MAX {
            titles.clear();
        }
        titles.insert(key, t.clone());
        Ok(t)
    }
}

fn read(response: &http::Response) -> Answer<Value> {
    response.json::<Value>().map_err(|e| {
        log::warn(&format!("Seerr: {e}"));
        refuse(502, UNREADABLE)
    })
}

/// A Seerr answer outside 2xx that has no meaning of its own here.
fn failed(response: &http::Response, path: &str) -> Refusal {
    log::warn(&format!(
        "Seerr answered HTTP {} for {path}",
        response.status
    ));
    match response.status {
        401 | 403 => refuse(502, KEY_REFUSED),
        status => refuse(
            502,
            format!("Seerr answered with an error (HTTP {status}). Try again later."),
        ),
    }
}

/// The first tag of `Accept-Language` (`de-DE` of `de-DE,de;q=0.9`), or `en`.
fn language(header: Option<&str>) -> String {
    header
        .and_then(|h| h.split(',').next())
        .map(|tag| tag.split(';').next().unwrap_or("").trim())
        .filter(|tag| {
            !tag.is_empty()
                && tag.len() <= 35
                && tag.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
        .unwrap_or("en")
        .to_owned()
}

fn text(v: &Value) -> Option<String> {
    v.as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

/// `GET /search?q=`: Seerr's movies and shows for the query (one page, 20 results).
fn search(call: &Call, request: &routes::Request) -> Answer<Value> {
    let q = request.query_param("q").unwrap_or_default();
    let q = q.trim();
    if q.is_empty() {
        return Ok(json!({ "items": [] }));
    }
    let found = call.get(&format!(
        "/search?query={}&page=1&language={}",
        http::encode(q),
        http::encode(&call.language)
    ))?;
    let items: Vec<Value> = found["results"]
        .as_array()
        .ok_or_else(|| refuse(502, UNREADABLE))?
        .iter()
        .filter_map(|r| {
            let kind = Kind::parse(r["mediaType"].as_str()?)?;
            let tmdb = r["id"].as_u64()?;
            let t = Title::from(kind, r)?;
            Some(item(kind, tmdb, &t, &r["mediaInfo"]))
        })
        .collect();
    Ok(json!({ "items": items }))
}

#[derive(Deserialize)]
struct Action {
    action: String,
    item: String,
}

/// `POST /search`: files a request as the caller's Seerr account.
fn request_title(call: &Call, request: &routes::Request) -> Answer<Value> {
    let action: Action = request
        .json()
        .map_err(|_| refuse(400, "The request to the Seerr plugin was malformed."))?;
    if action.action != "request" {
        return Err(refuse(400, "The Seerr plugin has no such action."));
    }
    let (kind, tmdb) = action
        .item
        .split_once('-')
        .and_then(|(kind, id)| {
            let id = id.parse::<u64>().ok().filter(|id| *id > 0)?;
            Some((Kind::parse(kind)?, id))
        })
        .ok_or_else(|| refuse(400, "The Seerr plugin doesn't know that title."))?;

    let account = account(call, &request.caller.username)?;
    let t = call.title(kind, tmdb)?;
    let mut body = json!({ "mediaType": kind.api(), "mediaId": tmdb });
    if kind == Kind::Tv {
        body["seasons"] = json!("all");
    }
    let response = call.send("POST", "/request", Some(account.id), Some(&body))?;
    let seerr_message = || {
        read(&response)
            .ok()
            .and_then(|v| text(&v["message"]))
            .unwrap_or_default()
    };
    let kind_plural = match kind {
        Kind::Movie => "movies",
        Kind::Tv => "series",
    };
    match response.status {
        201 | 200 => {
            let created = read(&response)?;
            let mut item = item(kind, tmdb, &t, &Value::Null);
            item.as_object_mut().unwrap().remove("actions");
            let status = created["media"]["status"]
                .as_i64()
                .and_then(media_status)
                .unwrap_or("Requested");
            item["status"] = json!(status);
            Ok(json!({ "message": format!("Requested {}", t.title), "item": item }))
        }
        // Seerr's answer when every season is already requested or available.
        202 => Err(refuse(
            409,
            format!(
                "Every season of {} is already requested or available.",
                t.title
            ),
        )),
        409 => Err(refuse(409, format!("{} is already requested.", t.title))),
        403 => {
            let message = seerr_message();
            let lower = message.to_lowercase();
            if lower.contains("quota") {
                Err(refuse(
                    403,
                    format!(
                        "You've reached your Seerr request limit for {kind_plural}. Try again later."
                    ),
                ))
            } else if lower.contains("blocklist") {
                Err(refuse(
                    403,
                    format!("Seerr doesn't take requests for {}.", t.title),
                ))
            } else if message.is_empty() {
                // Seerr's own sign-in check: the key, or an account gone since the lookup.
                ACCOUNTS.lock().unwrap().clear();
                Err(refuse(502, KEY_REFUSED))
            } else {
                Err(refuse(
                    403,
                    format!(
                        "Your Seerr account ({}) may not request {kind_plural}. An admin can give it the Request permission in Seerr.",
                        account.name
                    ),
                ))
            }
        }
        _ => Err(failed(&response, "/request")),
    }
}

#[derive(Clone)]
struct Account {
    id: i64,
    name: String,
}

/// The one Seerr account matching a TruckBed username: from the cache, or one lookup.
fn account(call: &Call, username: &str) -> Answer<Account> {
    let key = username.trim().to_lowercase();
    if let Some((account, at)) = ACCOUNTS.lock().unwrap().get(&key)
        && at.elapsed() < ACCOUNT_TTL
    {
        return Ok(account.clone());
    }
    let no_match = || {
        refuse(
            403,
            format!(
                "No Seerr account matches '{}'. An admin can fix this by giving your Seerr account the same name as your TruckBed username.",
                username.trim()
            ),
        )
    };
    if key.is_empty() {
        return Err(no_match());
    }
    // Seerr narrows the list to accounts whose username, email or Plex or Jellyfin name contains
    // `q` (ignoring case); the exact match is picked here.
    let found = call.get(&format!(
        "/user?take={USERS_TAKE}&skip=0&q={}",
        http::encode(&key)
    ))?;
    let users = found["results"]
        .as_array()
        .ok_or_else(|| refuse(502, UNREADABLE))?;
    let total = found["pageInfo"]["results"]
        .as_u64()
        .unwrap_or(users.len() as u64);
    let matches: Vec<&Value> = users
        .iter()
        .filter(|u| {
            [
                "username",
                "plexUsername",
                "jellyfinUsername",
                "displayName",
                "email",
            ]
            .iter()
            .any(|field| text(&u[*field]).is_some_and(|v| v.to_lowercase() == key))
        })
        .collect();
    match matches[..] {
        [_, _, ..] => Err(refuse(
            403,
            format!(
                "More than one Seerr account matches '{}', so TruckBed can't tell which one is yours. An admin can fix this by keeping that name on only one of them.",
                username.trim()
            ),
        )),
        // More accounts contain the name than one answer lists: one of the others could match.
        [] | [_] if total > users.len() as u64 => Err(refuse(
            502,
            format!(
                "Too many Seerr accounts have names containing '{}' to find yours.",
                username.trim()
            ),
        )),
        [user] => {
            let id = user["id"].as_i64().ok_or_else(|| refuse(502, UNREADABLE))?;
            let account = Account {
                id,
                name: text(&user["displayName"])
                    .or_else(|| text(&user["username"]))
                    .unwrap_or_else(|| username.trim().to_owned()),
            };
            ACCOUNTS
                .lock()
                .unwrap()
                .insert(key, (account.clone(), Instant::now()));
            Ok(account)
        }
        [] => Err(no_match()),
    }
}

/// A request's status in words, from Seerr's request status (1 pending, 2 approved,
/// 3 declined, 4 failed, 5 completed) and, once approved, its media's.
fn request_status(r: &Value) -> &'static str {
    let media = if r["is4k"].as_bool() == Some(true) {
        &r["media"]["status4k"]
    } else {
        &r["media"]["status"]
    };
    match r["status"].as_i64() {
        Some(1) => "Pending approval",
        Some(3) => "Declined",
        Some(4) => "Failed",
        _ => match media.as_i64() {
            Some(5) => "Available",
            Some(4) => "Partially available",
            Some(3) => "Processing",
            _ => "Approved",
        },
    }
}

/// `GET /requests?page=N`: the caller's own requests, newest first, `PAGE_SIZE` a page.
fn requests(call: &Call, request: &routes::Request) -> Answer<Value> {
    let page = request
        .query_param("page")
        .and_then(|p| p.parse::<u64>().ok())
        .unwrap_or(1)
        .clamp(1, 100_000);
    let account = match account(call, &request.caller.username) {
        Ok(account) => account,
        // No match, or several: an empty list that says why.
        Err(r) if r.status == 403 => {
            return Ok(
                json!({ "requests": [], "page": 1, "nextPage": null, "message": r.message }),
            );
        }
        Err(r) => return Err(r),
    };
    let list = call.get(&format!(
        "/user/{}/requests?take={PAGE_SIZE}&skip={}",
        account.id,
        (page - 1) * PAGE_SIZE
    ))?;
    let results = list["results"]
        .as_array()
        .ok_or_else(|| refuse(502, UNREADABLE))?;
    let mut out = Vec::new();
    // The first title that can't be loaded stops loading the rest (cached ones still show).
    let mut stopped: Option<Refusal> = None;
    for r in results {
        let (Some(kind), Some(tmdb)) = (
            r["type"].as_str().and_then(Kind::parse),
            r["media"]["tmdbId"].as_u64(),
        ) else {
            continue;
        };
        let key = format!("{}:{tmdb}:{}", kind.api(), call.language);
        let cached = TITLES.lock().unwrap().get(&key).cloned();
        let t = match cached {
            Some(t) => Some(t),
            None if stopped.is_none() => match call.title(kind, tmdb) {
                Ok(t) => Some(t),
                Err(r) => {
                    stopped = Some(r);
                    None
                }
            },
            None => None,
        };
        out.push(json!({
            "id": r["id"],
            "title": t.as_ref().map(|t| t.title.clone()),
            "year": t.as_ref().and_then(|t| t.year.clone()),
            "kind": kind.name(),
            "status": request_status(r),
            "requestedAt": r["createdAt"],
        }));
    }
    let pages = list["pageInfo"]["pages"].as_u64().unwrap_or(1);
    let mut answer = json!({
        "requests": out,
        "page": page,
        "nextPage": if page < pages { json!(page + 1) } else { Value::Null },
    });
    if let Some(r) = stopped {
        answer["message"] = json!(format!("Some titles couldn't be loaded. {}", r.message));
    }
    Ok(answer)
}

export_plugin!(Seerr);
