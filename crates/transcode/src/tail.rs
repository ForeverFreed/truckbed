//! Finding out when a file's video ends, which can be before its sound or subtitles do. Read
//! when a playback starts that converts the video, from the end of the file.

use std::path::Path;
use std::sync::LazyLock;
use std::time::Duration;

use tokio::sync::Semaphore;
use truckbed_library::Prober;

use crate::in_flight::InFlight;

/// Reads at once on the whole server. More wait their turn.
const MAX_RUNS: usize = 4;
static RUNS: Semaphore = Semaphore::const_new(MAX_RUNS);
static IN_FLIGHT: LazyLock<InFlight<Option<i64>>> = LazyLock::new(InFlight::default);

/// A playback starts without the answer after this long, its turn included.
const TIMEOUT: Duration = Duration::from_secs(5);

/// When the last frame of `path`'s video is shown, in ms from the file's start time; `None`
/// if that can't be read in time. `duration_ms` is the whole file's.
pub async fn last_frame_ms(prober: &Prober, path: &Path, duration_ms: i64) -> Option<i64> {
    let read = async {
        let read = async {
            let _turn = RUNS.acquire().await.ok()?;
            match prober.last_frame(path, duration_ms, TIMEOUT).await {
                Ok(at) => at,
                Err(e) => {
                    tracing::debug!(path = %path.display(), "cannot read where the video ends: {e}");
                    None
                }
            }
        };
        IN_FLIGHT.run(path, read, |at| *at).await
    };
    tokio::time::timeout(TIMEOUT, read).await.ok().flatten()
}
