//! A small client for The Movie Database (TMDB) API v3.
//!
//! Accepts either a v3 API key (sent as `api_key`) or a v4 read-access token (sent as a
//! bearer token). Requests are limited to a few in flight and retried on HTTP 429.

use std::sync::Arc;
use std::time::Duration;

use serde::Deserialize;
use serde::de::DeserializeOwned;
use tokio::sync::Semaphore;

pub const DEFAULT_API_URL: &str = "https://api.themoviedb.org/3";
pub const DEFAULT_IMAGE_URL: &str = "https://image.tmdb.org/t/p";

#[derive(Debug, thiserror::Error)]
pub enum TmdbError {
    #[error("TMDB request failed: {0}")]
    Http(reqwest::Error),
    #[error("TMDB rejected the API key (HTTP 401)")]
    Unauthorized,
    #[error("TMDB returned HTTP {0}")]
    Status(u16),
}

impl TmdbError {
    /// Whether TMDB didn't answer at all: no connection, or none that lasted.
    pub fn is_unreachable(&self) -> bool {
        matches!(self, Self::Http(e) if !e.is_decode())
    }
}

impl From<reqwest::Error> for TmdbError {
    /// Without the URL, which holds a v3 key: errors are logged.
    fn from(e: reqwest::Error) -> Self {
        Self::Http(e.without_url())
    }
}

#[derive(Debug, Clone)]
pub struct TmdbClient {
    http: reqwest::Client,
    api_url: String,
    image_url: String,
    key: String,
    language: String,
    permits: Arc<Semaphore>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Page<T> {
    #[serde(default = "Vec::new")]
    pub results: Vec<T>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct MovieResult {
    pub id: i64,
    pub title: String,
    pub original_title: Option<String>,
    pub release_date: Option<String>,
    pub overview: Option<String>,
    pub poster_path: Option<String>,
    #[serde(default)]
    pub popularity: f64,
}

#[derive(Debug, Clone, Deserialize)]
pub struct TvResult {
    pub id: i64,
    pub name: String,
    pub original_name: Option<String>,
    pub first_air_date: Option<String>,
    pub overview: Option<String>,
    pub poster_path: Option<String>,
    #[serde(default)]
    pub popularity: f64,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Named {
    pub name: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct MovieDetails {
    pub id: i64,
    pub title: Option<String>,
    pub original_title: Option<String>,
    pub overview: Option<String>,
    pub tagline: Option<String>,
    pub release_date: Option<String>,
    pub runtime: Option<i64>,
    pub vote_average: Option<f64>,
    #[serde(default)]
    pub genres: Vec<Named>,
    #[serde(default)]
    pub production_companies: Vec<Named>,
    pub imdb_id: Option<String>,
    pub poster_path: Option<String>,
    pub backdrop_path: Option<String>,
    pub release_dates: Option<ReleaseDates>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ReleaseDates {
    #[serde(default)]
    pub results: Vec<CountryReleases>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct CountryReleases {
    pub iso_3166_1: String,
    #[serde(default)]
    pub release_dates: Vec<Certification>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Certification {
    #[serde(default)]
    pub certification: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct TvDetails {
    pub id: i64,
    pub name: Option<String>,
    pub original_name: Option<String>,
    pub overview: Option<String>,
    pub tagline: Option<String>,
    pub first_air_date: Option<String>,
    #[serde(default)]
    pub episode_run_time: Vec<i64>,
    pub vote_average: Option<f64>,
    #[serde(default)]
    pub genres: Vec<Named>,
    #[serde(default)]
    pub networks: Vec<Named>,
    pub poster_path: Option<String>,
    pub backdrop_path: Option<String>,
    pub content_ratings: Option<ContentRatings>,
    pub external_ids: Option<ExternalIds>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ContentRatings {
    #[serde(default)]
    pub results: Vec<ContentRating>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ContentRating {
    pub iso_3166_1: String,
    #[serde(default)]
    pub rating: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ExternalIds {
    pub imdb_id: Option<String>,
    pub tvdb_id: Option<i64>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SeasonDetails {
    pub name: Option<String>,
    pub overview: Option<String>,
    pub air_date: Option<String>,
    pub poster_path: Option<String>,
    #[serde(default)]
    pub episodes: Vec<EpisodeDetails>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct EpisodeDetails {
    pub episode_number: i32,
    pub name: Option<String>,
    pub overview: Option<String>,
    pub air_date: Option<String>,
    pub runtime: Option<i64>,
    pub still_path: Option<String>,
    pub vote_average: Option<f64>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct FindResults {
    #[serde(default)]
    pub movie_results: Vec<MovieResult>,
    #[serde(default)]
    pub tv_results: Vec<TvResult>,
}

impl TmdbClient {
    pub fn new(key: impl Into<String>, language: impl Into<String>) -> Self {
        Self::with_urls(key, language, DEFAULT_API_URL, DEFAULT_IMAGE_URL)
    }

    pub fn with_urls(
        key: impl Into<String>,
        language: impl Into<String>,
        api_url: impl Into<String>,
        image_url: impl Into<String>,
    ) -> Self {
        let http = reqwest::Client::builder()
            .user_agent(concat!("TruckBed/", env!("CARGO_PKG_VERSION")))
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(30))
            .build()
            .expect("HTTP client");
        Self {
            http,
            api_url: api_url.into().trim_end_matches('/').to_owned(),
            image_url: image_url.into().trim_end_matches('/').to_owned(),
            key: key.into(),
            language: language.into(),
            permits: Arc::new(Semaphore::new(4)),
        }
    }

    /// Region part of the language (`en-US` → `US`), used for age certifications.
    pub fn country(&self) -> &str {
        self.language.split('-').nth(1).unwrap_or("US")
    }

    fn is_bearer(&self) -> bool {
        // v4 read-access tokens are JWTs; v3 keys are 32 hex characters.
        self.key.len() > 40 && self.key.contains('.')
    }

    async fn get<T: DeserializeOwned>(
        &self,
        path: &str,
        query: &[(&str, String)],
    ) -> Result<T, TmdbError> {
        let _permit = self.permits.acquire().await.expect("semaphore open");
        let mut attempt = 0;
        loop {
            let mut request = self
                .http
                .get(format!("{}{path}", self.api_url))
                .query(&[("language", self.language.as_str())])
                .query(query);
            request = if self.is_bearer() {
                request.bearer_auth(&self.key)
            } else {
                request.query(&[("api_key", self.key.as_str())])
            };
            let response = request.send().await?;
            let status = response.status();
            if status.as_u16() == 429 && attempt < 3 {
                let wait = response
                    .headers()
                    .get("retry-after")
                    .and_then(|v| v.to_str().ok())
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(1u64);
                tokio::time::sleep(Duration::from_secs(wait.min(10))).await;
                attempt += 1;
                continue;
            }
            if status.as_u16() == 401 {
                return Err(TmdbError::Unauthorized);
            }
            if !status.is_success() {
                return Err(TmdbError::Status(status.as_u16()));
            }
            return Ok(response.json().await?);
        }
    }

    pub async fn search_movie(
        &self,
        title: &str,
        year: Option<i32>,
    ) -> Result<Vec<MovieResult>, TmdbError> {
        let mut query = vec![
            ("query", title.to_owned()),
            ("include_adult", "false".into()),
        ];
        if let Some(year) = year {
            query.push(("year", year.to_string()));
        }
        Ok(self
            .get::<Page<MovieResult>>("/search/movie", &query)
            .await?
            .results)
    }

    pub async fn search_tv(
        &self,
        title: &str,
        year: Option<i32>,
    ) -> Result<Vec<TvResult>, TmdbError> {
        let mut query = vec![
            ("query", title.to_owned()),
            ("include_adult", "false".into()),
        ];
        if let Some(year) = year {
            query.push(("first_air_date_year", year.to_string()));
        }
        Ok(self
            .get::<Page<TvResult>>("/search/tv", &query)
            .await?
            .results)
    }

    /// What TMDB has for an id at another site. `source` is TMDB's name for the site:
    /// `imdb_id`, or `tvdb_id`, by which it finds series but no movies.
    pub async fn find(&self, id: &str, source: &str) -> Result<FindResults, TmdbError> {
        self.get(
            &format!("/find/{id}"),
            &[("external_source", source.to_owned())],
        )
        .await
    }

    pub async fn movie(&self, id: i64) -> Result<MovieDetails, TmdbError> {
        self.get(
            &format!("/movie/{id}"),
            &[("append_to_response", "release_dates".into())],
        )
        .await
    }

    pub async fn tv(&self, id: i64) -> Result<TvDetails, TmdbError> {
        self.get(
            &format!("/tv/{id}"),
            &[("append_to_response", "content_ratings,external_ids".into())],
        )
        .await
    }

    pub async fn season(&self, tv_id: i64, season: i32) -> Result<SeasonDetails, TmdbError> {
        self.get(&format!("/tv/{tv_id}/season/{season}"), &[]).await
    }

    /// Full URL of an image path at a given size (`w780`, `w1280`, `original`).
    pub fn image_url(&self, path: &str, size: &str) -> String {
        format!("{}/{size}{path}", self.image_url)
    }

    /// Downloads an image (full body in memory; posters are a few hundred KB).
    pub async fn download(&self, url: &str) -> Result<Vec<u8>, TmdbError> {
        let _permit = self.permits.acquire().await.expect("semaphore open");
        let response = self.http.get(url).send().await?;
        if !response.status().is_success() {
            return Err(TmdbError::Status(response.status().as_u16()));
        }
        Ok(response.bytes().await?.to_vec())
    }
}

/// The year part of a `YYYY-MM-DD` date.
pub fn year_of(date: Option<&str>) -> Option<i32> {
    date.and_then(|d| d.get(..4)).and_then(|y| y.parse().ok())
}

fn normalize(title: &str) -> String {
    title
        .chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// Picks the best search result: exact title + year, then year within one, then title,
/// then the most popular. Returns `None` when nothing is a plausible match.
pub fn best_match<'a, T>(
    results: &'a [T],
    title: &str,
    year: Option<i32>,
    fields: impl Fn(&T) -> (&str, Option<&str>, Option<&str>, f64),
) -> Option<&'a T> {
    let wanted = normalize(title);
    let score = |r: &T| {
        let (name, original, date, popularity) = fields(r);
        let title_match =
            normalize(name) == wanted || original.is_some_and(|o| normalize(o) == wanted);
        let result_year = year_of(date);
        let year_score = match (year, result_year) {
            (Some(a), Some(b)) if a == b => 2,
            (Some(a), Some(b)) if (a - b).abs() == 1 => 1,
            (Some(_), _) => 0,
            (None, _) => 1,
        };
        (
            u8::from(title_match) * 4 + year_score,
            (popularity * 1000.0) as i64,
        )
    };
    let best = results.iter().max_by_key(|r| score(r))?;
    let (s, _) = score(best);
    // With a year: need at least a near-year match. Without: take TMDB's ranking.
    (year.is_none() || s >= 1).then_some(best)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn movie(id: i64, title: &str, date: &str, popularity: f64) -> MovieResult {
        MovieResult {
            id,
            title: title.into(),
            original_title: None,
            release_date: Some(date.into()),
            overview: None,
            poster_path: None,
            popularity,
        }
    }

    #[test]
    fn best_match_prefers_title_and_year() {
        fn fields(m: &MovieResult) -> (&str, Option<&str>, Option<&str>, f64) {
            (
                m.title.as_str(),
                m.original_title.as_deref(),
                m.release_date.as_deref(),
                m.popularity,
            )
        }
        let results = vec![
            movie(1, "Alien Resurrection", "1997-11-12", 90.0),
            movie(2, "Alien", "1979-05-25", 50.0),
            movie(3, "Alien", "2023-01-01", 10.0),
        ];
        assert_eq!(
            best_match(&results, "Alien", Some(1979), fields)
                .unwrap()
                .id,
            2
        );
        assert_eq!(
            best_match(&results, "Alien", Some(2023), fields)
                .unwrap()
                .id,
            3
        );
        assert_eq!(
            best_match(&results, "alien!", None, fields).unwrap().id,
            2,
            "popularity breaks ties"
        );
        assert!(best_match(&results, "Heat", Some(1950), fields).is_none());
        assert!(best_match::<MovieResult>(&[], "x", None, fields).is_none());
    }

    /// A v3 key is part of the URL, and errors end up in the log.
    #[tokio::test]
    async fn errors_do_not_name_the_key() {
        const KEY: &str = "0123456789abcdef0123456789abcdef";
        let server = wiremock::MockServer::start().await;
        wiremock::Mock::given(wiremock::matchers::query_param("api_key", KEY))
            .respond_with(wiremock::ResponseTemplate::new(200).set_body_string("no JSON"))
            .mount(&server)
            .await;
        // A port nothing listens on.
        let closed = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap();
        for url in [server.uri(), format!("http://{closed}")] {
            let client = TmdbClient::with_urls(KEY, "en-US", &url, &url);
            let e = client.movie(1).await.unwrap_err();
            assert!(matches!(e, TmdbError::Http(_)), "{e}");
            let text = format!("{e} {e:?}");
            assert!(!text.contains(KEY), "{text}");
        }
    }

    #[test]
    fn auth_style_depends_on_key_shape() {
        assert!(!TmdbClient::new("0123456789abcdef0123456789abcdef", "en-US").is_bearer());
        // Shaped like a v4 JWT (three dot-separated parts), built at runtime.
        let jwt = format!("{}.{}.{}", "h".repeat(20), "p".repeat(30), "s".repeat(20));
        assert!(TmdbClient::new(jwt, "en-US").is_bearer());
        assert_eq!(TmdbClient::new("k", "de-DE").country(), "DE");
    }
}
