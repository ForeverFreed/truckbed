//! The MyFlix HTTP API.
//!
//! Routes are declared with `utoipa` annotations, and the OpenAPI document is built from
//! the same router, so the spec can't drift from the code. `openapi.json` at the repo root
//! is generated from [`openapi`], and every client is generated from that file.
//!
//! Conventions:
//! * versioned routes live under `/api/v1`; `/health` is unversioned (it's for orchestrators);
//! * JSON bodies use `camelCase`;
//! * errors are `{ "code": "...", "message": "..." }` ([`ApiErrorBody`]) with a matching status.

use std::sync::Arc;

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::any;
use axum::{Json, Router};
use myflix_core::{ApiErrorBody, Health, HealthStatus, ServerInfo};
use utoipa::OpenApi;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

/// Shared state handed to every handler.
#[derive(Debug, Clone)]
pub struct AppState {
    inner: Arc<AppStateInner>,
}

#[derive(Debug)]
struct AppStateInner {
    server_name: String,
}

impl AppState {
    pub fn new(server_name: impl Into<String>) -> Self {
        Self {
            inner: Arc::new(AppStateInner {
                server_name: server_name.into(),
            }),
        }
    }
}

#[derive(OpenApi)]
#[openapi(
    info(
        title = "MyFlix API",
        description = "HTTP API of the MyFlix media server. Generated from the server code.",
        license(name = "GPL-3.0-or-later", identifier = "GPL-3.0-or-later"),
    ),
    tags(
        (name = "system", description = "Server status and information"),
    ),
    components(schemas(ApiErrorBody)),
)]
struct ApiDoc;

fn api_router() -> OpenApiRouter<AppState> {
    OpenApiRouter::with_openapi(ApiDoc::openapi())
        .routes(routes!(health))
        .nest(
            "/api/v1",
            OpenApiRouter::new()
                .routes(routes!(system_info))
                .routes(routes!(openapi_json)),
        )
}

/// The API router, without UI serving or middleware. Unknown `/api/...` paths get a JSON
/// 404; everything else is left to the caller's fallback (the web UI).
pub fn router(state: AppState) -> Router {
    let (router, _) = api_router().split_for_parts();
    router
        .route("/api/{*rest}", any(api_not_found))
        .with_state(state)
}

/// The OpenAPI document describing [`router`].
pub fn openapi() -> utoipa::openapi::OpenApi {
    let (_, mut doc) = api_router().split_for_parts();
    doc.info.version = myflix_core::SERVER_VERSION.to_owned();
    doc
}

/// An API error: status code plus a stable error code.
#[derive(Debug)]
pub struct ApiError {
    status: StatusCode,
    body: ApiErrorBody,
}

impl ApiError {
    pub fn new(status: StatusCode, code: &str, message: impl Into<String>) -> Self {
        Self {
            status,
            body: ApiErrorBody {
                code: code.to_owned(),
                message: message.into(),
            },
        }
    }

    pub fn not_found() -> Self {
        Self::new(StatusCode::NOT_FOUND, "not_found", "no such endpoint")
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.status, Json(self.body)).into_response()
    }
}

async fn api_not_found() -> ApiError {
    ApiError::not_found()
}

/// Liveness check for Docker/Kubernetes/systemd. Always `200 {"status":"ok"}` while the
/// server is accepting requests.
#[utoipa::path(get, path = "/health", tag = "system",
    responses((status = 200, description = "Server is up", body = Health)))]
async fn health() -> Json<Health> {
    Json(Health {
        status: HealthStatus::Ok,
    })
}

/// Public information about this server. Needs no authentication, so clients can show
/// which server they're talking to before login.
#[utoipa::path(get, path = "/system/info", tag = "system",
    responses((status = 200, description = "Server information", body = ServerInfo)))]
async fn system_info(State(state): State<AppState>) -> Json<ServerInfo> {
    Json(ServerInfo::current(state.inner.server_name.clone()))
}

/// This API's OpenAPI document.
#[utoipa::path(get, path = "/openapi.json", tag = "system",
    responses((status = 200, description = "OpenAPI 3.1 document", content_type = "application/json")))]
async fn openapi_json() -> Json<utoipa::openapi::OpenApi> {
    Json(openapi())
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::Request;
    use http_body_util::BodyExt;
    use tower::ServiceExt;

    async fn get(uri: &str) -> (StatusCode, serde_json::Value) {
        let response = router(AppState::new("Test Server"))
            .oneshot(Request::get(uri).body(Body::empty()).unwrap())
            .await
            .unwrap();
        let status = response.status();
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        (status, serde_json::from_slice(&bytes).unwrap())
    }

    #[tokio::test]
    async fn health_is_ok() {
        let (status, body) = get("/health").await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body, serde_json::json!({"status": "ok"}));
    }

    #[tokio::test]
    async fn system_info_reports_name_and_version() {
        let (status, body) = get("/api/v1/system/info").await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["name"], "Test Server");
        assert_eq!(body["version"], myflix_core::SERVER_VERSION);
        assert_eq!(body["apiVersion"], 1);
    }

    #[tokio::test]
    async fn unknown_api_route_is_json_404() {
        let (status, body) = get("/api/v1/nope").await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(body["code"], "not_found");
    }

    #[test]
    fn openapi_lists_every_route() {
        let doc = openapi();
        let paths: Vec<_> = doc.paths.paths.keys().cloned().collect();
        for expected in ["/health", "/api/v1/system/info", "/api/v1/openapi.json"] {
            assert!(
                paths.iter().any(|p| p == expected),
                "{expected} missing: {paths:?}"
            );
        }
        assert_eq!(doc.info.version, myflix_core::SERVER_VERSION);
    }
}
