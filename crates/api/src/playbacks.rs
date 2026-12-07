//! Every playback the server knows about: direct play as much as HLS.
//!
//! `POST /items/{id}/playback` registers one and names it (`sessionId`). For HLS that is the
//! transcoder's session; a direct-play file has no stream of its own to end, so its session
//! lives here only. A playback ends when the player says so (`DELETE /playback/{session}`),
//! when an admin stops it, when its HLS session is gone, or, for direct play, after
//! [`DIRECT_IDLE`] without a progress report or a request for the file. Playbacks live in
//! memory, like HLS sessions, so a restart ends them.
//!
//! Starting, pausing, resuming and ending are published as events
//! (`playback_started`, `playback_paused`, `playback_resumed`, `playback_stopped`).
//!
//! A playback also keeps what its watch history entry is made of: the time spent playing
//! (from the gaps between progress reports while playing), how often it ran out of data, and
//! the heaviest way it was streamed. Its entry is made once the playing time reaches
//! [`PlaybackPolicy::history_min_seconds`], written again at most every [`SAVE_EVERY`] while
//! it runs, and finished when it ends ([`finish`]), so a crash keeps what was known. One
//! writer task does those writes in order ([`spawn_history_writer`]).

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use tokio::sync::{mpsc, oneshot};
use truckbed_core::events::Event;
use truckbed_core::model::{PlayMode, PlaybackState};
use truckbed_db::history::{self, Progress};

/// A direct-play playback ends after this long without a progress report (players send one
/// every 10 s, paused or not) or a request for the file.
pub const DIRECT_IDLE: Duration = Duration::from_secs(90);

/// How long a playback whose stream is being replaced is left alone by [`Playbacks::reap`]:
/// its old HLS session is already gone and the new one is still being set up.
const HANDOVER: Duration = Duration::from_secs(60);

/// How long the server remembers that someone else stopped a playback, so the player's next
/// report can be told so.
const STOPPED_MEMORY: Duration = Duration::from_secs(3600);

/// How often the server looks for playbacks that ended by themselves.
pub const REAP_EVERY: Duration = Duration::from_secs(5);

/// The most playing time one gap between reports counts for. Players report every 10 s; a
/// longer gap means reports went missing, which isn't proof of watching.
pub const MAX_GAP: Duration = Duration::from_secs(15);

/// A running playback's history entry is written at most this often.
pub const SAVE_EVERY: Duration = Duration::from_secs(60);

/// The playback settings the API applies (`[playback]`), without a restart.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlaybackPolicy {
    /// Playing time a playback needs to get a watch history entry; 0: every playback.
    pub history_min_seconds: u32,
}

impl Default for PlaybackPolicy {
    fn default() -> Self {
        Self {
            history_min_seconds: 60,
        }
    }
}

/// One playback in progress.
#[derive(Debug, Clone)]
pub struct Playback {
    /// The session the player holds: the HLS session's id, or this playback's own for
    /// direct play. Changes when the stream is replaced.
    pub id: String,
    pub user_id: i64,
    pub item_id: i64,
    pub file_id: i64,
    pub mode: PlayMode,
    /// Unix ms.
    pub started_at: i64,
    /// The signed-in device and client app (`sessions.device_name`, `sessions.client`).
    pub device: String,
    pub client: String,
    /// The client's address, through trusted proxies.
    pub address: Option<IpAddr>,
    pub state: PlaybackState,
    /// The last position the player reported.
    pub position_ms: Option<i64>,
    last_seen: Instant,
    handover_until: Option<Instant>,
    record: Record,
}

/// What a playback's watch history entry is made of. Carried over a change of stream.
#[derive(Debug, Clone)]
struct Record {
    /// Names the entry to the writer; the same across a change of stream.
    key: u64,
    played: Duration,
    /// When playing time was last counted up to.
    counted_to: Instant,
    buffering_count: i64,
    /// The player reported playing at least once since the stream started.
    has_played: bool,
    /// The stream was just replaced: the buffering that follows is the new stream loading.
    after_handover: bool,
    heaviest: PlayMode,
    /// Bits per second of the stream being sent now, when known.
    bitrate: Option<u64>,
    /// Bits sent while playing at a known bitrate, and over how many ms.
    bits: f64,
    bits_ms: f64,
    /// The last time the entry was written (`None`: it isn't made yet).
    saved_at: Option<Instant>,
}

impl Record {
    /// Counts the time since the last count as playing time, when the player said it was
    /// playing, up to [`MAX_GAP`].
    fn count_to(&mut self, now: Instant, state: PlaybackState) {
        if state == PlaybackState::Playing {
            let gap = now.saturating_duration_since(self.counted_to).min(MAX_GAP);
            self.played += gap;
            if let Some(bitrate) = self.bitrate {
                let ms = gap.as_millis() as f64;
                self.bits += bitrate as f64 * ms;
                self.bits_ms += ms;
            }
        }
        self.counted_to = now;
    }

    fn bitrate(&self) -> Option<i64> {
        if self.bits_ms > 0.0 {
            Some((self.bits / self.bits_ms).round() as i64)
        } else {
            self.bitrate.map(|b| b as i64)
        }
    }
}

fn weight(mode: PlayMode) -> u8 {
    match mode {
        PlayMode::Direct => 0,
        PlayMode::Remux => 1,
        PlayMode::Transcode => 2,
    }
}

impl Playback {
    pub fn started(&self) -> Event {
        Event::PlaybackStarted {
            session_id: self.id.clone(),
            user_id: self.user_id,
            item_id: self.item_id,
            mode: self.mode,
            device: self.device.clone(),
            client: self.client.clone(),
            address: self.address.map(|a| a.to_string()),
        }
    }

    pub fn stopped(&self) -> Event {
        Event::PlaybackStopped {
            session_id: self.id.clone(),
            user_id: self.user_id,
            item_id: self.item_id,
            position_ms: self.position_ms,
            started_at: self.started_at,
        }
    }

    /// Time spent playing so far.
    pub fn played(&self) -> Duration {
        self.record.played
    }

    /// Times it ran out of data after it had started playing.
    pub fn buffering_count(&self) -> i64 {
        self.record.buffering_count
    }

    /// The heaviest way it has been streamed: transcode over remux over direct.
    pub fn heaviest_mode(&self) -> PlayMode {
        self.record.heaviest
    }

    fn write(&self, last: bool) -> Write {
        Write::Save {
            key: self.record.key,
            user_id: self.user_id,
            item_id: self.item_id,
            started_at: self.started_at,
            progress: Progress {
                ended_at: now_ms(),
                played_ms: self.record.played.as_millis() as i64,
                position_ms: self.position_ms,
                play_method: self.record.heaviest,
                device: self.device.clone(),
                client: self.client.clone(),
                address: self.address.map(|a| a.to_string()),
                buffering_count: self.record.buffering_count,
                bitrate: self.record.bitrate(),
            },
            last,
        }
    }
}

/// What a new playback is, from the request that starts it.
#[derive(Debug, Clone)]
pub struct NewPlayback {
    pub id: String,
    pub user_id: i64,
    pub item_id: i64,
    pub file_id: i64,
    pub mode: PlayMode,
    pub device: String,
    pub client: String,
    pub address: Option<IpAddr>,
    pub position_ms: Option<i64>,
    /// Bits per second of what is sent, when known: the file's for a copied video, the
    /// encoder's targets for a converted one.
    pub bitrate: Option<u64>,
}

/// What [`Playbacks::start`] did.
#[derive(Debug)]
pub struct Started {
    /// The replaced playback of another item, which ended: pass it to [`finish`].
    pub ended: Option<Playback>,
    /// `playback_started`, unless the playback carried on from the one it replaced.
    pub started: Option<Event>,
}

/// A job for the history writer.
#[derive(Debug)]
enum Write {
    Save {
        key: u64,
        user_id: i64,
        item_id: i64,
        started_at: i64,
        progress: Progress,
        /// The playback ended: this is its entry's final state.
        last: bool,
    },
    /// Answers once every write before it is done.
    Flush(oneshot::Sender<()>),
}

/// The live playbacks.
#[derive(Debug)]
pub struct Playbacks {
    live: Mutex<HashMap<String, Playback>>,
    /// Playbacks someone other than their viewer stopped: the viewer and when.
    stopped: Mutex<HashMap<String, (i64, Instant)>>,
    history_min_seconds: AtomicU32,
    next_key: AtomicU64,
    /// Added to the clock (ms): see [`Self::skip_ahead`].
    skipped_ms: AtomicU64,
    writes: mpsc::UnboundedSender<Write>,
    /// Taken by the writer task when it starts.
    writer: Mutex<Option<mpsc::UnboundedReceiver<Write>>>,
}

impl Default for Playbacks {
    fn default() -> Self {
        let (writes, writer) = mpsc::unbounded_channel();
        Self {
            live: Mutex::default(),
            stopped: Mutex::default(),
            history_min_seconds: AtomicU32::new(PlaybackPolicy::default().history_min_seconds),
            next_key: AtomicU64::new(1),
            skipped_ms: AtomicU64::new(0),
            writes,
            writer: Mutex::new(Some(writer)),
        }
    }
}

impl Playbacks {
    fn live(&self) -> std::sync::MutexGuard<'_, HashMap<String, Playback>> {
        self.live.lock().expect("playbacks lock")
    }

    /// The clock playing time and quiet playbacks are measured with.
    fn now(&self) -> Instant {
        Instant::now() + Duration::from_millis(self.skipped_ms.load(Ordering::Relaxed))
    }

    /// Moves the clock playbacks are measured with forward by `by`, as if that much time had
    /// passed. Tests use it instead of waiting.
    pub fn skip_ahead(&self, by: Duration) {
        self.skipped_ms
            .fetch_add(by.as_millis() as u64, Ordering::Relaxed);
    }

    pub fn policy(&self) -> PlaybackPolicy {
        PlaybackPolicy {
            history_min_seconds: self.history_min_seconds.load(Ordering::Relaxed),
        }
    }

    /// Puts saved playback settings into effect.
    pub fn set_policy(&self, policy: PlaybackPolicy) {
        self.history_min_seconds
            .store(policy.history_min_seconds, Ordering::Relaxed);
    }

    fn history_min(&self) -> Duration {
        Duration::from_secs(self.history_min_seconds.load(Ordering::Relaxed).into())
    }

    /// Hands a write to the writer. Called with the live list locked, so one playback's
    /// writes keep their order.
    fn send(&self, write: Write) {
        // No writer (it stopped with the server): nothing more can be written anyway.
        let _ = self.writes.send(write);
    }

    /// A new id for a direct-play playback.
    pub fn new_id() -> String {
        truckbed_auth::new_token()
    }

    /// Marks `user_id`'s playback `id` as about to get a new stream, so it isn't taken for
    /// ended while its old stream is gone. `false` if there's no such playback.
    pub fn begin_handover(&self, id: &str, user_id: i64) -> bool {
        let now = self.now();
        match self.live().get_mut(id) {
            Some(p) if p.user_id == user_id => {
                p.handover_until = Some(now + HANDOVER);
                true
            }
            _ => false,
        }
    }

    /// Registers a playback. When `replaces` is the same user's playback of the same item,
    /// that one carries on under the new id (its start time, state and history entry are
    /// kept) and no event is due. Otherwise this is a new playback; a replaced one of
    /// another item ends.
    pub fn start(&self, new: NewPlayback, replaces: Option<&str>) -> Started {
        let now = self.now();
        let mut live = self.live();
        let old = replaces.and_then(|id| match live.get(id) {
            Some(p) if p.user_id == new.user_id => live.remove(id),
            _ => None,
        });
        let (carried, ended) = match old {
            Some(old) if old.item_id == new.item_id => (Some(old), None),
            other => (None, other),
        };
        let fresh = carried.is_none();
        let record = match &carried {
            Some(old) => {
                let mut record = old.record.clone();
                record.count_to(now, old.state);
                if weight(new.mode) > weight(record.heaviest) {
                    record.heaviest = new.mode;
                }
                record.bitrate = new.bitrate;
                record.after_handover = true;
                record
            }
            None => Record {
                key: self.next_key.fetch_add(1, Ordering::Relaxed),
                played: Duration::ZERO,
                counted_to: now,
                buffering_count: 0,
                has_played: false,
                after_handover: false,
                heaviest: new.mode,
                bitrate: new.bitrate,
                bits: 0.0,
                bits_ms: 0.0,
                saved_at: None,
            },
        };
        let playback = Playback {
            started_at: carried.as_ref().map_or_else(now_ms, |old| old.started_at),
            state: carried
                .as_ref()
                .map_or(PlaybackState::Buffering, |old| old.state),
            position_ms: new
                .position_ms
                .or(carried.as_ref().and_then(|old| old.position_ms)),
            id: new.id,
            user_id: new.user_id,
            item_id: new.item_id,
            file_id: new.file_id,
            mode: new.mode,
            device: new.device,
            client: new.client,
            address: new.address,
            last_seen: now,
            handover_until: None,
            record,
        };
        let started = fresh.then(|| playback.started());
        live.insert(playback.id.clone(), playback);
        Started { ended, started }
    }

    /// A progress report from `user_id`'s player. `None` if the playback isn't live (it
    /// ended, or the server restarted); otherwise the pause or resume this report amounts
    /// to, if any.
    pub fn report(
        &self,
        id: &str,
        user_id: i64,
        state: Option<PlaybackState>,
        position_ms: i64,
    ) -> Option<Option<Event>> {
        let now = self.now();
        let min = self.history_min();
        let mut live = self.live();
        let p = live.get_mut(id).filter(|p| p.user_id == user_id)?;
        p.last_seen = now;
        p.position_ms = Some(position_ms);
        p.record.count_to(now, p.state);
        let event = state.and_then(|state| {
            let was_paused = p.state == PlaybackState::Paused;
            let is_paused = state == PlaybackState::Paused;
            match state {
                PlaybackState::Buffering
                    if p.state != PlaybackState::Buffering
                        && p.record.has_played
                        && !p.record.after_handover =>
                {
                    p.record.buffering_count += 1;
                }
                PlaybackState::Playing => {
                    p.record.has_played = true;
                    p.record.after_handover = false;
                }
                _ => {}
            }
            p.state = state;
            let (session_id, user_id, item_id, position_ms) =
                (p.id.clone(), p.user_id, p.item_id, p.position_ms);
            match (was_paused, is_paused) {
                (false, true) => Some(Event::PlaybackPaused {
                    session_id,
                    user_id,
                    item_id,
                    position_ms,
                }),
                (true, false) => Some(Event::PlaybackResumed {
                    session_id,
                    user_id,
                    item_id,
                    position_ms,
                }),
                _ => None,
            }
        });
        let due = p.record.played >= min
            && p.record
                .saved_at
                .is_none_or(|at| now.saturating_duration_since(at) >= SAVE_EVERY);
        if due {
            p.record.saved_at = Some(now);
            let write = p.write(false);
            self.send(write);
        }
        Some(event)
    }

    /// Notes a request for the file of `user_id`'s playback `id` of `item_id`. `false` if
    /// that playback isn't live.
    pub fn touch(&self, id: &str, user_id: i64, item_id: i64) -> bool {
        let now = self.now();
        match self.live().get_mut(id) {
            Some(p) if p.user_id == user_id && p.item_id == item_id => {
                p.last_seen = now;
                true
            }
            _ => false,
        }
    }

    pub fn get(&self, id: &str) -> Option<Playback> {
        self.live().get(id).cloned()
    }

    pub fn contains(&self, id: &str) -> bool {
        self.live().contains_key(id)
    }

    /// Every live playback, oldest first.
    pub fn list(&self) -> Vec<Playback> {
        let mut all: Vec<Playback> = self.live().values().cloned().collect();
        all.sort_by(|a, b| (a.started_at, &a.id).cmp(&(b.started_at, &b.id)));
        all
    }

    /// Takes a playback out of the live list. `None` if it isn't live. Pass it to
    /// [`finish`].
    pub fn end(&self, id: &str) -> Option<Playback> {
        self.live().remove(id)
    }

    /// Takes every playback out of the live list (the server is stopping). Pass each to
    /// [`finish`].
    pub fn end_all(&self) -> Vec<Playback> {
        self.live().drain().map(|(_, p)| p).collect()
    }

    /// Counts an ended playback's last stretch and writes its entry's final state: if it
    /// has one, or has now played long enough for one.
    fn finalise(&self, mut playback: Playback) {
        let now = self.now();
        playback.record.count_to(now, playback.state);
        if playback.record.saved_at.is_some() || playback.record.played >= self.history_min() {
            self.send(playback.write(true));
        }
    }

    /// Waits until every history write handed over so far is done. Returns at once when no
    /// writer runs.
    pub async fn flush(&self) {
        if self.writer.lock().expect("history writer lock").is_some() {
            return;
        }
        let (done, wait) = oneshot::channel();
        if self.writes.send(Write::Flush(done)).is_ok() {
            // An error means the writer is gone, and with it every write it had.
            let _ = wait.await;
        }
    }

    /// Remembers that someone else stopped `user_id`'s playback `id`.
    pub fn mark_stopped(&self, id: &str, user_id: i64) {
        let now = self.now();
        self.stopped
            .lock()
            .expect("stopped playbacks lock")
            .insert(id.to_owned(), (user_id, now));
    }

    /// Whether `user_id`'s ended playback `id` was stopped by someone else.
    pub fn was_stopped(&self, id: &str, user_id: i64) -> bool {
        self.stopped
            .lock()
            .expect("stopped playbacks lock")
            .get(id)
            .is_some_and(|(user, _)| *user == user_id)
    }

    /// Takes the playbacks that ended by themselves out of the live list: direct play that
    /// went quiet for `direct_idle`, and HLS ones whose session `hls_alive` no longer knows.
    /// Pass each to [`finish`].
    pub fn reap(&self, direct_idle: Duration, hls_alive: impl Fn(&str) -> bool) -> Vec<Playback> {
        let now = self.now();
        self.stopped
            .lock()
            .expect("stopped playbacks lock")
            .retain(|_, (_, at)| now.saturating_duration_since(*at) < STOPPED_MEMORY);
        let mut live = self.live();
        let ended: Vec<String> = live
            .values()
            .filter(|p| p.handover_until.is_none_or(|until| until <= now))
            .filter(|p| match p.mode {
                PlayMode::Direct => now.saturating_duration_since(p.last_seen) > direct_idle,
                PlayMode::Remux | PlayMode::Transcode => !hls_alive(&p.id),
            })
            .map(|p| p.id.clone())
            .collect();
        ended.iter().filter_map(|id| live.remove(id)).collect()
    }

    #[cfg(test)]
    fn age(&self, id: &str, by: Duration) {
        let now = self.now();
        if let Some(p) = self.live().get_mut(id) {
            p.last_seen = now - by;
            p.handover_until = p.handover_until.map(|_| now - by);
        }
    }
}

/// Ends a playback taken out of the live list ([`Playbacks::end`], [`Playbacks::reap`],
/// [`Playbacks::end_all`], or replaced in [`Playbacks::start`]): finishes its watch history
/// entry and publishes `playback_stopped`. Every way a playback ends goes through here.
pub fn finish(state: &crate::AppState, playback: Playback) {
    let stopped = playback.stopped();
    state.playbacks.finalise(playback);
    state.bus.publish(stopped);
}

/// Ends every live playback, for a server that is stopping, and waits for their history
/// entries to be written.
pub async fn finish_all(state: &crate::AppState) {
    for playback in state.playbacks.end_all() {
        finish(state, playback);
    }
    state.playbacks.flush().await;
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

/// Watches for playbacks that ended by themselves and ends them ([`finish`]), for as long
/// as the state lives.
pub fn spawn_reaper(state: &crate::AppState) {
    let weak = std::sync::Arc::downgrade(&state.0);
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(REAP_EVERY);
        loop {
            tick.tick().await;
            let Some(state) = weak.upgrade() else { break };
            let state = crate::AppState(state);
            let ended = state
                .playbacks
                .reap(DIRECT_IDLE, |id| state.transcoder.get(id).is_some());
            for playback in ended {
                tracing::info!(session = %playback.id, mode = ?playback.mode, "playback ended by itself");
                finish(&state, playback);
            }
        }
    });
}

/// Starts the task that writes watch history entries, one write at a time in the order
/// they were handed over. It ends with the state. Does nothing if it already runs.
pub fn spawn_history_writer(state: &crate::AppState) {
    let Some(mut rx) = state
        .playbacks
        .writer
        .lock()
        .expect("history writer lock")
        .take()
    else {
        return;
    };
    let db = state.db.clone();
    tokio::spawn(async move {
        // Each playback's entry, once made. A removed entry stays removed: the playback
        // isn't written again.
        let mut entries: HashMap<u64, Option<i64>> = HashMap::new();
        while let Some(write) = rx.recv().await {
            match write {
                Write::Flush(done) => {
                    let _ = done.send(());
                }
                Write::Save {
                    key,
                    user_id,
                    item_id,
                    started_at,
                    progress,
                    last,
                } => {
                    let result = match entries.get(&key) {
                        Some(Some(id)) => history::update(&db, *id, &progress).await.map(|_| ()),
                        Some(None) => Ok(()),
                        None => history::insert(&db, user_id, item_id, started_at, &progress)
                            .await
                            .map(|id| {
                                entries.insert(key, id);
                            }),
                    };
                    if let Err(e) = result {
                        tracing::warn!(
                            user = user_id,
                            item = item_id,
                            "watch history entry not written: {e}"
                        );
                    }
                    if last {
                        entries.remove(&key);
                    }
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn new(id: &str, item_id: i64, mode: PlayMode) -> NewPlayback {
        NewPlayback {
            id: id.into(),
            user_id: 1,
            item_id,
            file_id: 9,
            mode,
            device: "Living room".into(),
            client: "web".into(),
            address: Some("192.0.2.7".parse().unwrap()),
            position_ms: None,
            bitrate: Some(4_000_000),
        }
    }

    fn kinds(started: &Started) -> Vec<&'static str> {
        started
            .ended
            .iter()
            .map(Playback::stopped)
            .chain(started.started.clone())
            .map(|e| match e {
                Event::PlaybackStarted { .. } => "started",
                Event::PlaybackPaused { .. } => "paused",
                Event::PlaybackResumed { .. } => "resumed",
                Event::PlaybackStopped { .. } => "stopped",
                _ => "other",
            })
            .collect()
    }

    /// The writes handed to the writer so far: `(key, whole seconds played, last)`. Real time
    /// passes too, so playing time is a little over what the test skipped.
    fn writes(all: &Playbacks) -> Vec<(u64, i64, bool)> {
        let mut rx = all.writer.lock().unwrap();
        let rx = rx.as_mut().unwrap();
        let mut out = Vec::new();
        while let Ok(write) = rx.try_recv() {
            if let Write::Save {
                key,
                progress,
                last,
                ..
            } = write
            {
                out.push((key, progress.played_ms / 1000, last));
            }
        }
        out
    }

    #[test]
    fn a_replaced_stream_carries_the_playback_on() {
        let all = Playbacks::default();
        let started = all.start(new("a", 7, PlayMode::Direct), None);
        assert_eq!(kinds(&started), ["started"]);
        let started_at = all.get("a").unwrap().started_at;
        all.report("a", 1, Some(PlaybackState::Playing), 5_000);

        // A change of quality: same item, new stream. No events, same start.
        assert!(all.begin_handover("a", 1));
        let started = all.start(new("b", 7, PlayMode::Transcode), Some("a"));
        assert_eq!(kinds(&started), Vec::<&str>::new());
        assert!(all.get("a").is_none());
        let b = all.get("b").unwrap();
        assert_eq!(
            (b.started_at, b.mode, b.state, b.position_ms),
            (
                started_at,
                PlayMode::Transcode,
                PlaybackState::Playing,
                Some(5_000)
            )
        );

        // Another item (the next episode) is a new playback; someone else's isn't replaced.
        let started = all.start(new("c", 8, PlayMode::Direct), Some("b"));
        assert_eq!(kinds(&started), ["stopped", "started"]);
        let mut other = new("d", 8, PlayMode::Direct);
        other.user_id = 2;
        assert!(!all.begin_handover("c", 2));
        assert_eq!(kinds(&all.start(other, Some("c"))), ["started"]);
        assert_eq!(all.list().len(), 2);
    }

    #[test]
    fn reports_say_paused_and_resumed_once() {
        let all = Playbacks::default();
        all.start(new("a", 7, PlayMode::Direct), None);
        let report = |state| all.report("a", 1, Some(state), 1_000).unwrap();
        // Buffering at the start, then playing: neither is a resume.
        assert!(report(PlaybackState::Buffering).is_none());
        assert!(report(PlaybackState::Playing).is_none());
        assert!(matches!(
            report(PlaybackState::Paused),
            Some(Event::PlaybackPaused { .. })
        ));
        assert!(report(PlaybackState::Paused).is_none());
        assert!(matches!(
            report(PlaybackState::Buffering),
            Some(Event::PlaybackResumed { .. })
        ));
        assert!(report(PlaybackState::Playing).is_none());
        // A report without a state keeps it; one for an unknown or foreign playback says so.
        assert_eq!(all.report("a", 1, None, 2_000), Some(None));
        assert_eq!(all.get("a").unwrap().position_ms, Some(2_000));
        assert!(all.report("nope", 1, None, 0).is_none());
        // Only the viewer of a playback someone else stopped is told so.
        all.mark_stopped("gone", 1);
        assert!(all.was_stopped("gone", 1));
        assert!(!all.was_stopped("gone", 2) && !all.was_stopped("a", 1));
        assert!(all.report("a", 2, None, 0).is_none());
    }

    #[test]
    fn quiet_direct_play_and_dead_hls_sessions_are_reaped() {
        let all = Playbacks::default();
        all.start(new("direct", 7, PlayMode::Direct), None);
        all.start(new("hls", 8, PlayMode::Transcode), None);
        all.start(new("gone", 9, PlayMode::Remux), None);
        let alive = |id: &str| id == "hls";
        assert!(all.reap(DIRECT_IDLE, alive).iter().all(|p| p.id == "gone"));
        assert_eq!(all.list().len(), 2);

        // Quiet for too long; a request for the file counts as a sign of life.
        all.age("direct", DIRECT_IDLE + Duration::from_secs(1));
        assert!(all.touch("direct", 1, 7));
        assert!(!all.touch("direct", 1, 8), "another item's URL");
        assert!(all.reap(DIRECT_IDLE, alive).is_empty());
        all.age("direct", DIRECT_IDLE + Duration::from_secs(1));
        let ended = all.reap(DIRECT_IDLE, alive);
        assert_eq!(ended.len(), 1);
        assert!(matches!(ended[0].stopped(), Event::PlaybackStopped { .. }));

        // Mid-handover the old stream is gone on purpose; a handover that never finishes
        // ends like any other.
        assert!(all.begin_handover("hls", 1));
        assert!(all.reap(DIRECT_IDLE, |_| false).is_empty());
        all.age("hls", HANDOVER + Duration::from_secs(1));
        assert_eq!(all.reap(DIRECT_IDLE, |_| false).len(), 1);
    }

    #[test]
    fn playing_time_counts_only_while_playing_and_caps_each_gap() {
        let all = Playbacks::default();
        all.start(new("a", 7, PlayMode::Direct), None);
        let step = |state, secs| {
            all.skip_ahead(Duration::from_secs(secs));
            all.report("a", 1, Some(state), 0).unwrap();
        };
        // Starting up isn't playing; 10 s gaps while playing count in full.
        step(PlaybackState::Buffering, 10);
        step(PlaybackState::Playing, 10);
        step(PlaybackState::Playing, 10);
        assert_eq!(all.get("a").unwrap().played().as_secs(), 10);
        // Paused time doesn't count; a gap with missing reports counts up to MAX_GAP.
        step(PlaybackState::Paused, 10);
        step(PlaybackState::Playing, 600);
        step(PlaybackState::Playing, 600);
        assert_eq!(
            all.get("a").unwrap().played().as_secs(),
            20 + MAX_GAP.as_secs()
        );
    }

    #[test]
    fn buffering_counts_after_playing_started_but_not_for_a_new_stream() {
        let all = Playbacks::default();
        all.start(new("a", 7, PlayMode::Direct), None);
        let report = |id, state| all.report(id, 1, Some(state), 0).unwrap();
        report("a", PlaybackState::Buffering);
        report("a", PlaybackState::Playing);
        report("a", PlaybackState::Buffering);
        report("a", PlaybackState::Buffering);
        report("a", PlaybackState::Playing);
        assert_eq!(all.get("a").unwrap().buffering_count(), 1);

        // A change of quality loads the new stream: not a running out of data. Transcode is
        // the heaviest mode the playback used, whatever came after.
        all.start(new("b", 7, PlayMode::Transcode), Some("a"));
        report("b", PlaybackState::Buffering);
        report("b", PlaybackState::Playing);
        all.start(new("c", 7, PlayMode::Direct), Some("b"));
        report("c", PlaybackState::Playing);
        report("c", PlaybackState::Buffering);
        let c = all.get("c").unwrap();
        assert_eq!(c.buffering_count(), 2);
        assert_eq!(
            (c.mode, c.heaviest_mode()),
            (PlayMode::Direct, PlayMode::Transcode)
        );
    }

    #[test]
    fn an_entry_is_written_past_the_threshold_then_every_minute_and_at_the_end() {
        let all = Playbacks::default();
        all.set_policy(PlaybackPolicy {
            history_min_seconds: 20,
        });
        all.start(new("short", 8, PlayMode::Direct), None);
        all.start(new("a", 7, PlayMode::Direct), None);
        let play = |id, secs| {
            all.skip_ahead(Duration::from_secs(secs));
            all.report(id, 1, Some(PlaybackState::Playing), 0).unwrap();
        };
        play("short", 0);
        play("short", 10);
        all.report("short", 1, Some(PlaybackState::Paused), 0)
            .unwrap();
        play("a", 0);
        play("a", 10);
        assert!(writes(&all).is_empty(), "under the threshold");
        play("a", 10);
        let key = all.get("a").unwrap().record.key;
        assert_eq!(writes(&all), [(key, 20, false)]);
        // Written again once a minute has passed, not at every report.
        for _ in 0..5 {
            play("a", 10);
        }
        assert!(writes(&all).is_empty());
        play("a", 10);
        assert_eq!(writes(&all), [(key, 80, false)]);

        // A change of stream is the same entry.
        all.start(new("b", 7, PlayMode::Transcode), Some("a"));
        all.skip_ahead(Duration::from_secs(5));
        let ended = all.end("b").unwrap();
        all.finalise(ended);
        assert_eq!(writes(&all), [(key, 85, true)]);

        // A playback that ends under the threshold leaves nothing; with 0, everything counts.
        all.finalise(all.end("short").unwrap());
        assert!(writes(&all).is_empty());
        all.set_policy(PlaybackPolicy {
            history_min_seconds: 0,
        });
        all.start(new("zero", 9, PlayMode::Direct), None);
        all.finalise(all.end("zero").unwrap());
        assert!(matches!(writes(&all).as_slice(), [(_, 0, true)]));
    }

    #[test]
    fn the_bitrate_is_weighted_by_playing_time() {
        let all = Playbacks::default();
        all.start(new("a", 7, PlayMode::Direct), None);
        let play = |id, secs| {
            all.skip_ahead(Duration::from_secs(secs));
            all.report(id, 1, Some(PlaybackState::Playing), 0).unwrap();
        };
        play("a", 0);
        play("a", 10);
        play("a", 10);
        // 20 s at 4 Mb/s, then 10 s at 1 Mb/s.
        let mut lower = new("b", 7, PlayMode::Transcode);
        lower.bitrate = Some(1_000_000);
        all.start(lower, Some("a"));
        play("b", 10);
        let bitrate = all.get("b").unwrap().record.bitrate().unwrap();
        assert!((bitrate - 3_000_000).abs() < 1_000, "{bitrate}");
    }
}
