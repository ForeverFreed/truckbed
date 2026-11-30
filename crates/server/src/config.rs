//! Settings sections owned by the server binary, and where its directories live.

use std::net::SocketAddr;
use std::path::PathBuf;

use myflix_settings::{SettingsRegistry, SettingsSection};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Every settings section the server knows about. Adding a section means registering it
/// here; it then shows up in `settings.schema.json` and (later) the dashboard.
pub fn registry() -> SettingsRegistry {
    let mut registry = SettingsRegistry::new();
    registry
        .register::<ServerSettings>()
        .register::<LoggingSettings>();
    registry
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct ServerSettings {
    /// Name shown to users and on client connection screens.
    pub name: String,
    /// Address and port to listen on, e.g. `0.0.0.0:8420` (all IPv4 interfaces) or
    /// `[::]:8420` (IPv6, and IPv4 too on most Linux systems).
    #[schemars(extend("x-restart" = true))]
    pub bind: String,
    /// Serve the web UI from this directory instead of the copy built into the server.
    /// Mostly useful for development.
    #[schemars(extend("x-restart" = true))]
    pub web_dir: Option<PathBuf>,
    /// Seconds to wait for open connections to finish on shutdown before closing them.
    pub shutdown_grace_secs: u64,
}

impl Default for ServerSettings {
    fn default() -> Self {
        Self {
            name: "MyFlix".into(),
            bind: "0.0.0.0:8420".into(),
            web_dir: None,
            shutdown_grace_secs: 10,
        }
    }
}

impl ServerSettings {
    pub fn bind_addr(&self) -> Result<SocketAddr, String> {
        self.bind
            .parse()
            .map_err(|e| format!("bind `{}` is not an address:port ({e})", self.bind))
    }
}

impl SettingsSection for ServerSettings {
    const KEY: &'static str = "server";
    const TITLE: &'static str = "Server";

    fn validate(&self) -> Result<(), String> {
        self.bind_addr()?;
        if self.name.trim().is_empty() {
            return Err("name must not be empty".into());
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct LoggingSettings {
    /// Log filter, e.g. `info` or `info,myflix_api=debug`. `RUST_LOG`, if set, wins.
    pub level: String,
    /// Output format. `json` is one object per line, for log collectors.
    pub format: LogFormat,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum LogFormat {
    /// Human-readable, colored when writing to a terminal.
    Pretty,
    /// Newline-delimited JSON.
    Json,
}

impl Default for LoggingSettings {
    fn default() -> Self {
        Self {
            level: "info".into(),
            format: LogFormat::Pretty,
        }
    }
}

impl SettingsSection for LoggingSettings {
    const KEY: &'static str = "logging";
    const TITLE: &'static str = "Logging";
}

/// Where the server keeps its files. Set by CLI flags or `MYFLIX_{CONFIG,DATA,CACHE}_DIR`;
/// otherwise the platform defaults (XDG on Linux, `%APPDATA%` on Windows). The container
/// image sets `/config`, `/data` and `/cache`.
#[derive(Debug, Clone)]
pub struct Dirs {
    /// `myflix.toml` lives here.
    pub config: PathBuf,
    /// Database, metadata, images.
    pub data: PathBuf,
    /// Transcodes and other disposable files. Safe to put on tmpfs.
    pub cache: PathBuf,
}

impl Dirs {
    pub fn resolve(
        config: Option<PathBuf>,
        data: Option<PathBuf>,
        cache: Option<PathBuf>,
    ) -> anyhow::Result<Self> {
        let project = directories::ProjectDirs::from("", "", "myflix");
        let fallback = |pick: fn(&directories::ProjectDirs) -> PathBuf| {
            project.as_ref().map(pick).ok_or_else(|| {
                anyhow::anyhow!("no home directory; pass --config-dir/--data-dir/--cache-dir")
            })
        };
        Ok(Self {
            config: config.map_or_else(|| fallback(|p| p.config_dir().to_owned()), Ok)?,
            data: data.map_or_else(|| fallback(|p| p.data_local_dir().to_owned()), Ok)?,
            cache: cache.map_or_else(|| fallback(|p| p.cache_dir().to_owned()), Ok)?,
        })
    }

    pub fn config_file(&self) -> PathBuf {
        self.config.join("myflix.toml")
    }

    pub fn create_all(&self) -> std::io::Result<()> {
        for dir in [&self.config, &self.data, &self.cache] {
            std::fs::create_dir_all(dir)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registry_loads_defaults() {
        let loaded = registry().load_from(&registry().defaults()).unwrap();
        assert_eq!(
            loaded.settings.get::<ServerSettings>(),
            ServerSettings::default()
        );
        assert_eq!(
            loaded.settings.get::<LoggingSettings>(),
            LoggingSettings::default()
        );
    }

    #[test]
    fn bad_bind_is_rejected() {
        let settings = ServerSettings {
            bind: "localhost".into(),
            ..Default::default()
        };
        assert!(settings.validate().unwrap_err().contains("localhost"));
    }
}
