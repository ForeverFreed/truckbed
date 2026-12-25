//! Every playback the server knows about: direct play as much as HLS.
//!
//! `POST /items/{id}/playback` registers one and names it (`sessionId`). For HLS that is the
//! transcoder's session; a direct-play file has no stream of its own to end, so its session
//! lives here only. A playback ends when the player says so (`DELETE /playback/{session}`), as
//! it closes or once the title has played to its end, when an admin stops it, after it has been
//! paused for longer than [`PlaybackPolicy::paused_timeout_minutes`], or when its player has
//! gone: for direct play, after [`DIRECT_IDLE`] without a progress report or a request for the
//! file; for HLS, when its session has ended for being idle, which the reports of a paused
//! player prevent ([`keep_stream`]). Playbacks live in memory, like HLS sessions, so a restart
//! ends them.
//!
//! Someone who manages users can send a playback's viewer a message. It waits with the
//! playback (a change of stream keeps it) until the player's next progress report takes it.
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

use std::collections::{HashMap, HashSet};
use std::net::IpAddr;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tokio::sync::{mpsc, oneshot};
use truckbed_core::events::Event;

use crate::dto::{PlayerMessage, StopReason};
use truckbed_core::model::{PlayMode, PlaybackState};
use truckbed_db::history::{self, Progress};

/// A direct-play playback ends after this long without a progress report (players send one
/// every 10 s, paused or not) or a request for the file.
pub const DIRECT_IDLE: Duration = Duration::from_secs(90);

/// How long one report that says paused keeps an HLS session that gets no requests: a paused
/// player that has gone is noticed as soon as in direct play.
const PAUSED_HOLD: Duration = DIRECT_IDLE;

/// How long a playback whose stream is being replaced is left alone by [`Playbacks::reap`]:
/// its old HLS session is already gone and the new one is still being set up.
const HANDOVER: Duration = Duration::from_secs(60);

/// How long the server remembers that someone else stopped a playback, so the player's next
/// report can be told so.
const STOPPED_MEMORY: Duration = Duration::from_secs(3600);

/// How many messages a playback keeps for its viewer; a newer one pushes the oldest out.
pub const MAX_QUEUED: usize = 5;

/// How often the server looks for playbacks that ended by themselves.
pub const REAP_EVERY: Duration = Duration::from_secs(5);

/// The most playing time one gap between reports counts for. Players report every 10 s; a
/// longer gap means reports went missing, which isn't proof of watching.
pub const MAX_GAP: Duration = Duration::from_secs(15);

/// A running playback's history entry is written at most this often.
pub const SAVE_EVERY: Duration = Duration::from_secs(60);

/// The playback settings the API applies (`[playback]`), without a restart.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlaybackPolicy {
    /// Playing time a playback needs to get a watch history entry; 0: every playback.
    pub history_min_seconds: u32,
    /// Minutes a playback may stay paused before it ends; 0: no limit.
    pub paused_timeout_minutes: u32,
    /// What players are told when the server stops or restarts; `None`: their own standard
    /// sentence.
    pub shutdown_message: Option<String>,
    /// The most titles Continue watching shows.
    pub continue_watching_count: u32,
    /// Continue watching shows only titles played within this many weeks; 0: no limit.
    pub continue_watching_weeks: u32,
    /// The most a remote playback is sent, in Mbit/s; 0: no limit.
    pub remote_max_bitrate_mbps: u32,
}

impl Default for PlaybackPolicy {
    fn default() -> Self {
        Self {
            history_min_seconds: 60,
            paused_timeout_minutes: 0,
            shutdown_message: None,
            continue_watching_count: 20,
            continue_watching_weeks: 0,
            remote_max_bitrate_mbps: 0,
        }
    }
}

impl PlaybackPolicy {
    /// [`Self::remote_max_bitrate_mbps`] in bits per second; `None` for no limit.
    pub fn remote_max_bitrate(&self) -> Option<u64> {
        (self.remote_max_bitrate_mbps > 0)
            .then(|| u64::from(self.remote_max_bitrate_mbps) * 1_000_000)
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
    /// Started from outside `server.local_networks` (or from an unknown address). Set once,
    /// from the address the playback started from, and kept across a change of stream.
    pub remote: bool,
    pub state: PlaybackState,
    /// The last position the player reported.
    pub position_ms: Option<i64>,
    last_seen: Instant,
    handover_until: Option<Instant>,
    /// Since when it has been paused; `None` while it isn't. Carried over a change of stream.
    paused_since: Option<Instant>,
    /// Messages for the viewer that the player hasn't taken yet, oldest first.
    messages: Vec<PlayerMessage>,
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
    /// Outside the local networks. A playback that carries on from the one it replaces
    /// keeps that one's.
    pub remote: bool,
    pub position_ms: Option<i64>,
    /// Bits per second of what is sent, when known: the file's for a copied video, the
    /// encoder's targets for a converted one.
    pub bitrate: Option<u64>,
}

/// Remote playbacks being started.
#[derive(Debug, Default)]
struct Starting {
    by_user: HashMap<i64, usize>,
    /// Playbacks a start is replacing, so a second start can't leave them out too.
    replacing: HashSet<String>,
}

/// A place for one more remote playback, from [`Playbacks::reserve_remote`]. Dropping it
/// gives it back.
#[derive(Debug)]
pub struct RemotePlace {
    starting: Arc<Mutex<Starting>>,
    user_id: i64,
    replacing: Option<String>,
}

impl Drop for RemotePlace {
    fn drop(&mut self) {
        let mut starting = self.starting.lock().expect("starting playbacks lock");
        if let Some(n) = starting.by_user.get_mut(&self.user_id) {
            *n = n.saturating_sub(1);
            if *n == 0 {
                starting.by_user.remove(&self.user_id);
            }
        }
        if let Some(id) = &self.replacing {
            starting.replacing.remove(id);
        }
    }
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

/// A playback that ended for a reason its viewer is told: someone stopped it, or it was
/// paused for too long.
#[derive(Debug, Clone)]
struct Stopped {
    user_id: i64,
    at: Instant,
    reason: StopReason,
    /// The message the stop came with.
    message: Option<PlayerMessage>,
    /// Messages the player hadn't taken when the playback ended.
    pending: Vec<PlayerMessage>,
}

/// Why a playback the player still names isn't live, when it didn't just go quiet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StopInfo {
    pub reason: StopReason,
    /// The message the stop came with, if any.
    pub message: Option<PlayerMessage>,
}

/// The live playbacks.
#[derive(Debug)]
pub struct Playbacks {
    live: Mutex<HashMap<String, Playback>>,
    /// Playbacks that ended for a reason their viewer is told, by id.
    stopped: Mutex<HashMap<String, Stopped>>,
    history_min_seconds: AtomicU32,
    paused_timeout_minutes: AtomicU32,
    shutdown_message: Mutex<Option<String>>,
    continue_watching_count: AtomicU32,
    continue_watching_weeks: AtomicU32,
    remote_max_bitrate_mbps: AtomicU32,
    /// Remote playbacks being started, see [`Self::reserve_remote`]. Locked after `live`,
    /// never before.
    starting: Arc<Mutex<Starting>>,
    next_key: AtomicU64,
    next_message: AtomicU64,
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
            paused_timeout_minutes: AtomicU32::new(0),
            shutdown_message: Mutex::default(),
            continue_watching_count: AtomicU32::new(
                PlaybackPolicy::default().continue_watching_count,
            ),
            continue_watching_weeks: AtomicU32::new(0),
            remote_max_bitrate_mbps: AtomicU32::new(0),
            starting: Arc::default(),
            next_key: AtomicU64::new(1),
            next_message: AtomicU64::new(1),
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

    fn stopped(&self) -> std::sync::MutexGuard<'_, HashMap<String, Stopped>> {
        self.stopped.lock().expect("stopped playbacks lock")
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
            paused_timeout_minutes: self.paused_timeout_minutes.load(Ordering::Relaxed),
            shutdown_message: self.shutdown_message(),
            continue_watching_count: self.continue_watching_count.load(Ordering::Relaxed),
            continue_watching_weeks: self.continue_watching_weeks.load(Ordering::Relaxed),
            remote_max_bitrate_mbps: self.remote_max_bitrate_mbps.load(Ordering::Relaxed),
        }
    }

    /// Puts saved playback settings into effect.
    pub fn set_policy(&self, policy: PlaybackPolicy) {
        self.history_min_seconds
            .store(policy.history_min_seconds, Ordering::Relaxed);
        self.paused_timeout_minutes
            .store(policy.paused_timeout_minutes, Ordering::Relaxed);
        self.continue_watching_count
            .store(policy.continue_watching_count, Ordering::Relaxed);
        self.continue_watching_weeks
            .store(policy.continue_watching_weeks, Ordering::Relaxed);
        self.remote_max_bitrate_mbps
            .store(policy.remote_max_bitrate_mbps, Ordering::Relaxed);
        *self.shutdown_message.lock().expect("shutdown message lock") = policy.shutdown_message;
    }

    /// What players are told when the server stops or restarts (`playback.shutdown_message`).
    pub fn shutdown_message(&self) -> Option<String> {
        self.shutdown_message
            .lock()
            .expect("shutdown message lock")
            .clone()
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

    /// Whether a playback started now from an address `remote` says about would be remote:
    /// the replaced playback's flag when it carries on (`user_id`'s own playback of
    /// `item_id`), else `remote`.
    pub fn remote_for(
        &self,
        user_id: i64,
        item_id: i64,
        replaces: Option<&str>,
        remote: bool,
    ) -> bool {
        replaces
            .and_then(|id| {
                self.live()
                    .get(id)
                    .filter(|p| p.user_id == user_id && p.item_id == item_id)
                    .map(|p| p.remote)
            })
            .unwrap_or(remote)
    }

    /// Takes a place for one more remote playback of `user_id`, who may run at most `limit`
    /// at once (0: no limit), or answers how many they already run. Counted and taken in one
    /// step, so simultaneous starts can't all pass. `replaces`, when it is the user's own remote
    /// playback that no other start is replacing, doesn't count: it ends as this one
    /// starts. The place is the user's until it's handed to [`Self::start_with`], or
    /// dropped because the start failed.
    pub fn reserve_remote(
        &self,
        user_id: i64,
        limit: u32,
        replaces: Option<&str>,
    ) -> Result<RemotePlace, usize> {
        let live = self.live();
        let mut starting = self.starting.lock().expect("starting playbacks lock");
        let replaced = replaces.filter(|id| {
            live.get(*id)
                .is_some_and(|p| p.user_id == user_id && p.remote)
                && !starting.replacing.contains(*id)
        });
        let running = live
            .values()
            .filter(|p| p.user_id == user_id && p.remote && Some(p.id.as_str()) != replaced)
            .count();
        let pending = starting.by_user.get(&user_id).copied().unwrap_or(0);
        let count = running + pending;
        if limit > 0 && count >= limit as usize {
            return Err(count);
        }
        *starting.by_user.entry(user_id).or_insert(0) += 1;
        if let Some(id) = replaced {
            starting.replacing.insert(id.to_owned());
        }
        Ok(RemotePlace {
            starting: self.starting.clone(),
            user_id,
            replacing: replaced.map(str::to_owned),
        })
    }

    /// [`Self::start_with`] without a reserved place.
    pub fn start(&self, new: NewPlayback, replaces: Option<&str>) -> Started {
        self.start_with(new, replaces, None)
    }

    /// Registers a playback. When `replaces` is the same user's playback of the same item,
    /// that one carries on under the new id (its start time, state and history entry are
    /// kept) and no event is due. Otherwise this is a new playback; a replaced one of
    /// another item ends. `place`, the one [`Self::reserve_remote`] gave for it, becomes
    /// the playback in the same step.
    pub fn start_with(
        &self,
        new: NewPlayback,
        replaces: Option<&str>,
        place: Option<RemotePlace>,
    ) -> Started {
        let now = self.now();
        let mut live = self.live();
        let old = replaces.and_then(|id| match live.get(id) {
            Some(p) if p.user_id == new.user_id => live.remove(id),
            _ => None,
        });
        let (mut carried, ended) = match old {
            Some(old) if old.item_id == new.item_id => (Some(old), None),
            other => (None, other),
        };
        let fresh = carried.is_none();
        let (paused_since, messages) = match &mut carried {
            Some(old) => (old.paused_since, std::mem::take(&mut old.messages)),
            None => (None, Vec::new()),
        };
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
            remote: carried.as_ref().map_or(new.remote, |old| old.remote),
            last_seen: now,
            handover_until: None,
            paused_since,
            messages,
            record,
        };
        let started = fresh.then(|| playback.started());
        live.insert(playback.id.clone(), playback);
        // Given back while `live` is locked, so no count sees the playback twice.
        drop(place);
        drop(live);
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
            p.paused_since = match state {
                PlaybackState::Paused => p.paused_since.or(Some(now)),
                _ => None,
            };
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
    fn finalize(&self, mut playback: Playback) {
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

    /// Remembers why an ended playback ended, with the message the stop came with, so its
    /// player's next report can be told; messages it hadn't taken yet wait for that report.
    pub fn mark_stopped(
        &self,
        playback: &Playback,
        reason: StopReason,
        message: Option<PlayerMessage>,
    ) {
        let stopped = Stopped {
            user_id: playback.user_id,
            at: self.now(),
            reason,
            message,
            pending: playback.messages.clone(),
        };
        self.stopped().insert(playback.id.clone(), stopped);
    }

    /// Why `user_id`'s ended playback `id` ended, if it didn't just go quiet: someone else
    /// stopped it, or it was paused for too long.
    pub fn stop_info(&self, id: &str, user_id: i64) -> Option<StopInfo> {
        self.stopped()
            .get(id)
            .filter(|s| s.user_id == user_id)
            .map(|s| StopInfo {
                reason: s.reason,
                message: s.message.clone(),
            })
    }

    /// A message from `sender_name`, with a new id, sent now.
    pub fn new_message(&self, text: String, sender_name: String) -> PlayerMessage {
        PlayerMessage {
            id: self.next_message.fetch_add(1, Ordering::Relaxed) as i64,
            text,
            sent_at: now_ms(),
            sender_name,
        }
    }

    /// Queues `message` for the viewer of playback `id`. Returns the viewer, or `None` if the
    /// playback isn't live.
    pub fn queue_message(&self, id: &str, message: PlayerMessage) -> Option<i64> {
        let mut live = self.live();
        let p = live.get_mut(id)?;
        push_message(&mut p.messages, message);
        Some(p.user_id)
    }

    /// Queues `message` for the viewer of every live playback, in one step. Returns each
    /// playback that got it, as `(session, viewer)`.
    pub fn queue_message_all(&self, message: &PlayerMessage) -> Vec<(String, i64)> {
        let mut live = self.live();
        live.values_mut()
            .map(|p| {
                push_message(&mut p.messages, message.clone());
                (p.id.clone(), p.user_id)
            })
            .collect()
    }

    /// Takes the messages waiting for `user_id`'s playback `id`, oldest first: from the live
    /// playback, or from one that ended for a reason the player is told.
    pub fn take_messages(&self, id: &str, user_id: i64) -> Vec<PlayerMessage> {
        if let Some(p) = self.live().get_mut(id).filter(|p| p.user_id == user_id) {
            return std::mem::take(&mut p.messages);
        }
        self.stopped()
            .get_mut(id)
            .filter(|s| s.user_id == user_id)
            .map(|s| std::mem::take(&mut s.pending))
            .unwrap_or_default()
    }

    /// Takes the playbacks paused for longer than [`PlaybackPolicy::paused_timeout_minutes`]
    /// out of the live list, and remembers why they ended. None without a limit. Pass each
    /// to [`finish`] and stop its HLS session.
    pub fn reap_paused(&self) -> Vec<Playback> {
        let minutes = self.paused_timeout_minutes.load(Ordering::Relaxed);
        if minutes == 0 {
            return Vec::new();
        }
        let limit = Duration::from_secs(u64::from(minutes) * 60);
        let now = self.now();
        let ended: Vec<Playback> = {
            let mut live = self.live();
            let ids: Vec<String> = live
                .values()
                .filter(|p| {
                    p.paused_since
                        .is_some_and(|since| now.saturating_duration_since(since) > limit)
                })
                .map(|p| p.id.clone())
                .collect();
            ids.iter().filter_map(|id| live.remove(id)).collect()
        };
        for playback in &ended {
            self.mark_stopped(playback, StopReason::PausedTimeout, None);
        }
        ended
    }

    /// Takes the playbacks that ended by themselves out of the live list: direct play that
    /// went quiet for `direct_idle`, and HLS ones whose session `hls_alive` no longer knows.
    /// Pass each to [`finish`].
    pub fn reap(&self, direct_idle: Duration, hls_alive: impl Fn(&str) -> bool) -> Vec<Playback> {
        let now = self.now();
        self.stopped()
            .retain(|_, s| now.saturating_duration_since(s.at) < STOPPED_MEMORY);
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

/// Passes on to a live playback's HLS session what a progress report of its player said:
/// paused, it stays without requests for [`PAUSED_HOLD`]; playing again (`event`, from
/// [`Playbacks::report`]), its idle time starts over. Any other report leaves it to the
/// player's requests, so one that says it plays but fetches nothing doesn't keep it.
pub fn keep_stream(state: &crate::AppState, id: &str, event: Option<&Event>) {
    let Some(stream) = state.transcoder.get(id) else {
        return;
    };
    if matches!(event, Some(Event::PlaybackResumed { .. })) {
        stream.resume();
    } else if state
        .playbacks
        .get(id)
        .is_some_and(|p| p.state == PlaybackState::Paused)
    {
        stream.hold(PAUSED_HOLD);
    }
}

/// Ends a playback taken out of the live list ([`Playbacks::end`], [`Playbacks::reap`],
/// [`Playbacks::reap_paused`], [`Playbacks::end_all`], or replaced in [`Playbacks::start`]): finishes its watch history
/// entry and publishes `playback_stopped`. Every way a playback ends goes through here.
pub fn finish(state: &crate::AppState, playback: Playback) {
    let stopped = playback.stopped();
    state.playbacks.finalize(playback);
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

/// Adds a message to a playback's queue, pushing the oldest out past [`MAX_QUEUED`].
fn push_message(queue: &mut Vec<PlayerMessage>, message: PlayerMessage) {
    queue.push(message);
    if queue.len() > MAX_QUEUED {
        queue.drain(..queue.len() - MAX_QUEUED);
    }
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

/// Watches for playbacks that ended by themselves and ends them ([`reap`]), for as long as
/// the state lives.
pub fn spawn_reaper(state: &crate::AppState) {
    let weak = std::sync::Arc::downgrade(&state.0);
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(REAP_EVERY);
        loop {
            tick.tick().await;
            let Some(state) = weak.upgrade() else { break };
            reap(&crate::AppState(state)).await;
        }
    });
}

/// Ends ([`finish`]) the playbacks that ended by themselves: direct play gone quiet, HLS
/// sessions that are gone, and playbacks paused for too long, whose HLS sessions stop too.
/// One round of [`spawn_reaper`].
pub async fn reap(state: &crate::AppState) {
    let ended = state
        .playbacks
        .reap(DIRECT_IDLE, |id| state.transcoder.get(id).is_some());
    for playback in ended {
        tracing::info!(session = %playback.id, mode = ?playback.mode, "playback ended by itself");
        finish(state, playback);
    }
    for playback in state.playbacks.reap_paused() {
        tracing::info!(session = %playback.id, "playback paused for too long, ended");
        let id = playback.id.clone();
        finish(state, playback);
        // An HLS session's encoders stop and its files go; a direct-play one has none.
        state.transcoder.stop(&id).await;
    }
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
            remote: true,
            position_ms: None,
            bitrate: Some(4_000_000),
        }
    }

    #[test]
    fn remote_places_count_running_and_starting_playbacks() {
        let all = Playbacks::default();
        let a = all.reserve_remote(1, 2, None).unwrap();
        all.start_with(new("a", 7, PlayMode::Direct), None, Some(a));
        let b = all.reserve_remote(1, 2, None).unwrap();
        assert_eq!(
            all.reserve_remote(1, 2, None).unwrap_err(),
            2,
            "one running, one starting"
        );
        assert!(all.reserve_remote(2, 2, None).is_ok(), "per account");
        drop(b);
        let b = all.reserve_remote(1, 2, None).unwrap();
        all.start_with(new("b", 8, PlayMode::Direct), None, Some(b));
        assert!(all.reserve_remote(1, 2, None).is_err());
        assert!(all.reserve_remote(1, 0, None).is_ok(), "0: no limit");

        // A replaced stream doesn't count twice, but only for one start at a time.
        let again = all.reserve_remote(1, 2, Some("a")).unwrap();
        assert!(all.reserve_remote(1, 2, Some("a")).is_err());
        all.start_with(new("a2", 7, PlayMode::Direct), Some("a"), Some(again));
        assert!(all.get("a").is_none());
        assert!(all.reserve_remote(1, 2, Some("a2")).is_ok());

        // Local playbacks don't count, and a carried-on playback keeps its flag.
        let local = NewPlayback {
            remote: false,
            ..new("c", 9, PlayMode::Direct)
        };
        all.start(local, None);
        let carried = all.remote_for(1, 9, Some("c"), true);
        assert!(!carried, "the replaced playback's flag");
        assert!(all.remote_for(1, 10, Some("c"), true), "another title");
        assert!(all.reserve_remote(1, 3, None).is_ok());
    }

    #[test]
    fn the_last_remote_place_goes_to_one_of_many_at_once() {
        let all = Playbacks::default();
        let all = &all;
        let won = std::thread::scope(|scope| {
            let handles: Vec<_> = (0..16)
                .map(|_| scope.spawn(move || all.reserve_remote(1, 3, None).ok()))
                .collect();
            let places: Vec<_> = handles.into_iter().map(|h| h.join().unwrap()).collect();
            places.iter().filter(|p| p.is_some()).count()
        });
        assert_eq!(won, 3);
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
        all.start(new("gone", 8, PlayMode::Direct), None);
        let gone = all.end("gone").unwrap();
        all.mark_stopped(&gone, StopReason::Stopped, None);
        assert_eq!(
            all.stop_info("gone", 1).map(|s| s.reason),
            Some(StopReason::Stopped)
        );
        assert!(all.stop_info("gone", 2).is_none() && all.stop_info("a", 1).is_none());
        assert!(all.report("a", 2, None, 0).is_none());
    }

    fn message(all: &Playbacks, text: &str) -> PlayerMessage {
        all.new_message(text.into(), "Admin".into())
    }

    fn texts(messages: &[PlayerMessage]) -> Vec<&str> {
        messages.iter().map(|m| m.text.as_str()).collect()
    }

    #[test]
    fn messages_wait_for_the_viewers_next_report_and_keep_the_newest() {
        let all = Playbacks::default();
        all.start(new("a", 7, PlayMode::Direct), None);
        let mut other = new("b", 8, PlayMode::Direct);
        other.user_id = 2;
        all.start(other, None);
        assert_eq!(all.queue_message("a", message(&all, "one")), Some(1));
        assert_eq!(all.queue_message("nope", message(&all, "lost")), None);
        // Only the viewer takes them, once, in order.
        assert!(all.take_messages("a", 2).is_empty());
        let taken = all.take_messages("a", 1);
        assert_eq!(texts(&taken), ["one"]);
        assert_eq!(taken[0].sender_name, "Admin");
        assert!(all.take_messages("a", 1).is_empty());

        // A burst keeps the newest few; ids rise.
        for n in 0..MAX_QUEUED + 2 {
            all.queue_message("a", message(&all, &format!("m{n}")));
        }
        let taken = all.take_messages("a", 1);
        assert_eq!(taken.len(), MAX_QUEUED);
        assert_eq!(taken[0].text, "m2");
        assert!(taken.windows(2).all(|w| w[0].id < w[1].id));

        // To everyone: every playback in one step.
        let mut reached = all.queue_message_all(&message(&all, "all"));
        reached.sort();
        assert_eq!(reached, [("a".to_owned(), 1), ("b".to_owned(), 2)]);
        assert_eq!(texts(&all.take_messages("b", 2)), ["all"]);
    }

    #[test]
    fn a_message_survives_a_change_of_stream_and_a_stop() {
        let all = Playbacks::default();
        all.start(new("a", 7, PlayMode::Direct), None);
        all.queue_message("a", message(&all, "hello"));
        assert!(all.begin_handover("a", 1));
        all.start(new("b", 7, PlayMode::Transcode), Some("a"));
        assert!(all.take_messages("a", 1).is_empty());
        assert_eq!(texts(&all.take_messages("b", 1)), ["hello"]);

        // A message the player hadn't taken arrives with the stop's own.
        all.queue_message("b", message(&all, "first"));
        let ended = all.end("b").unwrap();
        all.mark_stopped(&ended, StopReason::Stopped, Some(message(&all, "bye")));
        let info = all.stop_info("b", 1).unwrap();
        assert_eq!(
            (info.reason, info.message.map(|m| m.text)),
            (StopReason::Stopped, Some("bye".into()))
        );
        assert_eq!(texts(&all.take_messages("b", 1)), ["first"]);
        assert!(all.take_messages("b", 1).is_empty());
        // The stop itself is told again until the server forgets it.
        assert!(all.stop_info("b", 1).is_some());
        all.skip_ahead(STOPPED_MEMORY + Duration::from_secs(1));
        all.reap(DIRECT_IDLE, |_| true);
        assert!(all.stop_info("b", 1).is_none());
    }

    #[test]
    fn a_playback_paused_too_long_ends_and_says_why() {
        let all = Playbacks::default();
        let minutes = |m| {
            all.set_policy(PlaybackPolicy {
                paused_timeout_minutes: m,
                ..PlaybackPolicy::default()
            })
        };
        let report = |id, state| all.report(id, 1, Some(state), 0).unwrap();
        all.start(new("a", 7, PlayMode::Direct), None);
        report("a", PlaybackState::Playing);
        report("a", PlaybackState::Paused);
        // No limit by default.
        all.skip_ahead(Duration::from_secs(3600));
        report("a", PlaybackState::Paused);
        assert!(all.reap_paused().is_empty());

        // Paused time counts from the first paused report, not the latest.
        minutes(10);
        let ended = all.reap_paused();
        assert_eq!(ended.len(), 1);
        assert_eq!(
            all.stop_info("a", 1).map(|s| (s.reason, s.message)),
            Some((StopReason::PausedTimeout, None))
        );

        // Playing again starts the count over; a change of stream keeps it.
        all.start(new("b", 7, PlayMode::Direct), None);
        report("b", PlaybackState::Paused);
        all.skip_ahead(Duration::from_secs(9 * 60));
        report("b", PlaybackState::Playing);
        report("b", PlaybackState::Paused);
        all.skip_ahead(Duration::from_secs(9 * 60));
        assert!(all.reap_paused().is_empty(), "paused 9 minutes");
        all.start(new("c", 7, PlayMode::Transcode), Some("b"));
        all.skip_ahead(Duration::from_secs(2 * 60));
        let ended = all.reap_paused();
        assert_eq!(
            ended.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(),
            ["c"]
        );

        // Buffering isn't paused.
        all.start(new("d", 7, PlayMode::Direct), None);
        report("d", PlaybackState::Paused);
        report("d", PlaybackState::Buffering);
        all.skip_ahead(Duration::from_secs(3600));
        assert!(all.reap_paused().is_empty());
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
            ..PlaybackPolicy::default()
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
        all.finalize(ended);
        assert_eq!(writes(&all), [(key, 85, true)]);

        // A playback that ends under the threshold leaves nothing; with 0, everything counts.
        all.finalize(all.end("short").unwrap());
        assert!(writes(&all).is_empty());
        all.set_policy(PlaybackPolicy {
            history_min_seconds: 0,
            ..PlaybackPolicy::default()
        });
        all.start(new("zero", 9, PlayMode::Direct), None);
        all.finalize(all.end("zero").unwrap());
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
