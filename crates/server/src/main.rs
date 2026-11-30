use std::path::PathBuf;
use std::time::Duration;

use anyhow::Context;
use clap::{Parser, Subcommand};
use myflix_server::config::{self, Dirs, LoggingSettings, ServerSettings};

/// The MyFlix media server.
#[derive(Debug, Parser)]
#[command(version, about)]
struct Cli {
    /// Directory holding myflix.toml.
    #[arg(long, env = "MYFLIX_CONFIG_DIR", global = true)]
    config_dir: Option<PathBuf>,
    /// Directory for the database, metadata and images.
    #[arg(long, env = "MYFLIX_DATA_DIR", global = true)]
    data_dir: Option<PathBuf>,
    /// Directory for transcodes and other disposable files.
    #[arg(long, env = "MYFLIX_CACHE_DIR", global = true)]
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
            println!("{}", myflix_api::openapi().to_pretty_json()?);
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
            println!(
                "{}",
                serde_json::to_string_pretty(&loaded.settings.to_json())?
            );
            Ok(())
        }
        Command::Healthcheck => {
            let server: ServerSettings = loaded.settings.get();
            let bind = server.bind_addr().map_err(anyhow::Error::msg)?;
            runtime.block_on(myflix_server::healthcheck(myflix_server::probe_addr(bind)))
        }
        Command::Serve | Command::Openapi | Command::SettingsSchema => {
            myflix_server::init_logging(&loaded.settings.get::<LoggingSettings>())?;
            for warning in &loaded.warnings {
                tracing::warn!("{warning}");
            }
            runtime.block_on(serve(&dirs, loaded.settings.get()))
        }
    }
}

async fn serve(dirs: &Dirs, server: ServerSettings) -> anyhow::Result<()> {
    dirs.create_all()
        .context("cannot create server directories")?;
    tracing::info!(
        version = env!("CARGO_PKG_VERSION"),
        config = %dirs.config.display(),
        data = %dirs.data.display(),
        cache = %dirs.cache.display(),
        "starting MyFlix"
    );
    let bind = server.bind_addr().map_err(anyhow::Error::msg)?;
    let listener = tokio::net::TcpListener::bind(bind)
        .await
        .with_context(|| format!("cannot listen on {bind}"))?;
    tracing::info!(addr = %listener.local_addr()?, "listening");
    let app = myflix_server::app(&server);
    myflix_server::serve(
        listener,
        app,
        Duration::from_secs(server.shutdown_grace_secs),
    )
    .await
}
