//! Authentication building blocks.
//!
//! * Passwords: Argon2id with the `argon2` crate defaults (19 MiB, t=2, p=1; OWASP's
//!   recommendation), hashed on the blocking pool so logins don't stall the runtime.
//! * Sessions: 256-bit random bearer tokens. The database stores only their SHA-256, so a
//!   leaked database doesn't leak usable tokens.
//! * Login throttling: per-username and per-IP failure counters with lockout.
//! * Account extras: outgoing email ([`mail`]), authenticator codes and recovery
//!   codes ([`mfa`]), passkeys ([`passkeys`]).

pub mod mail;
pub mod mfa;
pub mod passkeys;

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use argon2::Argon2;
use argon2::password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use rand::Rng;
use sha2::{Digest, Sha256};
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

pub async fn hash_password(password: String) -> Result<String, AuthError> {
    tokio::task::spawn_blocking(move || {
        let salt = SaltString::generate(&mut argon2::password_hash::rand_core::OsRng);
        Argon2::default()
            .hash_password(password.as_bytes(), &salt)
            .map(|h| h.to_string())
            .map_err(|e| AuthError::Hash(e.to_string()))
    })
    .await
    .map_err(|e| AuthError::Hash(e.to_string()))?
}

pub async fn verify_password(password: String, hash: String) -> bool {
    tokio::task::spawn_blocking(move || {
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

/// Throttles password guessing: after `max_failures` failures for a username or from an IP
/// within `window`, further attempts are refused until the window passes. Usernames are
/// compared trimmed and without case.
#[derive(Debug)]
pub struct LoginLimiter {
    max_failures: u32,
    window: Duration,
    state: Mutex<HashMap<String, (u32, Instant)>>,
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
        }
    }

    fn user_key(username: &str) -> String {
        format!("u:{}", username.trim().to_lowercase())
    }

    /// The key for an account, whichever of its names (username, email address) was typed.
    /// `#` can't appear in a username, so it never collides with one.
    pub fn account_key(user_id: i64) -> String {
        format!("#{user_id}")
    }

    fn keys(username: &str, ip: Option<IpAddr>) -> Vec<String> {
        let mut keys = vec![Self::user_key(username)];
        if let Some(ip) = ip {
            keys.push(format!("ip:{ip}"));
        }
        keys
    }

    /// `Err(retry_after)` if this login attempt must be refused.
    pub fn check(&self, username: &str, ip: Option<IpAddr>) -> Result<(), Duration> {
        let mut state = self.state.lock().expect("limiter lock");
        let now = Instant::now();
        state.retain(|_, (_, since)| now.duration_since(*since) < self.window);
        for key in Self::keys(username, ip) {
            if let Some((failures, since)) = state.get(&key)
                && *failures >= self.max_failures
            {
                return Err(self.window.saturating_sub(now.duration_since(*since)));
            }
        }
        Ok(())
    }

    /// Counts a failed attempt. `true` when it starts a lock: the name or the address
    /// reached the limit with this failure.
    pub fn record_failure(&self, username: &str, ip: Option<IpAddr>) -> bool {
        let mut state = self.state.lock().expect("limiter lock");
        let now = Instant::now();
        let mut locked = false;
        for key in Self::keys(username, ip) {
            let entry = state.entry(key).or_insert((0, now));
            entry.0 += 1;
            locked |= entry.0 == self.max_failures;
        }
        locked
    }

    pub fn record_success(&self, username: &str) {
        let mut state = self.state.lock().expect("limiter lock");
        state.remove(&Self::user_key(username));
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

    #[test]
    fn limiter_locks_out_after_failures() {
        let limiter = LoginLimiter::new(2, Duration::from_secs(60));
        let ip: IpAddr = "10.0.0.1".parse().unwrap();
        assert!(limiter.check("bob", Some(ip)).is_ok());
        assert!(!limiter.record_failure("bob", Some(ip)));
        assert!(
            limiter.record_failure(" BOB ", Some(ip)),
            "the failure that starts the lock says so"
        );
        assert!(
            !limiter.record_failure("bob", Some(ip)),
            "once, not again while it lasts"
        );
        assert!(
            limiter.check("bob", None).is_err(),
            "username locked, whatever its case or padding"
        );
        assert!(limiter.check("bob ", None).is_err());
        assert!(limiter.check("carol", Some(ip)).is_err(), "IP locked too");
        assert!(limiter.check("carol", None).is_ok());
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
