//! Playback sessions: one ffmpeg job per rendition at a time, restarted when the player
//! seeks outside what's being encoded, paused when it runs too far ahead, and cleaned up
//! when the player goes away.

use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, Instant};

use rand::RngCore;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;
use tokio::sync::{Mutex, Notify, oneshot};

use crate::command::{BURN_ASS, BURN_FONTS, JobSpec, VideoEncoder};
use crate::decision::{AudioPlan, Burn, Decision, PlayMode, VideoPlan};
use crate::hls::{self, SegmentPlan, Variant};
use crate::mp4::{self, Track};
use crate::subtitles;

#[derive(Debug, Clone)]
pub struct TranscodeConfig {
    pub ffmpeg_path: String,
    /// Session folders live here (as `session-<id>`).
    pub work_dir: PathBuf,
    /// Length of transcoded segments.
    pub segment_secs: u32,
    /// Pause the encoder when it's this far ahead of what the player last asked for.
    pub throttle_ahead: Duration,
    /// End sessions that saw no requests for this long.
    pub idle_timeout: Duration,
    /// Transcoding sessions (re-encoded video) allowed at once. Remuxes don't count.
    pub max_transcodes: usize,
    /// How long a request waits for a segment that's being encoded.
    pub segment_wait: Duration,
}

impl Default for TranscodeConfig {
    fn default() -> Self {
        Self {
            ffmpeg_path: "ffmpeg".into(),
            work_dir: std::env::temp_dir().join("nitrate-transcodes"),
            segment_secs: 6,
            throttle_ahead: Duration::from_secs(90),
            idle_timeout: Duration::from_secs(300),
            max_transcodes: 4,
            segment_wait: Duration::from_secs(30),
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum SessionError {
    #[error("no such playback session")]
    NotFound,
    #[error("no such segment")]
    NoSuchSegment,
    #[error("the server is already running {0} transcodes; try again later")]
    Busy(usize),
    #[error("timed out waiting for the encoder")]
    Timeout,
    #[error("cannot start ffmpeg ({path}): {source}")]
    Spawn {
        path: String,
        source: std::io::Error,
    },
    #[error("transcoding failed: {0}")]
    Failed(String),
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

/// What to play: built by the caller from the item, file and decision.
#[derive(Debug, Clone)]
pub struct SessionSpec {
    pub user_id: i64,
    pub item_id: i64,
    pub file_id: i64,
    pub input: PathBuf,
    pub decision: Decision,
    pub start_ms: i64,
    pub duration_ms: i64,
    /// Source keyframes (ms), required when video is copied.
    pub keyframes_ms: Option<Vec<i64>>,
    pub source_width: u32,
    pub source_height: u32,
    /// Video codec (ffprobe name) and bit depth of the source.
    pub source_codec: String,
    pub source_bit_depth: u32,
    pub frame_rate: Option<f64>,
    /// Source bits per second, for the playlist's BANDWIDTH when copying.
    pub source_bitrate: Option<u64>,
}

/// A live playback session, as listed for admins.
#[derive(Debug, Clone, serde::Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SessionInfo {
    pub id: String,
    pub user_id: i64,
    pub item_id: i64,
    pub file_id: i64,
    pub mode: PlayMode,
    pub rendition: String,
    pub encoder: String,
    /// Encoding speed relative to realtime (1.0 = realtime), when known.
    pub speed: Option<f64>,
    /// The encoder is paused because it's far enough ahead of the player.
    pub throttled: bool,
    pub segments_ready: usize,
    pub segment_count: usize,
}

struct Job {
    id: u32,
    start_index: usize,
    pid: Option<u32>,
    kill: Option<oneshot::Sender<()>>,
    /// Highest segment index this job has produced.
    produced: Option<usize>,
    /// Job playlist entries already filed.
    seen: HashSet<String>,
    paused: bool,
    exited: bool,
}

impl Job {
    /// The next segment this job will write.
    fn frontier(&self) -> usize {
        self.produced.map_or(self.start_index, |p| p + 1)
    }

    fn stop(&mut self) {
        if self.paused {
            signal(self.pid, false);
        }
        if let Some(kill) = self.kill.take() {
            let _ = kill.send(());
        }
    }
}

#[derive(Default)]
struct State {
    job: Option<Job>,
    next_job: u32,
    ready: BTreeSet<usize>,
    tracks: Option<Vec<Track>>,
    requested: usize,
    error: Option<String>,
    speed: Option<f64>,
}

pub struct Session {
    pub id: String,
    pub user_id: i64,
    pub item_id: i64,
    pub file_id: i64,
    pub rendition: String,
    pub decision: Decision,
    pub plan: SegmentPlan,
    input: PathBuf,
    dir: PathBuf,
    config: TranscodeConfig,
    /// Current encoder; switched to `fallback` if it fails before producing anything.
    encoder: StdMutex<Arc<dyn VideoEncoder>>,
    fallback: Option<Arc<dyn VideoEncoder>>,
    source_width: u32,
    source_height: u32,
    source_codec: String,
    source_bit_depth: u32,
    frame_rate: Option<f64>,
    bandwidth: u64,
    state: Mutex<State>,
    changed: Notify,
    last_access: StdMutex<Instant>,
    stderr: Arc<StdMutex<VecDeque<String>>>,
}

/// A filesystem- and URL-safe id describing every output parameter, so different outputs
/// never share files.
pub fn rendition_id(d: &Decision) -> String {
    let video = match &d.video {
        VideoPlan::Copy => "copy".to_owned(),
        VideoPlan::Encode {
            codec,
            height,
            bitrate,
            tonemap,
            ..
        } => format!(
            "{codec}-{height}p-{}k{}",
            bitrate / 1000,
            if *tonemap { "-sdr" } else { "" }
        ),
    };
    let audio = match (d.audio_index, &d.audio) {
        (Some(i), Some(AudioPlan::Copy)) => format!("-a{i}"),
        (
            Some(i),
            Some(AudioPlan::Encode {
                codec, channels, ..
            }),
        ) => {
            format!("-a{i}-{codec}{channels}")
        }
        _ => "-noaudio".to_owned(),
    };
    let subs = d
        .burn
        .as_ref()
        .map(|b| format!("-burn-{}", b.key()))
        .unwrap_or_default();
    format!("{video}{audio}{subs}")
}

fn new_id() -> String {
    let mut bytes = [0u8; 16];
    rand::rng().fill_bytes(&mut bytes);
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Pauses (SIGSTOP) or resumes (SIGCONT) ffmpeg. A no-op where that isn't possible.
fn signal(pid: Option<u32>, pause: bool) {
    #[cfg(unix)]
    if let Some(pid) = pid.and_then(|p| i32::try_from(p).ok()) {
        use nix::sys::signal::{Signal, kill};
        let sig = if pause {
            Signal::SIGSTOP
        } else {
            Signal::SIGCONT
        };
        if let Err(e) = kill(nix::unistd::Pid::from_raw(pid), sig) {
            tracing::debug!(pid, "cannot signal ffmpeg: {e}");
        }
    }
    #[cfg(not(unix))]
    let _ = (pid, pause);
}

impl Session {
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    fn encoder(&self) -> Arc<dyn VideoEncoder> {
        self.encoder.lock().expect("not poisoned").clone()
    }

    /// Name of the encoder re-encoding this session's video (`software`, `vaapi`, ...).
    pub fn encoder_name(&self) -> &'static str {
        self.encoder().name()
    }

    fn touch(&self) {
        *self.last_access.lock().expect("not poisoned") = Instant::now();
    }

    fn idle_for(&self) -> Duration {
        self.last_access.lock().expect("not poisoned").elapsed()
    }

    pub async fn info(&self) -> SessionInfo {
        let st = self.state.lock().await;
        SessionInfo {
            id: self.id.clone(),
            user_id: self.user_id,
            item_id: self.item_id,
            file_id: self.file_id,
            mode: self.decision.mode,
            rendition: self.rendition.clone(),
            encoder: match self.decision.video {
                VideoPlan::Copy => "copy".into(),
                VideoPlan::Encode { .. } => self.encoder().name().into(),
            },
            speed: st.speed,
            throttled: st.job.as_ref().is_some_and(|j| j.paused),
            segments_ready: st.ready.len(),
            segment_count: self.plan.len(),
        }
    }

    pub fn media_playlist(&self) -> String {
        self.touch();
        hls::media_playlist(&self.plan)
    }

    /// The master playlist. Waits for the first init segment, which carries the exact codec
    /// strings.
    pub async fn master_playlist(self: &Arc<Self>) -> Result<String, SessionError> {
        let tracks = self.tracks().await?;
        let (width, height) = match &self.decision.video {
            VideoPlan::Copy => (self.source_width, self.source_height),
            VideoPlan::Encode { width, height, .. } => (*width, *height),
        };
        Ok(hls::master_playlist(&[Variant {
            uri: format!("{}/index.m3u8", self.rendition),
            bandwidth: self.bandwidth,
            resolution: (width > 0 && height > 0).then_some((width, height)),
            codecs: mp4::codecs_attribute(&tracks),
            frame_rate: self.frame_rate,
        }]))
    }

    pub async fn init_segment(self: &Arc<Self>) -> Result<PathBuf, SessionError> {
        self.tracks().await?;
        Ok(self.dir.join("init.mp4"))
    }

    async fn tracks(self: &Arc<Self>) -> Result<Vec<Track>, SessionError> {
        self.touch();
        let deadline = Instant::now() + self.config.segment_wait;
        loop {
            let notified = self.changed.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            {
                let mut st = self.state.lock().await;
                if let Some(t) = &st.tracks {
                    return Ok(t.clone());
                }
                if let Some(e) = &st.error {
                    return Err(SessionError::Failed(e.clone()));
                }
                if st.job.as_ref().is_none_or(|j| j.exited) {
                    let at = st.requested;
                    self.start_job(&mut st, at)?;
                }
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(SessionError::Timeout);
            }
            let _ = tokio::time::timeout(left.min(Duration::from_secs(1)), notified).await;
        }
    }

    /// The path of segment `index`, once it exists. Starts or moves the encoder as needed.
    pub async fn segment(self: &Arc<Self>, index: usize) -> Result<PathBuf, SessionError> {
        if index >= self.plan.len() {
            return Err(SessionError::NoSuchSegment);
        }
        self.touch();
        let deadline = Instant::now() + self.config.segment_wait;
        // Restart the encoder at most once per request.
        let mut restarted = false;
        loop {
            let notified = self.changed.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            {
                let mut st = self.state.lock().await;
                st.requested = index;
                if st.ready.contains(&index) {
                    self.throttle(&mut st);
                    return Ok(self.dir.join(format!("{index}.m4s")));
                }
                if let Some(e) = &st.error {
                    return Err(SessionError::Failed(e.clone()));
                }
                let reachable = st.job.as_ref().is_some_and(|j| {
                    !j.exited
                        && j.start_index <= index
                        // Within ~30 s of where the encoder is: wait rather than restart.
                        && self.plan.start_ms(index) - self.plan.start_ms(j.frontier()) <= 30_000
                });
                if reachable || restarted {
                    self.throttle(&mut st);
                } else {
                    self.start_job(&mut st, index)?;
                    restarted = true;
                }
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(SessionError::Timeout);
            }
            let _ = tokio::time::timeout(left.min(Duration::from_secs(1)), notified).await;
        }
    }

    /// Pauses the encoder when it's far ahead of the player and resumes it when the player
    /// catches up.
    fn throttle(&self, st: &mut State) {
        let requested_ms = self.plan.start_ms(st.requested);
        let Some(job) = st.job.as_mut().filter(|j| !j.exited) else {
            return;
        };
        let ahead_ms = self.plan.start_ms(job.frontier()) - requested_ms;
        let limit = self.config.throttle_ahead.as_millis() as i64;
        if !job.paused && ahead_ms > limit {
            signal(job.pid, true);
            job.paused = true;
            tracing::debug!(session = %self.id, ahead_ms, "throttling encoder");
        } else if job.paused && ahead_ms < limit / 2 {
            signal(job.pid, false);
            job.paused = false;
            tracing::debug!(session = %self.id, ahead_ms, "resuming encoder");
        }
    }

    fn start_job(self: &Arc<Self>, st: &mut State, index: usize) -> Result<(), SessionError> {
        if let Some(mut old) = st.job.take() {
            old.stop();
        }
        st.error = None;
        let id = st.next_job;
        st.next_job += 1;
        let encoder = self.encoder();
        let spec = JobSpec {
            input: &self.input,
            decision: &self.decision,
            encoder: encoder.as_ref(),
            job_id: id,
            start_index: index,
            start_ms: self.plan.start_ms(index),
            segment_secs: f64::from(self.config.segment_secs),
            source_width: self.source_width,
            source_height: self.source_height,
            source_codec: &self.source_codec,
            source_bit_depth: self.source_bit_depth,
            frame_rate: self.frame_rate,
            out_dir: &self.dir,
        };
        let args = spec.args();
        tracing::debug!(session = %self.id, job = id, index, "ffmpeg {}", args.join(" "));
        let mut child = Command::new(&self.config.ffmpeg_path)
            .args(&args)
            // Burn-in reads `burn.ass` and `fonts/` relative to here (no path escaping).
            .current_dir(&self.dir)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .map_err(|source| SessionError::Spawn {
                path: self.config.ffmpeg_path.clone(),
                source,
            })?;
        let (kill_tx, kill_rx) = oneshot::channel();
        st.job = Some(Job {
            id,
            start_index: index,
            pid: child.id(),
            kill: Some(kill_tx),
            produced: None,
            seen: HashSet::new(),
            paused: false,
            exited: false,
        });

        if let Some(stdout) = child.stdout.take() {
            let session = Arc::downgrade(self);
            tokio::spawn(async move {
                let mut lines = BufReader::new(stdout).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    let Some(speed) = line.strip_prefix("speed=") else {
                        continue;
                    };
                    let Ok(speed) = speed.trim().trim_end_matches('x').parse::<f64>() else {
                        continue;
                    };
                    let Some(s) = session.upgrade() else { break };
                    s.state.lock().await.speed = Some(speed);
                }
            });
        }
        if let Some(stderr) = child.stderr.take() {
            let buffer = self.stderr.clone();
            tokio::spawn(async move {
                let mut lines = BufReader::new(stderr).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    let mut b = buffer.lock().expect("not poisoned");
                    if b.len() == 20 {
                        b.pop_front();
                    }
                    b.push_back(line);
                }
            });
        }

        let session = self.clone();
        tokio::spawn(async move { session.monitor(id, child, kill_rx).await });
        Ok(())
    }

    async fn monitor(
        self: Arc<Self>,
        job_id: u32,
        mut child: tokio::process::Child,
        mut kill: oneshot::Receiver<()>,
    ) {
        let mut tick = tokio::time::interval(Duration::from_millis(150));
        let (status, killed) = loop {
            tokio::select! {
                _ = &mut kill => {
                    let _ = child.start_kill();
                    break (child.wait().await.ok(), true);
                }
                status = child.wait() => break (status.ok(), false),
                _ = tick.tick() => self.collect(job_id).await,
            }
        };
        if !killed {
            self.collect(job_id).await;
        }
        let mut st = self.state.lock().await;
        let current = st.job.as_ref().is_some_and(|j| j.id == job_id);
        if current {
            if let Some(job) = st.job.as_mut() {
                job.exited = true;
            }
            let ok = status.is_some_and(|s| s.success());
            if !ok && !killed {
                let detail = self
                    .stderr
                    .lock()
                    .expect("not poisoned")
                    .iter()
                    .cloned()
                    .collect::<Vec<_>>()
                    .join("\n");
                let encoder = self.encoder();
                tracing::warn!(session = %self.id, job = job_id, encoder = encoder.name(), ?status, "ffmpeg failed:\n{detail}");
                let last = detail
                    .lines()
                    .last()
                    .unwrap_or("ffmpeg exited with an error")
                    .to_owned();
                // A GPU that fails before the first segment: the session continues in
                // software. (Later, the output format is fixed by the segments already sent.)
                let fallback = self
                    .fallback
                    .clone()
                    .filter(|f| f.name() != encoder.name())
                    .filter(|_| {
                        st.tracks.is_none()
                            && matches!(self.decision.video, VideoPlan::Encode { .. })
                    });
                match fallback {
                    Some(fallback) => {
                        tracing::warn!(
                            session = %self.id,
                            from = encoder.name(),
                            to = fallback.name(),
                            "encoder failed; falling back"
                        );
                        *self.encoder.lock().expect("not poisoned") = fallback;
                        self.stderr.lock().expect("not poisoned").clear();
                        let at = st.requested;
                        if let Err(e) = self.start_job(&mut st, at) {
                            st.error = Some(e.to_string());
                        }
                    }
                    None => st.error = Some(last),
                }
            }
        }
        drop(st);
        self.changed.notify_waiters();
        // Partial output of a killed job.
        if killed {
            let prefix = format!("job{job_id}");
            if let Ok(mut entries) = tokio::fs::read_dir(&self.dir).await {
                while let Ok(Some(e)) = entries.next_entry().await {
                    if e.file_name().to_string_lossy().starts_with(&prefix) {
                        let _ = tokio::fs::remove_file(e.path()).await;
                    }
                }
            }
        }
    }

    /// Files the segments a job has finished under their playlist index.
    async fn collect(&self, job_id: u32) {
        let mut st = self.state.lock().await;
        if st.job.as_ref().is_none_or(|j| j.id != job_id) {
            return;
        }
        let mut changed = false;
        if st.tracks.is_none() {
            let init = self.dir.join(format!("job{job_id}-init.mp4"));
            if let Ok(bytes) = tokio::fs::read(&init).await {
                let tracks = mp4::parse_init(&bytes);
                if !tracks.is_empty() {
                    let target = self.dir.join("init.mp4");
                    if tokio::fs::copy(&init, &target).await.is_ok() {
                        st.tracks = Some(tracks);
                        changed = true;
                    }
                }
            }
        }
        let Some(tracks) = st.tracks.clone() else {
            return;
        };
        let playlist = self.dir.join(format!("job{job_id}.m3u8"));
        let Ok(text) = tokio::fs::read_to_string(&playlist).await else {
            if changed {
                self.changed.notify_waiters();
            }
            return;
        };
        let names: Vec<String> = text
            .lines()
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
            .map(|l| l.rsplit('/').next().unwrap_or(l).to_owned())
            .collect();
        for name in names {
            if st.job.as_ref().is_some_and(|j| j.seen.contains(&name)) {
                continue;
            }
            let src = self.dir.join(&name);
            let Ok(bytes) = tokio::fs::read(&src).await else {
                continue;
            };
            let Some(start_ms) = mp4::segment_start_ms(&tracks, &bytes) else {
                tracing::warn!(session = %self.id, segment = %name, "segment without a decode time");
                continue;
            };
            let index = self.plan.nearest_index(start_ms);
            if st.ready.contains(&index) {
                let _ = tokio::fs::remove_file(&src).await;
            } else if tokio::fs::rename(&src, self.dir.join(format!("{index}.m4s")))
                .await
                .is_ok()
            {
                st.ready.insert(index);
            }
            if let Some(job) = st.job.as_mut() {
                job.seen.insert(name);
                job.produced = Some(job.produced.map_or(index, |p| p.max(index)));
            }
            changed = true;
        }
        if changed {
            self.throttle(&mut st);
            drop(st);
            self.changed.notify_waiters();
        }
    }

    async fn shutdown(&self) {
        if let Some(mut job) = self.state.lock().await.job.take() {
            job.stop();
        }
        // Give ffmpeg a moment to exit before its folder goes.
        tokio::time::sleep(Duration::from_millis(300)).await;
        // The session folder holds this rendition's folder.
        let dir = self.dir.parent().unwrap_or(&self.dir);
        if let Err(e) = tokio::fs::remove_dir_all(dir).await
            && e.kind() != std::io::ErrorKind::NotFound
        {
            tracing::warn!(dir = %dir.display(), "cannot remove session folder: {e}");
        }
    }
}

/// Writes the text subtitle to burn in as `burn.ass` (plus the file's embedded fonts) into
/// the rendition folder, where every job of the session reads it.
async fn prepare_burn(
    ffmpeg: &str,
    input: &Path,
    d: &Decision,
    dir: &Path,
) -> Result<(), SessionError> {
    let (source, stream) = match &d.burn {
        Some(Burn::TextStream { index }) => (input, Some(*index)),
        Some(Burn::TextFile { path, .. }) => (path.as_path(), None),
        Some(Burn::Image { .. }) | None => return Ok(()),
    };
    let fonts = dir.join(BURN_FONTS);
    tokio::fs::create_dir_all(&fonts).await?;
    subtitles::convert(
        ffmpeg,
        source,
        stream,
        subtitles::Target::Ass,
        &dir.join(BURN_ASS),
        Duration::from_secs(300),
    )
    .await
    .map_err(|e| SessionError::Failed(e.to_string()))?;
    if stream.is_some() {
        match subtitles::extract_fonts(ffmpeg, input, &fonts).await {
            Ok(n) if n > 0 => tracing::debug!(fonts = n, "using the file's embedded fonts"),
            Ok(_) => {}
            Err(e) => tracing::debug!("cannot extract embedded fonts: {e}"),
        }
    }
    Ok(())
}

struct Inner {
    config: TranscodeConfig,
    encoder: Arc<dyn VideoEncoder>,
    fallback: Option<Arc<dyn VideoEncoder>>,
    sessions: StdMutex<HashMap<String, Arc<Session>>>,
}

#[derive(Clone)]
pub struct TranscodeManager(Arc<Inner>);

impl TranscodeManager {
    /// Clears leftovers from a previous run and starts the idle-session reaper.
    pub fn start(config: TranscodeConfig, encoder: Arc<dyn VideoEncoder>) -> std::io::Result<Self> {
        Self::start_with_fallback(config, encoder, None)
    }

    /// Like [`Self::start`]; sessions whose encoder fails before producing anything switch
    /// to `fallback` (e.g. a GPU encoder falling back to software).
    pub fn start_with_fallback(
        config: TranscodeConfig,
        encoder: Arc<dyn VideoEncoder>,
        fallback: Option<Arc<dyn VideoEncoder>>,
    ) -> std::io::Result<Self> {
        std::fs::create_dir_all(&config.work_dir)?;
        for entry in std::fs::read_dir(&config.work_dir)? {
            let entry = entry?;
            if entry.file_name().to_string_lossy().starts_with("session-") {
                let _ = std::fs::remove_dir_all(entry.path());
            }
        }
        let manager = Self(Arc::new(Inner {
            config,
            encoder,
            fallback,
            sessions: StdMutex::new(HashMap::new()),
        }));
        let weak = Arc::downgrade(&manager.0);
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(Duration::from_secs(10));
            loop {
                tick.tick().await;
                let Some(inner) = weak.upgrade() else { break };
                let idle: Vec<String> = inner
                    .sessions
                    .lock()
                    .expect("not poisoned")
                    .values()
                    .filter(|s| s.idle_for() > inner.config.idle_timeout)
                    .map(|s| s.id.clone())
                    .collect();
                for id in idle {
                    tracing::info!(session = %id, "ending idle playback session");
                    Self(inner.clone()).stop(&id).await;
                }
            }
        });
        Ok(manager)
    }

    pub fn config(&self) -> &TranscodeConfig {
        &self.0.config
    }

    pub fn encoder_name(&self) -> &'static str {
        self.0.encoder.name()
    }

    /// Starts a session and its first job at `spec.start_ms`.
    pub async fn create(&self, spec: SessionSpec) -> Result<Arc<Session>, SessionError> {
        let config = &self.0.config;
        let plan = match (&spec.decision.video, &spec.keyframes_ms) {
            (VideoPlan::Copy, Some(kf)) => SegmentPlan::from_keyframes(kf, spec.duration_ms),
            (VideoPlan::Copy, None) => None,
            (VideoPlan::Encode { .. }, _) => Some(SegmentPlan::fixed(
                spec.duration_ms,
                i64::from(config.segment_secs) * 1000,
            )),
        }
        .ok_or_else(|| SessionError::Failed("no keyframe index for stream copy".into()))?;

        if spec.decision.mode == PlayMode::Transcode {
            let sessions: Vec<Arc<Session>> = self
                .0
                .sessions
                .lock()
                .expect("not poisoned")
                .values()
                .cloned()
                .collect();
            let running = sessions
                .iter()
                .filter(|s| s.decision.mode == PlayMode::Transcode)
                .count();
            if running >= config.max_transcodes {
                return Err(SessionError::Busy(running));
            }
        }

        let id = new_id();
        let rendition = rendition_id(&spec.decision);
        // Absolute: jobs run with the rendition folder as their working directory.
        let dir = std::path::absolute(&config.work_dir)?
            .join(format!("session-{id}"))
            .join(&rendition);
        tokio::fs::create_dir_all(&dir).await?;
        if let Err(e) = prepare_burn(&config.ffmpeg_path, &spec.input, &spec.decision, &dir).await {
            let _ = tokio::fs::remove_dir_all(dir.parent().unwrap_or(&dir)).await;
            return Err(e);
        }
        let bandwidth = match (&spec.decision.video, &spec.decision.audio) {
            (VideoPlan::Encode { bitrate, .. }, audio) => {
                bitrate
                    + match audio {
                        Some(AudioPlan::Encode { bitrate, .. }) => *bitrate,
                        _ => 640_000,
                    }
            }
            (VideoPlan::Copy, _) => spec.source_bitrate.unwrap_or(20_000_000) * 6 / 5,
        };
        let start_index = plan.index_at(spec.start_ms.max(0));
        let session = Arc::new(Session {
            id: id.clone(),
            user_id: spec.user_id,
            item_id: spec.item_id,
            file_id: spec.file_id,
            rendition,
            decision: spec.decision,
            plan,
            input: spec.input,
            dir,
            config: config.clone(),
            encoder: StdMutex::new(self.0.encoder.clone()),
            fallback: self.0.fallback.clone(),
            source_width: spec.source_width,
            source_height: spec.source_height,
            source_codec: spec.source_codec,
            source_bit_depth: spec.source_bit_depth,
            frame_rate: spec.frame_rate,
            bandwidth,
            state: Mutex::new(State {
                requested: start_index,
                ..State::default()
            }),
            changed: Notify::new(),
            last_access: StdMutex::new(Instant::now()),
            stderr: Arc::new(StdMutex::new(VecDeque::new())),
        });
        {
            let mut st = session.state.lock().await;
            session.start_job(&mut st, start_index)?;
        }
        self.0
            .sessions
            .lock()
            .expect("not poisoned")
            .insert(id, session.clone());
        tracing::info!(
            session = %session.id,
            item = session.item_id,
            mode = ?session.decision.mode,
            rendition = %session.rendition,
            "playback session started"
        );
        Ok(session)
    }

    pub fn get(&self, id: &str) -> Option<Arc<Session>> {
        self.0
            .sessions
            .lock()
            .expect("not poisoned")
            .get(id)
            .cloned()
    }

    pub async fn list(&self) -> Vec<SessionInfo> {
        let sessions: Vec<Arc<Session>> = self
            .0
            .sessions
            .lock()
            .expect("not poisoned")
            .values()
            .cloned()
            .collect();
        let mut out = Vec::with_capacity(sessions.len());
        for s in sessions {
            out.push(s.info().await);
        }
        out
    }

    pub async fn stop(&self, id: &str) -> bool {
        let session = self.0.sessions.lock().expect("not poisoned").remove(id);
        match session {
            Some(s) => {
                s.shutdown().await;
                true
            }
            None => false,
        }
    }

    pub async fn stop_all(&self) {
        let ids: Vec<String> = self
            .0
            .sessions
            .lock()
            .expect("not poisoned")
            .keys()
            .cloned()
            .collect();
        for id in ids {
            self.stop(&id).await;
        }
    }
}
