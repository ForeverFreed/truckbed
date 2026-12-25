//! Building the running server from settings: database, event bus, metadata, library
//! worker, watcher and first-run setup.

use std::fs::{File, OpenOptions, TryLockError};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::Context;
use truckbed_api::dto::{Problem, Severity};
use truckbed_api::{AppState, AppStateInner, AuthConfig};
use truckbed_auth::LoginLimiter;
use truckbed_db::Db;
use truckbed_events::EventBus;
use truckbed_library::{LibraryManager, LibraryWatcher, ScanOptions};
use truckbed_metadata::tmdb::TmdbClient;
use truckbed_metadata::{MetadataOptions, MetadataService, built_in_tmdb_key};
use truckbed_settings::{Settings, UnknownKey};

use crate::config::{
    AuthSettings, Dirs, LibrarySettings, MetadataSettings, MetricsSettings, PluginsSettings,
    ServerSettings, TranscodingSettings,
};

pub struct Started {
    pub state: AppState,
    pub db: Db,
}

/// Keeps other servers off this one's data and cache folders while it lives. A second server
/// on them would delete the folders of running playbacks and replace the setup token.
///
/// The lock is the operating system's, on an empty file that stays behind in each folder, so
/// it is gone when the process is, however that ended.
pub struct FolderLock {
    _files: Vec<File>,
}

impl FolderLock {
    /// Creates the server's folders where they don't exist and locks them. Fails when
    /// another server has one of them. Blocks.
    pub fn take(dirs: &Dirs) -> anyhow::Result<Self> {
        dirs.create_all()
            .context("cannot create server directories")?;
        let mut folders = Vec::new();
        for dir in [&dirs.data, &dirs.cache] {
            let dir = dir.canonicalize().unwrap_or_else(|_| dir.clone());
            // One folder can be both.
            if !folders.contains(&dir) {
                folders.push(dir);
            }
        }
        let mut files = Vec::new();
        for dir in folders {
            let file = OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(false)
                .open(dir.join("truckbed.lock"));
            let locked = file.and_then(|file| match file.try_lock() {
                Ok(()) => Ok(Some(file)),
                Err(TryLockError::WouldBlock) => Ok(None),
                Err(TryLockError::Error(e)) => Err(e),
            });
            match locked {
                Ok(Some(file)) => files.push(file),
                Ok(None) => anyhow::bail!(
                    "{} is in use by another TruckBed server: stop that one, or give this one folders of its own",
                    dir.display()
                ),
                // Some network shares have no locks; the server works there all the same.
                Err(e) => tracing::warn!(
                    dir = %dir.display(),
                    "the folder can't be locked, so a second server using it wouldn't be noticed: {e}"
                ),
            }
        }
        Ok(Self { _files: files })
    }
}

/// Opens everything and starts the background workers, in folders that exist and that no
/// other server uses ([`FolderLock::take`]). `logs` is the in-memory log the
/// dashboard reads and `problems` what is already known to be wrong (both from
/// [`crate::init_logging`]).
pub async fn start(
    dirs: &Dirs,
    settings: &Settings,
    logs: truckbed_events::LogBuffer,
    mut problems: Vec<Problem>,
) -> anyhow::Result<Started> {
    let server: ServerSettings = settings.get();
    let auth: AuthSettings = settings.get();
    let library: LibrarySettings = settings.get();
    let metadata: MetadataSettings = settings.get();
    let mut transcoding: TranscodingSettings = settings.get();
    let plugin_settings: PluginsSettings = settings.get();
    let metrics_settings: MetricsSettings = settings.get();
    let registry = Arc::new(crate::config::registry());

    let db_path = dirs.data.join("truckbed.db");
    let db = Db::open(&db_path)
        .await
        .with_context(|| format!("cannot open database {}", db_path.display()))?;
    // One-off data upgrades whose rules live in Rust (not SQL migrations).
    let resorted = truckbed_db::items::upgrade_sort_titles(&db)
        .await
        .context("cannot upgrade sort keys")?;
    if resorted > 0 {
        tracing::info!(items = resorted, "recomputed sort keys");
    }
    let color_db = db.clone();
    tokio::spawn(async move {
        match truckbed_metadata::fill_image_colors(&color_db).await {
            Ok(0) => {}
            Ok(n) => tracing::info!(images = n, "computed image placeholder colors"),
            Err(e) => tracing::warn!("computing image colors failed: {e}"),
        }
    });
    let bus = EventBus::default();

    // Plugins: each one's settings are read from `[plugin.<id>]` whenever it (re)starts.
    let plugins = if plugin_settings.enabled {
        let dir = crate::config::folder(&plugin_settings.directory)
            .map_or_else(|| dirs.data.join("plugins"), Path::to_path_buf);
        let source = plugin_settings_source(registry.clone(), dirs.config_file());
        match truckbed_plugin_host::PluginHost::start(
            db.clone(),
            &bus,
            dir.clone(),
            truckbed_plugin_host::Limits::default(),
            source,
        )
        .await
        {
            Ok(host) => Some(Arc::new(host)),
            Err(e) => {
                tracing::error!(dir = %dir.display(), "plugins can't run: {e}");
                problems.push(
                    Problem::new("plugins_unavailable", Severity::Error)
                        .param("path", dir.display().to_string())
                        .detail(e.to_string()),
                );
                None
            }
        }
    } else {
        tracing::info!("plugins are turned off (plugins.enabled)");
        None
    };

    let tmdb = metadata.tmdb_enabled.then(|| {
        let own_key = metadata
            .tmdb_api_key
            .as_deref()
            .map(str::trim)
            .filter(|k| !k.is_empty());
        TmdbClient::new(own_key.unwrap_or(built_in_tmdb_key()), &metadata.language)
    });
    let metadata_service = MetadataService::new(
        db.clone(),
        bus.clone(),
        tmdb,
        MetadataOptions {
            images_dir: dirs.data.join("metadata"),
            download_images: metadata.download_images,
            language: metadata.language.clone(),
        },
    );
    let metadata_service = match &plugins {
        Some(host) => metadata_service.with_plugins(host.clone()),
        None => metadata_service,
    };

    let options = ScanOptions {
        ffprobe_path: library.ffprobe_path.clone(),
        probe_concurrency: library.probe_concurrency as usize,
        extract_keyframes: library.extract_keyframes,
        scan_interval: library.scan_interval(),
        ..ScanOptions::default()
    };
    let manager =
        LibraryManager::start(db.clone(), bus.clone(), options, Arc::new(metadata_service));
    match manager.prober().version().await {
        Ok(version) => tracing::info!(%version, "ffprobe found"),
        Err(e) => {
            tracing::error!(
                "{e}. Media files can't be analyzed until ffprobe is installed or library.ffprobe_path is set."
            );
            problems.push(
                Problem::new("ffprobe_missing", Severity::Error)
                    .param("path", library.ffprobe_path.clone())
                    .detail(e.to_string()),
            );
        }
    }

    let watcher = library
        .watch_files
        .then(|| LibraryWatcher::start(manager.clone()));

    // First run: no users yet. Only someone who can read the log or the config folder can
    // claim the server.
    let (setup_token, setup_token_file) = if truckbed_db::users::count(&db).await? == 0 {
        let token = truckbed_auth::new_setup_token();
        let file = dirs.config.join("setup-token");
        if let Err(e) = write_private(&file, &token) {
            tracing::warn!(path = %file.display(), "cannot write setup token file: {e}");
        }
        tracing::warn!(
            "\n\n    TruckBed is not set up yet. Open the web UI and enter this setup token:\n\n        {token}\n\n    (also saved in {})\n",
            file.display()
        );
        (Some(token), Some(file))
    } else {
        (None, None)
    };

    problems.extend(drop_unusable_transcode_dir(&mut transcoding).await);
    let software: Arc<dyn truckbed_transcode::VideoEncoder> =
        Arc::new(truckbed_transcode::Software {
            preset: transcoding.software_preset.as_str().into(),
        });
    let (gpu, hardware) = pick_gpu(&transcoding, &dirs.cache).await;
    let (encoder, fallback) = match gpu {
        Some(gpu) => (gpu, Some(software)),
        None => (software, None),
    };
    let transcoder = truckbed_transcode::TranscodeManager::start_with_fallback(
        truckbed_transcode::TranscodeConfig {
            ffmpeg_path: transcoding.ffmpeg_path.clone(),
            work_dir: transcode_dir(&transcoding, dirs),
            segment_secs: transcoding.segment_seconds,
            throttle_ahead: Duration::from_secs(transcoding.throttle_seconds.into()),
            idle_timeout: Duration::from_secs(transcoding.idle_timeout_seconds.into()),
            max_cpu_transcodes: transcoding.max_cpu_transcodes as usize,
            max_gpu_transcodes: transcoding.max_gpu_transcodes as usize,
            max_transcodes_per_user: transcoding.max_transcodes_per_user as usize,
            segment_wait: Duration::from_secs(30),
            abr_renditions: transcoding.abr_renditions as usize,
            rendition_idle: Duration::from_secs(30),
            keep_behind: Duration::from_secs(180),
        },
        encoder,
        fallback,
    )
    .await
    .context("cannot prepare the transcode folder")?;
    match tokio::process::Command::new(&transcoding.ffmpeg_path)
        .arg("-version")
        .output()
        .await
    {
        Ok(out) if out.status.success() => {
            let version = String::from_utf8_lossy(&out.stdout);
            tracing::info!(
                version = version.lines().next().unwrap_or(""),
                "ffmpeg found"
            );
        }
        _ => {
            tracing::error!(
                path = %transcoding.ffmpeg_path,
                "ffmpeg not found: only direct play will work. Install it or set transcoding.ffmpeg_path."
            );
            problems.push(
                Problem::new("ffmpeg_missing", Severity::Error)
                    .param("path", transcoding.ffmpeg_path.clone()),
            );
        }
    }
    let metrics = truckbed_metrics::Metrics::new(metrics_settings.config());
    start_metrics(&metrics, &db, &hardware).await;
    if let Some(problem) = &hardware.problem {
        problems.push(Problem::new("gpu_unavailable", Severity::Warning).detail(problem.clone()));
    }

    // The settings were validated when loaded, so this shouldn't fail; if it does, sign-in
    // falls back to the defaults (no sign-up, no email) rather than refusing to start.
    let account_policy = crate::config::account_policy(settings).unwrap_or_else(|e| {
        tracing::error!("account settings can't be applied: {e}");
        truckbed_api::accounts::AccountPolicy::default()
    });
    let notifications = truckbed_notifications::Notifier::new(
        db.clone(),
        Arc::new(truckbed_notifications::HttpTransport::new(
            truckbed_auth::mail::Mailer::Smtp,
        )),
        truckbed_notifications::Options {
            server_name: server.name.clone(),
            ..Default::default()
        },
    );
    let state = AppState(Arc::new(AppStateInner {
        server_name: server.name.clone(),
        db: db.clone(),
        bus,
        library: manager.clone(),
        watcher,
        auth: AuthConfig {
            session_ttl: Duration::from_secs(u64::from(auth.session_days) * 86_400),
            secure_cookies: auth.secure_cookies,
        },
        limiter: LoginLimiter::default(),
        setup_token: Mutex::new(setup_token),
        setup_token_file,
        image_cache: dirs.cache.join("images"),
        branding: truckbed_api::branding::Branding::load(dirs.data.join("branding")).await,
        subtitle_cache: dirs.cache.join("subtitles"),
        transcoder,
        hardware,
        settings: Some(truckbed_api::state::SettingsAdmin {
            registry,
            config_file: dirs.config_file(),
            running: settings.to_json(),
            write_lock: tokio::sync::Mutex::new(()),
            account_policy: Some(crate::config::account_policy),
            playback_policy: Some(crate::config::playback_policy),
            allow_plugin_scripts: Some(crate::config::allow_plugin_scripts),
        }),
        max_transcode_height: transcoding.max_height,
        lifecycle: truckbed_api::Lifecycle::restartable(),
        logs,
        startup_problems: problems,
        accounts: truckbed_api::accounts::Accounts::new(
            account_policy,
            truckbed_auth::mail::Mailer::Smtp,
        ),
        plugins,
        allow_plugin_scripts: plugin_settings.allow_scripts.into(),
        stream_tokens: Default::default(),
        playbacks: Default::default(),
        metrics,
        notifications,
    }));
    state
        .playbacks
        .set_policy(crate::config::playback_policy(settings));
    // Only lists the libraries: the watches are set up in the background while the server
    // starts listening and answering.
    state.sync_watcher().await;

    // Expired sessions pile up otherwise.
    let cleanup_db = db.clone();
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(Duration::from_secs(6 * 3600));
        loop {
            ticker.tick().await;
            if let Err(e) = truckbed_db::sessions::delete_expired(&cleanup_db).await {
                tracing::warn!("session cleanup failed: {e}");
            }
            if let Err(e) = truckbed_db::accounts::delete_expired_email_tokens(&cleanup_db).await {
                tracing::warn!("email link cleanup failed: {e}");
            }
        }
    });

    Ok(Started { state, db })
}

/// Reads a plugin's `[plugin.<id>]` settings from the config file each time the plugin host
/// asks (when the plugin starts or its settings change). The read blocks: the host makes it
/// on a blocking thread ([`truckbed_plugin_host::read_settings`]).
fn plugin_settings_source(
    registry: Arc<truckbed_settings::SettingsRegistry>,
    config_file: PathBuf,
) -> truckbed_plugin_host::SettingsSource {
    Arc::new(move |id| {
        registry
            .table(Some(&config_file), "plugin", id)
            .unwrap_or_else(|e| {
                tracing::warn!(plugin = id, "cannot read the plugin's settings: {e}");
                Default::default()
            })
    })
}

/// Reports a setting whose value can't be used, so the server starts with its default:
/// a warning in the log and a problem for the dashboard. `setting` is its full key.
pub(crate) fn setting_fallback(setting: &str, reason: String) -> Problem {
    tracing::warn!("{setting} can't be used, so its default is: {reason}");
    Problem::new("setting_fallback", Severity::Warning)
        .param("setting", setting)
        .detail(reason)
}

/// Reports a key that names no setting, which the server started without: a warning in the
/// log and a problem for the dashboard.
pub fn setting_unknown(unknown: &UnknownKey) -> Problem {
    let UnknownKey { key, place } = unknown;
    tracing::warn!(
        "{key} (from {place}) names no setting, so it's ignored: correct it, or remove it there"
    );
    Problem::new("setting_unknown", Severity::Warning)
        .param("setting", key)
        .param("place", place)
}

/// Unsets `transcoding.transcode_dir` when that folder can't be created or written, so
/// [`transcode_dir`] gives the default. Returns the problem to list.
async fn drop_unusable_transcode_dir(transcoding: &mut TranscodingSettings) -> Option<Problem> {
    let dir = crate::config::folder(&transcoding.transcode_dir)?.to_path_buf();
    let tried = dir.clone();
    let reason = match tokio::task::spawn_blocking(move || crate::config::try_folder(&tried)).await
    {
        Ok(Ok(())) => return None,
        Ok(Err(e)) => e.to_string(),
        Err(e) => e.to_string(),
    };
    transcoding.transcode_dir = None;
    Some(setting_fallback(
        "transcoding.transcode_dir",
        format!("{}: {reason}", dir.display()),
    ))
}

/// Where transcodes are written: `transcoding.transcode_dir`, or a folder in the cache.
fn transcode_dir(transcoding: &TranscodingSettings, dirs: &Dirs) -> PathBuf {
    crate::config::folder(&transcoding.transcode_dir)
        .map_or_else(|| dirs.cache.join("transcodes"), Path::to_path_buf)
}

/// Finds what this machine lets the server measure (the GPU among the cards the transcoder
/// found), then starts the metrics sampler.
async fn start_metrics(
    metrics: &truckbed_metrics::Metrics,
    db: &Db,
    hardware: &truckbed_transcode::HardwareInfo,
) {
    use truckbed_metrics::{SystemProbe, gpu};
    let nvidia = truckbed_transcode::nvenc::present().await;
    let hardware = hardware.clone();
    let probe = tokio::task::spawn_blocking(move || {
        let root = std::path::Path::new("/");
        SystemProbe::detect(root, gpu::detect(root, &hardware, nvidia))
    })
    .await;
    match probe {
        Ok(probe) => {
            let sources = truckbed_metrics::Probe::sources(&probe);
            tracing::info!(
                enabled = metrics.config().enabled,
                cpu = sources.cpu,
                memory = sources.memory,
                memory_limit = sources.memory_limit,
                gpu = ?sources.gpu.as_ref().map(|g| g.vendor),
                no_gpu = ?sources.gpu_unavailable,
                "system metrics"
            );
            metrics.start(db.clone(), Box::new(probe));
        }
        Err(e) => tracing::warn!("system metrics can't be measured: {e}"),
    }
}

type Gpu = (
    Option<Arc<dyn truckbed_transcode::VideoEncoder>>,
    truckbed_transcode::HardwareInfo,
);

/// The GPU encoder to use, per the settings and what actually works on this machine, and the
/// report of it.
async fn pick_gpu(settings: &TranscodingSettings, cache_dir: &std::path::Path) -> Gpu {
    let (gpu, info) = probe_gpu(settings, cache_dir).await;
    apply_encode_switches(
        gpu,
        info,
        &settings.hardware_decode_off,
        &settings.hardware_encode_off,
    )
}

/// Leaves the GPU out when H.264 encoding on it is turned off (`hardware_encode_off`): video
/// is then converted in software from start to end. The report still describes the card, and
/// gets its codec switches.
fn apply_encode_switches(
    gpu: Option<Arc<dyn truckbed_transcode::VideoEncoder>>,
    mut info: truckbed_transcode::HardwareInfo,
    decode_off: &[String],
    encode_off: &[String],
) -> Gpu {
    let h264 = truckbed_transcode::VideoCodec::H264.name();
    let gpu = match gpu {
        Some(gpu) if encode_off.iter().any(|c| c == h264) => {
            tracing::info!(
                encoder = gpu.name(),
                "H.264 encoding on the graphics card is off (transcoding.hardware_encode_off): transcoding on the CPU"
            );
            info.encoder = "software".into();
            // HDR is tone-mapped by the software encoder too.
            if let Some(caps) = &mut info.gpu {
                caps.tonemap = false;
            }
            None
        }
        gpu => gpu,
    };
    info.set_codec_switches(decode_off, encode_off);
    (gpu, info)
}

/// Probes the GPU the settings ask for. `auto` prefers an NVIDIA card (through NVENC) when
/// its driver is there, then VAAPI.
async fn probe_gpu(settings: &TranscodingSettings, cache_dir: &std::path::Path) -> Gpu {
    use crate::config::HardwareAcceleration as Hw;
    use truckbed_transcode::{HardwareInfo, nvenc, vaapi};
    let mut info = HardwareInfo {
        encoder: "software".into(),
        render_nodes: vaapi::render_nodes(),
        ..Default::default()
    };
    let wanted = settings.hardware_acceleration;
    if wanted == Hw::None {
        tracing::info!("hardware acceleration off: transcoding on the CPU");
        return (None, info);
    }

    if wanted == Hw::Nvenc || (wanted == Hw::Auto && nvenc::present().await) {
        let compute_cache = cache_dir.join("cuda");
        match nvenc::probe(&settings.ffmpeg_path, Some(&compute_cache)).await {
            Ok(nvenc::Probed { model, caps }) => {
                tracing::info!(
                    driver = %caps.driver,
                    decode = ?decode_list(&caps),
                    encode = ?caps.encode,
                    tonemap_on_gpu = caps.tonemap,
                    "transcoding with NVENC"
                );
                info.encoder = "nvenc".into();
                info.device = model;
                info.gpu = Some(caps.clone());
                let nvenc = truckbed_transcode::Nvenc {
                    caps,
                    compute_cache: Some(compute_cache),
                    cpu_decode: false,
                    decode_off: settings.hardware_decode_off.clone(),
                };
                return (Some(Arc::new(nvenc)), info);
            }
            Err(e) => {
                let hint = match e {
                    nvenc::ProbeError::NoDriver => {
                        ". In Docker, pass the card in with the NVIDIA Container Toolkit: --gpus all"
                    }
                    nvenc::ProbeError::Encode(_) => "",
                };
                if wanted == Hw::Nvenc {
                    tracing::error!("NVENC doesn't work ({e}): transcoding on the CPU{hint}");
                } else {
                    tracing::warn!("NVENC doesn't work ({e}){hint}");
                }
                info.problem = Some(format!("NVENC: {e}"));
                if wanted == Hw::Nvenc {
                    return (None, info);
                }
            }
        }
    }

    let explicit = wanted == Hw::Vaapi;
    let device = settings
        .vaapi_device
        .clone()
        .filter(|d| !d.trim().is_empty())
        .or_else(|| info.render_nodes.first().cloned());
    let Some(device) = device else {
        if explicit {
            tracing::error!(
                "VAAPI requested, but there's no GPU render node (/dev/dri/renderD*): transcoding on the CPU. In Docker, pass the device: --device /dev/dri"
            );
            info.problem = Some("no GPU render node found (/dev/dri/renderD*)".into());
        } else {
            tracing::info!("no usable GPU found: transcoding on the CPU");
        }
        return (None, info);
    };
    match vaapi::probe(&settings.ffmpeg_path, "vainfo", &device).await {
        Ok(caps) => {
            tracing::info!(
                %device,
                driver = %caps.driver,
                decode = ?decode_list(&caps),
                encode = ?caps.encode,
                tonemap_on_gpu = caps.tonemap,
                "transcoding with VAAPI"
            );
            info.encoder = "vaapi".into();
            info.device = Some(device.clone());
            info.gpu = Some(caps.clone());
            info.problem = None;
            (
                Some(Arc::new(truckbed_transcode::Vaapi {
                    device,
                    caps,
                    cpu_decode: false,
                    decode_off: settings.hardware_decode_off.clone(),
                })),
                info,
            )
        }
        Err(e) => {
            let msg = format!("VAAPI on {device} doesn't work ({e}): transcoding on the CPU");
            if explicit {
                tracing::error!("{msg}");
            } else {
                tracing::warn!("{msg}");
            }
            // An NVIDIA card that failed above is the likelier thing to fix.
            info.problem.get_or_insert(format!("{device}: {e}"));
            (None, info)
        }
    }
}

/// What a card decodes, for the log ("hevc/10bit").
fn decode_list(caps: &truckbed_transcode::GpuCaps) -> Vec<String> {
    caps.decode
        .iter()
        .map(|c| format!("{}/{}bit", c.codec, c.bit_depth))
        .collect()
}

fn write_private(path: &std::path::Path, contents: &str) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(path)?;
        file.write_all(contents.as_bytes())?;
        file.write_all(b"\n")
    }
    #[cfg(not(unix))]
    {
        std::fs::write(path, format!("{contents}\n"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use truckbed_transcode::hardware::CodecDepth;
    use truckbed_transcode::{CodecUnavailable, GpuCaps, HardwareInfo, Vaapi, VideoEncoder};

    fn found() -> Gpu {
        let caps = GpuCaps {
            driver: "Mesa".into(),
            decode: vec![CodecDepth {
                codec: "hevc".into(),
                bit_depth: 10,
            }],
            encode: vec!["h264".into()],
            tonemap: true,
        };
        let gpu: Arc<dyn VideoEncoder> = Arc::new(Vaapi {
            device: "/dev/dri/renderD128".into(),
            caps: caps.clone(),
            cpu_decode: false,
            decode_off: vec![],
        });
        let info = HardwareInfo {
            encoder: "vaapi".into(),
            device: Some("/dev/dri/renderD128".into()),
            gpu: Some(caps),
            ..Default::default()
        };
        (Some(gpu), info)
    }

    #[test]
    fn encoding_off_uses_the_software_encoder() {
        let (gpu, info) = found();
        let (gpu, info) = apply_encode_switches(gpu, info, &["hevc".into()], &["h264".into()]);
        assert!(gpu.is_none(), "the GPU still encodes");
        assert_eq!(info.encoder, "software");
        // The card is still described, with what it decodes.
        assert_eq!(info.device.as_deref(), Some("/dev/dri/renderD128"));
        let caps = info.gpu.as_ref().expect("the card is described");
        assert!(caps.decodes("hevc", 10));
        assert!(!caps.tonemap, "HDR is tone-mapped in software");
        assert!(info.encode_codecs[0].off && info.encode_codecs[0].unavailable.is_none());
        let hevc = info
            .decode_codecs
            .iter()
            .find(|c| c.codec == "hevc")
            .unwrap();
        assert!(hevc.off && hevc.unavailable.is_none() && hevc.bit_depth == Some(10));
        let h264 = info
            .decode_codecs
            .iter()
            .find(|c| c.codec == "h264")
            .unwrap();
        assert_eq!(h264.unavailable, Some(CodecUnavailable::Unsupported));
    }

    #[test]
    fn encoding_on_keeps_the_gpu() {
        let (gpu, info) = found();
        let (gpu, info) = apply_encode_switches(gpu, info, &[], &[]);
        assert_eq!(gpu.map(|g| g.name()), Some("vaapi"));
        assert_eq!(info.encoder, "vaapi");
        assert!(info.gpu.unwrap().tonemap);
        assert!(!info.encode_codecs[0].off);
        // No card: every switch says so.
        let (gpu, info) =
            apply_encode_switches(None, HardwareInfo::default(), &[], &["h264".into()]);
        assert!(gpu.is_none());
        assert_eq!(
            info.encode_codecs[0].unavailable,
            Some(CodecUnavailable::NoGpu)
        );
        assert!(info.encode_codecs[0].off);
    }

    fn plugin_settings_file() -> (tempfile::TempDir, truckbed_plugin_host::SettingsSource) {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("truckbed.toml");
        std::fs::write(&file, "[plugin.probe]\ngreeting = \"hi\"\n").unwrap();
        let source = plugin_settings_source(Arc::new(crate::config::registry()), file);
        (dir, source)
    }

    /// The way the plugin host asks for a plugin's settings.
    async fn read_plugin_settings() {
        let (_dir, source) = plugin_settings_file();
        let read = |id| truckbed_plugin_host::read_settings(&source, id);
        assert_eq!(read("probe").await.unwrap()["greeting"], "hi");
        assert!(read("other").await.unwrap().is_empty());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn plugin_settings_are_read_on_a_multi_threaded_runtime() {
        read_plugin_settings().await;
    }

    #[tokio::test]
    async fn plugin_settings_are_read_on_a_single_threaded_runtime() {
        read_plugin_settings().await;
    }

    #[test]
    fn plugin_settings_are_read_outside_a_runtime() {
        let (_dir, source) = plugin_settings_file();
        assert_eq!(source("probe")["greeting"], "hi");
        assert!(source("other").is_empty());
    }
}
