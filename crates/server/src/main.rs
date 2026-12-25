use std::path::PathBuf;
use std::time::Duration;

use anyhow::Context;
use clap::{Parser, Subcommand};
use truckbed_api::dto::Problem;
use truckbed_server::config::{self, Dirs, LoggingSettings, ServerSettings};

/// The TruckBed media server.
#[derive(Debug, Parser)]
#[command(version, about)]
struct Cli {
    /// Directory holding truckbed.toml.
    #[arg(long, env = "TRUCKBED_CONFIG_DIR", global = true)]
    config_dir: Option<PathBuf>,
    /// Directory for the database, metadata and images.
    #[arg(long, env = "TRUCKBED_DATA_DIR", global = true)]
    data_dir: Option<PathBuf>,
    /// Directory for transcodes and other disposable files.
    #[arg(long, env = "TRUCKBED_CACHE_DIR", global = true)]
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

/// The stack every command runs on. Building the API's router needs more than the 1 MiB that
/// Windows gives a program's first thread, so the size is set here instead of left to the
/// system.
const STACK_BYTES: usize = 8 * 1024 * 1024;

fn main() -> anyhow::Result<()> {
    let run = std::thread::Builder::new()
        .name("main".to_owned())
        .stack_size(STACK_BYTES)
        .spawn(run)
        .context("cannot start the main thread")?;
    run.join()
        .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
}

fn run() -> anyhow::Result<()> {
    let Cli {
        config_dir,
        data_dir,
        cache_dir,
        command,
    } = Cli::parse();
    let registry = config::registry();
    // The settings as the file and the environment set them; the commands that only print
    // the contract don't read them.
    let load = || -> anyhow::Result<(Dirs, truckbed_settings::Loaded)> {
        let dirs = Dirs::resolve(config_dir, data_dir, cache_dir)?;
        let loaded = registry
            .load(Some(&dirs.config_file()))
            .context("cannot load settings")?;
        Ok((dirs, loaded))
    };

    match command.unwrap_or(Command::Serve) {
        Command::Openapi => {
            println!("{}", truckbed_api::openapi().to_pretty_json()?);
            Ok(())
        }
        Command::SettingsSchema => {
            println!("{}", serde_json::to_string_pretty(&registry.json_schema())?);
            Ok(())
        }
        Command::Settings => {
            let (_, loaded) = load()?;
            let effective = registry.redact(loaded.settings.to_json());
            println!("{}", serde_json::to_string_pretty(&effective)?);
            Ok(())
        }
        Command::Healthcheck => {
            let (_, loaded) = load()?;
            let server: ServerSettings = loaded.settings.get();
            let bind = server.bind_addr().map_err(anyhow::Error::msg)?;
            tokio::runtime::Runtime::new()?.block_on(truckbed_server::healthcheck(
                truckbed_server::probe_addr(bind),
            ))
        }
        Command::Serve => {
            let (dirs, loaded) = load()?;
            let runtime = tokio::runtime::Runtime::new()?;
            let (logs, problem) =
                truckbed_server::init_logging(&loaded.settings.get::<LoggingSettings>())?;
            for warning in &loaded.warnings {
                tracing::warn!("{warning}");
            }
            let unknown = loaded.unknown.iter();
            let problems = problem
                .into_iter()
                .chain(unknown.map(truckbed_server::startup::setting_unknown))
                .collect();
            let lock = truckbed_server::startup::FolderLock::take(&dirs)?;
            let restart = runtime.block_on(serve(&dirs, &loaded.settings, logs, problems))?;
            // Connections, encoders and the database are closed by now; background workers
            // (scans) get a moment to notice, then are dropped.
            runtime.shutdown_timeout(Duration::from_secs(5));
            // Before a restart: the new copy takes the folders itself.
            drop(lock);
            if restart {
                tracing::warn!("restarting");
                return Err(truckbed_server::restart_process());
            }
            Ok(())
        }
    }
}

/// Runs the server until it stops. `problems`: what went wrong before it. `true`: it stopped to restart.
async fn serve(
    dirs: &Dirs,
    settings: &truckbed_settings::Settings,
    logs: truckbed_events::LogBuffer,
    problems: Vec<Problem>,
) -> anyhow::Result<bool> {
    let server: ServerSettings = settings.get();
    tracing::info!(
        version = env!("CARGO_PKG_VERSION"),
        config = %dirs.config.display(),
        data = %dirs.data.display(),
        cache = %dirs.cache.display(),
        "starting TruckBed"
    );
    let bind = server.bind_addr().map_err(anyhow::Error::msg)?;
    // First, so a port that is taken ends startup before it changes anything. Connections
    // made while the server starts wait until it answers.
    let listener = tokio::net::TcpListener::bind(bind)
        .await
        .with_context(|| format!("cannot listen on {bind}"))?;
    let started = truckbed_server::startup::start(dirs, settings, logs, problems).await?;
    tracing::info!(addr = %listener.local_addr()?, "listening");
    let app = truckbed_server::app(started.state.clone(), &server);
    let (lifecycle, draining) = (started.state.clone(), started.state.clone());
    let result = truckbed_server::serve(
        listener,
        app,
        Duration::from_secs(server.shutdown_grace_secs),
        async move { lifecycle.lifecycle.requested().await },
        move || draining.lifecycle.begin_shutdown(),
    )
    .await;
    // Playbacks still running end here, so their watch history entries are finished.
    truckbed_api::playbacks::finish_all(&started.state).await;
    started.state.transcoder.stop_all().await;
    // The samples still in memory are written before the database closes.
    started.state.metrics.stop().await;
    // Notifications being sent get a moment; the subscriber's database reads finish first.
    started.state.notifications.stop().await;
    started.db.close().await;
    result.map(|()| started.state.lifecycle.restart_requested())
}
