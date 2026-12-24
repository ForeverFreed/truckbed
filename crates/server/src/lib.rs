//! The TruckBed server: wiring of settings, API, UI and process lifecycle.

pub mod config;
pub mod logs;
pub mod startup;
pub mod ui;

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::time::Duration;

use anyhow::{Context, bail};
use axum::Router;
use axum::http::header::{self, HeaderName};
use axum::http::{Extensions, HeaderMap, HeaderValue, StatusCode, Version};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tower_http::compression::CompressionLayer;
use tower_http::compression::predicate::{Predicate, SizeAbove};
use tower_http::set_header::SetResponseHeaderLayer;
use tower_http::trace::TraceLayer;
use tracing_subscriber::EnvFilter;
use truckbed_api::AppState;
use truckbed_api::dto::Problem;

use crate::config::{LogFormat, LoggingSettings, ServerSettings};

/// The complete HTTP application: API routes, then the web UI as fallback.
pub fn app(state: AppState, server: &ServerSettings) -> Router {
    let ui = match config::folder(&server.web_dir) {
        Some(dir) => {
            tracing::info!(dir = %dir.display(), "serving web UI from disk");
            ui::from_dir(dir)
        }
        None => embedded_ui(),
    };
    let counters = state.metrics.counters();
    with_layers(
        truckbed_api::router(state).fallback_service(ui),
        server,
        counters,
    )
}

/// What every response goes through: compression of text, the security headers, the request
/// log, and the byte counters of the metrics (outermost, so they count what goes over the
/// network).
fn with_layers(
    router: Router,
    server: &ServerSettings,
    counters: truckbed_metrics::ByteCounters,
) -> Router {
    let compress = SizeAbove::default().and(
        |_: StatusCode, _: Version, headers: &HeaderMap, _: &Extensions| {
            headers
                .get(header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok())
                .is_some_and(compressible)
        },
    );
    let fixed = |name: HeaderName, value: &'static str| {
        SetResponseHeaderLayer::if_not_present(name, HeaderValue::from_static(value))
    };
    // Only TruckBed itself and the sites the owner listed may show it in a frame
    // (clickjacking). Settings are validated before the server starts, so this is the list.
    let allowed = server.frame_ancestors().unwrap_or_default();
    let ancestors = std::iter::once("frame-ancestors 'self'")
        .chain(allowed.iter().map(String::as_str))
        .collect::<Vec<_>>()
        .join(" ");
    let ancestors = HeaderValue::from_str(&ancestors)
        .unwrap_or_else(|_| HeaderValue::from_static("frame-ancestors 'self'"));
    // For browsers older than `frame-ancestors`. It can't name other sites, so it's left
    // out when some are allowed.
    let router = if allowed.is_empty() {
        router.layer(fixed(header::X_FRAME_OPTIONS, "SAMEORIGIN"))
    } else {
        router
    };
    router
        .layer(CompressionLayer::new().compress_when(compress))
        // A file is what its Content-Type says, never what its bytes look like.
        .layer(fixed(header::X_CONTENT_TYPE_OPTIONS, "nosniff"))
        // A response with a policy of its own (a plugin's answer: `sandbox`) keeps it and
        // gets the frame rule added.
        .layer(axum::middleware::map_response(
            move |mut response: axum::response::Response| {
                let ancestors = ancestors.clone();
                async move {
                    add_frame_ancestors(response.headers_mut(), ancestors);
                    response
                }
            },
        ))
        // Links to other sites don't tell them this server's address.
        .layer(fixed(header::REFERRER_POLICY, "same-origin"))
        .layer(TraceLayer::new_for_http())
        .layer(axum::middleware::from_fn_with_state(
            counters,
            truckbed_metrics::bandwidth::count,
        ))
}

/// Sets the `frame-ancestors` policy: as the whole `Content-Security-Policy`, or added to the
/// one a response already has unless that one names its own.
fn add_frame_ancestors(headers: &mut HeaderMap, ancestors: HeaderValue) {
    let combined = match headers.get(header::CONTENT_SECURITY_POLICY) {
        None => Some(ancestors),
        Some(own) => match own.to_str() {
            Ok(own) if !own.contains("frame-ancestors") => HeaderValue::from_str(&format!(
                "{own}; {}",
                ancestors.to_str().unwrap_or_default()
            ))
            .ok(),
            _ => None,
        },
    };
    if let Some(value) = combined {
        headers.insert(header::CONTENT_SECURITY_POLICY, value);
    }
}

/// Whether a response of this type shrinks when compressed: text, JSON, playlists and the
/// like. Video, audio, images, fonts and unknown binary data are sent as they are, which
/// also keeps their `Content-Length` and range support. Event streams must not be buffered.
fn compressible(content_type: &str) -> bool {
    let essence = content_type
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    if essence == "text/event-stream" {
        return false;
    }
    essence.starts_with("text/")
        || essence.ends_with("+json")
        || essence.ends_with("+xml")
        || matches!(
            essence.as_str(),
            "application/json"
                | "application/javascript"
                | "application/xml"
                | "application/toml"
                | "application/wasm"
                | "application/vnd.apple.mpegurl"
                | "application/x-mpegurl"
        )
}

#[cfg(feature = "embed-ui")]
fn embedded_ui() -> Router {
    if ui::embedded::available() {
        ui::embedded::router()
    } else {
        tracing::warn!("built with embed-ui, but apps/ui/dist was empty at build time");
        ui::missing()
    }
}

#[cfg(not(feature = "embed-ui"))]
fn embedded_ui() -> Router {
    tracing::warn!("no web UI: built without embed-ui and server.web_dir is not set");
    ui::missing()
}

/// Serves `app` until SIGINT/SIGTERM or `stop` resolves (a restart from the dashboard), then
/// calls `draining` (so endless responses like event streams can end) and gives open
/// connections `grace` to finish.
pub async fn serve(
    listener: TcpListener,
    app: Router,
    grace: Duration,
    stop: impl std::future::Future<Output = ()> + Send + 'static,
    draining: impl FnOnce() + Send + 'static,
) -> anyhow::Result<()> {
    let (signalled_tx, signalled_rx) = tokio::sync::oneshot::channel::<()>();
    let make_service = app.into_make_service_with_connect_info::<SocketAddr>();
    let server = axum::serve(listener, make_service).with_graceful_shutdown(async move {
        tokio::select! {
            () = shutdown_signal() => {},
            () = stop => {},
        }
        tracing::info!("shutdown requested, draining connections");
        draining();
        let _ = signalled_tx.send(());
    });

    tokio::select! {
        result = server => result.context("server error")?,
        () = async {
            if signalled_rx.await.is_ok() {
                tokio::time::sleep(grace).await;
            } else {
                std::future::pending::<()>().await;
            }
        } => tracing::warn!(?grace, "connections still open after grace period, closing them"),
    }
    tracing::info!("stopped");
    Ok(())
}

async fn shutdown_signal() {
    let ctrl_c = async {
        if let Err(e) = tokio::signal::ctrl_c().await {
            tracing::error!("cannot listen for Ctrl-C: {e}");
            std::future::pending::<()>().await;
        }
    };
    #[cfg(unix)]
    let terminate = async {
        use tokio::signal::unix::{SignalKind, signal};
        match signal(SignalKind::terminate()) {
            Ok(mut sig) => {
                sig.recv().await;
            }
            Err(e) => {
                tracing::error!("cannot listen for SIGTERM: {e}");
                std::future::pending::<()>().await;
            }
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        () = ctrl_c => {},
        () = terminate => {},
    }
}

/// Replaces this process with a fresh copy of the server, same arguments and environment
/// (the dashboard's "Restart now"). On Unix the process id stays the same, so containers and
/// service managers don't notice. Only returns on failure.
pub fn restart_process() -> anyhow::Error {
    let exe = match std::env::current_exe() {
        Ok(exe) => exe,
        Err(e) => return anyhow::anyhow!("cannot find the server executable: {e}"),
    };
    let mut command = std::process::Command::new(&exe);
    command.args(std::env::args_os().skip(1));
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        anyhow::anyhow!("cannot restart {}: {}", exe.display(), command.exec())
    }
    #[cfg(not(unix))]
    {
        match command.spawn() {
            Ok(_) => std::process::exit(0),
            Err(e) => anyhow::anyhow!("cannot restart {}: {e}", exe.display()),
        }
    }
}

/// Sets up the global tracing subscriber. `RUST_LOG` overrides the configured level. Every
/// line that passes the filter is also kept in the returned buffer (the dashboard's log view).
///
/// A filter that can't be used is replaced by the default one, with a warning. When it came
/// from the settings, the problem to list in the dashboard is returned too.
pub fn init_logging(
    logging: &LoggingSettings,
) -> anyhow::Result<(truckbed_events::LogBuffer, Option<Problem>)> {
    use tracing_subscriber::layer::SubscriberExt;
    use tracing_subscriber::util::SubscriberInitExt;
    let env = std::env::var("RUST_LOG").ok().filter(|v| !v.is_empty());
    let wanted = match &env {
        Some(env) => {
            EnvFilter::try_new(env).map_err(|e| format!("`{env}` isn't a log filter: {e}"))
        }
        None => config::log_filter(&logging.level),
    };
    let (filter, invalid) = match wanted {
        Ok(filter) => (filter, None),
        Err(reason) => (
            EnvFilter::new(LoggingSettings::default().level),
            Some(reason),
        ),
    };
    let buffer = truckbed_events::LogBuffer::default();
    let registry = tracing_subscriber::registry()
        .with(filter)
        .with(logs::BufferLayer::new(buffer.clone()));
    let result = match logging.format {
        LogFormat::Pretty => registry.with(tracing_subscriber::fmt::layer()).try_init(),
        LogFormat::Json => registry
            .with(tracing_subscriber::fmt::layer().json().flatten_event(true))
            .try_init(),
    };
    result.map_err(|e| anyhow::anyhow!("cannot init logging: {e}"))?;
    let problem = match invalid {
        Some(reason) if env.is_some() => {
            tracing::warn!("RUST_LOG can't be used, so the default log detail is: {reason}");
            None
        }
        Some(reason) => Some(startup::setting_fallback("logging.level", reason)),
        None => None,
    };
    Ok((buffer, problem))
}

/// Address to probe for a server bound to `bind`: wildcard binds are reached via loopback.
pub fn probe_addr(bind: SocketAddr) -> SocketAddr {
    let ip = match bind.ip() {
        IpAddr::V4(ip) if ip.is_unspecified() => IpAddr::V4(Ipv4Addr::LOCALHOST),
        IpAddr::V6(ip) if ip.is_unspecified() => IpAddr::V6(Ipv6Addr::LOCALHOST),
        ip => ip,
    };
    SocketAddr::new(ip, bind.port())
}

/// `GET /health` against a running server. Used as the container `HEALTHCHECK`, so it
/// needs no curl/wget in the image. Plain HTTP/1.1 is enough for a loopback probe.
pub async fn healthcheck(addr: SocketAddr) -> anyhow::Result<()> {
    let attempt = async {
        let mut stream = TcpStream::connect(addr)
            .await
            .with_context(|| format!("cannot connect to {addr}"))?;
        stream
            .write_all(b"GET /health HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
            .await?;
        let mut response = Vec::new();
        stream.read_to_end(&mut response).await?;
        let response = String::from_utf8_lossy(&response);
        let status = response.lines().next().unwrap_or_default();
        if !status.starts_with("HTTP/1.1 200") {
            bail!("unhealthy: {status}");
        }
        anyhow::Ok(())
    };
    tokio::time::timeout(Duration::from_secs(5), attempt)
        .await
        .context("health check timed out")?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wildcard_binds_probe_loopback() {
        assert_eq!(
            probe_addr("0.0.0.0:8420".parse().unwrap()),
            "127.0.0.1:8420".parse().unwrap()
        );
        assert_eq!(
            probe_addr("[::]:8420".parse().unwrap()),
            "[::1]:8420".parse().unwrap()
        );
        assert_eq!(
            probe_addr("192.168.0.5:1".parse().unwrap()),
            "192.168.0.5:1".parse().unwrap()
        );
    }

    #[test]
    fn only_text_like_responses_are_compressed() {
        for yes in [
            "application/json",
            "text/html; charset=utf-8",
            "text/javascript",
            "text/vtt",
            "application/vnd.apple.mpegurl",
            "image/svg+xml",
            "application/manifest+json",
            "Application/TOML; charset=utf-8",
        ] {
            assert!(compressible(yes), "{yes}");
        }
        for no in [
            "video/mp4",
            "video/x-matroska",
            "audio/mp4",
            "application/octet-stream",
            "image/jpeg",
            "font/woff2",
            "text/event-stream",
            "",
        ] {
            assert!(!compressible(no), "{no}");
        }
    }

    /// The response head for `GET path` from a client that accepts compression.
    async fn head_of(addr: SocketAddr, path: &str) -> String {
        let mut stream = TcpStream::connect(addr).await.unwrap();
        let request = format!(
            "GET {path} HTTP/1.1\r\nHost: localhost\r\nAccept-Encoding: gzip, br\r\nConnection: close\r\n\r\n"
        );
        stream.write_all(request.as_bytes()).await.unwrap();
        let mut response = Vec::new();
        stream.read_to_end(&mut response).await.unwrap();
        let end = response
            .windows(4)
            .position(|w| w == b"\r\n\r\n")
            .expect("a response head");
        String::from_utf8_lossy(&response[..end]).to_ascii_lowercase()
    }

    #[tokio::test]
    async fn media_keeps_its_length_and_every_response_gets_security_headers() {
        use axum::routing::get;
        let counters = truckbed_metrics::ByteCounters::default();
        let body = || "x".repeat(64 * 1024);
        let router =
            with_layers(
                Router::new()
                    .route(
                        "/segment",
                        get(move || async move { ([(header::CONTENT_TYPE, "video/mp4")], body()) }),
                    )
                    .route(
                        "/list",
                        get(move || async move {
                            ([(header::CONTENT_TYPE, "application/json")], body())
                        }),
                    ),
                &ServerSettings::default(),
                counters.clone(),
            );
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(axum::serve(listener, router).into_future());

        let segment = head_of(addr, "/segment").await;
        assert!(segment.starts_with("http/1.1 200"), "{segment}");
        assert!(!segment.contains("content-encoding"), "{segment}");
        assert!(segment.contains("content-length: 65536"), "{segment}");

        assert_eq!(counters.sent(), 64 * 1024, "the segment's body was counted");

        let list = head_of(addr, "/list").await;
        assert!(list.starts_with("http/1.1 200"), "{list}");
        assert!(list.contains("content-encoding: br"), "{list}");
        // What went over the network: the compressed list.
        let list_bytes = counters.sent() - 64 * 1024;
        assert!(
            list_bytes > 0 && list_bytes < 1024,
            "{list_bytes} bytes counted for the compressed list"
        );

        for head in [&segment, &list, &head_of(addr, "/missing").await] {
            assert!(head.contains("x-content-type-options: nosniff"), "{head}");
            assert!(
                head.contains("content-security-policy: frame-ancestors 'self'"),
                "{head}"
            );
            assert!(head.contains("x-frame-options: sameorigin"), "{head}");
            assert!(head.contains("referrer-policy: same-origin"), "{head}");
        }
    }

    #[tokio::test]
    async fn listed_sites_may_embed_truckbed() {
        let server = ServerSettings {
            frame_ancestors: vec![
                " https://dash.example.com/ ".into(),
                "http://192.168.1.5:7575".into(),
            ],
            ..ServerSettings::default()
        };
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(
            axum::serve(
                listener,
                with_layers(Router::new(), &server, Default::default()),
            )
            .into_future(),
        );
        let head = head_of(addr, "/").await;
        assert!(
            head.contains(
                "content-security-policy: frame-ancestors 'self' https://dash.example.com http://192.168.1.5:7575"
            ),
            "{head}"
        );
        assert!(!head.contains("x-frame-options"), "{head}");

        for bad in [
            "dash.example.com",
            "https://a.example/path",
            "https://a b",
            "'none'",
            "https://x;script-src *",
        ] {
            let server = ServerSettings {
                frame_ancestors: vec![bad.into()],
                ..ServerSettings::default()
            };
            assert!(server.frame_ancestors().is_err(), "{bad}");
        }
        let any = ServerSettings {
            frame_ancestors: vec![
                "*".into(),
                "https://*.example.com".into(),
                "http://[::1]:3000".into(),
            ],
            ..ServerSettings::default()
        };
        assert_eq!(any.frame_ancestors().unwrap().len(), 3);
    }

    #[tokio::test]
    async fn healthcheck_against_live_server() {
        let dir = tempfile::tempdir().unwrap();
        let dirs = config::Dirs::resolve(
            Some(dir.path().join("config")),
            Some(dir.path().join("data")),
            Some(dir.path().join("cache")),
        )
        .unwrap();
        let settings = config::registry().load(None).unwrap().settings;
        let _lock = startup::FolderLock::take(&dirs).unwrap();
        let started = startup::start(&dirs, &settings, Default::default(), vec![])
            .await
            .unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let app = app(started.state.clone(), &ServerSettings::default());
        tokio::spawn(axum::serve(listener, app).into_future());
        healthcheck(addr).await.unwrap();
        assert!(
            dirs.config.join("setup-token").is_file(),
            "fresh install writes a setup token"
        );
    }

    #[test]
    fn frame_ancestors_join_a_policy_of_its_own() {
        let ancestors = HeaderValue::from_static("frame-ancestors 'self'");
        let policy = |own: Option<&'static str>| {
            let mut headers = HeaderMap::new();
            if let Some(own) = own {
                headers.insert(
                    header::CONTENT_SECURITY_POLICY,
                    HeaderValue::from_static(own),
                );
            }
            add_frame_ancestors(&mut headers, ancestors.clone());
            let all: Vec<_> = headers
                .get_all(header::CONTENT_SECURITY_POLICY)
                .iter()
                .collect();
            assert_eq!(all.len(), 1);
            all[0].to_str().unwrap().to_owned()
        };
        assert_eq!(policy(None), "frame-ancestors 'self'");
        assert_eq!(policy(Some("sandbox")), "sandbox; frame-ancestors 'self'");
        assert_eq!(
            policy(Some("frame-ancestors 'none'")),
            "frame-ancestors 'none'"
        );
    }

    /// Sends a request and returns the response head (lowercase) and body.
    async fn exchange(addr: SocketAddr, request: String) -> (String, String) {
        let mut stream = TcpStream::connect(addr).await.unwrap();
        stream.write_all(request.as_bytes()).await.unwrap();
        let mut response = Vec::new();
        stream.read_to_end(&mut response).await.unwrap();
        let end = response
            .windows(4)
            .position(|w| w == b"\r\n\r\n")
            .expect("a response head");
        (
            String::from_utf8_lossy(&response[..end]).to_ascii_lowercase(),
            String::from_utf8_lossy(&response[end + 4..]).into_owned(),
        )
    }

    /// A plugin's answer as it leaves the server: sandboxed, with the frame rule of every
    /// response, and without the headers the plugin may not set.
    #[tokio::test]
    #[ignore = "needs TRUCKBED_TEST_PLUGINS (dev/truckbed check sets it)"]
    async fn plugin_answers_are_sandboxed_on_the_wire() {
        let plugins = std::path::PathBuf::from(
            std::env::var_os("TRUCKBED_TEST_PLUGINS")
                .expect("TRUCKBED_TEST_PLUGINS points at the built plugins"),
        );
        let dir = tempfile::tempdir().unwrap();
        let dirs = config::Dirs::resolve(
            Some(dir.path().join("config")),
            Some(dir.path().join("data")),
            Some(dir.path().join("cache")),
        )
        .unwrap();
        std::fs::create_dir_all(dirs.data.join("plugins")).unwrap();
        std::fs::copy(
            plugins.join("truckbed_plugin_probe.wasm"),
            dirs.data.join("plugins/probe.wasm"),
        )
        .unwrap();
        let settings = config::registry().load(None).unwrap().settings;
        let _lock = startup::FolderLock::take(&dirs).unwrap();
        let started = startup::start(&dirs, &settings, Default::default(), vec![])
            .await
            .unwrap();
        let host = started.state.plugins.clone().expect("plugins are on");
        let asked = host.info("probe").await.unwrap().manifest.capabilities;
        host.enable("probe", asked).await.unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let app = app(started.state.clone(), &ServerSettings::default());
        tokio::spawn(axum::serve(listener, app).into_future());

        let setup_token = std::fs::read_to_string(dirs.config.join("setup-token")).unwrap();
        let body = format!(
            r#"{{"setupToken":"{}","username":"admin","password":"correct horse battery"}}"#,
            setup_token.trim()
        );
        let (head, body) = exchange(
            addr,
            format!(
                "POST /api/v1/setup HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            ),
        )
        .await;
        assert!(head.starts_with("http/1.1 201"), "{head}\n{body}");
        let token = body
            .split_once(r#""token":""#)
            .and_then(|(_, rest)| rest.split_once('"'))
            .map(|(token, _)| token.to_owned())
            .unwrap_or_else(|| panic!("no token in {body}"));
        let get = |path: &str| {
            format!(
                "GET {path} HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer {token}\r\nAccept-Encoding: gzip, br\r\nConnection: close\r\n\r\n"
            )
        };

        for path in [
            "/api/v1/plugins/probe/http/page",
            "/api/v1/plugins/probe/http/headers",
        ] {
            let (head, _) = exchange(addr, get(path)).await;
            assert!(head.starts_with("http/1.1 200"), "{path}: {head}");
            assert!(
                head.contains("\r\ncontent-security-policy: sandbox; frame-ancestors 'self'\r\n"),
                "{path}: {head}"
            );
            assert_eq!(head.matches("content-security-policy").count(), 1, "{head}");
            assert_eq!(
                head.matches("x-content-type-options: nosniff").count(),
                1,
                "{head}"
            );
            assert!(head.contains("x-frame-options: sameorigin"), "{head}");
            for dropped in ["set-cookie", "location", "access-control", "x-probe"] {
                assert!(!head.contains(dropped), "{path}: {dropped} in {head}");
            }
        }
        let (head, _) = exchange(addr, get("/api/v1/plugins/probe/http/page")).await;
        assert!(head.contains("content-type: text/html"), "{head}");
        // The server's own answers keep their policy.
        let (head, _) = exchange(addr, get("/api/v1/plugins/probe")).await;
        assert!(head.starts_with("http/1.1 200"), "{head}");
        assert!(
            head.contains("\r\ncontent-security-policy: frame-ancestors 'self'\r\n"),
            "{head}"
        );
    }

    #[tokio::test]
    async fn healthcheck_fails_when_nothing_listens() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        drop(listener);
        assert!(healthcheck(addr).await.is_err());
    }
}
