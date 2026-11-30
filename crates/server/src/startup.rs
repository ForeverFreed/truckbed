//! Building the running server from settings: database, event bus, metadata, library
//! worker, watcher and first-run setup.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::Context;
use myflix_api::{AppState, AppStateInner, AuthConfig};
use myflix_auth::LoginLimiter;
use myflix_db::Db;
use myflix_events::EventBus;
use myflix_library::{LibraryManager, LibraryWatcher, ScanOptions};
use myflix_metadata::tmdb::TmdbClient;
use myflix_metadata::{MetadataOptions, MetadataService, built_in_tmdb_key};
use myflix_settings::Settings;

use crate::config::{AuthSettings, Dirs, LibrarySettings, MetadataSettings, ServerSettings};

pub struct Started {
    pub state: AppState,
    pub db: Db,
}

/// Opens everything and starts the background workers.
pub async fn start(dirs: &Dirs, settings: &Settings) -> anyhow::Result<Started> {
    dirs.create_all()
        .context("cannot create server directories")?;
    let server: ServerSettings = settings.get();
    let auth: AuthSettings = settings.get();
    let library: LibrarySettings = settings.get();
    let metadata: MetadataSettings = settings.get();

    let db_path = dirs.data.join("myflix.db");
    let db = Db::open(&db_path)
        .await
        .with_context(|| format!("cannot open database {}", db_path.display()))?;
    let bus = EventBus::default();

    let tmdb = if metadata.tmdb_enabled {
        let key = metadata
            .tmdb_api_key
            .clone()
            .filter(|k| !k.trim().is_empty())
            .or_else(|| built_in_tmdb_key().map(str::to_owned));
        match key {
            Some(key) => Some(TmdbClient::new(key.trim(), &metadata.language)),
            None => {
                tracing::warn!(
                    "no TMDB API key: only local NFO files and artwork will be used. \
                     Set metadata.tmdb_api_key (MYFLIX__METADATA__TMDB_API_KEY) to fetch metadata."
                );
                None
            }
        }
    } else {
        None
    };
    let metadata_service = MetadataService::new(
        db.clone(),
        bus.clone(),
        tmdb,
        MetadataOptions {
            images_dir: dirs.data.join("metadata"),
            download_images: metadata.download_images,
        },
    );

    let options = ScanOptions {
        ffprobe_path: library.ffprobe_path.clone(),
        probe_concurrency: library.probe_concurrency as usize,
        extract_keyframes: library.extract_keyframes,
        scan_interval: (library.scan_interval_minutes > 0)
            .then(|| Duration::from_secs(library.scan_interval_minutes * 60)),
        ..ScanOptions::default()
    };
    let manager =
        LibraryManager::start(db.clone(), bus.clone(), options, Arc::new(metadata_service));
    match manager.prober().version().await {
        Ok(version) => tracing::info!(%version, "ffprobe found"),
        Err(e) => tracing::error!(
            "{e}. Media files can't be analysed until ffprobe is installed or library.ffprobe_path is set."
        ),
    }

    let watcher = library
        .watch_files
        .then(|| LibraryWatcher::start(manager.clone()));

    // First run: no users yet. Only someone who can read the log or the config folder can
    // claim the server.
    let (setup_token, setup_token_file) = if myflix_db::users::count(&db).await? == 0 {
        let token = myflix_auth::new_setup_token();
        let file = dirs.config.join("setup-token");
        if let Err(e) = write_private(&file, &token) {
            tracing::warn!(path = %file.display(), "cannot write setup token file: {e}");
        }
        tracing::warn!(
            "\n\n    MyFlix is not set up yet. Open the web UI and enter this setup token:\n\n        {token}\n\n    (also saved in {})\n",
            file.display()
        );
        (Some(token), Some(file))
    } else {
        (None, None)
    };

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
    }));
    state.sync_watcher().await;

    // Expired sessions pile up otherwise.
    let cleanup_db = db.clone();
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(Duration::from_secs(6 * 3600));
        loop {
            ticker.tick().await;
            if let Err(e) = myflix_db::sessions::delete_expired(&cleanup_db).await {
                tracing::warn!("session cleanup failed: {e}");
            }
        }
    });

    Ok(Started { state, db })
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
