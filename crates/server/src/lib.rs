//! The Nitrate server: wiring of settings, API, UI and process lifecycle.

pub mod config;
pub mod startup;
pub mod ui;

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::time::Duration;

use anyhow::{Context, bail};
use axum::Router;
use nitrate_api::AppState;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tower_http::compression::CompressionLayer;
use tower_http::trace::TraceLayer;
use tracing_subscriber::EnvFilter;

use crate::config::{LogFormat, LoggingSettings, ServerSettings};

/// The complete HTTP application: API routes, then the web UI as fallback.
pub fn app(state: AppState, server: &ServerSettings) -> Router {
    let ui = match &server.web_dir {
        Some(dir) => {
            tracing::info!(dir = %dir.display(), "serving web UI from disk");
            ui::from_dir(dir)
        }
        None => embedded_ui(),
    };
    nitrate_api::router(state)
        .fallback_service(ui)
        .layer(CompressionLayer::new())
        .layer(TraceLayer::new_for_http())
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

/// Serves `app` until SIGINT/SIGTERM, then gives open connections `grace` to finish.
pub async fn serve(listener: TcpListener, app: Router, grace: Duration) -> anyhow::Result<()> {
    let (signalled_tx, signalled_rx) = tokio::sync::oneshot::channel::<()>();
    let make_service = app.into_make_service_with_connect_info::<SocketAddr>();
    let server = axum::serve(listener, make_service).with_graceful_shutdown(async move {
        shutdown_signal().await;
        tracing::info!("shutdown requested, draining connections");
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

/// Sets up the global tracing subscriber. `RUST_LOG` overrides the configured level.
pub fn init_logging(logging: &LoggingSettings) -> anyhow::Result<()> {
    let filter = match std::env::var("RUST_LOG") {
        Ok(env) if !env.is_empty() => EnvFilter::try_new(env),
        _ => EnvFilter::try_new(&logging.level),
    }
    .context("invalid log filter")?;
    let builder = tracing_subscriber::fmt().with_env_filter(filter);
    let result = match logging.format {
        LogFormat::Pretty => builder.try_init(),
        LogFormat::Json => builder.json().flatten_event(true).try_init(),
    };
    result.map_err(|e| anyhow::anyhow!("cannot init logging: {e}"))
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
        let started = startup::start(&dirs, &settings).await.unwrap();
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

    #[tokio::test]
    async fn healthcheck_fails_when_nothing_listens() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        drop(listener);
        assert!(healthcheck(addr).await.is_err());
    }
}
