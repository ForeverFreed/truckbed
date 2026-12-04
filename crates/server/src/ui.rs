//! Serving the web UI: either baked into the binary (`embed-ui` feature) or from a
//! directory on disk (`server.web_dir`). Both do SPA routing: unknown paths that don't look
//! like files get `index.html`, so client-side routes survive a page reload.

use std::path::Path;

use axum::Router;
use axum::http::{StatusCode, header};
use axum::response::IntoResponse;
use tower_http::services::{ServeDir, ServeFile};
use tower_http::set_header::SetResponseHeaderLayer;

/// Hashed build assets can be cached forever; everything else must be revalidated so a
/// server upgrade is picked up immediately.
pub fn cache_control_for(path: &str) -> &'static str {
    if path.starts_with("assets/") {
        "public, max-age=31536000, immutable"
    } else {
        "no-cache"
    }
}

/// `true` if the last path segment has an extension, i.e. the client asked for a file
/// rather than a client-side route. Missing files get a 404 instead of `index.html`.
pub fn looks_like_file(path: &str) -> bool {
    path.rsplit('/')
        .next()
        .is_some_and(|last| last.contains('.'))
}

/// Router that serves the UI from `dir` on disk.
pub fn from_dir(dir: &Path) -> Router {
    let index = ServeFile::new(dir.join("index.html"));
    Router::new()
        .fallback_service(ServeDir::new(dir).fallback(index))
        .layer(SetResponseHeaderLayer::if_not_present(
            header::CACHE_CONTROL,
            header::HeaderValue::from_static("no-cache"),
        ))
}

/// Router used when there is no UI to serve.
pub fn missing() -> Router {
    Router::new().fallback(|| async {
        (
            StatusCode::NOT_FOUND,
            "The TruckBed web UI is not part of this build. Build it with `dev/truckbed ui` and set \
             TRUCKBED__SERVER__WEB_DIR, or build the server with `--features embed-ui`.\n",
        )
            .into_response()
    })
}

#[cfg(feature = "embed-ui")]
pub mod embedded {
    use axum::Router;
    use axum::http::{StatusCode, Uri, header};
    use axum::response::{IntoResponse, Response};

    #[derive(rust_embed::RustEmbed)]
    #[folder = "../../apps/ui/dist"]
    struct Assets;

    /// `true` if a UI was embedded at build time (the folder may have been empty).
    pub fn available() -> bool {
        Assets::get("index.html").is_some()
    }

    pub fn router() -> Router {
        Router::new().fallback(serve)
    }

    async fn serve(uri: Uri) -> Response {
        let path = uri.path().trim_start_matches('/');
        let (path, file) = match Assets::get(path) {
            Some(file) if !path.is_empty() => (path, file),
            _ if super::looks_like_file(path) => return StatusCode::NOT_FOUND.into_response(),
            _ => match Assets::get("index.html") {
                Some(file) => ("index.html", file),
                None => return StatusCode::NOT_FOUND.into_response(),
            },
        };
        let mime = mime_guess::from_path(path).first_or_octet_stream();
        (
            [
                (header::CONTENT_TYPE, mime.as_ref().to_owned()),
                (
                    header::CACHE_CONTROL,
                    super::cache_control_for(path).to_owned(),
                ),
            ],
            file.data,
        )
            .into_response()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hashed_assets_are_immutable() {
        assert!(cache_control_for("assets/index-abc123.js").contains("immutable"));
        assert_eq!(cache_control_for("index.html"), "no-cache");
    }

    #[test]
    fn file_detection() {
        assert!(looks_like_file("assets/app.js"));
        assert!(looks_like_file("favicon.svg"));
        assert!(!looks_like_file("library/movies"));
        assert!(!looks_like_file(""));
    }
}
