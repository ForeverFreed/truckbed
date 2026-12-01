use std::path::PathBuf;
use std::time::Duration;

use anyhow::Context;
use clap::{Parser, Subcommand};
use nitrate_server::config::{self, Dirs, LoggingSettings, ServerSettings};

/// The Nitrate media server.
#[derive(Debug, Parser)]
#[command(version, about)]
struct Cli {
    /// Directory holding nitrate.toml.
    #[arg(long, env = "NITRATE_CONFIG_DIR", global = true)]
    config_dir: Option<PathBuf>,
    /// Directory for the database, metadata and images.
    #[arg(long, env = "NITRATE_DATA_DIR", global = true)]
    data_dir: Option<PathBuf>,
    /// Directory for transcodes and other disposable files.
    #[arg(long, env = "NITRATE_CACHE_DIR", global = true)]
    cache_dir: Option<PathBuf>,

    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Run the server (default).
    Serve,
    /// Print the OpenAPI document (source of openapi.json).
    Openapi,
    /// Print the JSON Schema of all settings (source of settings.schema.json).
    SettingsSchema,
    /// Print the effective settings after file and env overrides, as JSON.
    Settings,
    /// Exit 0 if a server is answering on the configured bind address (container HEALTHCHECK).
    Healthcheck,
}

fn main() -> anyhow::Result<()> {
    let cli = Cli::parse();
    let registry = config::registry();

    let command = match cli.command.unwrap_or(Command::Serve) {
        Command::Openapi => {
            println!("{}", nitrate_api::openapi().to_pretty_json()?);
            return Ok(());
        }
        Command::SettingsSchema => {
            println!("{}", serde_json::to_string_pretty(&registry.json_schema())?);
            return Ok(());
        }
        command => command,
    };

    let dirs = Dirs::resolve(cli.config_dir, cli.data_dir, cli.cache_dir)?;
    let loaded = registry
        .load(Some(&dirs.config_file()))
        .context("cannot load settings")?;
    let runtime = tokio::runtime::Runtime::new()?;

    match command {
        Command::Settings => {
            let effective = registry.redact(loaded.settings.to_json());
            println!("{}", serde_json::to_string_pretty(&effective)?);
            Ok(())
        }
        Command::Healthcheck => {
            let server: ServerSettings = loaded.settings.get();
            let bind = server.bind_addr().map_err(anyhow::Error::msg)?;
            runtime.block_on(nitrate_server::healthcheck(nitrate_server::probe_addr(
                bind,
            )))
        }
        Command::Serve | Command::Openapi | Command::SettingsSchema => {
            let logs = nitrate_server::init_logging(&loaded.settings.get::<LoggingSettings>())?;
            for warning in &loaded.warnings {
                tracing::warn!("{warning}");
            }
            let restart = runtime.block_on(serve(&dirs, &loaded.settings, logs))?;
            // Connections, encoders and the database are closed by now; background workers
            // (scans) get a moment to notice, then are dropped.
            runtime.shutdown_timeout(Duration::from_secs(5));
            if restart {
                tracing::warn!("restarting");
                return Err(nitrate_server::restart_process());
            }
            Ok(())
        }
    }
}

/// Runs the server until it stops. `true`: it stopped to restart.
async fn serve(
    dirs: &Dirs,
    settings: &nitrate_settings::Settings,
    logs: nitrate_events::LogBuffer,
) -> anyhow::Result<bool> {
    let server: ServerSettings = settings.get();
    tracing::info!(
        version = env!("CARGO_PKG_VERSION"),
        config = %dirs.config.display(),
        data = %dirs.data.display(),
        cache = %dirs.cache.display(),
        "starting Nitrate"
    );
    let bind = server.bind_addr().map_err(anyhow::Error::msg)?;
    let started = nitrate_server::startup::start(dirs, settings, logs).await?;
    let listener = tokio::net::TcpListener::bind(bind)
        .await
        .with_context(|| format!("cannot listen on {bind}"))?;
    tracing::info!(addr = %listener.local_addr()?, "listening");
    let app = nitrate_server::app(started.state.clone(), &server);
    let (lifecycle, draining) = (started.state.clone(), started.state.clone());
    let result = nitrate_server::serve(
        listener,
        app,
        Duration::from_secs(server.shutdown_grace_secs),
        async move { lifecycle.lifecycle.requested().await },
        move || draining.lifecycle.begin_shutdown(),
    )
    .await;
    started.state.transcoder.stop_all().await;
    started.db.close().await;
    result.map(|()| started.state.lifecycle.restart_requested())
}
