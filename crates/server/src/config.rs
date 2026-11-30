//! Settings sections owned by the server binary, and where its directories live.

use std::net::SocketAddr;
use std::path::PathBuf;

use nitrate_settings::{SettingsRegistry, SettingsSection};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Every settings section the server knows about. Adding a section means registering it
/// here; it then shows up in `settings.schema.json` and (later) the dashboard.
pub fn registry() -> SettingsRegistry {
    let mut registry = SettingsRegistry::new();
    registry
        .register::<ServerSettings>()
        .register::<LoggingSettings>()
        .register::<AuthSettings>()
        .register::<LibrarySettings>()
        .register::<MetadataSettings>();
    registry
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct AuthSettings {
    /// Sign devices out after this many days without activity.
    pub session_days: u32,
    /// Mark the session cookie `Secure`. Turn on when Nitrate is served over HTTPS
    /// (e.g. behind a TLS reverse proxy); browsers then never send it over plain HTTP.
    pub secure_cookies: bool,
}

impl Default for AuthSettings {
    fn default() -> Self {
        Self {
            session_days: 30,
            secure_cookies: false,
        }
    }
}

impl SettingsSection for AuthSettings {
    const KEY: &'static str = "auth";
    const TITLE: &'static str = "Accounts & sign-in";

    fn validate(&self) -> Result<(), String> {
        if self.session_days == 0 {
            return Err("session_days must be at least 1".into());
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct LibrarySettings {
    /// Rescan a library shortly after files in it change. Network shares (NFS/SMB)
    /// usually don't report changes; the periodic scan covers them.
    #[schemars(extend("x-restart" = true))]
    pub watch_files: bool,
    /// Rescan every library this often, in minutes. 0 turns periodic scans off.
    #[schemars(extend("x-restart" = true))]
    pub scan_interval_minutes: u64,
    /// Files probed in parallel during a scan. Raise for fast local disks, lower for
    /// slow network shares.
    #[schemars(extend("x-restart" = true))]
    pub probe_concurrency: u32,
    /// Index keyframes of every video in the background (needed for seamless quality
    /// switching later). Reads each file once.
    #[schemars(extend("x-restart" = true))]
    pub extract_keyframes: bool,
    /// The `ffprobe` executable.
    #[schemars(extend("x-restart" = true))]
    pub ffprobe_path: String,
}

impl Default for LibrarySettings {
    fn default() -> Self {
        Self {
            watch_files: true,
            scan_interval_minutes: 360,
            probe_concurrency: 2,
            extract_keyframes: true,
            ffprobe_path: "ffprobe".into(),
        }
    }
}

impl SettingsSection for LibrarySettings {
    const KEY: &'static str = "library";
    const TITLE: &'static str = "Libraries";

    fn validate(&self) -> Result<(), String> {
        if !(1..=32).contains(&self.probe_concurrency) {
            return Err("probe_concurrency must be between 1 and 32".into());
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct MetadataSettings {
    /// Your own TMDB API key (v3 key or v4 read-access token). Leave empty to use the key
    /// built into this release, if it has one.
    #[schemars(extend("x-secret" = true, "x-restart" = true))]
    pub tmdb_api_key: Option<String>,
    /// Use TMDB at all. Off: only local NFO files and artwork are used.
    #[schemars(extend("x-restart" = true))]
    pub tmdb_enabled: bool,
    /// Language (and region, for age ratings) of fetched metadata, e.g. `en-US`, `de-DE`.
    #[schemars(extend("x-restart" = true))]
    pub language: String,
    /// Download posters and backdrops when there are no local images.
    #[schemars(extend("x-restart" = true))]
    pub download_images: bool,
}

impl Default for MetadataSettings {
    fn default() -> Self {
        Self {
            tmdb_api_key: None,
            tmdb_enabled: true,
            language: "en-US".into(),
            download_images: true,
        }
    }
}

impl SettingsSection for MetadataSettings {
    const KEY: &'static str = "metadata";
    const TITLE: &'static str = "Metadata";

    fn validate(&self) -> Result<(), String> {
        let ok = self.language.len() == 5
            && self.language.as_bytes()[2] == b'-'
            && self.language[..2].chars().all(|c| c.is_ascii_lowercase())
            && self.language[3..].chars().all(|c| c.is_ascii_uppercase());
        if !ok {
            return Err(format!(
                "language `{}` must look like `en-US`",
                self.language
            ));
        }
        Ok(())
    }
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
            name: "Nitrate".into(),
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
    /// Log filter, e.g. `info` or `info,nitrate_api=debug`. `RUST_LOG`, if set, wins.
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

/// Where the server keeps its files. Set by CLI flags or `NITRATE_{CONFIG,DATA,CACHE}_DIR`;
/// otherwise the platform defaults (XDG on Linux, `%APPDATA%` on Windows). The container
/// image sets `/config`, `/data` and `/cache`.
#[derive(Debug, Clone)]
pub struct Dirs {
    /// `nitrate.toml` lives here.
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
        let project = directories::ProjectDirs::from("", "", "nitrate");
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
        self.config.join("nitrate.toml")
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
