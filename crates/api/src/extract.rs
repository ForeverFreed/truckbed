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
/// `bad_request` when it isn't one, doesn't fit `T` or has a field `T` doesn't define, 413
/// `payload_too_large` over the route's limit and 415 `unsupported_media_type` without a JSON
/// `Content-Type`.
///
/// An unknown field is refused here and not by `deny_unknown_fields` on every type, because some
/// of the types are stored too, and a stored document is still read when it has a field its
/// type lost. Everything in a [`serde_json::Value`] or a map is known: a handler that takes one
/// answers for what is in it. serde reads a type with `flatten`, and an untagged or internally
/// tagged enum, from a copy of the body in which unknown fields can't be told, so no request
/// has one (`tests/api/unknown_fields.rs` sends every object of every request such a field).
#[derive(Debug)]
pub struct Json<T>(pub T);

impl<T, S> FromRequest<S> for Json<T>
where
    T: DeserializeOwned,
    S: Send + Sync,
{
    type Rejection = ApiError;

    async fn from_request(req: Request, state: &S) -> Result<Self, Self::Rejection> {
        let axum::Json(Object { value, unknown }) = axum::Json::from_request(req, state).await?;
        match unknown {
            None => Ok(Self(value)),
            Some(field) => Err(ApiError::bad_request(format!(
                "unknown field `{field}`: this request doesn't take it"
            ))),
        }
    }
}

/// A `T` read from a JSON object only. serde also takes an array for a struct, as its fields
/// in order: `[]` would be a request with every default.
struct Object<T> {
    value: T,
    /// The path of the first field `T` doesn't define.
    unknown: Option<String>,
}

impl<'de, T: Deserialize<'de>> Deserialize<'de> for Object<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct ObjectVisitor<T>(PhantomData<T>);

        impl<'de, T: Deserialize<'de>> Visitor<'de> for ObjectVisitor<T> {
            type Value = Object<T>;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("an object")
            }

            fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<Self::Value, A::Error> {
                let mut unknown = None;
                let value = serde_ignored::deserialize(MapAccessDeserializer::new(map), |path| {
                    unknown.get_or_insert_with(|| path_text(&path));
                })?;
                Ok(Object { value, unknown })
            }
        }

        deserializer.deserialize_map(ObjectVisitor(PhantomData))
    }
}

/// A field's path as serde's own messages write it: `query.filter.rules[0].field`.
fn path_text(path: &serde_ignored::Path<'_>) -> String {
    use serde_ignored::Path;
    match path {
        Path::Root => String::new(),
        Path::Seq { parent, index } => format!("{}[{index}]", path_text(parent)),
        Path::Map { parent, key } => match path_text(parent) {
            parent if parent.is_empty() => key.clone(),
            parent => format!("{parent}.{key}"),
        },
        Path::Some { parent }
        | Path::NewtypeStruct { parent }
        | Path::NewtypeVariant { parent } => path_text(parent),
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
    use std::collections::BTreeMap;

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

    async fn json<T: DeserializeOwned + 'static>(
        content_type: &str,
        body: &str,
    ) -> Result<T, (StatusCode, ApiErrorBody)> {
        let request = Request::builder()
            .header("content-type", content_type)
            .body(Body::from(body.to_owned()))
            .unwrap();
        match request.extract::<Json<T>, _>().await {
            Ok(Json(value)) => Ok(value),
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
        assert_eq!(json::<Login>("application/json", sent).await.unwrap(), sam);
        let with_charset = "application/json; charset=utf-8";
        assert_eq!(json::<Login>(with_charset, sent).await.unwrap(), sam);
        assert_eq!(
            json::<Login>("application/json", "{}").await.unwrap(),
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
            let refused = json::<Login>("application/json", body).await;
            let (status, error) = refused.unwrap_err();
            assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
            assert_eq!(error.code, "bad_request", "{body}");
            assert!(error.message.contains(says), "{body}: {}", error.message);
        }
        let (status, error) = json::<Login>("text/plain", sent).await.unwrap_err();
        assert_eq!(status, StatusCode::UNSUPPORTED_MEDIA_TYPE);
        assert_eq!(error.code, "unsupported_media_type");
    }

    #[derive(Debug, Default, Deserialize)]
    #[serde(default)]
    struct Search {
        query: Option<Box<Search>>,
        rules: Vec<Search>,
        by_name: BTreeMap<String, Search>,
        anything: serde_json::Value,
        text: Text,
    }

    #[derive(Debug, Default, Deserialize)]
    struct Text(String);

    /// None of these types refuses unknown fields itself: the extractor does, by the path of
    /// the first one. What a value or a map holds is nobody's unknown field.
    #[tokio::test]
    async fn a_field_the_type_does_not_define_is_refused_by_its_path() {
        for (body, path) in [
            (r#"{"nope": 1}"#, "nope"),
            (r#"{"text": "x", "nope": {"deep": []}, "other": 1}"#, "nope"),
            (r#"{"query": {"nope": null}}"#, "query.nope"),
            (
                r#"{"query": {"rules": [{}, {"nope": 1}]}, "nope": 1}"#,
                "query.rules[1].nope",
            ),
            (r#"{"by_name": {"a": {"nope": 1}}}"#, "by_name.a.nope"),
        ] {
            let (status, error) = json::<Search>("application/json", body).await.unwrap_err();
            assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
            assert_eq!(error.code, "bad_request", "{body}");
            let message = format!("unknown field `{path}`: this request doesn't take it");
            assert_eq!(error.message, message, "{body}");
        }
        let free = r#"{"anything": {"nope": {"nope": 1}}, "by_name": {"nope": {}}, "text": "x"}"#;
        let search: Search = json("application/json", free).await.unwrap();
        assert_eq!(search.anything["nope"]["nope"], 1);
        assert!(search.by_name.contains_key("nope"));
        assert_eq!(search.text.0, "x");
        assert!(search.query.is_none() && search.rules.is_empty());
        let map: serde_json::Map<String, serde_json::Value> =
            json("application/json", free).await.unwrap();
        assert_eq!(map.len(), 3);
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
