//! The harness the API tests share: the router over an in-memory database, request helpers
//! that keep the status with the body and hold it to the contract, and a polling helper for
//! background work.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::Router;
use axum::body::Body;
use axum::http::{HeaderMap, Method, Request, StatusCode, header};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tower::ServiceExt;
use truckbed_api::accounts::{AccountPolicy, Accounts};
use truckbed_api::state::SettingsAdmin;
use truckbed_api::{AppState, AppStateInner, AuthConfig};
use truckbed_auth::LoginLimiter;
use truckbed_auth::mail::{Mailer, OutgoingEmail};
use truckbed_core::model::{ImageKind, StreamKind};
use truckbed_db::media::{self, MediaStream, ProbeResult};
use truckbed_db::{Db, images, sqlx};
use truckbed_events::EventBus;
use truckbed_library::{LibraryManager, MetadataRefresher, NoMetadata, ScanOptions};
use truckbed_metadata::tmdb::TmdbClient;
use truckbed_metadata::{MetadataOptions, MetadataService};
use truckbed_settings::SettingsRegistry;
use truckbed_transcode::subtitles::{self, SubtitleKey};
use wiremock::MockServer;

pub const SETUP_TOKEN: &str = "test-setup-token";
pub const ADMIN_PASSWORD: &str = "correct horse battery";
/// The password of the accounts [`user`] creates.
pub const PASSWORD: &str = "a good password 1";
/// The bitrate of [`movie`]'s file.
pub const MOVIE_BITRATE: i64 = 5_000_000;
/// The key a harness with a TMDB ([`HarnessBuilder::tmdb`]) asks it with.
pub const TMDB_KEY: &str = "test-tmdb-key";

pub struct Harness {
    pub app: Router,
    pub state: AppState,
    /// An empty folder for a test's library.
    pub media: tempfile::TempDir,
    /// Every email the server sent.
    pub outbox: Arc<Mutex<Vec<OutgoingEmail>>>,
    /// Where settings are saved, for a harness built with [`HarnessBuilder::settings`].
    pub config_file: PathBuf,
    _dir: tempfile::TempDir,
}

/// What differs between harnesses. The defaults: no ffprobe, the ffmpeg on the PATH, three
/// failed sign-ins a minute, the default account policy, no settings, no plugins, no metadata
/// and no restarting.
pub struct HarnessBuilder {
    ffprobe: String,
    ffmpeg: String,
    login_attempts: u32,
    account_policy: AccountPolicy,
    mailer: Option<Mailer>,
    settings: Option<SettingsRegistry>,
    plugins: bool,
    plugin_limits: truckbed_plugin_host::Limits,
    tmdb: Option<String>,
    match_limit: Option<Duration>,
    restartable: bool,
}

impl HarnessBuilder {
    /// The ffprobe that scans run.
    pub fn ffprobe(mut self, path: &str) -> Self {
        self.ffprobe = path.into();
        self
    }

    /// The ffmpeg that playback sessions run.
    #[cfg_attr(
        not(unix),
        expect(
            dead_code,
            reason = "only the tests that run a shell-script ffmpeg set it"
        )
    )]
    pub fn ffmpeg(mut self, path: &str) -> Self {
        self.ffmpeg = path.into();
        self
    }

    /// How many failed sign-ins a minute the throttle allows.
    pub fn login_attempts(mut self, attempts: u32) -> Self {
        self.login_attempts = attempts;
        self
    }

    pub fn account_policy(mut self, policy: AccountPolicy) -> Self {
        self.account_policy = policy;
        self
    }

    /// Sends emails with this mailer: [`Harness::outbox`] then stays empty.
    pub fn mailer(mut self, mailer: Mailer) -> Self {
        self.mailer = Some(mailer);
        self
    }

    /// Serves the settings API from this registry, saving to [`Harness::config_file`].
    pub fn settings(mut self, registry: SettingsRegistry) -> Self {
        self.settings = Some(registry);
        self
    }

    /// Starts a plugin host. Its plugins read their settings from the registry given to
    /// [`Self::settings`], which must have the `plugin` section reserved.
    pub fn plugins(mut self) -> Self {
        self.plugins = true;
        self
    }

    /// [`Self::plugins`], with these limits instead of the defaults.
    pub fn plugin_limits(mut self, limits: truckbed_plugin_host::Limits) -> Self {
        self.plugins = true;
        self.plugin_limits = limits;
        self
    }

    /// Looks titles up at this TMDB, as scans, refreshes and picks do. Without one, the
    /// built-in provider is off and scans fetch no metadata.
    pub fn tmdb(mut self, server: &MockServer) -> Self {
        self.tmdb = Some(server.uri());
        self
    }

    /// How long a request about a title's match may take, instead of the default.
    pub fn match_limit(mut self, limit: Duration) -> Self {
        self.match_limit = Some(limit);
        self
    }

    /// A server that can restart itself (`Lifecycle::request_restart` works).
    pub fn restartable(mut self) -> Self {
        self.restartable = true;
        self
    }

    pub async fn build(self) -> Harness {
        let dir = tempfile::tempdir().unwrap();
        let config_file = dir.path().join("truckbed.toml");
        let db = Db::in_memory().await.unwrap();
        let bus = EventBus::default();
        let registry = self.settings.map(Arc::new);
        let plugins = if self.plugins {
            let source_registry = registry
                .clone()
                .expect("plugins read their settings from a registry");
            let source_file = config_file.clone();
            let host = truckbed_plugin_host::PluginHost::start(
                db.clone(),
                &bus,
                dir.path().join("plugins"),
                self.plugin_limits,
                Arc::new(move |id| {
                    source_registry
                        .table(Some(&source_file), "plugin", id)
                        .unwrap()
                }),
            )
            .await
            .unwrap();
            Some(Arc::new(host))
        } else {
            None
        };
        let tmdb = self.tmdb.map(|url| {
            let (api, images) = (format!("{url}/3"), format!("{url}/img"));
            TmdbClient::with_urls(TMDB_KEY, "en-US", api, images)
        });
        let looks_up = tmdb.is_some();
        let metadata = MetadataService::new(
            db.clone(),
            bus.clone(),
            tmdb,
            MetadataOptions {
                images_dir: dir.path().join("metadata"),
                download_images: true,
                language: "en-US".into(),
            },
        );
        let metadata = match self.match_limit {
            Some(limit) => metadata.with_request_limit(limit),
            None => metadata,
        };
        let metadata = Arc::new(metadata);
        let refresher: Arc<dyn MetadataRefresher> = if looks_up {
            metadata.clone()
        } else {
            Arc::new(NoMetadata)
        };
        let library = LibraryManager::start(
            db.clone(),
            bus.clone(),
            ScanOptions {
                ffprobe_path: self.ffprobe,
                extract_keyframes: false,
                ..Default::default()
            },
            refresher,
        );
        let settings = registry.map(|registry| SettingsAdmin {
            running: registry.load(None).unwrap().settings.to_json(),
            registry,
            config_file: config_file.clone(),
            write_lock: tokio::sync::Mutex::new(()),
            account_policy: None,
            playback_policy: None,
            allow_plugin_scripts: None,
        });
        let (memory, outbox) = Mailer::memory();
        let mailer = self.mailer.unwrap_or(memory);
        // Retries without waiting, and a Telegram that's local (and closed): no test reaches
        // the internet.
        let notifications = truckbed_notifications::Notifier::new(
            db.clone(),
            Arc::new(truckbed_notifications::HttpTransport::new(mailer.clone())),
            truckbed_notifications::Options {
                server_name: "Test".into(),
                backoff: vec![Duration::from_millis(1); 3],
                endpoints: truckbed_notifications::Endpoints {
                    telegram: "http://127.0.0.1:9".into(),
                },
                ..Default::default()
            },
        );
        let state = AppState(Arc::new(AppStateInner {
            server_name: "Test".into(),
            db,
            bus,
            library,
            metadata,
            watcher: None,
            auth: AuthConfig {
                session_ttl: Duration::from_secs(3600),
                secure_cookies: false,
            },
            limiter: LoginLimiter::new(self.login_attempts, Duration::from_secs(60)),
            setup_token: Mutex::new(Some(SETUP_TOKEN.into())),
            setup_token_file: None,
            image_cache: dir.path().to_path_buf(),
            branding: truckbed_api::branding::Branding::load(dir.path().join("branding")).await,
            subtitle_cache: dir.path().join("subtitles"),
            transcoder: truckbed_transcode::TranscodeManager::start(
                truckbed_transcode::TranscodeConfig {
                    ffmpeg_path: self.ffmpeg,
                    work_dir: dir.path().join("transcodes"),
                    ..Default::default()
                },
                Arc::new(truckbed_transcode::Software {
                    preset: "ultrafast".into(),
                }),
            )
            .await
            .unwrap(),
            max_transcode_height: None,
            hardware: Default::default(),
            settings,
            lifecycle: if self.restartable {
                truckbed_api::state::Lifecycle::restartable()
            } else {
                Default::default()
            },
            logs: Default::default(),
            startup_problems: vec![],
            accounts: Accounts::new(self.account_policy, mailer),
            plugins,
            allow_plugin_scripts: Default::default(),
            stream_tokens: Default::default(),
            playbacks: Default::default(),
            metrics: Default::default(),
            notifications,
        }));
        Harness {
            app: truckbed_api::router(state.clone()),
            state,
            media: tempfile::tempdir().unwrap(),
            outbox,
            config_file,
            _dir: dir,
        }
    }
}

/// A response with its body read.
pub struct Resp {
    pub status: StatusCode,
    pub headers: HeaderMap,
    pub body: Vec<u8>,
}

impl Resp {
    /// The body as text, for failure messages.
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }

    /// The body as JSON. Check the status first: [`Self::json_ok`] and [`Self::json_at`] do
    /// both.
    #[track_caller]
    pub fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap_or_else(|e| {
            panic!(
                "the body isn't JSON ({e}): status {}, body {:?}",
                self.status,
                self.text()
            )
        })
    }

    /// The JSON body of a response that must have this status.
    #[track_caller]
    pub fn json_at(&self, status: StatusCode) -> Value {
        assert_eq!(self.status, status, "body {:?}", self.text());
        self.json()
    }

    /// The JSON body of a response that must be `200 OK`.
    #[track_caller]
    pub fn json_ok(&self) -> Value {
        self.json_at(StatusCode::OK)
    }
}

impl Harness {
    pub fn builder() -> HarnessBuilder {
        HarnessBuilder {
            ffprobe: "/nonexistent/ffprobe".into(),
            ffmpeg: "ffmpeg".into(),
            login_attempts: 3,
            account_policy: AccountPolicy::default(),
            mailer: None,
            settings: None,
            plugins: false,
            plugin_limits: Default::default(),
            tmdb: None,
            match_limit: None,
            restartable: false,
        }
    }

    /// The harness with every default.
    pub async fn new() -> Self {
        Self::builder().build().await
    }

    /// Sends a request with any body. A status the contract doesn't list for the operation
    /// that answered fails the test.
    pub async fn send_body(
        &self,
        method: Method,
        uri: &str,
        auth: Option<&str>,
        body: Body,
        extra: &[(&str, &str)],
    ) -> Resp {
        let mut req = Request::builder().method(method.clone()).uri(uri);
        if let Some(token) = auth {
            req = req.header(header::AUTHORIZATION, format!("Bearer {token}"));
        }
        for (k, v) in extra {
            req = req.header(*k, *v);
        }
        let response = self
            .app
            .clone()
            .oneshot(req.body(body).unwrap())
            .await
            .unwrap();
        let status = response.status();
        crate::contract::check_status(&method, uri, status);
        let headers = response.headers().clone();
        let body = response
            .into_body()
            .collect()
            .await
            .unwrap()
            .to_bytes()
            .to_vec();
        Resp {
            status,
            headers,
            body,
        }
    }

    /// Sends a request with a JSON body, or with none.
    pub async fn send(
        &self,
        method: Method,
        uri: &str,
        auth: Option<&str>,
        body: Option<Value>,
        extra: &[(&str, &str)],
    ) -> Resp {
        match body {
            Some(body) => {
                let mut headers = vec![("content-type", "application/json")];
                headers.extend_from_slice(extra);
                self.send_body(method, uri, auth, Body::from(body.to_string()), &headers)
                    .await
            }
            None => {
                self.send_body(method, uri, auth, Body::empty(), extra)
                    .await
            }
        }
    }

    pub async fn get(&self, uri: &str, auth: Option<&str>) -> Resp {
        self.send(Method::GET, uri, auth, None, &[]).await
    }

    pub async fn post(&self, uri: &str, auth: Option<&str>, body: Value) -> Resp {
        self.send(Method::POST, uri, auth, Some(body), &[]).await
    }

    pub async fn put(&self, uri: &str, auth: Option<&str>, body: Value) -> Resp {
        self.send(Method::PUT, uri, auth, Some(body), &[]).await
    }

    pub async fn patch(&self, uri: &str, auth: Option<&str>, body: Value) -> Resp {
        self.send(Method::PATCH, uri, auth, Some(body), &[]).await
    }

    pub async fn delete(&self, uri: &str, auth: Option<&str>) -> Resp {
        self.send(Method::DELETE, uri, auth, None, &[]).await
    }

    /// Runs setup and returns the admin's token.
    pub async fn admin(&self) -> String {
        let r = self
            .post(
                "/api/v1/setup",
                None,
                json!({"setupToken": SETUP_TOKEN, "username": "admin", "password": ADMIN_PASSWORD}),
            )
            .await;
        r.json_at(StatusCode::CREATED)["token"]
            .as_str()
            .unwrap()
            .to_owned()
    }

    pub async fn login(&self, username: &str, password: &str) -> Resp {
        self.post(
            "/api/v1/auth/login",
            None,
            json!({"username": username, "password": password}),
        )
        .await
    }

    /// Changes the account policy in effect.
    pub fn set_policy(&self, f: impl FnOnce(&mut AccountPolicy)) {
        let mut policy = self.state.accounts.policy();
        f(&mut policy);
        self.state.accounts.set_policy(policy);
    }

    /// The emails sent since the last call.
    pub fn take_mail(&self) -> Vec<OutgoingEmail> {
        std::mem::take(&mut *self.outbox.lock().unwrap())
    }
}

/// Polls `check` until it answers `Ok`, and returns that value. `Err` says what it saw
/// instead; when `timeout` runs out, the wait fails with `what` and the last `Err`.
pub async fn wait_for<T>(
    what: &str,
    timeout: Duration,
    mut check: impl AsyncFnMut() -> Result<T, String>,
) -> T {
    let deadline = Instant::now() + timeout;
    loop {
        match check().await {
            Ok(value) => return value,
            Err(seen) => assert!(
                Instant::now() < deadline,
                "gave up waiting {timeout:?} for {what}: {seen}"
            ),
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

/// Opens the caller's event stream and returns its body, positioned after `ready`.
pub async fn open_events(h: &Harness, token: &str, query: &str) -> Body {
    let request = Request::builder()
        .uri(format!("/api/v1/events{query}"))
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .body(Body::empty())
        .unwrap();
    let response = h.app.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let mut body = response.into_body();
    let ready = next_frame(&mut body).await.expect("the stream opens");
    assert!(ready.starts_with("event: ready"), "{ready}");
    body
}

/// The stream's next message; `None` when the stream ended. Fails after five seconds of
/// neither.
pub async fn next_frame(body: &mut Body) -> Option<String> {
    let frame = tokio::time::timeout(Duration::from_secs(5), body.frame())
        .await
        .expect("a message or the end of the stream within 5 s")?;
    Some(String::from_utf8(frame.unwrap().into_data().unwrap().to_vec()).unwrap())
}

/// Reads messages until `done` says so (it fails after five seconds without one), each as
/// `(event name, data)`.
pub async fn read_until(
    body: &mut Body,
    done: impl Fn(&[(String, Value)]) -> bool,
) -> Vec<(String, Value)> {
    let mut seen = Vec::new();
    while !done(&seen) {
        let frame = tokio::time::timeout(Duration::from_secs(5), body.frame())
            .await
            .unwrap_or_else(|_| panic!("no further message within 5 s; saw {seen:?}"))
            .unwrap_or_else(|| panic!("the stream ended; saw {seen:?}"));
        let frame = String::from_utf8(frame.unwrap().into_data().unwrap().to_vec()).unwrap();
        let field = |name: &str| frame.lines().find_map(|l| l.strip_prefix(name));
        let data = field("data: ").map_or(Value::Null, |d| serde_json::from_str(d).unwrap());
        seen.push((field("event: ").unwrap_or_default().to_owned(), data));
    }
    seen
}

/// A client that plays the test file as it is.
pub fn direct() -> Value {
    json!({"capabilities": {"containers": ["mp4"], "videoCodecs": ["h264"], "audioCodecs": ["aac"]}})
}

/// Creates an account (`extra` adds request fields), signs it in, and returns its id and token.
pub async fn user(h: &Harness, admin: &str, name: &str, extra: Value) -> (i64, String) {
    let mut body = json!({"username": name, "password": PASSWORD});
    for (key, value) in extra.as_object().unwrap() {
        body[key] = value.clone();
    }
    let created = h.post("/api/v1/users", Some(admin), body).await;
    let id = created.json_at(StatusCode::CREATED)["id"].as_i64().unwrap();
    let token = h.login(name, PASSWORD).await.json_ok()["token"]
        .as_str()
        .unwrap()
        .to_owned();
    (id, token)
}

/// A library with one movie whose analyzed file plays as it is. Returns `(library, movie)`.
pub async fn movie(h: &Harness, title: &str) -> (i64, i64) {
    let db = h.state.db.pool();
    let lib: i64 = sqlx::query_scalar(
        "INSERT INTO libraries (name, kind, created_at, updated_at)
         VALUES (?, 'movies', 0, 0) RETURNING id",
    )
    .bind(format!("{title} library"))
    .fetch_one(db)
    .await
    .unwrap();
    let item: i64 = sqlx::query_scalar(
        "INSERT INTO items (library_id, kind, identity, title, sort_title, runtime_ms, created_at, updated_at)
         VALUES (?, 'movie', ?, ?, ?, 6000000, 0, 0) RETURNING id",
    )
    .bind(lib)
    .bind(format!("movie:{title}"))
    .bind(title)
    .bind(title.to_lowercase())
    .fetch_one(db)
    .await
    .unwrap();
    let file: i64 = sqlx::query_scalar(
        "INSERT INTO media_files (item_id, path, size, mtime_ms, created_at, updated_at)
         VALUES (?, ?, 1, 0, 0, 0) RETURNING id",
    )
    .bind(item)
    .bind(format!("/{title}.mp4"))
    .fetch_one(db)
    .await
    .unwrap();
    media::set_probe(
        &h.state.db,
        file,
        &ProbeResult {
            container: Some("mov,mp4,m4a,3gp,3g2,mj2".into()),
            duration_ms: Some(6_000_000),
            bitrate: Some(MOVIE_BITRATE),
            streams: vec![
                MediaStream {
                    index: 0,
                    kind: Some(StreamKind::Video),
                    codec: Some("h264".into()),
                    ..Default::default()
                },
                MediaStream {
                    index: 1,
                    kind: Some(StreamKind::Audio),
                    codec: Some("aac".into()),
                    ..Default::default()
                },
            ],
            chapters: vec![],
        },
    )
    .await
    .unwrap();
    (lib, item)
}

/// Puts everything the server serves of a movie behind it: a media file that holds `content`,
/// a poster, and a subtitle that is converted already, so that serving it runs no ffmpeg.
/// Returns the ids of the media file and of the subtitle.
pub async fn with_files(h: &Harness, movie: i64, content: &[u8]) -> (i64, i64) {
    let db = &h.state.db;
    let named = |extension: &str| h.media.path().join(format!("{movie}.{extension}"));
    let media = named("mp4");
    tokio::fs::write(&media, content).await.unwrap();
    let file: i64 =
        sqlx::query_scalar("UPDATE media_files SET path = ? WHERE item_id = ? RETURNING id")
            .bind(media.to_str().unwrap())
            .bind(movie)
            .fetch_one(db.pool())
            .await
            .unwrap();
    let poster = named("png");
    image::RgbImage::new(4, 4).save(&poster).unwrap();
    let path = poster.to_str().unwrap();
    images::set_image(db, movie, ImageKind::Poster, path, "local")
        .await
        .unwrap();
    let srt = named("srt");
    tokio::fs::write(&srt, "1\n00:00:01,000 --> 00:00:02,000\nHello\n")
        .await
        .unwrap();
    let subtitle: i64 = sqlx::query_scalar(
        "INSERT INTO external_subtitles (file_id, path, codec) VALUES (?, ?, 'subrip') RETURNING id",
    )
    .bind(file)
    .bind(srt.to_str().unwrap())
    .fetch_one(db.pool())
    .await
    .unwrap();
    let written = tokio::fs::metadata(&srt).await.unwrap().modified().unwrap();
    let mtime = written
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64;
    let key = SubtitleKey::External(subtitle);
    let cached = subtitles::cache_path(&h.state.subtitle_cache, file, key, mtime, "vtt");
    tokio::fs::create_dir_all(cached.parent().unwrap())
        .await
        .unwrap();
    tokio::fs::write(&cached, "WEBVTT\n").await.unwrap();
    (file, subtitle)
}

/// A shows library with one series of two seasons, two episodes each, made out of order so
/// the order has to come from the numbers. Returns `(library, series, [seasons],
/// [episodes in order])`.
pub async fn series(h: &Harness, title: &str) -> (i64, i64, [i64; 2], [i64; 4]) {
    let lib = truckbed_db::libraries::create(
        &h.state.db,
        &format!("{title} library"),
        truckbed_core::model::LibraryKind::Shows,
        &[],
    )
    .await
    .unwrap();
    let insert = async |parent: Option<i64>, kind: &str, name: &str, index: Option<i32>| -> i64 {
        sqlx::query_scalar(
            "INSERT INTO items (library_id, parent_id, kind, identity, title, sort_title,
                 index_number, runtime_ms, created_at, updated_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, 60000, 0, 0) RETURNING id",
        )
        .bind(lib)
        .bind(parent)
        .bind(kind)
        .bind(format!("{kind}:{title}:{name}"))
        .bind(name)
        .bind(name.to_lowercase())
        .bind(index)
        .fetch_one(h.state.db.pool())
        .await
        .unwrap()
    };
    let show = insert(None, "series", title, None).await;
    let s2 = insert(Some(show), "season", "Season 2", Some(2)).await;
    let s1 = insert(Some(show), "season", "Season 1", Some(1)).await;
    let s2e2 = insert(Some(s2), "episode", "Two two", Some(2)).await;
    let s2e1 = insert(Some(s2), "episode", "Two one", Some(1)).await;
    let s1e2 = insert(Some(s1), "episode", "One two", Some(2)).await;
    let s1e1 = insert(Some(s1), "episode", "One one", Some(1)).await;
    (lib, show, [s1, s2], [s1e1, s1e2, s2e1, s2e2])
}

/// Starts playing `item` (taking over from `replaces`) and returns the session.
pub async fn start(h: &Harness, token: &str, item: i64, replaces: Option<&str>) -> String {
    let mut body = direct();
    if let Some(old) = replaces {
        body["replacesSession"] = json!(old);
    }
    let r = h
        .post(&format!("/api/v1/items/{item}/playback"), Some(token), body)
        .await;
    let info = r.json_ok();
    assert_eq!(info["mode"], "direct", "{info}");
    info["sessionId"].as_str().unwrap().to_owned()
}

/// Creates a role and returns its id.
pub async fn role(h: &Harness, admin: &str, body: Value) -> i64 {
    let r = h.post("/api/v1/roles", Some(admin), body).await;
    r.json_at(StatusCode::CREATED)["id"].as_i64().unwrap()
}

/// What a client sends to save a whole role (`PATCH /roles/{id}`): the answer that described
/// it, without the fields that aren't settings.
pub fn role_settings(role: &Value) -> Value {
    let mut settings = role.as_object().unwrap().clone();
    for field in ["id", "builtin", "userCount"] {
        assert!(settings.remove(field).is_some(), "no `{field}` in {role}");
    }
    settings.into()
}

/// Makes the account settings a test saves take effect when they're saved, through `policy`,
/// as the server binary does with its own sections. Use it on a harness that was just built.
pub fn with_live_accounts(h: Harness, policy: truckbed_api::state::AccountPolicyFn) -> Harness {
    let Harness {
        app,
        state,
        media,
        outbox,
        config_file,
        _dir,
    } = h;
    // The router holds the state too.
    drop(app);
    let mut inner = Arc::into_inner(state.0).expect("nothing else uses the state yet");
    let settings = inner.settings.as_mut().expect("a harness with settings");
    settings.account_policy = Some(policy);
    let state = AppState(Arc::new(inner));
    Harness {
        app: truckbed_api::router(state.clone()),
        state,
        media,
        outbox,
        config_file,
        _dir,
    }
}
