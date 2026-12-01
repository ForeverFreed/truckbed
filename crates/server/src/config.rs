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
        .register::<MetadataSettings>()
        .register::<TranscodingSettings>();
    registry
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct AuthSettings {
    /// Stay signed in for
    ///
    /// Days a device stays signed in without being used.
    #[schemars(extend("x-restart" = true), range(min = 1))]
    pub session_days: u32,
    /// HTTPS-only sign-in cookie
    ///
    /// Turn on when Nitrate is reached over HTTPS, e.g. behind a reverse proxy. Browsers then
    /// never send the sign-in cookie over plain HTTP.
    #[schemars(extend(
        "x-restart" = true,
        "x-category" = "networking",
        "x-advanced" = true,
        "x-docs" = "settings.md#https-only-sign-in-cookie"
    ))]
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
    const CATEGORY: &'static str = "users";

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
    /// Watch folders for changes
    ///
    /// Scan a library shortly after files in it change. Network shares usually don't report
    /// changes, so the regular scan covers them.
    #[schemars(extend("x-restart" = true))]
    pub watch_files: bool,
    /// Scan every
    ///
    /// Minutes between automatic scans of every library. 0 turns them off.
    #[schemars(extend("x-restart" = true))]
    pub scan_interval_minutes: u64,
    /// Files analysed at once
    ///
    /// How many files a scan reads in parallel. Raise it for fast local disks, lower it for
    /// slow network shares.
    #[schemars(extend("x-restart" = true, "x-advanced" = true), range(min = 1, max = 32))]
    pub probe_concurrency: u32,
    /// Index for fast seeking
    ///
    /// Read every video once in the background, so playback can switch quality and seek
    /// without gaps.
    #[schemars(extend(
        "x-restart" = true,
        "x-advanced" = true,
        "x-docs" = "settings.md#index-for-fast-seeking"
    ))]
    pub extract_keyframes: bool,
    /// ffprobe program
    ///
    /// The ffprobe program used to analyse files: a name on the PATH or a full path.
    #[schemars(extend("x-restart" = true, "x-advanced" = true))]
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
    const CATEGORY: &'static str = "libraries";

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
    /// Your TMDB API key
    ///
    /// Your own key from themoviedb.org (a v3 key or a v4 read-access token). Leave empty to
    /// use the key built into Nitrate.
    #[schemars(extend(
        "x-secret" = true,
        "x-restart" = true,
        "x-advanced" = true,
        "x-docs" = "settings.md#your-tmdb-api-key"
    ))]
    pub tmdb_api_key: Option<String>,
    /// Fetch details from TMDB
    ///
    /// Get titles, descriptions, cast and artwork from The Movie Database. Off: only the
    /// files' own NFO files and images are used.
    #[schemars(extend(
        "x-restart" = true,
        "x-rescan" = true,
        "x-docs" = "settings.md#metadata-settings-and-existing-titles"
    ))]
    pub tmdb_enabled: bool,
    /// Metadata language
    ///
    /// Language and region of titles, descriptions and age ratings, e.g. en-US or de-DE.
    #[schemars(extend(
        "x-restart" = true,
        "x-rescan" = true,
        "x-docs" = "settings.md#metadata-settings-and-existing-titles"
    ))]
    pub language: String,
    /// Download artwork
    ///
    /// Download posters and backdrops for titles that have no images next to their files.
    #[schemars(extend(
        "x-restart" = true,
        "x-rescan" = true,
        "x-docs" = "settings.md#metadata-settings-and-existing-titles"
    ))]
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
    const CATEGORY: &'static str = "libraries";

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
    /// Server name
    ///
    /// Shown to users and on the sign-in screens of apps.
    #[schemars(extend("x-restart" = true))]
    pub name: String,
    /// Listen address
    ///
    /// Address and port the server listens on. 0.0.0.0:8420 is every IPv4 network,
    /// [::]:8420 is IPv6 (and usually IPv4 too).
    #[schemars(extend(
        "x-restart" = true,
        "x-category" = "networking",
        "x-docs" = "settings.md#listen-address"
    ))]
    pub bind: String,
    /// Web app folder
    ///
    /// Serve the web app from this folder instead of the copy built into the server. For
    /// development.
    #[schemars(extend("x-restart" = true, "x-category" = "networking", "x-advanced" = true))]
    pub web_dir: Option<PathBuf>,
    /// Shutdown grace period
    ///
    /// Seconds to let open connections finish when the server stops or restarts.
    #[schemars(extend("x-restart" = true, "x-advanced" = true))]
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
    /// Log detail
    ///
    /// How much the server writes to its log: error, warn, info, debug or trace. Experts can
    /// set it per part, e.g. info,nitrate_api=debug. RUST_LOG, when set, wins.
    #[schemars(extend("x-restart" = true, "x-docs" = "settings.md#log-detail"))]
    pub level: String,
    /// Log format
    ///
    /// pretty is easy to read; json writes one object per line, for log collectors.
    #[schemars(extend("x-restart" = true, "x-advanced" = true))]
    pub format: LogFormat,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum LogFormat {
    /// Easy to read; coloured in a terminal.
    Pretty,
    /// One JSON object per line.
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
    const CATEGORY: &'static str = "logs";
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

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct TranscodingSettings {
    /// ffmpeg program
    ///
    /// The ffmpeg program used to convert video: a name on the PATH or a full path.
    #[schemars(extend("x-restart" = true, "x-advanced" = true))]
    pub ffmpeg_path: String,
    /// Graphics card
    ///
    /// Convert video on a graphics card when one works; it's much faster than the processor.
    /// If the card fails on a file, that playback continues on the processor.
    #[schemars(extend("x-restart" = true, "x-docs" = "settings.md#graphics-card"))]
    pub hardware_acceleration: HardwareAcceleration,
    /// Graphics card device
    ///
    /// Which card to use when there are several. Empty: the first one found.
    #[schemars(extend("x-restart" = true))]
    pub vaapi_device: Option<String>,
    /// Processor encoding speed
    ///
    /// Faster presets use less processor time; slower ones give smaller, sharper video.
    #[schemars(extend(
        "x-restart" = true,
        "x-advanced" = true,
        "x-docs" = "settings.md#processor-encoding-speed"
    ))]
    pub software_preset: SoftwarePreset,
    /// Highest quality
    ///
    /// Never convert video above this height in pixels (e.g. 1080), whatever the original
    /// is. Empty: no limit.
    #[schemars(extend("x-restart" = true), range(min = 144))]
    pub max_height: Option<u32>,
    /// Conversions at once
    ///
    /// How many videos can be converted at the same time. Playing a file as it is, or
    /// repackaging it, doesn't count.
    #[schemars(extend("x-restart" = true), range(min = 1))]
    pub max_transcodes: u32,
    /// Segment length
    ///
    /// Seconds of video per streaming segment.
    #[schemars(extend("x-restart" = true, "x-advanced" = true), range(min = 2, max = 10))]
    pub segment_seconds: u32,
    /// Convert ahead by
    ///
    /// Pause converting when this many seconds are ready ahead of the player.
    #[schemars(extend("x-restart" = true, "x-advanced" = true))]
    pub throttle_seconds: u32,
    /// End idle playback after
    ///
    /// Seconds without requests (e.g. a paused player) before a playback is ended.
    #[schemars(extend("x-restart" = true, "x-advanced" = true), range(min = 30))]
    pub idle_timeout_seconds: u32,
    /// Conversion folder
    ///
    /// Where converted video is written while it plays. A fast SSD or a RAM disk is ideal.
    /// Empty: a folder in the cache directory.
    #[schemars(extend("x-restart" = true, "x-advanced" = true))]
    pub transcode_dir: Option<String>,
    /// Qualities per playback
    ///
    /// How many qualities a player can switch between, the best one included. Lower ones
    /// are only converted while a player uses them. 1 turns switching off.
    #[schemars(
        extend(
            "x-restart" = true,
            "x-advanced" = true,
            "x-docs" = "settings.md#qualities-per-playback"
        ),
        range(min = 1, max = 5)
    )]
    pub abr_renditions: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum HardwareAcceleration {
    /// Use a graphics card if one works, otherwise the processor.
    Auto,
    /// Always use the processor.
    None,
    /// VAAPI: AMD and Intel graphics cards on Linux. Falls back to the processor.
    Vaapi,
}

/// x264 presets, fastest first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum SoftwarePreset {
    Ultrafast,
    Superfast,
    Veryfast,
    Faster,
    Fast,
    Medium,
    Slow,
    Slower,
    Veryslow,
}

impl SoftwarePreset {
    /// The x264 preset name.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ultrafast => "ultrafast",
            Self::Superfast => "superfast",
            Self::Veryfast => "veryfast",
            Self::Faster => "faster",
            Self::Fast => "fast",
            Self::Medium => "medium",
            Self::Slow => "slow",
            Self::Slower => "slower",
            Self::Veryslow => "veryslow",
        }
    }
}

impl Default for TranscodingSettings {
    fn default() -> Self {
        Self {
            ffmpeg_path: "ffmpeg".into(),
            hardware_acceleration: HardwareAcceleration::Auto,
            vaapi_device: None,
            software_preset: SoftwarePreset::Veryfast,
            max_height: None,
            max_transcodes: 4,
            segment_seconds: 6,
            throttle_seconds: 90,
            idle_timeout_seconds: 300,
            transcode_dir: None,
            abr_renditions: 4,
        }
    }
}

impl SettingsSection for TranscodingSettings {
    const KEY: &'static str = "transcoding";
    const TITLE: &'static str = "Transcoding";
    const CATEGORY: &'static str = "transcoding";

    fn validate(&self) -> Result<(), String> {
        if !(2..=10).contains(&self.segment_seconds) {
            return Err("segment_seconds must be between 2 and 10".into());
        }
        if self.max_transcodes == 0 {
            return Err("max_transcodes must be at least 1".into());
        }
        if self.max_height.is_some_and(|h| h < 144) {
            return Err("max_height must be at least 144".into());
        }
        if self.throttle_seconds < 2 * self.segment_seconds {
            return Err("throttle_seconds must be at least twice segment_seconds".into());
        }
        if self.idle_timeout_seconds < 30 {
            return Err("idle_timeout_seconds must be at least 30".into());
        }
        Ok(())
    }
}
