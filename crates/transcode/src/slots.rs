//! Transcode slots: how many videos are converted at once, server-wide and per user.
//!
//! A slot is one video being converted. A transcoding session holds one from the moment it's
//! created until it ends. A remuxing session takes one when a lower quality of its ladder is
//! first encoded, and keeps it while that quality is the one played: through a pause, and
//! after its encoder has finished. The slot goes back once the player is on the copied quality
//! again ([`SessionSlot::give_back_unplayed`]), or when the session ends.
//!
//! A session holds one slot at most, whichever of its qualities are encoded. Within a session
//! at most [`MAX_ENCODERS_PER_SESSION`] encoders run at once (the quality being played and the
//! one being switched to), so the number of ffmpeg encoders on the server never exceeds that
//! many per slot.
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
use std::time::Duration;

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
    kept: Kept,
    /// When a converted quality was last asked for.
    converted_at: Option<Instant>,
    /// The copied quality has been asked for since then.
    copied_since: bool,
    ended: bool,
    encoders: Vec<Encoder>,
    next_token: u64,
}

/// How long a session keeps the slot it holds.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Kept {
    /// As long as the encoder that is being started: none has run yet.
    #[default]
    WhileStarting,
    /// While a converted quality is the one played.
    WhilePlayed,
    /// Until the session ends.
    ToTheEnd,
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
                kept: Kept::ToTheEnd,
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
    /// session's least recently used other encoder to stop when there would be too many. The
    /// guard holds the place until it's dropped, and a slot taken here goes back with it unless
    /// the encoder ran ([`EncoderGuard::started`]). The receiver resolves when this encoder
    /// must stop (or the guard is gone).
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

    /// A player asked for a converted quality, whether that needs an encoder or not.
    pub fn converted_asked_for(&self) {
        let mut held = self.held.lock().expect("not poisoned");
        held.converted_at = Some(Instant::now());
        held.copied_since = false;
    }

    /// A player asked for a segment of the copied quality: it plays that one, unless it asks
    /// for a converted one again.
    pub fn copied_asked_for(&self) {
        self.held.lock().expect("not poisoned").copied_since = true;
    }

    /// Gives a remuxing session's slot back if the player is on the copied quality again: it
    /// has asked for that one since, and for no converted one for longer than `after`. A paused
    /// player asks for nothing, so it stays on the quality it was playing.
    pub fn give_back_unplayed(&self, after: Duration) {
        let mut held = self.held.lock().expect("not poisoned");
        if held.kept == Kept::WhilePlayed
            && held.encoders.is_empty()
            && held.copied_since
            && held.converted_at.is_none_or(|at| at.elapsed() > after)
        {
            held.slot = None;
            held.kept = Kept::WhileStarting;
        }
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

impl EncoderGuard {
    /// The encoder runs, so its quality is being played: the session keeps its slot when the
    /// encoder goes.
    pub fn started(&self) {
        let mut held = self.session.held.lock().expect("not poisoned");
        if held.kept == Kept::WhileStarting {
            held.kept = Kept::WhilePlayed;
        }
    }
}

impl Drop for EncoderGuard {
    fn drop(&mut self) {
        let mut held = self.session.held.lock().expect("not poisoned");
        held.encoders.retain(|e| e.token != self.token);
        if held.encoders.is_empty() && held.kept == Kept::WhileStarting {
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

    /// A player asks for the converted `rendition`: its encoder runs, and is through.
    fn run_encoder(session: &Arc<SessionSlot>, rendition: &str, kind: EncoderKind) {
        session.converted_asked_for();
        let (encoder, _stop) = session.encoder(rendition, kind, at(0)).unwrap();
        encoder.started();
    }

    #[tokio::test(start_paused = true)]
    async fn a_transcode_keeps_its_slot_and_a_remux_borrows_one() {
        let slots = Slots::new(1, 1, 0);
        let remux = SessionSlot::on_demand(&slots, 1);
        assert_eq!(total(&slots), 0);
        run_encoder(&remux, "480p", Gpu);
        assert_eq!(
            taken(&slots, Gpu),
            1,
            "a lower quality counts by its encoder, also once that has stopped"
        );
        assert!(matches!(
            SessionSlot::reserve(&slots, 2, Gpu),
            Err(SessionError::Busy(1, Gpu))
        ));
        // Its encoder fell back to the processor, or another quality runs: still that slot.
        run_encoder(&remux, "480p", Cpu);
        run_encoder(&remux, "360p", Cpu);
        assert_eq!((taken(&slots, Cpu), taken(&slots, Gpu)), (0, 1));
        remux.copied_asked_for();
        tokio::time::advance(Duration::from_secs(31)).await;
        remux.give_back_unplayed(Duration::from_secs(30));
        assert_eq!(total(&slots), 0, "back on the copied quality");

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
        run_encoder(&remux, "480p", Cpu);
        assert_eq!(
            taken(&slots, Cpu),
            1,
            "a remux on the processor takes a processor slot"
        );
        remux.end();
        assert_eq!(total(&slots), 1);
        transcode.copied_asked_for();
        tokio::time::advance(Duration::from_secs(31)).await;
        transcode.give_back_unplayed(Duration::from_secs(30));
        assert_eq!(total(&slots), 1, "a transcode's stays until it ends");
        transcode.end();
        assert_eq!(total(&slots), 0);
        assert!(matches!(
            transcode.encoder("720p", Gpu, at(0)),
            Err(SessionError::NotFound)
        ));
        assert_eq!(total(&slots), 0, "an ended session takes nothing");
    }

    #[tokio::test(start_paused = true)]
    async fn a_remux_gives_its_slot_back_only_when_the_copied_quality_is_played() {
        const AFTER: Duration = Duration::from_secs(30);
        let slots = Slots::new(1, 1, 0);
        let remux = SessionSlot::on_demand(&slots, 1);
        let held_after = async |secs| {
            tokio::time::advance(Duration::from_secs(secs)).await;
            remux.give_back_unplayed(AFTER);
            total(&slots) == 1
        };
        // It started on the copied quality, then switched.
        remux.copied_asked_for();
        run_encoder(&remux, "480p", Cpu);
        assert!(held_after(3600).await, "a pause asks for nothing");

        // A look at the copied quality, then more of the converted one.
        remux.copied_asked_for();
        remux.converted_asked_for();
        assert!(held_after(3600).await, "the converted one is played");

        // Back on the copied one: not at once, and not while an encoder still runs.
        remux.copied_asked_for();
        remux.converted_asked_for();
        remux.copied_asked_for();
        assert!(held_after(30).await, "the player may only be trying it");
        let (encoder, _stop) = remux.encoder("480p", Cpu, at(0)).unwrap();
        encoder.started();
        assert!(held_after(1).await, "an encoder without a slot");
        drop(encoder);
        assert!(!held_after(0).await);
        assert!(!held_after(3600).await, "given back once");

        // The next switch takes one anew.
        run_encoder(&remux, "480p", Cpu);
        assert!(held_after(3600).await);
        remux.end();
        assert!(!held_after(0).await);
    }

    /// A place among the encoders that is dropped before its encoder ran.
    #[test]
    fn an_encoder_that_never_ran_leaves_the_slots_as_they_were() {
        let slots = Slots::new(1, 1, 1);
        let remux = SessionSlot::on_demand(&slots, 1);
        let start = |session: &Arc<SessionSlot>, rendition| {
            session.converted_asked_for();
            session
                .encoder(rendition, Cpu, at(0))
                .map(|(guard, _)| guard)
        };
        drop(start(&remux, "480p").unwrap());
        assert_eq!(total(&slots), 0, "it took the slot, so it gives it back");

        // Two at once, of which one runs.
        let (fails, runs) = (
            start(&remux, "480p").unwrap(),
            start(&remux, "360p").unwrap(),
        );
        drop(fails);
        assert_eq!(total(&slots), 1);
        runs.started();
        drop(runs);
        assert_eq!(total(&slots), 1);
        drop(start(&remux, "480p").unwrap());
        assert_eq!(total(&slots), 1, "the slot was the session's already");

        // Refused, for the server's cap and for the user's.
        let other = SessionSlot::on_demand(&slots, 2);
        assert!(matches!(
            start(&other, "480p"),
            Err(SessionError::Busy(1, Cpu))
        ));
        let own = SessionSlot::on_demand(&slots, 1);
        let on_the_card = own.encoder("480p", Gpu, at(0));
        assert!(matches!(on_the_card, Err(SessionError::UserBusy(1))));
        drop((other, own));
        assert_eq!(total(&slots), 1);

        // The session ends while an encoder is being started.
        let late = start(&remux, "480p").unwrap();
        remux.end();
        assert_eq!(total(&slots), 0);
        late.started();
        drop(late);
        assert_eq!(total(&slots), 0);
        assert!(SessionSlot::reserve(&slots, 1, Cpu).is_ok(), "nothing left");
    }

    /// A full server: some held playbacks go on, others end, and new ones want their slots,
    /// all at the same moment.
    #[test]
    fn held_slots_and_new_ones_at_once_stay_within_the_cap() {
        const CAP: usize = 4;
        const ENDING: usize = 2;
        const NEW: usize = 10;
        for round in 0..200 {
            let slots = Slots::new(CAP, CAP, 0);
            let held: Vec<_> = (0..CAP as i64)
                .map(|user| {
                    let remux = SessionSlot::on_demand(&slots, user);
                    run_encoder(&remux, "480p", Cpu);
                    remux
                })
                .collect();
            assert!(SessionSlot::reserve(&slots, 9, Cpu).is_err(), "it is full");

            let (ending, going_on) = held.split_at(ENDING);
            let at_once = std::sync::Barrier::new(CAP + NEW);
            let ended = std::sync::atomic::AtomicUsize::new(0);
            let (slots, at_once, ended) = (&slots, &at_once, &ended);
            // Whoever gets a slot has it until all of them are counted.
            let started: Vec<_> = std::thread::scope(|scope| {
                for session in ending {
                    scope.spawn(move || {
                        at_once.wait();
                        session.end();
                        ended.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    });
                }
                for session in going_on {
                    scope.spawn(move || {
                        at_once.wait();
                        run_encoder(session, "480p", Cpu);
                    });
                }
                let new: Vec<_> = (0..NEW)
                    .map(|i| {
                        scope.spawn(move || {
                            at_once.wait();
                            loop {
                                let all = ended.load(std::sync::atomic::Ordering::SeqCst) == ENDING;
                                let user = 10 + i as i64;
                                let session = if i % 2 == 0 {
                                    SessionSlot::reserve(slots, user, Cpu).ok()
                                } else {
                                    let remux = SessionSlot::on_demand(slots, user);
                                    let place = remux.encoder("480p", Cpu, at(0)).ok();
                                    place.map(|(encoder, _)| {
                                        encoder.started();
                                        remux
                                    })
                                };
                                // Refused after both have ended: others were faster.
                                if session.is_some() || all {
                                    return session;
                                }
                            }
                        })
                    })
                    .collect();
                new.into_iter().filter_map(|t| t.join().unwrap()).collect()
            });
            assert_eq!(
                (started.len(), total(slots)),
                (ENDING, CAP),
                "round {round}: the slots of those that ended, no more and no fewer"
            );
            drop((started, held));
            assert_eq!(total(slots), 0, "round {round}: all are back");
        }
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
