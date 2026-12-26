//! A request stopped between two of its database calls, so that a test changes something right
//! there, or makes the next call fail.
//!
//! The test database has one connection, and whoever waits for it gets it in turn. A test that
//! queues behind the request holds the connection again after each turn the request had. What
//! the request does in one transaction is one turn: nothing gets in between.

use std::cell::Cell;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use futures::future::join;
use truckbed_db::sqlx::sqlite::SqliteConnection;

use crate::common::Harness;

/// Calls `callback` while a statement runs on this connection, at least once for each; the
/// statement fails when it answers `false`. It replaces the one set before.
async fn on_statement(
    connection: &mut SqliteConnection,
    callback: impl FnMut() -> bool + Send + 'static,
) {
    let mut handle = connection.lock_handle().await.unwrap();
    handle.set_progress_handler(1, callback);
}

/// Runs `request` and, once it had `turns` turns at the database, `meanwhile`, before it gets
/// another. The flag is `false` when the request ended first, and `meanwhile` didn't run.
///
/// Called with 0, 1, 2... until the flag is `false`, `meanwhile` happens at every point of the
/// request at which something else could.
pub async fn after_turns<T>(
    h: &Harness,
    turns: usize,
    request: impl Future<Output = T>,
    meanwhile: impl AsyncFnOnce(&mut SqliteConnection),
) -> (T, bool) {
    let pool = h.state.db.pool();
    let mut held = pool.acquire().await.unwrap();
    let used = Arc::new(AtomicBool::new(false));
    let statement = used.clone();
    on_statement(&mut held, move || {
        statement.store(true, Ordering::SeqCst);
        true
    })
    .await;
    let ended = Cell::new(false);
    let request = async {
        let answer = request.await;
        ended.set(true);
        answer
    };
    let between = async {
        let mut taken = 0;
        while taken < turns && !ended.get() {
            // The request is first in the queue, unless it is busy with something else (a
            // password hash): then the connection comes straight back, unused.
            drop(held);
            held = pool.acquire().await.unwrap();
            taken += usize::from(used.swap(false, Ordering::SeqCst));
            tokio::task::yield_now().await;
        }
        let reached = !ended.get();
        if reached {
            meanwhile(&mut held).await;
        }
        reached
    };
    // The request is polled first, up to where it waits for the connection.
    join(request, between).await
}

/// Runs `request` with the first statement of its turn number `turn` (from 0) failing, the way
/// a full disk would make it. The flag is `false` when the request had fewer turns, and nothing
/// failed.
pub async fn failing_at<T>(
    h: &Harness,
    turn: usize,
    request: impl Future<Output = T>,
) -> (T, bool) {
    let failed = Arc::new(AtomicBool::new(false));
    let first = failed.clone();
    let fail_once = async |connection: &mut SqliteConnection| {
        on_statement(connection, move || first.swap(true, Ordering::SeqCst)).await;
    };
    let (answer, _) = after_turns(h, turn, request, fail_once).await;
    // One that wasn't reached must not hit the test's own next statement.
    (answer, failed.swap(true, Ordering::SeqCst))
}
