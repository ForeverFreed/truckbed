//! The API's extractors: axum's, refusing with an [`ApiError`] instead of plain text, so every
//! error a request can cause has the API's error body. Handlers use these, never axum's own.
//!
//! Nothing here logs what a request held: the messages of a refused body or query can quote
//! it, and it may be a password. They go back to the caller only.

use std::fmt;
use std::marker::PhantomData;

use axum::extract::path::ErrorKind;
use axum::extract::rejection::{BytesRejection, JsonRejection, PathRejection, QueryRejection};
use axum::extract::{FromRequest, FromRequestParts, MatchedPath, Request};
use axum::http::StatusCode;
use axum::http::request::Parts;
use axum::response::{IntoResponse, Response};
use serde::de::value::MapAccessDeserializer;
use serde::de::{DeserializeOwned, MapAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize};

use crate::error::ApiError;

/// A JSON body, of a request or of an answer. A request's is an object, refused with 400
/// `bad_request` when it isn't one or doesn't fit `T`, 413 `payload_too_large` over the
/// route's limit and 415 `unsupported_media_type` without a JSON `Content-Type`.
#[derive(Debug)]
pub struct Json<T>(pub T);

impl<T, S> FromRequest<S> for Json<T>
where
    T: DeserializeOwned,
    S: Send + Sync,
{
    type Rejection = ApiError;

    async fn from_request(req: Request, state: &S) -> Result<Self, Self::Rejection> {
        let axum::Json(Object(value)) = axum::Json::from_request(req, state).await?;
        Ok(Self(value))
    }
}

/// A `T` read from a JSON object only. serde also takes an array for a struct, as its fields
/// in order: `[]` would be a request with every default.
struct Object<T>(T);

impl<'de, T: Deserialize<'de>> Deserialize<'de> for Object<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct ObjectVisitor<T>(PhantomData<T>);

        impl<'de, T: Deserialize<'de>> Visitor<'de> for ObjectVisitor<T> {
            type Value = Object<T>;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("an object")
            }

            fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<Self::Value, A::Error> {
                T::deserialize(MapAccessDeserializer::new(map)).map(Object)
            }
        }

        deserializer.deserialize_map(ObjectVisitor(PhantomData))
    }
}

impl<T: Serialize> IntoResponse for Json<T> {
    fn into_response(self) -> Response {
        axum::Json(self.0).into_response()
    }
}

/// A request's body as it is: 413 `payload_too_large` over the route's limit.
#[derive(Debug)]
pub struct Bytes(pub axum::body::Bytes);

impl<S: Send + Sync> FromRequest<S> for Bytes {
    type Rejection = ApiError;

    async fn from_request(req: Request, state: &S) -> Result<Self, Self::Rejection> {
        Ok(Self(axum::body::Bytes::from_request(req, state).await?))
    }
}

/// The query's parameters: 400 `bad_request` when they don't fit `T`.
#[derive(Debug)]
pub struct Query<T>(pub T);

impl<T, S> FromRequestParts<S> for Query<T>
where
    T: DeserializeOwned,
    S: Send + Sync,
{
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let axum::extract::Query(value) =
            axum::extract::Query::from_request_parts(parts, state).await?;
        Ok(Self(value))
    }
}

/// The path's parameters. One that doesn't fit `T` (`/items/abc`) names nothing there is, so
/// it gets the 404 `not_found` an unknown id of the same route gets.
#[derive(Debug)]
pub struct Path<T>(pub T);

impl<T, S> FromRequestParts<S> for Path<T>
where
    T: DeserializeOwned + Send,
    S: Send + Sync,
{
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let refused = match axum::extract::Path::from_request_parts(parts, state).await {
            Ok(axum::extract::Path(value)) => return Ok(Self(value)),
            Err(refused) => refused,
        };
        match &refused {
            PathRejection::FailedToDeserializePathParams(e)
                if e.status() == StatusCode::BAD_REQUEST =>
            {
                let template = parts
                    .extensions
                    .get::<MatchedPath>()
                    .map_or("", MatchedPath::as_str);
                Err(ApiError::not_found(what_is_missing(template, e.kind())))
            }
            // The handler asks for parameters its route doesn't have.
            _ => Err(ApiError::internal(refused)),
        }
    }
}

/// What the refused parameter of the route `template` would have named, in the words the
/// route's handler uses for an unknown id.
fn what_is_missing(template: &str, refused: &ErrorKind) -> &'static str {
    let segments: Vec<&str> = template.split('/').collect();
    let mut params = (0..segments.len()).filter(|i| segments[*i].starts_with('{'));
    let at = match refused {
        ErrorKind::ParseErrorAtIndex { index, .. } => params.nth(*index),
        ErrorKind::ParseErrorAtKey { key, .. }
        | ErrorKind::DeserializeError { key, .. }
        | ErrorKind::InvalidUtf8InPathParam { key } => {
            params.find(|i| segments[*i].trim_matches(['{', '}', '*']) == key)
        }
        // The other kinds don't say which: a route's only parameter, or one of a fixed set of
        // names, which routes take last.
        _ => params.next_back(),
    };
    let Some((before, after)) = at.and_then(|at| {
        let before = *segments.get(at.checked_sub(1)?)?;
        Some((before, &segments[at + 1..]))
    }) else {
        return "endpoint";
    };
    match (before, after) {
        ("playlists", ["items", _, ..]) => "playlist entry",
        ("items", _) if segments.contains(&"playlists") => "playlist entry",
        ("users", ["avatar"]) => "profile picture",
        ("destinations", _) => "destination",
        ("files", _) => "file",
        ("history", _) => "history entry",
        ("http", _) => "plugin route",
        ("images", _) => "image",
        ("invites", _) => "invite",
        ("items", _) => "item",
        ("libraries", _) => "library",
        ("passkeys", _) => "passkey",
        ("playback", _) => "playback session",
        ("playlists", _) => "playlist",
        ("plugins", _) => "plugin",
        ("roles", _) => "role",
        ("sessions", _) => "session",
        ("settings", _) => "settings section",
        ("subtitles", _) => "subtitle",
        ("tasks", _) => "task",
        ("themes", _) => "theme",
        ("users", _) => "user",
        ("views", _) => "view",
        ("{session}", _) => "rendition",
        ("{rendition}", _) => "file",
        _ => "endpoint",
    }
}

/// The error for a body that was refused with `status`.
fn body_refused(status: StatusCode, message: String) -> ApiError {
    match status {
        StatusCode::PAYLOAD_TOO_LARGE => {
            ApiError::new(status, "payload_too_large", "the request body is too large")
        }
        StatusCode::UNSUPPORTED_MEDIA_TYPE => ApiError::new(
            status,
            "unsupported_media_type",
            "send the body as JSON, with `Content-Type: application/json`",
        ),
        _ => ApiError::bad_request(message),
    }
}

impl From<JsonRejection> for ApiError {
    fn from(e: JsonRejection) -> Self {
        body_refused(e.status(), e.body_text())
    }
}

impl From<BytesRejection> for ApiError {
    fn from(e: BytesRejection) -> Self {
        body_refused(e.status(), e.body_text())
    }
}

impl From<QueryRejection> for ApiError {
    fn from(e: QueryRejection) -> Self {
        ApiError::bad_request(e.body_text())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::extract::DefaultBodyLimit;
    use axum::routing::{get, post};
    use axum::{RequestExt, Router};
    use http_body_util::BodyExt;
    use tower::ServiceExt;
    use truckbed_core::ApiErrorBody;

    #[derive(Debug, Default, Deserialize, PartialEq)]
    #[serde(default, deny_unknown_fields)]
    struct Login {
        name: String,
        tries: u8,
    }

    async fn json(content_type: &str, body: &str) -> Result<Login, (StatusCode, ApiErrorBody)> {
        let request = Request::builder()
            .header("content-type", content_type)
            .body(Body::from(body.to_owned()))
            .unwrap();
        match request.extract::<Json<Login>, _>().await {
            Ok(Json(login)) => Ok(login),
            Err(e) => Err(answer(e.into_response()).await),
        }
    }

    async fn answer(response: Response) -> (StatusCode, ApiErrorBody) {
        let status = response.status();
        let body = response.into_body().collect().await.unwrap().to_bytes();
        (status, serde_json::from_slice(&body).unwrap())
    }

    #[tokio::test]
    async fn a_json_body_is_an_object_that_fits() {
        let sam = Login {
            name: "sam".into(),
            tries: 2,
        };
        let sent = r#"{"name": "sam", "tries": 2}"#;
        assert_eq!(json("application/json", sent).await.unwrap(), sam);
        let with_charset = "application/json; charset=utf-8";
        assert_eq!(json(with_charset, sent).await.unwrap(), sam);
        assert_eq!(
            json("application/json", "{}").await.unwrap(),
            Login::default()
        );
        for (body, says) in [
            (r#"{"tries": "many"}"#, "tries: invalid type"),
            (r#"{"nmae": "sam"}"#, "unknown field `nmae`"),
            ("[]", "invalid type: sequence, expected an object"),
            (
                r#"["sam", 2]"#,
                "invalid type: sequence, expected an object",
            ),
            ("null", "invalid type: null, expected an object"),
            (r#"{"name": "#, "EOF while parsing"),
            ("", "EOF while parsing"),
            ("{} {}", "trailing characters"),
        ] {
            let (status, error) = json("application/json", body).await.unwrap_err();
            assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
            assert_eq!(error.code, "bad_request", "{body}");
            assert!(error.message.contains(says), "{body}: {}", error.message);
        }
        let (status, error) = json("text/plain", sent).await.unwrap_err();
        assert_eq!(status, StatusCode::UNSUPPORTED_MEDIA_TYPE);
        assert_eq!(error.code, "unsupported_media_type");
    }

    #[tokio::test]
    async fn a_body_is_taken_up_to_the_routes_limit() {
        let app = Router::new()
            .route("/json", post(async |_: Json<Login>| ()))
            .route("/raw", post(async |_: Bytes| ()))
            .layer(DefaultBodyLimit::max(64));
        let send = async |path: &str, len: usize| {
            let request = Request::post(path)
                .header("content-type", "application/json")
                .body(Body::from(format!("{:<len$}", "{}")))
                .unwrap();
            app.clone().oneshot(request).await.unwrap()
        };
        for path in ["/json", "/raw"] {
            assert_eq!(send(path, 64).await.status(), StatusCode::OK, "{path}");
            let (status, error) = answer(send(path, 65).await).await;
            assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE, "{path}");
            assert_eq!(error.code, "payload_too_large", "{path}");
        }
    }

    #[tokio::test]
    async fn a_path_that_names_nothing_is_a_404() {
        async fn one(_: Path<i64>) {}
        async fn two(_: Path<(i64, i64)>) {}
        let app = Router::new()
            .route("/items/{id}", get(one))
            .route("/users/{id}/history/{entry}", get(two))
            .route("/playlists/{id}/items/{item}", get(two))
            .route("/unheard-of/{id}", get(one))
            // The handler reads two parameters and the route has one.
            .route("/roles/{id}", get(two));
        let send = async |uri: &str| {
            let request = Request::get(uri).body(Body::empty()).unwrap();
            answer(app.clone().oneshot(request).await.unwrap()).await
        };
        for (uri, message) in [
            ("/items/abc", "item not found"),
            ("/items/99999999999999999999", "item not found"),
            ("/items/%FF", "item not found"),
            ("/users/abc/history/1", "user not found"),
            ("/users/1/history/abc", "history entry not found"),
            ("/users/1/history/%FF", "history entry not found"),
            ("/playlists/abc/items/1", "playlist entry not found"),
            ("/unheard-of/abc", "endpoint not found"),
        ] {
            let (status, error) = send(uri).await;
            assert_eq!(status, StatusCode::NOT_FOUND, "{uri}");
            assert_eq!((&*error.code, &*error.message), ("not_found", message));
        }
        let (status, _) = send("/roles/1").await;
        assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    }
}
