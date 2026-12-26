//! API errors: a status code plus a stable, machine-readable code.

use axum::Json;
use axum::http::{HeaderName, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use truckbed_core::ApiErrorBody;

#[derive(Debug)]
pub struct ApiError {
    status: StatusCode,
    body: ApiErrorBody,
    retry_after: Option<u64>,
    /// Sent beside the body's own: see [`Self::with_header`].
    headers: Vec<(HeaderName, HeaderValue)>,
}

pub type ApiResult<T> = Result<T, ApiError>;

impl ApiError {
    pub fn new(status: StatusCode, code: &str, message: impl Into<String>) -> Self {
        Self {
            status,
            body: ApiErrorBody {
                code: code.to_owned(),
                message: message.into(),
            },
            retry_after: None,
            headers: Vec::new(),
        }
    }

    /// The error, answered with this header too.
    pub fn with_header(mut self, name: HeaderName, value: HeaderValue) -> Self {
        self.headers.push((name, value));
        self
    }

    /// The machine-readable code, e.g. `not_found`.
    pub fn code(&self) -> &str {
        &self.body.code
    }

    pub fn message(&self) -> &str {
        &self.body.message
    }

    pub fn not_found(what: &str) -> Self {
        Self::new(
            StatusCode::NOT_FOUND,
            "not_found",
            format!("{what} not found"),
        )
    }

    pub fn bad_request(message: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, "bad_request", message)
    }

    pub fn unauthorized() -> Self {
        Self::new(StatusCode::UNAUTHORIZED, "unauthorized", "sign in required")
    }

    pub fn forbidden(message: impl Into<String>) -> Self {
        Self::new(StatusCode::FORBIDDEN, "forbidden", message)
    }

    pub fn conflict(message: impl Into<String>) -> Self {
        Self::new(StatusCode::CONFLICT, "conflict", message)
    }

    pub fn too_many_requests(retry_after_secs: u64) -> Self {
        let mut e = Self::new(
            StatusCode::TOO_MANY_REQUESTS,
            "too_many_requests",
            format!("too many attempts; try again in {retry_after_secs}s"),
        );
        e.retry_after = Some(retry_after_secs);
        e
    }

    pub fn unavailable(message: impl Into<String>, retry_after_secs: u64) -> Self {
        let mut e = Self::new(StatusCode::SERVICE_UNAVAILABLE, "unavailable", message);
        e.retry_after = Some(retry_after_secs);
        e
    }

    pub fn internal(error: impl std::fmt::Display) -> Self {
        tracing::error!("internal error: {error}");
        Self::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "internal",
            "internal server error; see the server log",
        )
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let mut response = (self.status, Json(self.body)).into_response();
        response.headers_mut().extend(self.headers);
        if let Some(secs) = self.retry_after
            && let Ok(v) = HeaderValue::from_str(&secs.to_string())
        {
            response.headers_mut().insert(header::RETRY_AFTER, v);
        }
        response
    }
}

impl From<truckbed_transcode::SessionError> for ApiError {
    fn from(e: truckbed_transcode::SessionError) -> Self {
        use truckbed_transcode::SessionError as E;
        match e {
            E::NotFound => ApiError::not_found("playback session"),
            E::NoSuchSegment => ApiError::not_found("segment"),
            E::Busy(..) | E::UserBusy(_) => ApiError::unavailable(e.to_string(), 30),
            // Players retry segment requests that fail with 503.
            E::Timeout => ApiError::unavailable(e.to_string(), 1),
            E::Failed(_) => ApiError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                "transcode_failed",
                e.to_string(),
            ),
            E::Spawn { .. } | E::Io(_) => ApiError::internal(e),
        }
    }
}

impl From<truckbed_transcode::decision::DecisionError> for ApiError {
    fn from(e: truckbed_transcode::decision::DecisionError) -> Self {
        ApiError::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "cannot_play",
            e.to_string(),
        )
    }
}

impl From<truckbed_db::DbError> for ApiError {
    fn from(e: truckbed_db::DbError) -> Self {
        use truckbed_db::Refusal as R;
        match e {
            // The database layer names what is taken.
            truckbed_db::DbError::Conflict(_) => ApiError::conflict(e.to_string()),
            // A raw constraint message names tables and columns: log it, answer plainly.
            e if e.is_unique_violation() => {
                tracing::info!("unique constraint violated: {e}");
                ApiError::conflict("already exists")
            }
            truckbed_db::DbError::Refused(refusal) => match refusal {
                R::RoleNotFound | R::UnknownLibrary(_) | R::FullAccessRole | R::UnknownTheme(_) => {
                    ApiError::bad_request(refusal.to_string())
                }
                R::Escalation(_) => ApiError::forbidden(refusal.to_string()),
                R::LastAdmin | R::BuiltinRole | R::AdminRoleFixed | R::RoleInUse => {
                    ApiError::conflict(refusal.to_string())
                }
                R::UsernameTaken => {
                    ApiError::new(StatusCode::CONFLICT, "username_taken", refusal.to_string())
                }
                R::EmailTaken => {
                    ApiError::new(StatusCode::CONFLICT, "email_taken", refusal.to_string())
                }
                R::TooManyThemes => {
                    ApiError::new(StatusCode::CONFLICT, "theme_limit", refusal.to_string())
                }
                R::TooManyPlaylists => {
                    ApiError::new(StatusCode::CONFLICT, "playlist_limit", refusal.to_string())
                }
                R::PlaylistFull => {
                    ApiError::new(StatusCode::CONFLICT, "playlist_full", refusal.to_string())
                }
                R::TooManyDestinations => ApiError::new(
                    StatusCode::CONFLICT,
                    "destination_limit",
                    refusal.to_string(),
                ),
                R::InviteUnusable => {
                    ApiError::new(StatusCode::NOT_FOUND, "invite_invalid", refusal.to_string())
                }
            },
            e => ApiError::internal(e),
        }
    }
}

impl From<truckbed_auth::AuthError> for ApiError {
    fn from(e: truckbed_auth::AuthError) -> Self {
        match e {
            truckbed_auth::AuthError::Db(e) => e.into(),
            other => ApiError::internal(other),
        }
    }
}

impl From<truckbed_metadata::MatchError> for ApiError {
    fn from(e: truckbed_metadata::MatchError) -> Self {
        use truckbed_metadata::MatchError as E;
        /// Seconds after which a provider or a title that is busy is worth another try.
        const AGAIN: u64 = 10;
        match e {
            E::NotATitle => ApiError::bad_request(
                "Only movies and series have a match; seasons and episodes follow their series.",
            ),
            E::Gone => ApiError::not_found("item"),
            E::Off => ApiError::new(
                StatusCode::CONFLICT,
                "metadata_off",
                "The built-in metadata provider is turned off in the server's settings.",
            ),
            E::NoSuchEntry => ApiError::new(
                StatusCode::UNPROCESSABLE_ENTITY,
                "entry_not_found",
                "The metadata provider has no such entry.",
            ),
            E::KeyRefused => ApiError::new(
                StatusCode::BAD_GATEWAY,
                "provider_key_refused",
                "The metadata provider refuses the server's API key.",
            ),
            E::Unavailable => ApiError {
                retry_after: Some(AGAIN),
                ..ApiError::new(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "provider_unavailable",
                    "The metadata provider can't be reached or is busy. Try again in a moment.",
                )
            },
            E::Busy => ApiError::unavailable(
                "This title is being refreshed right now. Try again in a moment.",
                AGAIN,
            ),
            E::Db(e) => e.into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use truckbed_db::{Db, DbError, sqlx};

    #[tokio::test]
    async fn unique_violations_keep_table_names_out_of_the_answer() {
        let db = Db::in_memory().await.unwrap();
        sqlx::query("CREATE TEMP TABLE secret_table (secret_column TEXT UNIQUE)")
            .execute(db.pool())
            .await
            .unwrap();
        let insert = || {
            sqlx::query("INSERT INTO secret_table (secret_column) VALUES ('x')").execute(db.pool())
        };
        insert().await.unwrap();
        let raw = DbError::from(insert().await.unwrap_err());
        assert!(raw.is_unique_violation(), "{raw}");
        let error = ApiError::from(raw);
        assert_eq!(error.status, StatusCode::CONFLICT);
        assert_eq!(error.code(), "conflict");
        assert_eq!(error.message(), "already exists");

        let named = ApiError::from(DbError::Conflict("role name `Kids`".into()));
        assert_eq!(named.status, StatusCode::CONFLICT);
        assert_eq!(named.message(), "already exists: role name `Kids`");
    }
}
