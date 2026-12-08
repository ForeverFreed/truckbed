//! Transcode slots: how many videos are converted at once, server-wide and per user.
//!
//! A slot is one video being converted. A transcoding session holds one from the moment it's
//! created until it ends; a remuxing session takes one only while a lower quality of its
//! ladder is being encoded. Within a session at most [`MAX_ENCODERS_PER_SESSION`] encoders
//! run at once (the quality being played and the one being switched to), so the number of
//! ffmpeg encoders on the server never exceeds that many per slot.
//!
//! Slots are capped per [`EncoderKind`]: a video counts as a processor or a graphics-card
//! conversion by the encoder it starts with, and keeps that slot if its encoder later falls
//! back to the processor. A full kind refuses the next video even when the other kind has
//! room. The per-user cap counts both kinds together.
//!
//! Everything here is decided under one lock without awaiting, so two requests can't both
//! take the last slot.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use tokio::sync::oneshot;
// The clock the sessions measure idle time on.
use tokio::time::Instant;

use crate::command::EncoderKind;
use crate::session::SessionError;

/// Encoders one session may run at once. Starting another stops the one its player asked
/// for least recently.
pub const MAX_ENCODERS_PER_SESSION: usize = 2;

/// The server's slots.
#[derive(Debug)]
pub(crate) struct Slots {
    /// Slots per [`EncoderKind`], by [`EncoderKind::index`].
    max: [usize; 2],
    /// Slots one user may hold, of both kinds together; 0 for no limit of their own.
    per_user: usize,
    used: Mutex<Used>,
}

#[derive(Debug, Default)]
struct Used {
    /// By [`EncoderKind::index`].
    by_kind: [usize; 2],
    by_user: HashMap<i64, usize>,
}

impl Slots {
    pub fn new(max_cpu: usize, max_gpu: usize, per_user: usize) -> Arc<Self> {
        Arc::new(Self {
            max: [max_cpu, max_gpu],
            per_user,
            used: Mutex::new(Used::default()),
        })
    }

    fn take(self: &Arc<Self>, user_id: i64, kind: EncoderKind) -> Result<Slot, SessionError> {
        let mut used = self.used.lock().expect("not poisoned");
        let taken = used.by_kind[kind.index()];
        if taken >= self.max[kind.index()] {
            return Err(SessionError::Busy(taken, kind));
        }
        let mine = used.by_user.entry(user_id).or_insert(0);
        if self.per_user > 0 && *mine >= self.per_user {
            return Err(SessionError::UserBusy(*mine));
        }
        *mine += 1;
        used.by_kind[kind.index()] += 1;
        Ok(Slot {
            slots: self.clone(),
            user_id,
            kind,
        })
    }
}

/// One taken slot; dropping it gives it back.
#[derive(Debug)]
struct Slot {
    slots: Arc<Slots>,
    user_id: i64,
    kind: EncoderKind,
}

impl Drop for Slot {
    fn drop(&mut self) {
        let mut used = self.slots.used.lock().expect("not poisoned");
        let taken = &mut used.by_kind[self.kind.index()];
        *taken = taken.saturating_sub(1);
        if let Some(mine) = used.by_user.get_mut(&self.user_id) {
            *mine = mine.saturating_sub(1);
            if *mine == 0 {
                used.by_user.remove(&self.user_id);
            }
        }
    }
}

/// One session's slot and the encoders running under it.
#[derive(Debug)]
pub(crate) struct SessionSlot {
    slots: Arc<Slots>,
    user_id: i64,
    held: Mutex<Held>,
}

#[derive(Debug, Default)]
struct Held {
    slot: Option<Slot>,
    /// The slot stays for the whole session, not just while an encoder runs.
    pinned: bool,
    ended: bool,
    encoders: Vec<Encoder>,
    next_token: u64,
}

#[derive(Debug)]
struct Encoder {
    token: u64,
    rendition: String,
    /// When a player last asked for the rendition (shared with it).
    last_access: Arc<Mutex<Instant>>,
    stop: oneshot::Sender<()>,
}

impl SessionSlot {
    /// For a transcoding session: takes its slot now, of the kind of the encoder it starts
    /// with, or says why it can't.
    pub fn reserve(
        slots: &Arc<Slots>,
        user_id: i64,
        kind: EncoderKind,
    ) -> Result<Arc<Self>, SessionError> {
        let slot = slots.take(user_id, kind)?;
        Ok(Arc::new(Self {
            slots: slots.clone(),
            user_id,
            held: Mutex::new(Held {
                slot: Some(slot),
                pinned: true,
                ..Held::default()
            }),
        }))
    }

    /// For a remuxing session: no slot until one of its lower qualities is encoded.
    pub fn on_demand(slots: &Arc<Slots>, user_id: i64) -> Arc<Self> {
        Arc::new(Self {
            slots: slots.clone(),
            user_id,
            held: Mutex::new(Held::default()),
        })
    }

    /// Makes room for an encoder of `rendition`: takes the session's slot if it has none (of
    /// `kind`, the encoder's; a slot the session holds keeps its kind), and tells the
    /// session's least recently used other encoder to stop when there would be too many. The guard holds the place until it's dropped; the receiver resolves
    /// when this encoder must stop (or the guard is gone).
    pub fn encoder(
        self: &Arc<Self>,
        rendition: &str,
        kind: EncoderKind,
        last_access: Arc<Mutex<Instant>>,
    ) -> Result<(EncoderGuard, oneshot::Receiver<()>), SessionError> {
        let mut held = self.held.lock().expect("not poisoned");
        if held.ended {
            return Err(SessionError::NotFound);
        }
        if held.slot.is_none() {
            held.slot = Some(self.slots.take(self.user_id, kind)?);
        }
        // A restart of this rendition's own encoder replaces it, so only others count.
        loop {
            let mut others: Vec<(Instant, &str)> = Vec::new();
            for e in held.encoders.iter().filter(|e| e.rendition != rendition) {
                let at = *e.last_access.lock().expect("not poisoned");
                match others.iter_mut().find(|(_, r)| *r == e.rendition) {
                    Some(seen) => seen.0 = seen.0.max(at),
                    None => others.push((at, &e.rendition)),
                }
            }
            if others.len() < MAX_ENCODERS_PER_SESSION {
                break;
            }
            let Some(victim) = others
                .iter()
                .min_by_key(|(at, _)| *at)
                .map(|(_, r)| (*r).to_owned())
            else {
                break;
            };
            let (stop, keep): (Vec<Encoder>, Vec<Encoder>) = std::mem::take(&mut held.encoders)
                .into_iter()
                .partition(|e| e.rendition == victim);
            held.encoders = keep;
            for e in stop {
                let _ = e.stop.send(());
            }
        }
        let token = held.next_token;
        held.next_token += 1;
        let (stop, stopped) = oneshot::channel();
        held.encoders.push(Encoder {
            token,
            rendition: rendition.to_owned(),
            last_access,
            stop,
        });
        Ok((
            EncoderGuard {
                session: self.clone(),
                token,
            },
            stopped,
        ))
    }

    /// The session is over: its slot goes back, and no encoder starts for it again.
    pub fn end(&self) {
        let mut held = self.held.lock().expect("not poisoned");
        held.ended = true;
        held.encoders.clear();
        held.slot = None;
    }

    #[cfg(test)]
    fn encoders(&self) -> Vec<String> {
        let held = self.held.lock().expect("not poisoned");
        held.encoders.iter().map(|e| e.rendition.clone()).collect()
    }
}

/// An encoder's place in its session.
#[derive(Debug)]
pub(crate) struct EncoderGuard {
    session: Arc<SessionSlot>,
    token: u64,
}

impl Drop for EncoderGuard {
    fn drop(&mut self) {
        let mut held = self.session.held.lock().expect("not poisoned");
        held.encoders.retain(|e| e.token != self.token);
        if held.encoders.is_empty() && !held.pinned {
            held.slot = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use EncoderKind::{Cpu, Gpu};

    fn total(slots: &Slots) -> usize {
        slots.used.lock().unwrap().by_kind.iter().sum()
    }

    fn taken(slots: &Slots, kind: EncoderKind) -> usize {
        slots.used.lock().unwrap().by_kind[kind.index()]
    }

    fn at(secs_ago: u64) -> Arc<Mutex<Instant>> {
        Arc::new(Mutex::new(
            Instant::now() - std::time::Duration::from_secs(secs_ago),
        ))
    }

    #[test]
    fn slots_are_capped_server_wide_and_per_user() {
        let slots = Slots::new(3, 3, 2);
        let a1 = SessionSlot::reserve(&slots, 1, Cpu).unwrap();
        let _a2 = SessionSlot::reserve(&slots, 1, Cpu).unwrap();
        assert!(matches!(
            SessionSlot::reserve(&slots, 1, Cpu),
            Err(SessionError::UserBusy(2))
        ));
        let _b = SessionSlot::reserve(&slots, 2, Cpu).unwrap();
        assert!(matches!(
            SessionSlot::reserve(&slots, 3, Cpu),
            Err(SessionError::Busy(3, Cpu))
        ));
        drop(a1);
        assert_eq!(total(&slots), 2);
        SessionSlot::reserve(&slots, 3, Cpu).unwrap();
        assert_eq!(total(&slots), 2, "a dropped session gives its slot back");

        let unlimited = Slots::new(3, 3, 0);
        let _all: Vec<_> = (0..3)
            .map(|_| SessionSlot::reserve(&unlimited, 1, Cpu).unwrap())
            .collect();
    }

    #[test]
    fn each_kind_has_its_own_cap_and_the_user_cap_counts_both() {
        let slots = Slots::new(1, 2, 3);
        let _cpu = SessionSlot::reserve(&slots, 1, Cpu).unwrap();
        assert!(
            matches!(
                SessionSlot::reserve(&slots, 2, Cpu),
                Err(SessionError::Busy(1, Cpu))
            ),
            "a full kind refuses, whatever the other kind has free"
        );
        let _gpu = SessionSlot::reserve(&slots, 2, Gpu).unwrap();
        let gpu2 = SessionSlot::reserve(&slots, 1, Gpu).unwrap();
        assert!(matches!(
            SessionSlot::reserve(&slots, 3, Gpu),
            Err(SessionError::Busy(2, Gpu))
        ));
        assert_eq!((taken(&slots, Cpu), taken(&slots, Gpu)), (1, 2));
        drop(gpu2);
        let _gpu2 = SessionSlot::reserve(&slots, 1, Gpu).unwrap();

        let both = Slots::new(4, 4, 2);
        let _c = SessionSlot::reserve(&both, 1, Cpu).unwrap();
        let _g = SessionSlot::reserve(&both, 1, Gpu).unwrap();
        assert!(
            matches!(
                SessionSlot::reserve(&both, 1, Gpu),
                Err(SessionError::UserBusy(2))
            ),
            "the per-user cap counts both kinds"
        );
    }

    #[test]
    fn the_last_slot_goes_to_one_of_many_at_once() {
        let slots = Slots::new(1, 1, 0);
        let slots = &slots;
        let won: usize = std::thread::scope(|scope| {
            let handles: Vec<_> = (0..16)
                .map(|user| {
                    let kind = if user % 2 == 0 { Cpu } else { Gpu };
                    scope.spawn(move || SessionSlot::reserve(slots, user, kind).ok())
                })
                .collect();
            let sessions: Vec<_> = handles.into_iter().map(|h| h.join().unwrap()).collect();
            sessions.iter().filter(|s| s.is_some()).count()
        });
        assert_eq!(won, 2, "one per kind");
    }

    #[test]
    fn a_transcode_keeps_its_slot_and_a_remux_borrows_one() {
        let slots = Slots::new(1, 1, 0);
        let remux = SessionSlot::on_demand(&slots, 1);
        assert_eq!(total(&slots), 0);
        let (low, _stop) = remux.encoder("480p", Gpu, at(0)).unwrap();
        assert_eq!(
            taken(&slots, Gpu),
            1,
            "an encoded lower quality counts, by its encoder"
        );
        assert!(matches!(
            SessionSlot::reserve(&slots, 2, Gpu),
            Err(SessionError::Busy(1, Gpu))
        ));
        drop(low);
        assert_eq!(total(&slots), 0);

        let transcode = SessionSlot::reserve(&slots, 2, Gpu).unwrap();
        let (job, _stop) = transcode.encoder("720p", Gpu, at(0)).unwrap();
        drop(job);
        assert_eq!(total(&slots), 1, "kept between encoder restarts");
        // Its encoder fell back to the processor: it keeps the slot it holds.
        let (fallback, _stop) = transcode.encoder("720p", Cpu, at(0)).unwrap();
        assert_eq!((taken(&slots, Cpu), taken(&slots, Gpu)), (0, 1));
        drop(fallback);
        assert!(matches!(
            remux.encoder("480p", Gpu, at(0)),
            Err(SessionError::Busy(1, Gpu))
        ));
        let (cpu, _stop) = remux.encoder("480p", Cpu, at(0)).unwrap();
        assert_eq!(
            taken(&slots, Cpu),
            1,
            "a remux on the processor takes a processor slot"
        );
        drop(cpu);
        transcode.end();
        assert_eq!(total(&slots), 0);
        assert!(matches!(
            transcode.encoder("720p", Gpu, at(0)),
            Err(SessionError::NotFound)
        ));
        assert_eq!(total(&slots), 0, "an ended session takes nothing");
    }

    #[test]
    fn a_session_runs_two_encoders_and_stops_the_least_recently_used() {
        let slots = Slots::new(4, 4, 0);
        let session = SessionSlot::reserve(&slots, 1, Cpu).unwrap();
        let (_low, mut low_stop) = session.encoder("360p", Cpu, at(30)).unwrap();
        let (mid, mut mid_stop) = session.encoder("720p", Cpu, at(5)).unwrap();
        assert!(low_stop.try_recv().is_err() && mid_stop.try_recv().is_err());

        // A restart of a running rendition replaces its own encoder, nobody else's.
        let (mid_again, mut mid_again_stop) = session.encoder("720p", Cpu, at(0)).unwrap();
        assert!(low_stop.try_recv().is_err());
        drop(mid);
        assert_eq!(session.encoders(), ["360p", "720p"]);

        // A third quality: the one asked for longest ago goes.
        let (_top, mut top_stop) = session.encoder("1080p", Cpu, at(0)).unwrap();
        assert_eq!(low_stop.try_recv(), Ok(()));
        assert!(mid_again_stop.try_recv().is_err() && top_stop.try_recv().is_err());
        assert_eq!(session.encoders(), ["720p", "1080p"]);
        assert_eq!(total(&slots), 1, "one video, however many encoders");
        drop(mid_again);
    }
}
