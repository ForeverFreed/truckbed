//! Settings sections owned by the server binary, and where its directories live.
//!
//! The doc comments on settings fields are also the help text the dashboard shows, so they
//! are plain sentences, not Markdown: an address like `[::]:8420` or a bare web address in
//! them is meant literally, and rustdoc's link lints don't apply.
#![allow(rustdoc::broken_intra_doc_links, rustdoc::bare_urls)]

use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::time::Duration;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use tracing_subscriber::EnvFilter;
use tracing_subscriber::filter::LevelFilter;
use truckbed_core::model::SettingsArea;
use truckbed_settings::{SettingsRegistry, SettingsSection};

/// Every settings section the server knows about. Adding a section means registering it
/// here; it then shows up in `settings.schema.json` and the dashboard.
pub fn registry() -> SettingsRegistry {
    let mut registry = SettingsRegistry::new();
    registry
        .register::<ServerSettings>()
        .register::<LoggingSettings>()
        .register::<AuthSettings>()
        .register::<EmailSettings>()
        .register::<LibrarySettings>()
        .register::<MetadataSettings>()
        .register::<TranscodingSettings>()
        .register::<PlaybackSettings>()
        .register::<PluginsSettings>()
        .register::<MetricsSettings>()
        // Each plugin's own settings: `[plugin.<id>]`, checked by the plugin host.
        .reserve("plugin");
    registry
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct PlaybackSettings {
    /// Watched for at least
    ///
    /// Seconds a playback must actually play before it goes into the watch history and the
    /// statistics. 0: every playback does.
    pub history_min_seconds: u32,
    /// End playback paused for longer than
    ///
    /// Minutes a playback may stay paused before the server ends it. The viewer is told why
    /// and can carry on. A video that is converted keeps its place among the conversions at
    /// once while it is paused. 0: no limit.
    pub paused_timeout_minutes: u32,
    /// Message when the server stops
    ///
    /// Shown to everyone watching when the server stops or restarts, up to 500 characters.
    /// Empty: a standard sentence saying the server is stopping or restarting.
    pub shutdown_message: Option<String>,
    /// Titles in Continue watching
    ///
    /// The most unfinished titles the Home page's Continue watching row shows, most recently
    /// played first, from 1 to 100.
    #[schemars(range(min = 1, max = 100))]
    pub continue_watching_count: u32,
    /// Continue watching looks back
    ///
    /// Weeks. A title last played longer ago than this isn't shown; its progress is kept, and
    /// playing it again brings it back. 0: however long ago.
    #[schemars(range(max = 520))]
    pub continue_watching_weeks: u32,
    /// Bitrate limit for remote streams
    ///
    /// Mbit/s. A stream to an address outside the local networks is sent at most this much:
    /// a file above it is converted, and a stream with several qualities offers none above
    /// it. 0: no limit.
    #[schemars(extend("x-docs" = "settings.md#bitrate-limit-for-remote-streams"))]
    pub remote_max_bitrate_mbps: u32,
}

impl Default for PlaybackSettings {
    fn default() -> Self {
        let policy = truckbed_api::playbacks::PlaybackPolicy::default();
        Self {
            history_min_seconds: policy.history_min_seconds,
            paused_timeout_minutes: policy.paused_timeout_minutes,
            shutdown_message: policy.shutdown_message,
            continue_watching_count: policy.continue_watching_count,
            continue_watching_weeks: policy.continue_watching_weeks,
            remote_max_bitrate_mbps: policy.remote_max_bitrate_mbps,
        }
    }
}

impl SettingsSection for PlaybackSettings {
    const KEY: &'static str = "playback";
    const TITLE: &'static str = "Playback";
    const AREA: SettingsArea = SettingsArea::Playback;
    const CATEGORY: &'static str = "playback";

    fn validate(&self) -> Result<(), String> {
        let max = truckbed_api::dto::MESSAGE_MAX_CHARS;
        if let Some(text) = &self.shutdown_message
            && text.trim().chars().count() > max
        {
            return Err(format!("shutdown_message must be at most {max} characters"));
        }
        if !(1..=100).contains(&self.continue_watching_count) {
            return Err("continue_watching_count must be between 1 and 100".into());
        }
        if self.continue_watching_weeks > 520 {
            return Err("continue_watching_weeks must be at most 520".into());
        }
        Ok(())
    }
}

/// The playback settings from saved settings: what the API applies without a restart.
pub fn playback_policy(
    settings: &truckbed_settings::Settings,
) -> truckbed_api::playbacks::PlaybackPolicy {
    let playback: PlaybackSettings = settings.get();
    truckbed_api::playbacks::PlaybackPolicy {
        history_min_seconds: playback.history_min_seconds,
        paused_timeout_minutes: playback.paused_timeout_minutes,
        // Trimmed; nothing left is no message.
        shutdown_message: playback
            .shutdown_message
            .map(|text| text.trim().to_owned())
            .filter(|text| !text.is_empty()),
        continue_watching_count: playback.continue_watching_count,
        continue_watching_weeks: playback.continue_watching_weeks,
        remote_max_bitrate_mbps: playback.remote_max_bitrate_mbps,
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct MetricsSettings {
    /// Record system metrics
    ///
    /// Measure the server's processor, memory, graphics card and network use for the graphs
    /// on this page. Off: nothing new is recorded, and what was recorded is still deleted
    /// once it's older than the time it is kept for.
    #[schemars(extend("x-restart" = true, "x-docs" = "settings.md#system-metrics"))]
    pub enabled: bool,
    /// Measure every
    ///
    /// Seconds between two measurements.
    #[schemars(extend("x-restart" = true, "x-advanced" = true), range(min = 5, max = 300))]
    pub sample_seconds: u32,
    /// Keep metrics for
    ///
    /// Days measurements are kept. After a day they are averaged over 5 minutes.
    #[schemars(extend("x-restart" = true), range(min = 1, max = 365))]
    pub retention_days: u32,
}

impl Default for MetricsSettings {
    fn default() -> Self {
        let config = truckbed_metrics::MetricsConfig::default();
        Self {
            enabled: config.enabled,
            sample_seconds: config.sample_seconds(),
            retention_days: config.retention_days,
        }
    }
}

impl SettingsSection for MetricsSettings {
    const KEY: &'static str = "metrics";
    const TITLE: &'static str = "Metrics";
    const AREA: SettingsArea = SettingsArea::Metrics;
    const CATEGORY: &'static str = "metrics";

    fn validate(&self) -> Result<(), String> {
        if !(5..=300).contains(&self.sample_seconds) {
            return Err("sample_seconds must be between 5 and 300".into());
        }
        if !(1..=365).contains(&self.retention_days) {
            return Err("retention_days must be between 1 and 365".into());
        }
        Ok(())
    }
}

impl MetricsSettings {
    /// What the sampler runs with.
    pub fn config(&self) -> truckbed_metrics::MetricsConfig {
        truckbed_metrics::MetricsConfig {
            enabled: self.enabled,
            sample_every: Duration::from_secs(self.sample_seconds.into()),
            retention_days: self.retention_days,
            ..truckbed_metrics::MetricsConfig::default()
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct PluginsSettings {
    /// Run plugins
    ///
    /// Load and run installed plugins. Off: no plugin runs, and none can be installed.
    #[schemars(extend("x-restart" = true, "x-docs" = "plugins.md"))]
    pub enabled: bool,
    /// Plugins folder
    ///
    /// Where plugin files are kept. Empty: the plugins folder in the data folder.
    #[schemars(extend("x-restart" = true, "x-advanced" = true))]
    pub directory: Option<PathBuf>,
    /// Allow plugin scripts
    ///
    /// Lets the app load the scripts of plugins whose scripts an admin approved. A plugin
    /// script runs in the app with the full access of whoever is signed in, and nothing
    /// sandboxes it. Turn this on only for plugins you trust completely.
    #[schemars(extend("x-docs" = "plugins.md#scripts"))]
    pub allow_scripts: bool,
}

impl Default for PluginsSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            directory: None,
            allow_scripts: false,
        }
    }
}

/// `plugins.allow_scripts` from saved settings: the API applies it without a restart.
pub fn allow_plugin_scripts(settings: &truckbed_settings::Settings) -> bool {
    settings.get::<PluginsSettings>().allow_scripts
}

impl SettingsSection for PluginsSettings {
    const KEY: &'static str = "plugins";
    const TITLE: &'static str = "Plugins";
    const AREA: SettingsArea = SettingsArea::Plugins;
    const CATEGORY: &'static str = "plugins";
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
    /// Turn on when TruckBed is reached over HTTPS, e.g. behind a reverse proxy. Browsers then
    /// never send the sign-in cookie over plain HTTP.
    #[schemars(extend(
        "x-restart" = true,
        "x-category" = "networking",
        "x-advanced" = true,
        "x-docs" = "settings.md#https-only-sign-in-cookie"
    ))]
    pub secure_cookies: bool,
    /// Anyone can create an account
    ///
    /// Shows "Create account" on the sign-in page to everyone who can reach the server.
    /// Off: only people with an invite link, or accounts you make, can sign in.
    #[schemars(extend("x-docs" = "settings.md#anyone-can-create-an-account"))]
    pub open_signup: bool,
    /// New accounts see the default role's libraries
    ///
    /// For accounts made through open sign-up, which get the default role. Off: they see
    /// no library until you give them access. Invite links say which role and libraries
    /// they give.
    #[schemars(extend("x-advanced" = true))]
    pub signup_all_libraries: bool,
    /// Confirm email addresses
    ///
    /// People who sign up must open a link sent to their email address before they can
    /// sign in. Needs email to be set up.
    pub verify_email: bool,
    /// Password reset by email
    ///
    /// "Forgot password?" on the sign-in page sends a reset link to the account's confirmed
    /// email address. Needs email to be set up. Someone who manages users can send that link
    /// from Server → Users whether or not this is on.
    pub password_reset: bool,
    /// Require two-step sign-in
    ///
    /// Who must add an authenticator app or a passkey. They're asked to right after signing
    /// in, and can't use the server until they have.
    #[schemars(extend("x-docs" = "settings.md#require-two-step-sign-in"))]
    pub require_mfa: RequireMfa,
    /// Sign in with a code
    ///
    /// TVs and other devices can sign in by showing a code that someone signed in on
    /// another device approves, instead of typing a password with a remote.
    pub quick_connect: bool,
}

/// Who must use a second sign-in step.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum RequireMfa {
    /// Nobody: it's optional.
    #[default]
    #[schemars(title = "Optional")]
    Off,
    /// Everyone whose role manages the server.
    #[schemars(title = "Required for admins")]
    Admins,
    /// Everyone.
    #[schemars(title = "Required for everyone")]
    Everyone,
}

impl Default for AuthSettings {
    fn default() -> Self {
        Self {
            session_days: 30,
            secure_cookies: false,
            open_signup: false,
            signup_all_libraries: false,
            verify_email: false,
            password_reset: false,
            require_mfa: RequireMfa::Off,
            quick_connect: true,
        }
    }
}

impl SettingsSection for AuthSettings {
    const KEY: &'static str = "auth";
    const TITLE: &'static str = "Accounts & sign-in";
    const AREA: SettingsArea = SettingsArea::SignIn;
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
pub struct EmailSettings {
    /// Mail server
    ///
    /// The SMTP server that sends TruckBed's email (password resets, confirmations,
    /// invitations), e.g. smtp.example.com. Empty: no email.
    #[schemars(extend("x-docs" = "settings.md#email"))]
    pub smtp_host: Option<String>,
    /// Port
    ///
    /// Usually 587 with STARTTLS, or 465 with TLS.
    #[schemars(range(min = 1, max = 65535))]
    pub smtp_port: u16,
    /// Connection security
    ///
    /// How the connection to the mail server is encrypted.
    pub smtp_security: SmtpSecurity,
    /// Username
    ///
    /// For signing in to the mail server. Empty if it doesn't need one.
    pub smtp_username: Option<String>,
    /// Password
    ///
    /// For signing in to the mail server. Changing the server, the port or the connection
    /// security asks for it again.
    #[schemars(extend(
        "x-secret" = true,
        "x-secret-for" = ["smtp_host", "smtp_port", "smtp_security"]
    ))]
    pub smtp_password: Option<String>,
    /// Sender
    ///
    /// Who the email comes from, e.g. TruckBed <truckbed@example.com>. Many mail servers only
    /// accept their own addresses here.
    pub from_address: Option<String>,
}

/// How the connection to the mail server is protected.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum SmtpSecurity {
    /// STARTTLS (usually port 587).
    #[default]
    #[schemars(title = "STARTTLS")]
    Starttls,
    /// TLS (usually port 465).
    #[schemars(title = "TLS")]
    Tls,
    /// None: only for a mail relay on the same machine or network.
    #[schemars(title = "None")]
    None,
}

impl Default for EmailSettings {
    fn default() -> Self {
        Self {
            smtp_host: None,
            smtp_port: 587,
            smtp_security: SmtpSecurity::Starttls,
            smtp_username: None,
            smtp_password: None,
            from_address: None,
        }
    }
}

impl EmailSettings {
    /// The mail server to use; `None` when email isn't set up.
    pub fn smtp(&self) -> Result<Option<truckbed_auth::mail::SmtpConfig>, String> {
        let Some(host) = self
            .smtp_host
            .as_deref()
            .map(str::trim)
            .filter(|h| !h.is_empty())
        else {
            return Ok(None);
        };
        let from = self
            .from_address
            .as_deref()
            .map(str::trim)
            .filter(|f| !f.is_empty())
            .ok_or("email needs a sender address (from_address)")?;
        let config = truckbed_auth::mail::SmtpConfig {
            host: host.to_owned(),
            port: self.smtp_port,
            security: match self.smtp_security {
                SmtpSecurity::Starttls => truckbed_auth::mail::SmtpSecurity::StartTls,
                SmtpSecurity::Tls => truckbed_auth::mail::SmtpSecurity::Tls,
                SmtpSecurity::None => truckbed_auth::mail::SmtpSecurity::None,
            },
            username: self.smtp_username.clone().filter(|u| !u.trim().is_empty()),
            password: self.smtp_password.clone().filter(|p| !p.is_empty()),
            from: from.to_owned(),
        };
        config.validate()?;
        Ok(Some(config))
    }
}

impl SettingsSection for EmailSettings {
    const KEY: &'static str = "email";
    const TITLE: &'static str = "Email";
    const AREA: SettingsArea = SettingsArea::Email;
    const CATEGORY: &'static str = "users";

    fn validate(&self) -> Result<(), String> {
        if self.smtp_port == 0 {
            return Err("smtp_port must be 1-65535".into());
        }
        self.smtp().map(|_| ())
    }
}

/// The sign-in policy from saved settings: what the API applies without a restart.
pub fn account_policy(
    settings: &truckbed_settings::Settings,
) -> Result<truckbed_api::accounts::AccountPolicy, String> {
    use truckbed_api::accounts::{AccountPolicy, IpNet, MfaRequirement};
    let auth: AuthSettings = settings.get();
    let email: EmailSettings = settings.get();
    let server: ServerSettings = settings.get();
    Ok(AccountPolicy {
        open_signup: auth.open_signup,
        signup_all_libraries: auth.signup_all_libraries,
        verify_email: auth.verify_email,
        password_reset: auth.password_reset,
        require_mfa: match auth.require_mfa {
            RequireMfa::Off => MfaRequirement::Off,
            RequireMfa::Admins => MfaRequirement::Admins,
            RequireMfa::Everyone => MfaRequirement::Everyone,
        },
        quick_connect: auth.quick_connect,
        public_url: server.public_url()?,
        trusted_proxies: server
            .trusted_proxies
            .iter()
            .map(|p| IpNet::parse(p))
            .collect::<Result<_, _>>()?,
        local_networks: server
            .local_networks
            .iter()
            .map(|p| IpNet::parse(p))
            .collect::<Result<_, _>>()?,
        smtp: email.smtp()?,
    })
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct LibrarySettings {
    /// Watch folders for changes
    ///
    /// Scan a library shortly after files in it change. Network shares usually don't report
    /// changes, so the regular scan covers them.
    #[schemars(extend("x-restart" = true, "x-docs" = "settings.md#watch-folders-for-changes"))]
    pub watch_files: bool,
    /// Scan every
    ///
    /// Minutes between automatic scans of every library, up to a year (525600). 0 turns
    /// them off.
    #[schemars(
        extend("x-restart" = true, "x-docs" = "settings.md#watch-folders-for-changes"),
        range(max = 525600)
    )]
    pub scan_interval_minutes: u64,
    /// Files analyzed at once
    ///
    /// How many files the library index analyzes in parallel. Raise it for fast local
    /// disks, lower it for slow network shares.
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
    /// The ffprobe program used to analyze files: a name on the PATH or a full path.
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

const MAX_SCAN_INTERVAL_MINUTES: u64 = 365 * 24 * 60;

impl LibrarySettings {
    /// Time between automatic scans; `None` when they're off.
    pub fn scan_interval(&self) -> Option<Duration> {
        (self.scan_interval_minutes > 0)
            .then(|| Duration::from_secs(self.scan_interval_minutes.saturating_mul(60)))
    }
}

impl SettingsSection for LibrarySettings {
    const KEY: &'static str = "library";
    const TITLE: &'static str = "Libraries";
    const AREA: SettingsArea = SettingsArea::Library;
    const CATEGORY: &'static str = "libraries";

    fn validate(&self) -> Result<(), String> {
        if !(1..=32).contains(&self.probe_concurrency) {
            return Err("probe_concurrency must be between 1 and 32".into());
        }
        if self.scan_interval_minutes > MAX_SCAN_INTERVAL_MINUTES {
            return Err(format!(
                "scan_interval_minutes must be at most {MAX_SCAN_INTERVAL_MINUTES} (a year)"
            ));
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
    /// use the key built into TruckBed.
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
    const AREA: SettingsArea = SettingsArea::Metadata;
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
    /// Shown in the app beside the logo, on the sign-in page and in the browser tab, and in
    /// emails, invites and authenticator apps.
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
    /// Seconds to let open connections finish when the server stops or restarts. Keep it
    /// well below the time Docker or your service manager gives the server to stop.
    #[schemars(extend(
        "x-restart" = true,
        "x-advanced" = true,
        "x-docs" = "settings.md#shutdown-grace-period"
    ))]
    pub shutdown_grace_secs: u64,
    /// Public address
    ///
    /// The address people use to reach TruckBed, e.g. https://media.example.com. Links in
    /// emails (password resets, invitations) point here.
    #[schemars(extend("x-category" = "networking", "x-docs" = "settings.md#public-address"))]
    pub public_url: Option<String>,
    /// Trusted proxies
    ///
    /// Reverse proxies (addresses or networks like 172.18.0.0/16) whose X-Forwarded-For
    /// header says who the real client is. Sign-in throttling uses it. A proxy on another
    /// machine or in another container has to be added here.
    #[schemars(extend(
        "x-category" = "networking",
        "x-advanced" = true,
        "x-docs" = "settings.md#trusted-proxies"
    ))]
    pub trusted_proxies: Vec<String>,
    /// Local networks
    ///
    /// Address ranges (like 192.168.0.0/16) whose streams are local. A stream from any other
    /// address is remote: the bitrate limit for remote streams and each role's remote stream
    /// count apply to it.
    #[schemars(extend(
        "x-category" = "networking",
        "x-advanced" = true,
        "x-docs" = "settings.md#local-networks"
    ))]
    pub local_networks: Vec<String>,
    /// Sites that may embed TruckBed
    ///
    /// Web addresses (like https://dash.example.com) that may show TruckBed inside their own
    /// pages, for dashboards that frame their apps. * allows every site. Empty: none.
    #[schemars(extend(
        "x-restart" = true,
        "x-category" = "networking",
        "x-advanced" = true,
        "x-docs" = "settings.md#sites-that-may-embed-truckbed"
    ))]
    pub frame_ancestors: Vec<String>,
}

impl Default for ServerSettings {
    fn default() -> Self {
        Self {
            name: "TruckBed".into(),
            bind: "0.0.0.0:8420".into(),
            web_dir: None,
            // Below the 10 seconds Docker gives a container, with time left to close up.
            shutdown_grace_secs: 5,
            public_url: None,
            trusted_proxies: truckbed_api::accounts::DEFAULT_TRUSTED_PROXIES
                .iter()
                .map(|net| (*net).to_owned())
                .collect(),
            local_networks: truckbed_api::accounts::DEFAULT_LOCAL_NETWORKS
                .iter()
                .map(|net| (*net).to_owned())
                .collect(),
            frame_ancestors: Vec::new(),
        }
    }
}

impl ServerSettings {
    /// `public_url` checked and without a trailing slash; `None` when empty.
    pub fn public_url(&self) -> Result<Option<String>, String> {
        let Some(url) = self
            .public_url
            .as_deref()
            .map(str::trim)
            .filter(|u| !u.is_empty())
        else {
            return Ok(None);
        };
        let rest = url
            .strip_prefix("https://")
            .or_else(|| url.strip_prefix("http://"))
            .ok_or_else(|| format!("public_url `{url}` must start with http:// or https://"))?;
        if rest.is_empty() || rest.contains(char::is_whitespace) || rest.contains(['?', '#']) {
            return Err(format!("public_url `{url}` isn't a web address"));
        }
        Ok(Some(url.trim_end_matches('/').to_owned()))
    }

    /// `frame_ancestors` checked and trimmed: each `*` or `scheme://host[:port]` (the host
    /// may start with `*.`).
    pub fn frame_ancestors(&self) -> Result<Vec<String>, String> {
        self.frame_ancestors
            .iter()
            .map(|site| site.trim().trim_end_matches('/'))
            .filter(|site| !site.is_empty())
            .map(|site| {
                let host = site
                    .strip_prefix("https://")
                    .or_else(|| site.strip_prefix("http://"));
                let plain = |host: &str| {
                    !host.is_empty()
                        && host.chars().all(|c| {
                            c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':' | '[' | ']')
                        })
                };
                match host {
                    _ if site == "*" => Ok(site.to_owned()),
                    Some(host) if plain(host.strip_prefix("*.").unwrap_or(host)) => {
                        Ok(site.to_owned())
                    }
                    _ => Err(format!(
                        "frame_ancestors: `{site}` must be * or an address like https://dash.example.com"
                    )),
                }
            })
            .collect()
    }

    pub fn bind_addr(&self) -> Result<SocketAddr, String> {
        self.bind
            .parse()
            .map_err(|e| format!("bind `{}` is not an address:port ({e})", self.bind))
    }
}

impl SettingsSection for ServerSettings {
    const KEY: &'static str = "server";
    const TITLE: &'static str = "Server";
    const AREA: SettingsArea = SettingsArea::Server;

    fn validate(&self) -> Result<(), String> {
        self.bind_addr()?;
        if self.name.trim().is_empty() {
            return Err("name must not be empty".into());
        }
        self.public_url()?;
        for proxy in &self.trusted_proxies {
            truckbed_api::accounts::IpNet::parse(proxy)?;
        }
        for network in &self.local_networks {
            truckbed_api::accounts::IpNet::parse(network)
                .map_err(|e| format!("local_networks: {e}"))?;
        }
        self.frame_ancestors()?;
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct LoggingSettings {
    /// Log detail
    ///
    /// How much the server writes to its log: error, warn, info, debug or trace. Experts can
    /// set it per part, e.g. info,truckbed_api=debug. RUST_LOG, when set, wins.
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
    /// Easy to read; colored in a terminal.
    #[schemars(title = "Readable")]
    Pretty,
    /// One JSON object per line.
    #[schemars(title = "JSON")]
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
    const AREA: SettingsArea = SettingsArea::Logs;
    const CATEGORY: &'static str = "logs";

    fn check_save(&self, fields: &Map<String, Value>) -> Result<(), String> {
        if fields.contains_key("level") {
            log_filter(&self.level).map_err(|e| format!("level: {e}"))?;
        }
        Ok(())
    }
}

/// Reads `logging.level`. A word on its own has to be a level: `EnvFilter` would take a
/// misspelled one as the name of a part of the server, and nothing else would be logged.
pub fn log_filter(level: &str) -> Result<EnvFilter, String> {
    let filter =
        EnvFilter::try_new(level).map_err(|e| format!("`{level}` isn't a log filter: {e}"))?;
    let unknown = level
        .split(',')
        .find(|part| !part.contains(['=', '[']) && part.parse::<LevelFilter>().is_err());
    match unknown {
        Some(word) => Err(format!(
            "`{word}` isn't a level (error, warn, info, debug, trace or off); for one part of \
             the server, add its level, e.g. truckbed_api=debug"
        )),
        None => Ok(filter),
    }
}

/// Where the server keeps its files. Set by CLI flags or `TRUCKBED_{CONFIG,DATA,CACHE}_DIR`;
/// otherwise the platform defaults (XDG on Linux, `%APPDATA%` on Windows). The container
/// image points config and data both at `/config` (one volume) and cache at `/cache`.
#[derive(Debug, Clone)]
pub struct Dirs {
    /// `truckbed.toml` lives here.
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
        let project = directories::ProjectDirs::from("", "", "truckbed");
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
        self.config.join("truckbed.toml")
    }

    /// Creates the folders that don't exist. The config and data folders hold secrets, so on
    /// Unix new ones are only open to their owner.
    pub fn create_all(&self) -> std::io::Result<()> {
        for dir in [&self.config, &self.data] {
            let mut builder = std::fs::DirBuilder::new();
            builder.recursive(true);
            #[cfg(unix)]
            std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
            builder.create(dir)?;
        }
        std::fs::create_dir_all(&self.cache)
    }
}

/// A folder setting's value, or `None` when it isn't set. Empty (or only spaces) counts as
/// not set: that is how the dashboard clears a folder, and each folder setting then falls
/// back to its default.
pub fn folder(setting: &Option<PathBuf>) -> Option<&Path> {
    setting
        .as_deref()
        .filter(|path| !path.to_string_lossy().trim().is_empty())
}

/// Tries a folder the server writes to: creates it if needed, lists it, and writes and
/// removes a file in it. Blocks.
pub fn try_folder(dir: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    std::fs::read_dir(dir)?;
    let file = dir.join(format!(".truckbed-test-{}", truckbed_auth::new_token()));
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&file)?;
    std::fs::remove_file(&file)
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
    /// Which AMD or Intel card to use when there are several. Empty: the first one found.
    /// Of several NVIDIA cards, the first is always used.
    #[schemars(extend(
        "x-restart" = true,
        "x-docs" = "settings.md#graphics-card-device",
        "x-picker" = "graphics-card"
    ))]
    pub vaapi_device: Option<String>,
    /// Decode on the graphics card
    ///
    /// Codecs the graphics card decodes. One turned off is decoded by the processor and still
    /// encoded on the card.
    #[schemars(extend(
        "x-restart" = true,
        "x-docs" = "settings.md#codecs-on-the-graphics-card"
    ))]
    pub hardware_decode_off: Vec<String>,
    /// Encode on the graphics card
    ///
    /// Codecs the graphics card encodes. With one turned off, video converted to it is
    /// converted by the processor alone.
    #[schemars(extend(
        "x-restart" = true,
        "x-docs" = "settings.md#codecs-on-the-graphics-card"
    ))]
    pub hardware_encode_off: Vec<String>,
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
    /// Conversions at once on the processor
    ///
    /// How many videos the processor can convert at the same time. Playing a file as it is,
    /// or repackaging it, doesn't count.
    #[schemars(
        extend("x-restart" = true, "x-docs" = "settings.md#conversions-at-once"),
        range(min = 1)
    )]
    pub max_cpu_transcodes: u32,
    /// Conversions at once on the graphics card
    ///
    /// How many videos the graphics card can convert at the same time. With every one
    /// taken, the next video is refused rather than converted on the processor.
    #[schemars(
        extend("x-restart" = true, "x-docs" = "settings.md#conversions-at-once"),
        range(min = 1)
    )]
    pub max_gpu_transcodes: u32,
    /// Conversions per person
    ///
    /// How many videos one account can have converting at the same time, on the processor
    /// and the graphics card together, so one person can't use up every conversion. 0: no
    /// limit per person.
    #[schemars(extend("x-restart" = true, "x-docs" = "settings.md#conversions-at-once"))]
    pub max_transcodes_per_user: u32,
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
    /// Seconds without requests before a converted playback is ended because its player has
    /// gone. A paused player that is still open keeps its playback.
    #[schemars(extend("x-restart" = true, "x-advanced" = true), range(min = 30))]
    pub idle_timeout_seconds: u32,
    /// Conversion folder
    ///
    /// Where converted video is written while it plays. A fast SSD or a RAM disk is ideal.
    /// Empty: a folder in the cache directory.
    #[schemars(extend(
        "x-restart" = true,
        "x-advanced" = true,
        "x-docs" = "settings.md#conversion-folder"
    ))]
    pub transcode_dir: Option<PathBuf>,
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
    #[schemars(title = "Automatic")]
    Auto,
    /// Always use the processor.
    #[schemars(title = "Processor only")]
    None,
    /// VAAPI: AMD and Intel graphics cards on Linux. Falls back to the processor.
    #[schemars(title = "VAAPI (AMD and Intel)")]
    Vaapi,
    /// NVENC: NVIDIA graphics cards. Falls back to the processor.
    #[schemars(title = "NVENC (NVIDIA)")]
    Nvenc,
}

/// x264 presets, fastest first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum SoftwarePreset {
    #[schemars(title = "Ultrafast")]
    Ultrafast,
    #[schemars(title = "Superfast")]
    Superfast,
    #[schemars(title = "Very fast")]
    Veryfast,
    #[schemars(title = "Faster")]
    Faster,
    #[schemars(title = "Fast")]
    Fast,
    #[schemars(title = "Medium")]
    Medium,
    #[schemars(title = "Slow")]
    Slow,
    #[schemars(title = "Slower")]
    Slower,
    #[schemars(title = "Very slow")]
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
            hardware_decode_off: Vec::new(),
            hardware_encode_off: Vec::new(),
            software_preset: SoftwarePreset::Veryfast,
            max_height: None,
            max_cpu_transcodes: 4,
            max_gpu_transcodes: 4,
            max_transcodes_per_user: 3,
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
    const AREA: SettingsArea = SettingsArea::Transcoding;
    const CATEGORY: &'static str = "transcoding";
    /// One cap for every encoder, before it split into one per kind.
    const RETIRED: &'static [&'static str] = &["max_transcodes"];

    fn upgrade(values: &mut Map<String, Value>) -> Vec<String> {
        let Some(both) = values.get("max_transcodes").cloned() else {
            return Vec::new();
        };
        for key in ["max_cpu_transcodes", "max_gpu_transcodes"] {
            values.entry(key).or_insert_with(|| both.clone());
        }
        vec![format!(
            "transcoding.max_transcodes is now two settings, max_cpu_transcodes and \
             max_gpu_transcodes; {both} is used for each one that isn't set. The old key is \
             removed the next time the transcoding settings are saved."
        )]
    }

    fn validate(&self) -> Result<(), String> {
        if !(2..=10).contains(&self.segment_seconds) {
            return Err("segment_seconds must be between 2 and 10".into());
        }
        if self.max_cpu_transcodes == 0 {
            return Err("max_cpu_transcodes must be at least 1".into());
        }
        if self.max_gpu_transcodes == 0 {
            return Err("max_gpu_transcodes must be at least 1".into());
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
        if !(1..=5).contains(&self.abr_renditions) {
            return Err("abr_renditions must be between 1 and 5".into());
        }
        for (key, list) in [
            ("hardware_decode_off", &self.hardware_decode_off),
            ("hardware_encode_off", &self.hardware_encode_off),
        ] {
            known_codecs(key, list)?;
        }
        Ok(())
    }

    fn check_save(&self, fields: &Map<String, Value>) -> Result<(), String> {
        if fields.contains_key("transcode_dir")
            && let Some(dir) = folder(&self.transcode_dir)
        {
            try_folder(dir).map_err(|e| {
                format!(
                    "transcode_dir: `{}` can't be created or written ({e})",
                    dir.display()
                )
            })?;
        }
        Ok(())
    }
}

/// Checks that every entry of the codec list `key` is a codec the GPU backends know.
fn known_codecs(key: &str, list: &[String]) -> Result<(), String> {
    use truckbed_transcode::VideoCodec;
    match list.iter().find(|c| VideoCodec::from_name(c).is_none()) {
        Some(unknown) => Err(format!(
            "{key}: unknown codec \"{unknown}\" (known: {})",
            VideoCodec::ALL.map(VideoCodec::name).join(", ")
        )),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Which area each section is in. A section without one doesn't compile
    /// ([`SettingsSection::AREA`]); one that isn't listed here fails.
    #[test]
    fn every_section_is_in_its_area() {
        let registry = registry();
        let areas: Vec<(&str, SettingsArea)> = registry
            .keys()
            .map(|key| (key, registry.area(key).unwrap()))
            .collect();
        assert_eq!(
            areas,
            [
                ("auth", SettingsArea::SignIn),
                ("email", SettingsArea::Email),
                ("library", SettingsArea::Library),
                ("logging", SettingsArea::Logs),
                ("metadata", SettingsArea::Metadata),
                ("metrics", SettingsArea::Metrics),
                ("playback", SettingsArea::Playback),
                ("plugins", SettingsArea::Plugins),
                ("server", SettingsArea::Server),
                ("transcoding", SettingsArea::Transcoding),
            ]
        );
        // Clients read it from the schema.
        let schema = registry.json_schema();
        for (key, area) in areas {
            assert_eq!(schema["properties"][key]["x-area"], area.as_str());
        }
    }

    /// The saved email password goes only to the server it was entered for: a save that
    /// changes the server brings it again.
    #[test]
    fn a_new_mail_server_needs_the_password_again() {
        // The settings the rule names exist, so renaming one can't turn it off.
        let schema = registry().json_schema();
        let email = &schema["properties"]["email"]["properties"];
        let places = email["smtp_password"]["x-secret-for"].as_array().unwrap();
        assert_eq!(places.len(), 3);
        for place in places {
            assert!(email.get(place.as_str().unwrap()).is_some(), "{place}");
        }

        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("truckbed.toml");
        let save =
            |values: Value| registry().save_section(&file, "email", values.as_object().unwrap());
        let first = serde_json::json!({"smtp_host": "smtp.example.com",
            "smtp_password": "s3cret", "from_address": "a@example.com"});
        save(first).unwrap();
        let saved = std::fs::read_to_string(&file).unwrap();
        for change in [
            serde_json::json!({"smtp_host": "smtp.evil.example"}),
            serde_json::json!({"smtp_port": 25, "smtp_password": truckbed_settings::MASK}),
            serde_json::json!({"smtp_security": "tls"}),
        ] {
            let err = save(change.clone()).unwrap_err();
            assert!(
                matches!(err, truckbed_settings::SettingsError::SecretRequired { .. }),
                "{change}: {err}"
            );
        }
        assert_eq!(std::fs::read_to_string(&file).unwrap(), saved);
        save(serde_json::json!({"smtp_port": 465, "smtp_password": "s3cret"})).unwrap();
        save(serde_json::json!({"from_address": "b@example.com"})).unwrap();
    }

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
    fn hardware_codec_switches_take_known_codecs() {
        // Saved the way the settings API saves a section.
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("truckbed.toml");
        let save = |values: serde_json::Value| {
            registry().save_section(&file, "transcoding", values.as_object().unwrap())
        };
        let loaded = save(serde_json::json!({
            "hardware_decode_off": ["hevc", "vc1"],
            "hardware_encode_off": ["h264"],
        }))
        .unwrap();
        let t: TranscodingSettings = loaded.settings.get();
        assert_eq!(t.hardware_decode_off, ["hevc", "vc1"]);
        assert_eq!(t.hardware_encode_off, ["h264"]);
        let e = save(serde_json::json!({ "hardware_decode_off": ["h265"] }))
            .unwrap_err()
            .to_string();
        assert!(
            e.contains("hardware_decode_off: unknown codec \"h265\""),
            "{e}"
        );
        // Nothing was written.
        let t: TranscodingSettings = registry().load(Some(&file)).unwrap().settings.get();
        assert_eq!(t.hardware_decode_off, ["hevc", "vc1"]);

        assert!(TranscodingSettings::default().validate().is_ok());
        let bad = TranscodingSettings {
            hardware_decode_off: vec!["hevc".into(), "HEVC".into()],
            ..Default::default()
        };
        let e = bad.validate().unwrap_err();
        assert!(
            e.starts_with("hardware_decode_off: unknown codec \"HEVC\""),
            "{e}"
        );
        assert!(e.contains("h264, hevc, av1"), "{e}");
        let bad = TranscodingSettings {
            hardware_encode_off: vec!["x264".into()],
            ..Default::default()
        };
        assert!(bad.validate().unwrap_err().contains("hardware_encode_off"));
    }

    #[test]
    fn bad_bind_is_rejected() {
        let settings = ServerSettings {
            bind: "localhost".into(),
            ..Default::default()
        };
        assert!(settings.validate().unwrap_err().contains("localhost"));
    }

    #[test]
    fn the_old_transcode_cap_sets_both_and_goes_at_the_next_save() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("truckbed.toml");
        let defaults = TranscodingSettings::default();
        assert_eq!(
            (defaults.max_cpu_transcodes, defaults.max_gpu_transcodes),
            (4, 4)
        );
        std::fs::write(&file, "[transcoding]\nmax_transcodes = 2\n").unwrap();
        let loaded = registry().load(Some(&file)).unwrap();
        let t: TranscodingSettings = loaded.settings.get();
        assert_eq!((t.max_cpu_transcodes, t.max_gpu_transcodes), (2, 2));
        assert_eq!(loaded.warnings.len(), 1, "{:?}", loaded.warnings);
        assert!(loaded.warnings[0].contains("max_transcodes"));

        std::fs::write(
            &file,
            "[transcoding]\nmax_transcodes = 2\nmax_gpu_transcodes = 6\n",
        )
        .unwrap();
        let t: TranscodingSettings = registry().load(Some(&file)).unwrap().settings.get();
        assert_eq!((t.max_cpu_transcodes, t.max_gpu_transcodes), (2, 6));
        std::fs::write(&file, "[transcoding]\nmax_transcodes = 0\n").unwrap();
        let e = registry().load(Some(&file)).unwrap_err().to_string();
        assert!(e.contains("max_cpu_transcodes must be at least 1"), "{e}");

        // Saved the way the settings API saves a section: the old key's value is kept.
        std::fs::write(&file, "[transcoding]\nmax_transcodes = 2\n").unwrap();
        let loaded = registry()
            .save_section(
                &file,
                "transcoding",
                serde_json::json!({ "max_cpu_transcodes": 3 })
                    .as_object()
                    .unwrap(),
            )
            .unwrap();
        assert!(loaded.warnings.is_empty(), "{:?}", loaded.warnings);
        let t: TranscodingSettings = loaded.settings.get();
        assert_eq!((t.max_cpu_transcodes, t.max_gpu_transcodes), (3, 2));
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(!text.contains("max_transcodes ="), "{text}");
        let bad = TranscodingSettings {
            max_gpu_transcodes: 0,
            ..Default::default()
        };
        assert!(bad.validate().unwrap_err().contains("max_gpu_transcodes"));
    }

    #[test]
    fn local_networks_and_the_remote_bitrate_limit() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("truckbed.toml");
        let defaults = registry().load(Some(&file)).unwrap().settings;
        let policy = account_policy(&defaults).unwrap();
        assert!(!policy.is_remote(Some("192.168.1.2".parse().unwrap())));
        assert!(policy.is_remote(Some("100.64.0.1".parse().unwrap())));
        assert_eq!(playback_policy(&defaults).remote_max_bitrate(), None);

        let loaded = registry()
            .save_sections(
                &file,
                &[
                    (
                        "server".to_owned(),
                        serde_json::json!({ "local_networks": ["100.64.0.0/10"] }),
                    ),
                    (
                        "playback".to_owned(),
                        serde_json::json!({ "remote_max_bitrate_mbps": 8 }),
                    ),
                ]
                .into_iter()
                .map(|(k, v)| (k, v.as_object().unwrap().clone()))
                .collect(),
            )
            .unwrap();
        let policy = account_policy(&loaded.settings).unwrap();
        assert!(!policy.is_remote(Some("100.64.0.1".parse().unwrap())));
        assert!(policy.is_remote(Some("192.168.1.2".parse().unwrap())));
        assert_eq!(
            playback_policy(&loaded.settings).remote_max_bitrate(),
            Some(8_000_000)
        );
        let e = registry()
            .save_section(
                &file,
                "server",
                serde_json::json!({ "local_networks": ["10.0.0.0/33"] })
                    .as_object()
                    .unwrap(),
            )
            .unwrap_err()
            .to_string();
        assert!(e.contains("local_networks"), "{e}");
    }

    #[test]
    fn abr_renditions_out_of_range_are_rejected() {
        let with = |abr_renditions| TranscodingSettings {
            abr_renditions,
            ..Default::default()
        };
        assert!(with(1).validate().is_ok());
        assert!(with(5).validate().is_ok());
        for bad in [0, 6] {
            assert_eq!(
                with(bad).validate().unwrap_err(),
                "abr_renditions must be between 1 and 5"
            );
        }
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("truckbed.toml");
        std::fs::write(&file, "[transcoding]\nabr_renditions = 9\n").unwrap();
        let e = registry().load(Some(&file)).unwrap_err().to_string();
        assert!(e.contains("abr_renditions must be between 1 and 5"), "{e}");
    }

    #[test]
    fn the_scan_interval_is_at_most_a_year() {
        let with = |scan_interval_minutes| LibrarySettings {
            scan_interval_minutes,
            ..Default::default()
        };
        let hours =
            |settings: LibrarySettings| settings.scan_interval().map(|d| d.as_secs() / 3600);
        assert!(with(0).validate().is_ok());
        assert_eq!(hours(with(0)), None);
        assert_eq!(hours(LibrarySettings::default()), Some(6));
        assert!(with(525_600).validate().is_ok());
        assert_eq!(hours(with(525_600)), Some(365 * 24));
        for bad in [525_601, u64::MAX] {
            assert_eq!(
                with(bad).validate().unwrap_err(),
                "scan_interval_minutes must be at most 525600 (a year)"
            );
            assert!(with(bad).scan_interval().is_some(), "and never overflows");
        }
    }

    #[test]
    fn a_misspelled_log_level_is_refused() {
        for good in [
            "info",
            "WARN",
            "off",
            "info,truckbed_api=debug",
            "info,truckbed_api[request{method}]=debug",
            "truckbed_api=debug",
        ] {
            assert!(log_filter(good).is_ok(), "{good}");
        }
        for (bad, word) in [
            ("inof", "`inof`"),
            ("info,truckbed_api", "`truckbed_api`"),
            ("truckbed_api=debug,wran", "`wran`"),
            ("info,truckbed_api=loud", "`info,truckbed_api=loud`"),
        ] {
            let error = log_filter(bad).unwrap_err();
            assert!(error.contains(word), "{bad}: {error}");
        }
    }

    #[test]
    fn empty_folder_settings_mean_the_default() {
        assert_eq!(folder(&None), None);
        for empty in ["", "  "] {
            assert_eq!(folder(&Some(empty.into())), None, "{empty:?}");
        }
        assert_eq!(
            folder(&Some("/srv/transcodes".into())),
            Some(Path::new("/srv/transcodes"))
        );

        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("truckbed.toml");
        std::fs::write(
            &file,
            "[transcoding]\ntranscode_dir = \"/srv/transcodes\"\n\n\
             [plugins]\ndirectory = \"\"\n\n[server]\nweb_dir = \" \"\n",
        )
        .unwrap();
        let settings = registry().load(Some(&file)).unwrap().settings;
        let transcoding: TranscodingSettings = settings.get();
        assert_eq!(
            folder(&transcoding.transcode_dir),
            Some(Path::new("/srv/transcodes"))
        );
        assert_eq!(folder(&settings.get::<PluginsSettings>().directory), None);
        assert_eq!(folder(&settings.get::<ServerSettings>().web_dir), None);
    }

    /// Every "Learn more" link lands on a heading of its page in `docs/`.
    #[test]
    fn docs_links_name_existing_headings() {
        fn links(value: &serde_json::Value, out: &mut Vec<String>) {
            match value {
                serde_json::Value::Object(map) => {
                    for (key, value) in map {
                        match (key.as_str(), value) {
                            ("x-docs", serde_json::Value::String(link)) => out.push(link.clone()),
                            _ => links(value, out),
                        }
                    }
                }
                serde_json::Value::Array(list) => list.iter().for_each(|v| links(v, out)),
                _ => {}
            }
        }
        // GitHub's anchor for a heading: lower case, spaces to dashes, other punctuation gone.
        let anchor = |heading: &str| -> String {
            heading
                .trim()
                .to_lowercase()
                .chars()
                .filter_map(|c| match c {
                    ' ' => Some('-'),
                    c if c.is_alphanumeric() || c == '-' || c == '_' => Some(c),
                    _ => None,
                })
                .collect()
        };
        let docs = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs");
        let mut found = Vec::new();
        links(&registry().json_schema(), &mut found);
        assert!(found.len() > 10, "{found:?}");
        for link in found {
            let Some((page, heading)) = link.rsplit('/').next().and_then(|l| l.split_once('#'))
            else {
                continue;
            };
            let text = std::fs::read_to_string(docs.join(page))
                .unwrap_or_else(|e| panic!("{link}: cannot read docs/{page}: {e}"));
            let headings: Vec<String> = text
                .lines()
                .filter_map(|l| l.strip_prefix("## ").or_else(|| l.strip_prefix("### ")))
                .map(anchor)
                .collect();
            assert!(
                headings.iter().any(|h| h == heading),
                "{link}: no such heading in docs/{page}"
            );
        }
    }
}

#[cfg(test)]
mod playback_tests {
    use super::*;

    #[test]
    fn the_shutdown_message_is_trimmed_and_bounded() {
        let with = |text: &str| PlaybackSettings {
            shutdown_message: Some(text.into()),
            ..Default::default()
        };
        let long = "é".repeat(500);
        assert!(with(&format!(" {long} ")).validate().is_ok());
        assert!(with(&format!("{long}é")).validate().is_err());

        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("truckbed.toml");
        let load = |toml: &str| {
            std::fs::write(&file, toml).unwrap();
            playback_policy(&registry().load(Some(&file)).unwrap().settings)
        };
        let policy =
            load("[playback]\npaused_timeout_minutes = 15\nshutdown_message = \"  Back soon  \"\n");
        assert_eq!(policy.paused_timeout_minutes, 15);
        assert_eq!(policy.shutdown_message.as_deref(), Some("Back soon"));
        let policy = load("[playback]\nshutdown_message = \"   \"\n");
        assert_eq!(policy.shutdown_message, None);
    }

    #[test]
    fn continue_watching_is_bounded_and_unlimited_by_default() {
        let defaults = PlaybackSettings::default();
        assert_eq!(
            (
                defaults.continue_watching_count,
                defaults.continue_watching_weeks
            ),
            (20, 0),
            "the 20 most recent, however old"
        );
        let with = |count, weeks| PlaybackSettings {
            continue_watching_count: count,
            continue_watching_weeks: weeks,
            ..Default::default()
        };
        assert!(with(1, 0).validate().is_ok());
        assert!(with(100, 520).validate().is_ok());
        assert!(with(0, 0).validate().is_err());
        assert!(with(101, 0).validate().is_err());
        assert!(with(20, 521).validate().is_err());

        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("truckbed.toml");
        std::fs::write(
            &file,
            "[playback]\ncontinue_watching_count = 5\ncontinue_watching_weeks = 4\n",
        )
        .unwrap();
        let policy = playback_policy(&registry().load(Some(&file)).unwrap().settings);
        assert_eq!(
            (
                policy.continue_watching_count,
                policy.continue_watching_weeks
            ),
            (5, 4)
        );
    }
}

#[cfg(test)]
mod metrics_tests {
    use super::*;

    #[test]
    fn metrics_settings_are_bounded() {
        assert!(MetricsSettings::default().validate().is_ok());
        let config = MetricsSettings::default().config();
        assert_eq!(config, truckbed_metrics::MetricsConfig::default());
        for (sample_seconds, retention_days) in [(4, 30), (301, 30), (10, 0), (10, 366)] {
            let bad = MetricsSettings {
                sample_seconds,
                retention_days,
                ..Default::default()
            };
            assert!(bad.validate().is_err(), "{bad:?}");
        }

        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("truckbed.toml");
        let save = |values: serde_json::Value| {
            registry().save_section(&file, "metrics", values.as_object().unwrap())
        };
        let loaded = save(serde_json::json!({
            "enabled": false, "sample_seconds": 30, "retention_days": 7,
        }))
        .unwrap();
        let config = loaded.settings.get::<MetricsSettings>().config();
        assert!(!config.enabled);
        assert_eq!(config.sample_seconds(), 30);
        assert_eq!(config.retention_days, 7);
        let e = save(serde_json::json!({ "sample_seconds": 1 })).unwrap_err();
        assert!(e.to_string().contains("sample_seconds"), "{e}");
    }
}

#[cfg(test)]
mod plugin_tests {
    use super::*;

    #[test]
    fn plugin_scripts_are_off_unless_turned_on() {
        assert!(!PluginsSettings::default().allow_scripts);
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("truckbed.toml");
        let load = |toml: &str| {
            std::fs::write(&file, toml).unwrap();
            allow_plugin_scripts(&registry().load(Some(&file)).unwrap().settings)
        };
        assert!(!load(""));
        assert!(!load("[plugins]\nenabled = true\n"));
        assert!(load("[plugins]\nallow_scripts = true\n"));
    }
}
