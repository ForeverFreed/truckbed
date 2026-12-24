//! Decoding pictures the server didn't make (uploads, library artwork) with fixed limits, so
//! a small file that claims a huge size can't take much memory, and making scaled copies of
//! them a few at a time.

use std::io::{BufRead, Cursor, Seek};
use std::path::Path;
use std::sync::{Arc, LazyLock};

use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader};
use tokio::sync::Semaphore;
use truckbed_transcode::InFlight;

/// The widest or tallest picture decoded, in pixels.
const MAX_SIDE: u32 = 12_000;
/// The most memory one decode may allocate.
const MAX_ALLOC: u64 = 256 << 20;

fn limits() -> image::Limits {
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    limits.max_alloc = Some(MAX_ALLOC);
    limits
}

fn unreadable(e: image::ImageError) -> String {
    format!("not a picture this server can read ({e})")
}

/// Decodes a picture whose format is already known or guessed, within the limits, and turns
/// it upright.
pub(crate) fn decode<R: BufRead + Seek>(
    mut reader: ImageReader<R>,
) -> Result<DynamicImage, String> {
    reader.limits(limits());
    let mut decoder = reader.into_decoder().map_err(unreadable)?;
    let orientation = decoder
        .orientation()
        .unwrap_or(image::metadata::Orientation::NoTransforms);
    let mut img = DynamicImage::from_decoder(decoder).map_err(unreadable)?;
    img.apply_orientation(orientation);
    Ok(img)
}

/// Decodes an uploaded picture: the content decides, never a header or a file name, and it
/// must be a PNG, JPEG or WebP image.
pub(crate) fn decode_upload(data: &[u8]) -> Result<DynamicImage, String> {
    let reader = ImageReader::new(Cursor::new(data))
        .with_guessed_format()
        .map_err(|e| e.to_string())?;
    if !matches!(
        reader.format(),
        Some(ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::WebP)
    ) {
        return Err("use a PNG, JPEG or WebP picture".into());
    }
    decode(reader)
}

/// The most scaled copies made at once, on a machine with that many cores: each decode may
/// take [`MAX_ALLOC`].
const MAX_RUNS: usize = 8;

/// The server's scaled copies: at most one run per core at once, up to [`MAX_RUNS`].
static SCALED: LazyLock<Scaler> = LazyLock::new(|| {
    Scaler::new(std::thread::available_parallelism().map_or(1, |n| n.get().min(MAX_RUNS)))
});

/// Makes `out` with `make`, unless it exists. Requests for the same `out` that arrive while
/// it is being made share one run and its result; different ones wait for their turn.
pub(crate) async fn scaled(
    out: &Path,
    make: impl FnOnce() -> Result<(), String> + Send + 'static,
) -> Result<(), String> {
    SCALED.run(out, make).await
}

struct Scaler {
    turns: Arc<Semaphore>,
    in_flight: InFlight<Result<(), String>>,
}

impl Scaler {
    fn new(runs: usize) -> Self {
        Self {
            turns: Arc::new(Semaphore::new(runs)),
            in_flight: InFlight::default(),
        }
    }

    async fn run(
        &self,
        out: &Path,
        make: impl FnOnce() -> Result<(), String> + Send + 'static,
    ) -> Result<(), String> {
        let exists = async || tokio::fs::try_exists(out).await.unwrap_or(false);
        if exists().await {
            return Ok(());
        }
        let run = async {
            let turn = self
                .turns
                .clone()
                .acquire_owned()
                .await
                .map_err(|e| e.to_string())?;
            // Made between the check above and this turn.
            if exists().await {
                return Ok(());
            }
            // The turn ends with the work: a request that is given up doesn't stop it.
            tokio::task::spawn_blocking(move || {
                let _turn = turn;
                make()
            })
            .await
            .map_err(|e| e.to_string())?
        };
        self.in_flight.run(out, run, Clone::clone).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn png(width: u32, height: u32) -> Vec<u8> {
        let mut out = Vec::new();
        image::GrayImage::new(width, height)
            .write_to(&mut Cursor::new(&mut out), ImageFormat::Png)
            .unwrap();
        out
    }

    #[test]
    fn pictures_past_the_size_limit_are_refused() {
        assert!(decode_upload(&png(MAX_SIDE, 1)).is_ok());
        let wide = png(MAX_SIDE + 1, 1);
        assert!(wide.len() < 1024, "a small file");
        assert!(decode_upload(&wide).is_err());
        assert!(decode_upload(&png(1, MAX_SIDE + 1)).is_err());
    }

    /// Counts the runs of a test, and holds each until `open` is unlocked.
    #[derive(Default)]
    struct Runs {
        open: Mutex<()>,
        started: AtomicUsize,
        running: AtomicUsize,
        most: AtomicUsize,
    }

    impl Runs {
        fn run(&self) {
            self.started.fetch_add(1, Ordering::SeqCst);
            let running = self.running.fetch_add(1, Ordering::SeqCst) + 1;
            self.most.fetch_max(running, Ordering::SeqCst);
            drop(self.open.lock().unwrap());
            self.running.fetch_sub(1, Ordering::SeqCst);
        }
    }

    /// Asks `scaler` for every one of `outs` at once, and lets the runs finish only after
    /// all of them have asked and the first ones are running.
    async fn ask_at_once(scaler: Arc<Scaler>, outs: Vec<std::path::PathBuf>) -> Arc<Runs> {
        let runs = Arc::new(Runs::default());
        let asked = Arc::new(AtomicUsize::new(0));
        let total = outs.len();
        let held = runs.clone();
        let (hold, wait) = std::sync::mpsc::channel::<()>();
        let (locked, is_locked) = tokio::sync::oneshot::channel();
        let gate = std::thread::spawn(move || {
            let _open = held.open.lock().unwrap();
            locked.send(()).unwrap();
            wait.recv().unwrap();
        });
        is_locked.await.unwrap();
        let tasks: Vec<_> = outs
            .into_iter()
            .map(|out| {
                let (scaler, runs, asked) = (scaler.clone(), runs.clone(), asked.clone());
                tokio::spawn(async move {
                    asked.fetch_add(1, Ordering::SeqCst);
                    scaler
                        .run(&out, move || {
                            runs.run();
                            Err("not made".into())
                        })
                        .await
                })
            })
            .collect();
        tokio::time::timeout(std::time::Duration::from_secs(20), async {
            while asked.load(Ordering::SeqCst) < total || runs.started.load(Ordering::SeqCst) == 0 {
                tokio::task::yield_now().await;
            }
            // Give every request the chance to go as far as it can.
            for _ in 0..1_000 {
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("a run starts");
        hold.send(()).unwrap();
        gate.join().unwrap();
        for task in tasks {
            assert_eq!(task.await.unwrap(), Err("not made".into()));
        }
        runs
    }

    #[tokio::test]
    async fn only_so_many_copies_are_made_at_once() {
        let dir = tempfile::tempdir().unwrap();
        let outs = (0..12)
            .map(|i| dir.path().join(format!("{i}.jpg")))
            .collect();
        let runs = ask_at_once(Arc::new(Scaler::new(2)), outs).await;
        assert_eq!(runs.started.load(Ordering::SeqCst), 12);
        assert_eq!(runs.most.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn requests_for_one_copy_share_a_run() {
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("poster.jpg");
        let scaler = Arc::new(Scaler::new(4));
        let runs = ask_at_once(scaler.clone(), vec![out.clone(); 12]).await;
        assert_eq!(runs.started.load(Ordering::SeqCst), 1);
        // A failure isn't remembered: the next request tries again, and what is there isn't
        // made again.
        let made = out.clone();
        let make = move || std::fs::write(&made, b"x").map_err(|e| e.to_string());
        scaler.run(&out, make).await.unwrap();
        let again = scaler.run(&out, || Err("made twice".into())).await;
        assert_eq!(again, Ok(()));
    }
}
