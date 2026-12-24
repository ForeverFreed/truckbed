//! Authentication building blocks.
//!
//! * Passwords: Argon2id with the `argon2` crate defaults (19 MiB, t=2, p=1; OWASP's
//!   recommendation), hashed on the blocking pool so logins don't stall the runtime, and
//!   only a few at a time.
//! * Sessions: 256-bit random bearer tokens. The database stores only their SHA-256, so a
//!   leaked database doesn't leak usable tokens.
//! * Login throttling: per-username and per-IP attempt counters with lockout.
//! * Account extras: outgoing email ([`mail`]), authenticator codes and recovery
//!   codes ([`mfa`]), passkeys ([`passkeys`]).

pub mod mail;
pub mod mfa;
pub mod passkeys;

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

use argon2::Argon2;
use argon2::password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use rand::Rng;
use sha2::{Digest, Sha256};
use tokio::sync::{Notify, Semaphore};
use truckbed_db::sessions::{self, NewSession, Session};
use truckbed_db::users::{self, User};
use truckbed_db::{Db, DbError, now_ms};

#[derive(Debug, thiserror::Error)]
pub enum AuthError {
    #[error(transparent)]
    Db(#[from] DbError),
    #[error("password hashing failed: {0}")]
    Hash(String),
}

pub const MIN_PASSWORD_LEN: usize = 8;
pub const MAX_PASSWORD_LEN: usize = 1024;

/// Checks a new password against the (deliberately simple) policy: length only, per
/// NIST SP 800-63B. No composition rules.
pub fn check_password_policy(password: &str) -> Result<(), String> {
    let len = password.chars().count();
    if len < MIN_PASSWORD_LEN {
        return Err(format!(
            "password must be at least {MIN_PASSWORD_LEN} characters"
        ));
    }
    if password.len() > MAX_PASSWORD_LEN {
        return Err(format!("password must be at most {MAX_PASSWORD_LEN} bytes"));
    }
    Ok(())
}

/// 1–64 characters of letters, digits and `. _ - @`.
pub fn check_username(username: &str) -> Result<(), String> {
    let ok_chars = username
        .chars()
        .all(|c| c.is_alphanumeric() || matches!(c, '.' | '_' | '-' | '@'));
    if username.is_empty() || username.chars().count() > 64 || !ok_chars {
        return Err("username must be 1-64 letters, digits or . _ - @".into());
    }
    Ok(())
}

/// A display name: what other people see. Returns it trimmed; 1-64 characters, no control
/// characters (they'd break layouts and logs).
pub fn check_display_name(name: &str) -> Result<String, String> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 64 || name.chars().any(char::is_control) {
        return Err("display name must be 1-64 characters, without control characters".into());
    }
    Ok(name.to_owned())
}

/// How many passwords are hashed at once: one per processor core. Each hash keeps a core
/// busy and takes 19 MiB, and signing in needs no account.
static HASHING: LazyLock<Arc<Semaphore>> = LazyLock::new(|| {
    let cores = std::thread::available_parallelism().map_or(1, std::num::NonZero::get);
    Arc::new(Semaphore::new(cores))
});

/// Runs `work` on the blocking pool once one of `permits` is free; callers queue for it. The
/// work itself holds the permit, so a caller that goes away frees it only when the work ends.
async fn run_limited<T: Send + 'static>(
    permits: Arc<Semaphore>,
    work: impl FnOnce() -> T + Send + 'static,
) -> Result<T, AuthError> {
    let permit = permits
        .acquire_owned()
        .await
        .map_err(|e| AuthError::Hash(e.to_string()))?;
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        work()
    })
    .await
    .map_err(|e| AuthError::Hash(e.to_string()))
}

pub async fn hash_password(password: String) -> Result<String, AuthError> {
    run_limited(HASHING.clone(), move || {
        let salt = SaltString::generate(&mut argon2::password_hash::rand_core::OsRng);
        Argon2::default()
            .hash_password(password.as_bytes(), &salt)
            .map(|h| h.to_string())
            .map_err(|e| AuthError::Hash(e.to_string()))
    })
    .await?
}

pub async fn verify_password(password: String, hash: String) -> bool {
    run_limited(HASHING.clone(), move || {
        PasswordHash::new(&hash)
            .map(|parsed| {
                Argon2::default()
                    .verify_password(password.as_bytes(), &parsed)
                    .is_ok()
            })
            .unwrap_or(false)
    })
    .await
    .unwrap_or(false)
}

/// A hash to verify against when the user doesn't exist, so a failed login takes the same
/// time whether or not the username is real.
pub async fn dummy_hash() -> String {
    static DUMMY: tokio::sync::OnceCell<String> = tokio::sync::OnceCell::const_new();
    DUMMY
        .get_or_init(|| async {
            hash_password("not-a-real-password".into())
                .await
                .unwrap_or_default()
        })
        .await
        .clone()
}

/// A new random token, URL-safe base64 (43 chars).
pub fn new_token() -> String {
    let mut bytes = [0u8; 32];
    rand::rng().fill_bytes(&mut bytes);
    URL_SAFE_NO_PAD.encode(bytes)
}

pub fn hash_token(token: &str) -> [u8; 32] {
    Sha256::digest(token.as_bytes()).into()
}

/// Creates a session and returns its bearer token (shown to the client once).
pub async fn create_session(
    db: &Db,
    user_id: i64,
    device_name: &str,
    client: &str,
    ttl: Duration,
) -> Result<(String, i64), AuthError> {
    let token = new_token();
    let hash = hash_token(&token);
    let id = sessions::create(
        db,
        &NewSession {
            user_id,
            token_hash: &hash,
            device_name,
            client,
            expires_at: now_ms() + ttl_ms(ttl),
        },
    )
    .await?;
    Ok((token, id))
}

/// Resolves a bearer token to its session and (enabled) user, sliding the expiry.
/// Activity is written at most once a minute per session to keep reads cheap.
pub async fn authenticate(
    db: &Db,
    token: &str,
    ttl: Duration,
) -> Result<Option<(User, Session)>, AuthError> {
    let Some(session) = sessions::find_valid(db, &hash_token(token)).await? else {
        return Ok(None);
    };
    let Some(user) = users::get(db, session.user_id).await? else {
        return Ok(None);
    };
    if user.disabled || user.awaiting_email {
        return Ok(None);
    }
    if now_ms() - session.last_seen_at > 60_000 {
        sessions::touch(db, session.id, now_ms() + ttl_ms(ttl)).await?;
    }
    Ok(Some((user, session)))
}

fn ttl_ms(ttl: Duration) -> i64 {
    i64::try_from(ttl.as_millis()).unwrap_or(i64::MAX / 2)
}

/// One-time token that authorizes creating the first admin. Printed to the log and written
/// to `<config>/setup-token` at startup while no user exists, so only someone with access to
/// the server's console or files can claim a fresh install.
pub fn new_setup_token() -> String {
    let mut bytes = [0u8; 12];
    rand::rng().fill_bytes(&mut bytes);
    URL_SAFE_NO_PAD.encode(bytes)
}

/// Constant-time string comparison.
pub fn constant_time_eq(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// Throttles password guessing: at most `max_failures` attempts for a username or from an IP
/// can fail within `window`; further ones are refused until the window passes. An attempt is
/// counted when it starts ([`attempt`](Self::attempt)), so attempts made at the same moment
/// can't all get in under the limit: one that the attempts still running could push past the
/// limit waits for them to end. Usernames are compared trimmed and without case.
#[derive(Debug)]
pub struct LoginLimiter {
    max_failures: u32,
    window: Duration,
    state: Mutex<HashMap<LimitKey, Window>>,
    /// Wakes the attempts that wait for a running one to end.
    ended: Notify,
}

/// What attempts are counted under. An account and a typed name are different kinds of key,
/// so no name someone types is ever counted as an account.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum LimitKey {
    /// A typed name (or another key the server makes up), trimmed and without case.
    Name(String),
    /// An account, whichever of its names (username, email address) was typed.
    Account(i64),
    Address(IpAddr),
}

impl From<&str> for LimitKey {
    fn from(name: &str) -> Self {
        Self::Name(name.trim().to_lowercase())
    }
}

/// Why an attempt isn't let through.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Refusal {
    /// The limit of failures is reached, for this long.
    Locked(Duration),
    /// The limit isn't reached, but would be if the attempts still running all failed.
    Busy,
}

/// The attempts counted under one key since `since`.
#[derive(Debug)]
struct Window {
    since: Instant,
    failures: u32,
    /// Attempts let through that haven't ended yet. They count towards the limit.
    running: u32,
}

/// An attempt the limiter let through and already counted. Say how it ended; one that is
/// dropped (its request was canceled) counts as failed.
#[derive(Debug)]
#[must_use = "an attempt that is dropped counts as failed"]
pub struct Attempt<'a> {
    limiter: &'a LoginLimiter,
    counted: Vec<Counted>,
}

/// One key an attempt is counted under.
#[derive(Debug)]
struct Counted {
    key: LimitKey,
    /// Which [`Window`] it was counted in: the key may have a later one by the time it ends.
    since: Instant,
    /// A success clears the key's failures. An address keeps them: it may be shared.
    clears: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Outcome {
    Succeeded,
    Failed,
    Withdrawn,
}

impl Default for LoginLimiter {
    fn default() -> Self {
        Self::new(5, Duration::from_secs(60))
    }
}

impl LoginLimiter {
    pub fn new(max_failures: u32, window: Duration) -> Self {
        Self {
            max_failures,
            window,
            state: Mutex::new(HashMap::new()),
            ended: Notify::new(),
        }
    }

    /// Counts an attempt for `username` from `ip` before anything about it is looked at.
    /// `Err(retry_after)` if it must be refused; a refused attempt isn't counted. While the
    /// attempts still running could reach the limit, this one waits for one of them to end:
    /// people signing in at the same moment with the right password all get in.
    pub async fn attempt(
        &self,
        username: &str,
        ip: Option<IpAddr>,
    ) -> Result<Attempt<'_>, Duration> {
        self.wait(|| self.try_attempt(username, ip)).await
    }

    /// [`attempt`](Self::attempt) without the wait.
    fn try_attempt(&self, username: &str, ip: Option<IpAddr>) -> Result<Attempt<'_>, Refusal> {
        let mut keys = vec![(LimitKey::from(username), true)];
        if let Some(ip) = ip {
            keys.push((LimitKey::Address(ip), false));
        }
        Ok(Attempt {
            limiter: self,
            counted: self.count(keys)?,
        })
    }

    /// Tries until the answer isn't [`Refusal::Busy`], once after each attempt that ends.
    async fn wait<T>(
        &self,
        mut attempt: impl FnMut() -> Result<T, Refusal>,
    ) -> Result<T, Duration> {
        loop {
            let ended = self.ended.notified();
            tokio::pin!(ended);
            // Listening before the try, so an attempt that ends right after it isn't missed.
            ended.as_mut().enable();
            match attempt() {
                Ok(counted) => return Ok(counted),
                Err(Refusal::Locked(retry_after)) => return Err(retry_after),
                Err(Refusal::Busy) => ended.await,
            }
        }
    }

    /// Checks every key and counts the attempt under all of them, or under none.
    fn count(&self, keys: Vec<(LimitKey, bool)>) -> Result<Vec<Counted>, Refusal> {
        let mut state = self.state.lock().expect("limiter lock");
        let now = Instant::now();
        state.retain(|_, w| now.duration_since(w.since) < self.window);
        let mut busy = false;
        for (key, _) in &keys {
            if let Some(w) = state.get(key) {
                if w.failures >= self.max_failures {
                    return Err(Refusal::Locked(
                        self.window.saturating_sub(now.duration_since(w.since)),
                    ));
                }
                busy |= w.failures + w.running >= self.max_failures;
            }
        }
        if busy {
            return Err(Refusal::Busy);
        }
        Ok(keys
            .into_iter()
            .map(|(key, clears)| {
                let window = state.entry(key.clone()).or_insert(Window {
                    since: now,
                    failures: 0,
                    running: 0,
                });
                window.running += 1;
                Counted {
                    key,
                    since: window.since,
                    clears,
                }
            })
            .collect())
    }

    /// Records how an attempt ended under all its keys in one step. `true` when it starts a
    /// lock: one of the keys reached the limit with this failure.
    fn settle(&self, counted: Vec<Counted>, outcome: Outcome) -> bool {
        let lock_started = self.record(counted, outcome);
        self.ended.notify_waiters();
        lock_started
    }

    fn record(&self, counted: Vec<Counted>, outcome: Outcome) -> bool {
        let mut state = self.state.lock().expect("limiter lock");
        let mut lock_started = false;
        for Counted { key, since, clears } in counted {
            let Some(window) = state.get_mut(&key).filter(|w| w.since == since) else {
                continue;
            };
            window.running -= 1;
            match outcome {
                Outcome::Failed => {
                    window.failures += 1;
                    lock_started |= window.failures == self.max_failures;
                }
                Outcome::Succeeded if clears => window.failures = 0,
                Outcome::Succeeded | Outcome::Withdrawn => {}
            }
            if window.failures == 0 && window.running == 0 {
                state.remove(&key);
            }
        }
        lock_started
    }
}

impl Attempt<'_> {
    /// Counts this attempt under one more key, known only after a lookup (a
    /// [`LimitKey::Account`]). `Err(retry_after)` if that key is at its limit; the attempt
    /// then stays counted under the others. It waits as [`attempt`](LoginLimiter::attempt)
    /// does.
    pub async fn count_also(&mut self, key: LimitKey) -> Result<(), Duration> {
        let limiter = self.limiter;
        let counted = limiter
            .wait(|| limiter.count(vec![(key.clone(), true)]))
            .await?;
        self.counted.extend(counted);
        Ok(())
    }

    /// [`count_also`](Self::count_also) without the wait.
    #[cfg(test)]
    fn try_count_also(&mut self, key: LimitKey) -> Result<(), Refusal> {
        self.counted.extend(self.limiter.count(vec![(key, true)])?);
        Ok(())
    }

    /// The password or code was right: the attempt no longer counts, and its names start
    /// over. The address keeps its earlier failures.
    pub fn succeeded(self) {
        self.end(Outcome::Succeeded);
    }

    /// The password or code was wrong. `true` when this attempt starts a lock: a name or the
    /// address reached the limit with it.
    pub fn failed(self) -> bool {
        self.end(Outcome::Failed)
    }

    /// The attempt no longer counts; earlier failures stay.
    pub fn withdrawn(self) {
        self.end(Outcome::Withdrawn);
    }

    fn end(mut self, outcome: Outcome) -> bool {
        self.limiter
            .settle(std::mem::take(&mut self.counted), outcome)
    }
}

impl Drop for Attempt<'_> {
    fn drop(&mut self) {
        if !self.counted.is_empty() {
            self.limiter
                .settle(std::mem::take(&mut self.counted), Outcome::Failed);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_names_are_trimmed_and_bounded() {
        assert_eq!(check_display_name("  Sam Q.  ").unwrap(), "Sam Q.");
        assert_eq!(check_display_name("Zoë 🎬").unwrap(), "Zoë 🎬");
        assert!(check_display_name("   ").is_err());
        assert!(check_display_name("a\nb").is_err());
        assert!(check_display_name(&"x".repeat(65)).is_err());
        assert!(
            check_display_name(&"é".repeat(64)).is_ok(),
            "characters, not bytes"
        );
    }
    use truckbed_core::model::{LibraryAccess, Role};
    use truckbed_db::users::NewUser;

    #[tokio::test]
    async fn password_round_trip() {
        let hash = hash_password("correct horse".into()).await.unwrap();
        assert!(hash.starts_with("$argon2id$"));
        assert!(verify_password("correct horse".into(), hash.clone()).await);
        assert!(!verify_password("wrong horse".into(), hash).await);
        assert!(!verify_password("x".into(), "not a hash".into()).await);
    }

    #[test]
    fn policies() {
        assert!(check_password_policy("short").is_err());
        assert!(check_password_policy("long enough").is_ok());
        assert!(check_username("alice.b-c_d@x").is_ok());
        assert!(check_username("").is_err());
        assert!(check_username("has space").is_err());
    }

    #[test]
    fn tokens_are_random_and_hash_stably() {
        let (a, b) = (new_token(), new_token());
        assert_ne!(a, b);
        assert_eq!(a.len(), 43);
        assert_eq!(hash_token(&a), hash_token(&a));
        assert!(constant_time_eq("abc", "abc"));
        assert!(!constant_time_eq("abc", "abd"));
        assert!(!constant_time_eq("abc", "ab"));
    }

    /// Work beyond the permits waits for its turn.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn hashing_runs_a_few_at_a_time() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let permits = Arc::new(Semaphore::new(2));
        let running = Arc::new(AtomicUsize::new(0));
        let most = Arc::new(AtomicUsize::new(0));
        let tasks: Vec<_> = (0..8)
            .map(|_| {
                let (running, most) = (running.clone(), most.clone());
                tokio::spawn(run_limited(permits.clone(), move || {
                    most.fetch_max(running.fetch_add(1, Ordering::SeqCst) + 1, Ordering::SeqCst);
                    let mut out = [0u8; 32];
                    let hashed = Argon2::default().hash_password_into(b"x", b"some salt", &mut out);
                    running.fetch_sub(1, Ordering::SeqCst);
                    hashed.is_ok()
                }))
            })
            .collect();
        for task in tasks {
            assert!(task.await.unwrap().unwrap());
        }
        let most = most.load(Ordering::SeqCst);
        assert!((1..=2).contains(&most), "{most} ran at once");
        assert_eq!(permits.available_permits(), 2, "every permit is given back");
    }

    #[test]
    fn limiter_locks_out_after_failures() {
        let limiter = LoginLimiter::new(2, Duration::from_secs(60));
        let ip: IpAddr = "10.0.0.1".parse().unwrap();
        assert!(!limiter.try_attempt("bob", Some(ip)).unwrap().failed());
        assert!(
            limiter.try_attempt(" BOB ", Some(ip)).unwrap().failed(),
            "the failure that starts the lock says so"
        );
        assert!(
            limiter.try_attempt("bob", None).is_err(),
            "username locked, whatever its case or padding"
        );
        assert!(limiter.try_attempt("bob ", None).is_err());
        let refusal = limiter.try_attempt("carol", Some(ip)).unwrap_err();
        assert!(
            matches!(refusal, Refusal::Locked(wait) if wait <= Duration::from_secs(60)),
            "IP locked too: {refusal:?}"
        );
        // Refused for the address, so it wasn't counted for the name either.
        for _ in 0..2 {
            let _ = limiter.try_attempt("carol", None).unwrap().failed();
        }
        assert!(limiter.try_attempt("carol", None).is_err());
    }

    /// Many threads at once get exactly the limit, and one of them starts the lock.
    #[test]
    fn simultaneous_attempts_get_exactly_the_limit() {
        let limiter = LoginLimiter::new(5, Duration::from_secs(60));
        let start = std::sync::Barrier::new(32);
        let account = LimitKey::Account(1);
        let results: Vec<Option<bool>> = std::thread::scope(|scope| {
            let threads: Vec<_> = (0..32)
                .map(|_| {
                    scope.spawn(|| {
                        start.wait();
                        let mut attempt = limiter.try_attempt("bob", None).ok()?;
                        attempt.try_count_also(account.clone()).unwrap();
                        Some(attempt)
                    })
                })
                .collect();
            // Every thread has tried before the first attempt ends.
            let attempts: Vec<_> = threads.into_iter().map(|t| t.join().unwrap()).collect();
            let ends: Vec<_> = attempts
                .into_iter()
                .map(|attempt| scope.spawn(|| attempt.map(Attempt::failed)))
                .collect();
            ends.into_iter().map(|t| t.join().unwrap()).collect()
        });
        assert_eq!(results.iter().flatten().count(), 5, "{results:?}");
        assert_eq!(
            results.iter().flatten().filter(|locks| **locks).count(),
            1,
            "{results:?}"
        );
        assert!(limiter.try_attempt("bob", None).is_err());
    }

    #[test]
    fn a_success_gives_its_attempt_back_and_clears_the_names() {
        let limiter = LoginLimiter::new(3, Duration::from_secs(60));
        let ip: IpAddr = "10.0.0.1".parse().unwrap();
        let account = LimitKey::Account(7);
        let fail = || {
            let mut attempt = limiter.try_attempt("bob", Some(ip)).unwrap();
            attempt.try_count_also(account.clone()).unwrap();
            attempt.failed()
        };
        assert!(!fail());
        // Still running while the right one succeeds: it counts when it fails.
        let running = limiter.try_attempt("bob", Some(ip)).unwrap();
        let mut right = limiter.try_attempt("bob", Some(ip)).unwrap();
        right.try_count_also(account.clone()).unwrap();
        assert_eq!(
            limiter.try_attempt("bob", None).unwrap_err(),
            Refusal::Busy,
            "three are counted"
        );
        right.succeeded();
        assert!(!running.failed());
        // The name is at one failure (the one still running then), the address at two.
        for _ in 0..2 {
            assert!(limiter.try_attempt("bob", None).is_ok());
        }
        assert!(
            limiter.try_attempt("bob", None).is_err(),
            "dropped ones count"
        );
        assert!(limiter.try_attempt("eve", Some(ip)).unwrap().failed());
        for n in 0..3 {
            let mut attempt = limiter.try_attempt(&format!("name{n}"), None).unwrap();
            assert_eq!(
                attempt.try_count_also(account.clone()),
                Ok(()),
                "account cleared"
            );
        }
    }

    #[test]
    fn a_withdrawn_attempt_keeps_earlier_failures() {
        let limiter = LoginLimiter::new(2, Duration::from_secs(60));
        assert!(!limiter.try_attempt("bob", None).unwrap().failed());
        limiter.try_attempt("bob", None).unwrap().withdrawn();
        assert!(limiter.try_attempt("bob", None).unwrap().failed());
        assert!(limiter.try_attempt("bob", None).is_err());
    }

    /// An attempt that outlives its window doesn't touch the counts of the next one.
    #[test]
    fn attempts_end_in_the_window_they_started_in() {
        let limiter = LoginLimiter::new(1, Duration::from_millis(1));
        let old = limiter.try_attempt("bob", None).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        let new = loop {
            match limiter.try_attempt("bob", None) {
                Ok(new) => break new,
                Err(_) => assert!(Instant::now() < deadline, "the window never ended"),
            }
        };
        assert!(!old.failed());
        assert!(new.failed(), "the new window's own failure locks it");
    }

    /// More people than the limit sign in at the same moment with the right password: the
    /// ones over the limit wait for the first to end, and nobody is refused.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn right_attempts_beyond_the_limit_wait_their_turn() {
        let limiter = Arc::new(LoginLimiter::new(2, Duration::from_secs(60)));
        let ip: IpAddr = "10.0.0.1".parse().unwrap();
        let account = LimitKey::Account(7);
        let first = limiter.attempt("bob", Some(ip)).await.unwrap();
        let second = limiter.attempt("bob", Some(ip)).await.unwrap();
        {
            use std::future::Future;
            let mut third = std::pin::pin!(limiter.attempt("bob", Some(ip)));
            let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
            assert!(
                third.as_mut().poll(&mut cx).is_pending(),
                "it waits while two are running"
            );
            limiter.try_attempt("carol", None).unwrap().withdrawn();
            assert!(
                third.as_mut().poll(&mut cx).is_pending(),
                "another name's attempt ending doesn't let it in"
            );
        }
        let (started, mut starts) = tokio::sync::mpsc::unbounded_channel();
        let waiting: Vec<_> = (0..6)
            .map(|_| {
                let (limiter, account, started) =
                    (limiter.clone(), account.clone(), started.clone());
                tokio::spawn(async move {
                    started.send(()).unwrap();
                    let mut attempt = limiter.attempt("bob", Some(ip)).await?;
                    attempt.count_also(account.clone()).await?;
                    attempt.succeeded();
                    Ok::<(), Duration>(())
                })
            })
            .collect();
        for _ in 0..6 {
            starts.recv().await.unwrap();
        }
        first.succeeded();
        second.succeeded();
        for task in waiting {
            assert_eq!(task.await.unwrap(), Ok(()));
        }
    }

    /// Wrong attempts beyond the limit wait as well, and are refused once the limit failed.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn wrong_attempts_beyond_the_limit_are_refused() {
        let limiter = Arc::new(LoginLimiter::new(5, Duration::from_secs(60)));
        let tasks: Vec<_> = (0..32)
            .map(|_| {
                let limiter = limiter.clone();
                tokio::spawn(async move {
                    let attempt = limiter.attempt("bob", None).await.ok()?;
                    tokio::task::yield_now().await;
                    Some(attempt.failed())
                })
            })
            .collect();
        let mut results = Vec::new();
        for task in tasks {
            results.push(task.await.unwrap());
        }
        assert_eq!(results.iter().flatten().count(), 5, "{results:?}");
        assert_eq!(
            results.iter().flatten().filter(|locks| **locks).count(),
            1,
            "{results:?}"
        );
    }

    /// A name at its limit refuses the attempt there; the others keep counting it.
    #[test]
    fn a_locked_account_still_counts_the_typed_name() {
        let limiter = LoginLimiter::new(1, Duration::from_secs(60));
        let account = LimitKey::Account(7);
        let mut first = limiter.try_attempt("bob", None).unwrap();
        first.try_count_also(account.clone()).unwrap();
        assert!(first.failed());
        let mut attempt = limiter.try_attempt("bob@example.com", None).unwrap();
        assert!(attempt.try_count_also(account.clone()).is_err());
        assert!(attempt.failed());
        assert!(limiter.try_attempt("bob@example.com", None).is_err());
    }

    #[tokio::test]
    async fn sessions_authenticate_until_user_disabled() {
        let db = Db::in_memory().await.unwrap();
        let user = users::create(
            &db,
            &NewUser {
                username: "eve".into(),
                display_name: "Eve".into(),
                password_hash: "x".into(),
                role: Role::User.into(),
                library_access: LibraryAccess::Role,
                library_ids: vec![],
                email: None,
                email_verified: false,
            },
        )
        .await
        .unwrap();
        let ttl = Duration::from_secs(3600);
        let (token, _) = create_session(&db, user, "Test", "test", ttl)
            .await
            .unwrap();
        let (found, _) = authenticate(&db, &token, ttl).await.unwrap().unwrap();
        assert_eq!(found.id, user);
        assert!(authenticate(&db, "bogus", ttl).await.unwrap().is_none());

        users::update(
            &db,
            user,
            &users::UserUpdate {
                disabled: Some(true),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert!(authenticate(&db, &token, ttl).await.unwrap().is_none());
    }
}
