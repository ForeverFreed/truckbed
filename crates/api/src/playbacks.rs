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

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use truckbed_core::events::Event;
use truckbed_core::model::{PlayMode, PlaybackState};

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
}

/// The live playbacks.
#[derive(Debug, Default)]
pub struct Playbacks {
    live: Mutex<HashMap<String, Playback>>,
    /// Playbacks someone other than their viewer stopped: the viewer and when.
    stopped: Mutex<HashMap<String, (i64, Instant)>>,
}

impl Playbacks {
    fn live(&self) -> std::sync::MutexGuard<'_, HashMap<String, Playback>> {
        self.live.lock().expect("playbacks lock")
    }

    /// A new id for a direct-play playback.
    pub fn new_id() -> String {
        truckbed_auth::new_token()
    }

    /// Marks `user_id`'s playback `id` as about to get a new stream, so it isn't taken for
    /// ended while its old stream is gone. `false` if there's no such playback.
    pub fn begin_handover(&self, id: &str, user_id: i64) -> bool {
        match self.live().get_mut(id) {
            Some(p) if p.user_id == user_id => {
                p.handover_until = Some(Instant::now() + HANDOVER);
                true
            }
            _ => false,
        }
    }

    /// Registers a playback. When `replaces` is the same user's playback of the same item,
    /// that one carries on under the new id (its start time and state are kept) and no
    /// event is due. Otherwise this is a new playback; a replaced one of another item ends.
    /// Returns the events to publish.
    pub fn start(&self, new: NewPlayback, replaces: Option<&str>) -> Vec<Event> {
        let mut live = self.live();
        let old = replaces.and_then(|id| match live.get(id) {
            Some(p) if p.user_id == new.user_id => live.remove(id),
            _ => None,
        });
        let mut events = Vec::new();
        let carried = match old {
            Some(old) if old.item_id == new.item_id => Some(old),
            Some(old) => {
                events.push(old.stopped());
                None
            }
            None => None,
        };
        let fresh = carried.is_none();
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
            last_seen: Instant::now(),
            handover_until: None,
        };
        if fresh {
            events.push(playback.started());
        }
        live.insert(playback.id.clone(), playback);
        events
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
        let mut live = self.live();
        let p = live.get_mut(id).filter(|p| p.user_id == user_id)?;
        p.last_seen = Instant::now();
        p.position_ms = Some(position_ms);
        let Some(state) = state else {
            return Some(None);
        };
        let was_paused = p.state == PlaybackState::Paused;
        let is_paused = state == PlaybackState::Paused;
        p.state = state;
        let (session_id, user_id, item_id, position_ms) =
            (p.id.clone(), p.user_id, p.item_id, p.position_ms);
        Some(match (was_paused, is_paused) {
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
        })
    }

    /// Notes a request for the file of `user_id`'s playback `id` of `item_id`. `false` if
    /// that playback isn't live.
    pub fn touch(&self, id: &str, user_id: i64, item_id: i64) -> bool {
        match self.live().get_mut(id) {
            Some(p) if p.user_id == user_id && p.item_id == item_id => {
                p.last_seen = Instant::now();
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

    /// Ends a playback. `None` if it isn't live.
    pub fn end(&self, id: &str) -> Option<Playback> {
        self.live().remove(id)
    }

    /// Remembers that someone else stopped `user_id`'s playback `id`.
    pub fn mark_stopped(&self, id: &str, user_id: i64) {
        self.stopped
            .lock()
            .expect("stopped playbacks lock")
            .insert(id.to_owned(), (user_id, Instant::now()));
    }

    /// Whether `user_id`'s ended playback `id` was stopped by someone else.
    pub fn was_stopped(&self, id: &str, user_id: i64) -> bool {
        self.stopped
            .lock()
            .expect("stopped playbacks lock")
            .get(id)
            .is_some_and(|(user, _)| *user == user_id)
    }

    /// Ends the playbacks that ended by themselves: direct play that went quiet for
    /// `direct_idle`, and HLS ones whose session `hls_alive` no longer knows.
    pub fn reap(&self, direct_idle: Duration, hls_alive: impl Fn(&str) -> bool) -> Vec<Playback> {
        let now = Instant::now();
        self.stopped
            .lock()
            .expect("stopped playbacks lock")
            .retain(|_, (_, at)| now.duration_since(*at) < STOPPED_MEMORY);
        let mut live = self.live();
        let ended: Vec<String> = live
            .values()
            .filter(|p| p.handover_until.is_none_or(|until| until <= now))
            .filter(|p| match p.mode {
                PlayMode::Direct => now.duration_since(p.last_seen) > direct_idle,
                PlayMode::Remux | PlayMode::Transcode => !hls_alive(&p.id),
            })
            .map(|p| p.id.clone())
            .collect();
        ended.iter().filter_map(|id| live.remove(id)).collect()
    }

    #[cfg(test)]
    fn age(&self, id: &str, by: Duration) {
        if let Some(p) = self.live().get_mut(id) {
            p.last_seen = Instant::now() - by;
            p.handover_until = p.handover_until.map(|_| Instant::now() - by);
        }
    }
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

/// Watches for playbacks that ended by themselves and publishes their `playback_stopped`,
/// for as long as the state lives.
pub fn spawn_reaper(state: &crate::AppState) {
    let weak = std::sync::Arc::downgrade(&state.0);
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(REAP_EVERY);
        loop {
            tick.tick().await;
            let Some(state) = weak.upgrade() else { break };
            let ended = state
                .playbacks
                .reap(DIRECT_IDLE, |id| state.transcoder.get(id).is_some());
            for playback in ended {
                tracing::info!(session = %playback.id, mode = ?playback.mode, "playback ended by itself");
                state.bus.publish(playback.stopped());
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
        }
    }

    fn kinds(events: &[Event]) -> Vec<&'static str> {
        events
            .iter()
            .map(|e| match e {
                Event::PlaybackStarted { .. } => "started",
                Event::PlaybackPaused { .. } => "paused",
                Event::PlaybackResumed { .. } => "resumed",
                Event::PlaybackStopped { .. } => "stopped",
                _ => "other",
            })
            .collect()
    }

    #[test]
    fn a_replaced_stream_carries_the_playback_on() {
        let all = Playbacks::default();
        let events = all.start(new("a", 7, PlayMode::Direct), None);
        assert_eq!(kinds(&events), ["started"]);
        let started_at = all.get("a").unwrap().started_at;
        all.report("a", 1, Some(PlaybackState::Playing), 5_000);

        // A change of quality: same item, new stream. No events, same start.
        assert!(all.begin_handover("a", 1));
        let events = all.start(new("b", 7, PlayMode::Transcode), Some("a"));
        assert!(events.is_empty(), "{events:?}");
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
        let events = all.start(new("c", 8, PlayMode::Direct), Some("b"));
        assert_eq!(kinds(&events), ["stopped", "started"]);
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
}
