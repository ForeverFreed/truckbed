//! Turns for titles: whoever refreshes a title, or changes what it is matched with, holds its
//! turn. A series with its seasons and episodes is one title.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use tokio::sync::{Mutex as Turn, OwnedMutexGuard};

/// The titles whose turn someone holds or waits for, by the id of the movie or series. A title
/// leaves the map with the last of them.
#[derive(Debug, Clone, Default)]
pub(crate) struct TitleLocks(Arc<Mutex<HashMap<i64, Arc<Turn<()>>>>>);

/// A title's turn, until it is dropped.
#[derive(Debug)]
pub(crate) struct TitleGuard {
    // In this order: the turn is over before the title leaves the map.
    _held: OwnedMutexGuard<()>,
    _place: Place,
}

/// Someone who holds a title's turn or waits for it.
#[derive(Debug)]
struct Place {
    locks: TitleLocks,
    title: i64,
    /// `None` once it is being dropped.
    turn: Option<Arc<Turn<()>>>,
}

impl TitleLocks {
    /// Waits for a title's turn. First come, first served.
    pub async fn lock(&self, title: i64) -> TitleGuard {
        let turn = self
            .0
            .lock()
            .expect("title locks")
            .entry(title)
            .or_default()
            .clone();
        let place = Place {
            locks: self.clone(),
            title,
            turn: Some(turn.clone()),
        };
        TitleGuard {
            _held: turn.lock_owned().await,
            _place: place,
        }
    }

    #[cfg(test)]
    fn titles(&self) -> usize {
        self.0.lock().unwrap().len()
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let mut titles = self.locks.0.lock().expect("title locks");
        // Under the lock, so that of two who leave at once the second sees that it is last.
        self.turn = None;
        if titles
            .get(&self.title)
            .is_some_and(|turn| Arc::strong_count(turn) == 1)
        {
            titles.remove(&self.title);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::pin::{Pin, pin};

    /// Whether a turn is still to be waited for, once it has been asked for.
    async fn waits(turn: Pin<&mut impl Future<Output = TitleGuard>>) -> bool {
        tokio::select! {
            biased;
            _ = turn => false,
            () = std::future::ready(()) => true,
        }
    }

    /// One at a time for each title, in the order they came, and nothing is left of a title
    /// nobody holds or waits for, also when someone gave up waiting.
    #[tokio::test]
    async fn a_title_has_one_turn_at_a_time_and_leaves_nothing_behind() {
        let locks = TitleLocks::default();
        let first = locks.lock(1).await;
        let other = locks.lock(2).await;
        assert_eq!(locks.titles(), 2);
        drop(other);
        assert_eq!(locks.titles(), 1);

        let mut second = pin!(locks.lock(1));
        assert!(waits(second.as_mut()).await);
        {
            let mut gives_up = pin!(locks.lock(1));
            assert!(waits(gives_up.as_mut()).await);
        }
        let mut third = pin!(locks.lock(1));
        assert!(waits(third.as_mut()).await);
        drop(first);
        assert!(waits(third.as_mut()).await, "the second is before it");
        let second = second.await;
        assert_eq!(locks.titles(), 1);
        drop(second);
        drop(third.await);
        assert_eq!(locks.titles(), 0);

        {
            let _held = locks.lock(3).await;
            let mut gives_up = Box::pin(locks.lock(3));
            assert!(waits(gives_up.as_mut()).await);
            drop(gives_up);
        }
        assert_eq!(locks.titles(), 0);
    }
}
