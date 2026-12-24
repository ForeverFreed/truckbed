//! Merging identical work in flight: requests for one output file that arrive while it is
//! being made share that run and its result.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use tokio::sync::OnceCell;

/// The runs in flight, by output path, each with a result of type `T`.
#[derive(Debug)]
pub struct InFlight<T>(Mutex<HashMap<PathBuf, Arc<OnceCell<T>>>>);

impl<T> Default for InFlight<T> {
    fn default() -> Self {
        Self(Mutex::default())
    }
}

/// Forgets an in-flight entry once it has a result (so a failure can be tried again later)
/// or nobody is left waiting for one.
struct Waiter<'a, T> {
    runs: &'a InFlight<T>,
    out: &'a Path,
    cell: Arc<OnceCell<T>>,
}

impl<T> Drop for Waiter<'_, T> {
    fn drop(&mut self) {
        let mut runs = self.runs.0.lock().expect("not poisoned");
        let ours = runs
            .get(self.out)
            .is_some_and(|cell| Arc::ptr_eq(cell, &self.cell));
        // Two references: the map's and this one.
        if ours && (self.cell.initialized() || Arc::strong_count(&self.cell) <= 2) {
            runs.remove(self.out);
        }
    }
}

impl<T> InFlight<T> {
    /// Runs `make` to produce `out`, unless a run for the same `out` is already in flight:
    /// then this waits for that one. `read` takes the answer from the shared result.
    pub async fn run<R>(
        &self,
        out: &Path,
        make: impl Future<Output = T>,
        read: impl FnOnce(&T) -> R,
    ) -> R {
        let cell = self
            .0
            .lock()
            .expect("not poisoned")
            .entry(out.to_path_buf())
            .or_default()
            .clone();
        let waiter = Waiter {
            runs: self,
            out,
            cell,
        };
        read(waiter.cell.get_or_init(|| make).await)
    }

    #[cfg(test)]
    pub(crate) fn contains(&self, out: &Path) -> bool {
        self.0.lock().expect("not poisoned").contains_key(out)
    }
}
