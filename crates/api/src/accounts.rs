//! Shared state for the account extras: the live sign-in policy from the settings, the
//! mailer, short-lived sign-in steps (two-step challenges, passkey ceremonies, quick
//! connect), and who the client is behind a reverse proxy.

use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::{Mutex, RwLock};
use std::time::{Duration, Instant};

use axum::http::HeaderMap;
use serde::{Deserialize, Serialize};
use truckbed_auth::LoginLimiter;
use truckbed_auth::mail::{Mailer, SmtpConfig};
use truckbed_auth::passkeys::prelude::{
    DiscoverableAuthentication, PasskeyAuthentication, PasskeyRegistration,
};
use truckbed_db::users::User;
use utoipa::ToSchema;

/// Who must use a second sign-in step.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub enum MfaRequirement {
    /// Optional for everyone.
    #[default]
    Off,
    /// Everyone whose role manages a part of the server (holds at least one permission)
    /// must set one up.
    Admins,
    /// Everyone must set one up.
    Everyone,
}

/// The sign-in rules in effect. Built from the settings at startup and replaced whenever an
/// admin saves them, so none of these need a restart.
#[derive(Debug, Clone, PartialEq)]
pub struct AccountPolicy {
    /// Anyone who can reach the server may create an account.
    pub open_signup: bool,
    /// Accounts from open sign-up see the default role's libraries (else none until someone
    /// who manages users grants some).
    pub signup_all_libraries: bool,
    /// New accounts must confirm their email address before signing in.
    pub verify_email: bool,
    /// "Forgot password?" sends reset links.
    pub password_reset: bool,
    pub require_mfa: MfaRequirement,
    /// TVs and other devices can sign in with a code approved on a signed-in device.
    pub quick_connect: bool,
    /// The address people use to reach the server, for links in emails.
    pub public_url: Option<String>,
    /// Reverse proxies whose `X-Forwarded-For` is believed.
    pub trusted_proxies: Vec<IpNet>,
    /// Networks whose playbacks are local; a playback from anywhere else is remote.
    pub local_networks: Vec<IpNet>,
    /// Outgoing mail; `None` when it isn't set up.
    pub smtp: Option<SmtpConfig>,
}

impl Default for AccountPolicy {
    fn default() -> Self {
        Self {
            open_signup: false,
            signup_all_libraries: false,
            verify_email: false,
            password_reset: false,
            require_mfa: MfaRequirement::Off,
            quick_connect: true,
            public_url: None,
            trusted_proxies: IpNet::default_trusted_proxies(),
            local_networks: IpNet::parse_all(DEFAULT_LOCAL_NETWORKS),
            smtp: None,
        }
    }
}

impl AccountPolicy {
    /// Emails with links can be sent: mail is set up and the server knows its own address.
    pub fn can_send_links(&self) -> bool {
        self.smtp.is_some() && self.public_url.is_some()
    }

    /// Reset links are offered on the sign-in page.
    pub fn password_reset_available(&self) -> bool {
        self.password_reset && self.can_send_links()
    }

    /// Sign-ups have to confirm their address (and can, because mail works).
    pub fn verification_required(&self) -> bool {
        self.verify_email && self.can_send_links()
    }

    /// The user must set up a second step before using the server.
    pub fn mfa_setup_required(&self, user: &User) -> bool {
        let applies = match self.require_mfa {
            MfaRequirement::Off => false,
            MfaRequirement::Admins => user.permissions.any(),
            MfaRequirement::Everyone => true,
        };
        applies && !user.has_mfa()
    }

    /// A playback from `address` is remote: the address isn't in `local_networks`, or isn't
    /// known.
    pub fn is_remote(&self, address: Option<IpAddr>) -> bool {
        address.is_none_or(|ip| !self.local_networks.iter().any(|net| net.contains(ip)))
    }

    /// A link into the web UI, e.g. `/reset-password?token=...`.
    pub fn link(&self, path_and_query: &str) -> Option<String> {
        let base = self.public_url.as_deref()?.trim_end_matches('/');
        Some(format!("{base}{path_and_query}"))
    }
}

/// An IP network (`10.0.0.0/8`, `fd00::/8`) or a single address.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IpNet {
    addr: IpAddr,
    prefix: u8,
}

impl IpNet {
    pub fn parse(s: &str) -> Result<Self, String> {
        let s = s.trim();
        let (addr, prefix) = match s.split_once('/') {
            Some((addr, prefix)) => (addr, Some(prefix)),
            None => (s, None),
        };
        let addr: IpAddr = addr
            .parse()
            .map_err(|_| format!("`{s}` isn't an IP address or network"))?;
        let max = if addr.is_ipv4() { 32 } else { 128 };
        let prefix = match prefix {
            Some(p) => p
                .parse::<u8>()
                .ok()
                .filter(|p| *p <= max)
                .ok_or_else(|| format!("`{s}`: the prefix must be 0-{max}"))?,
            None => max,
        };
        Ok(Self { addr, prefix })
    }

    pub fn contains(&self, ip: IpAddr) -> bool {
        let ip = match ip {
            IpAddr::V6(v6) => v6.to_ipv4_mapped().map_or(ip, IpAddr::V4),
            v4 => v4,
        };
        match (self.addr, ip) {
            (IpAddr::V4(net), IpAddr::V4(ip)) => {
                let mask = u32::MAX
                    .checked_shl(32 - u32::from(self.prefix))
                    .unwrap_or(0);
                u32::from(net) & mask == u32::from(ip) & mask
            }
            (IpAddr::V6(net), IpAddr::V6(ip)) => {
                let mask = u128::MAX
                    .checked_shl(128 - u32::from(self.prefix))
                    .unwrap_or(0);
                u128::from(net) & mask == u128::from(ip) & mask
            }
            _ => false,
        }
    }

    /// [`DEFAULT_TRUSTED_PROXIES`], parsed.
    pub fn default_trusted_proxies() -> Vec<Self> {
        Self::parse_all(DEFAULT_TRUSTED_PROXIES)
    }

    /// A built-in list of networks, parsed.
    fn parse_all(list: &[&str]) -> Vec<Self> {
        list.iter()
            .map(|s| Self::parse(s).expect("valid network"))
            .collect()
    }
}

/// The default of `server.trusted_proxies`: this machine only. A wider default (every
/// private network) would let any client on the LAN claim another address and slip past
/// the per-address throttles.
pub const DEFAULT_TRUSTED_PROXIES: &[&str] = &["127.0.0.0/8", "::1"];

/// The default of `server.local_networks`: the private IPv4 ranges, loopback, link-local and
/// IPv6 unique-local addresses. Not `100.64.0.0/10`: carriers use it as well as overlay VPNs.
pub const DEFAULT_LOCAL_NETWORKS: &[&str] = &[
    "10.0.0.0/8",
    "172.16.0.0/12",
    "192.168.0.0/16",
    "127.0.0.0/8",
    "::1",
    "169.254.0.0/16",
    "fe80::/10",
    "fc00::/7",
];

/// The client's address. `X-Forwarded-For` is followed only through trusted proxies: from
/// the right, each hop added by a trusted proxy is skipped, and the first address that
/// isn't one is the client. Without connection info (tests), the header is taken as is.
pub fn client_ip(
    headers: &HeaderMap,
    peer: Option<SocketAddr>,
    trusted: &[IpNet],
) -> Option<IpAddr> {
    let forwarded: Vec<IpAddr> = headers
        .get_all("x-forwarded-for")
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(','))
        .filter_map(|ip| ip.trim().parse().ok())
        .collect();
    let Some(peer) = peer.map(|p| p.ip()) else {
        return forwarded.first().copied();
    };
    let is_trusted = |ip: IpAddr| trusted.iter().any(|net| net.contains(ip));
    if !is_trusted(peer) {
        return Some(peer);
    }
    let mut client = peer;
    for ip in forwarded.into_iter().rev() {
        client = ip;
        if !is_trusted(ip) {
            break;
        }
    }
    Some(client)
}

/// What a pending sign-in step remembers.
pub enum Pending {
    /// Password accepted; waiting for the second step.
    Mfa {
        user_id: i64,
        device: String,
        client: String,
        /// Wrong codes so far.
        failures: u32,
    },
    /// A device showing a quick-connect code, waiting for someone to approve it.
    QuickConnect {
        code: String,
        device: String,
        client: String,
        approved_by: Option<i64>,
    },
    /// A passkey being added to an account.
    PasskeyRegistration {
        user_id: i64,
        rp_id: String,
        state: Box<PasskeyRegistration>,
    },
    /// Passwordless sign-in with a passkey the browser picks.
    PasskeyDiscoverable {
        rp_id: String,
        state: Box<DiscoverableAuthentication>,
        device: String,
        client: String,
    },
    /// A passkey as the second step after the password (`mfa` is the challenge's token).
    PasskeySecondStep {
        mfa: String,
        rp_id: String,
        state: Box<PasskeyAuthentication>,
    },
}

/// Short-lived sign-in state, in memory: a restart just means starting the step again.
/// Entries are keyed by an unguessable token and expire.
#[derive(Default)]
pub struct PendingSteps {
    entries: Mutex<HashMap<String, (Pending, Instant)>>,
}

/// More pending steps than this means someone is filling memory: refuse new ones.
const MAX_PENDING: usize = 10_000;

impl PendingSteps {
    /// Stores a step for `ttl` under a new token. `None` when full.
    pub fn insert(&self, pending: Pending, ttl: Duration) -> Option<String> {
        let mut entries = self.entries.lock().expect("pending lock");
        let now = Instant::now();
        entries.retain(|_, (_, expires)| *expires > now);
        if entries.len() >= MAX_PENDING {
            return None;
        }
        let token = truckbed_auth::new_token();
        entries.insert(token.clone(), (pending, now + ttl));
        Some(token)
    }

    /// Takes a step out: it's used up, whatever comes of the request.
    pub fn take(&self, token: &str) -> Option<Pending> {
        let mut entries = self.entries.lock().expect("pending lock");
        let (pending, expires) = entries.remove(token)?;
        (expires > Instant::now()).then_some(pending)
    }

    /// Takes a step out for as long as one request works on it: no other gets it meanwhile.
    pub fn hold(&self, token: &str) -> Option<HeldStep<'_>> {
        let mut entries = self.entries.lock().expect("pending lock");
        let (token, (pending, expires)) = entries.remove_entry(token)?;
        // Before a `HeldStep` exists: one that is dropped puts its step back, under this lock.
        if expires <= Instant::now() {
            return None;
        }
        Some(HeldStep {
            steps: self,
            token,
            pending: Some(pending),
            expires,
        })
    }

    /// Runs `f` on a live step without taking it.
    pub fn with<R>(&self, token: &str, f: impl FnOnce(&mut Pending) -> R) -> Option<R> {
        let mut entries = self.entries.lock().expect("pending lock");
        let (pending, expires) = entries.get_mut(token)?;
        if *expires <= Instant::now() {
            return None;
        }
        Some(f(pending))
    }

    /// Finds a live step by a predicate and runs `f` on it (quick-connect codes).
    pub fn find_mut<R>(
        &self,
        mut matches: impl FnMut(&Pending) -> bool,
        f: impl FnOnce(&mut Pending) -> R,
    ) -> Option<R> {
        let mut entries = self.entries.lock().expect("pending lock");
        let now = Instant::now();
        entries
            .values_mut()
            .find(|(pending, expires)| *expires > now && matches(pending))
            .map(|(pending, _)| f(pending))
    }
}

/// A step one request works on. It goes back when this is dropped, with the expiry it had, so
/// that retries never extend it: after a wrong code, and when the request ended for a reason
/// that isn't the caller's, such as a database error. Say so when it is [`used`](Self::used).
#[must_use = "a step that is dropped goes back"]
pub struct HeldStep<'a> {
    steps: &'a PendingSteps,
    token: String,
    /// `None` once it is used up.
    pending: Option<Pending>,
    expires: Instant,
}

impl HeldStep<'_> {
    /// What the step remembers; what is changed here goes back with it.
    pub fn step(&mut self) -> &mut Pending {
        self.pending.as_mut().expect("held until it is used")
    }

    /// The step is used up: it doesn't go back.
    pub fn used(mut self) {
        self.pending = None;
    }
}

impl Drop for HeldStep<'_> {
    fn drop(&mut self) {
        if let Some(pending) = self.pending.take() {
            let mut entries = self.steps.entries.lock().expect("pending lock");
            entries.insert(std::mem::take(&mut self.token), (pending, self.expires));
        }
    }
}

/// What the account extras add to the app state.
pub struct Accounts {
    pub policy: RwLock<AccountPolicy>,
    pub mailer: Mailer,
    pub pending: PendingSteps,
    /// Actions that cost something: without an account (sign-up, reset emails, new
    /// quick-connect codes) per IP, a new email address per account.
    pub action_limiter: LoginLimiter,
    /// Code guessing: second-step codes per challenge user, quick-connect codes per approver.
    pub code_limiter: LoginLimiter,
}

impl Default for Accounts {
    fn default() -> Self {
        Self::new(AccountPolicy::default(), Mailer::Smtp)
    }
}

impl Accounts {
    pub fn new(policy: AccountPolicy, mailer: Mailer) -> Self {
        Self {
            policy: RwLock::new(policy),
            mailer,
            pending: PendingSteps::default(),
            action_limiter: LoginLimiter::new(10, Duration::from_secs(15 * 60)),
            code_limiter: LoginLimiter::new(5, Duration::from_secs(5 * 60)),
        }
    }

    /// The policy in effect now.
    pub fn policy(&self) -> AccountPolicy {
        self.policy.read().expect("policy lock").clone()
    }

    pub fn set_policy(&self, policy: AccountPolicy) {
        *self.policy.write().expect("policy lock") = policy;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_held_step_goes_back_as_it_was_left_until_it_is_used() {
        let steps = PendingSteps::default();
        let mfa = Pending::Mfa {
            user_id: 1,
            device: "d".into(),
            client: "c".into(),
            failures: 0,
        };
        let token = steps.insert(mfa, Duration::from_secs(60)).unwrap();
        let mut held = steps.hold(&token).unwrap();
        assert!(steps.hold(&token).is_none(), "held by one at a time");
        let expires = held.expires;
        if let Pending::Mfa { failures, .. } = held.step() {
            *failures += 1;
        }
        drop(held);
        let mut held = steps.hold(&token).unwrap();
        assert!(matches!(held.step(), Pending::Mfa { failures: 1, .. }));
        assert_eq!(held.expires, expires, "a retry doesn't extend the step");
        held.used();
        assert!(steps.hold(&token).is_none(), "used up");
    }

    /// A step that ran out isn't held, and asking for it leaves the other steps reachable: the
    /// request that asks must not wait for a lock it holds itself.
    #[test]
    fn a_step_that_ran_out_is_not_held() {
        let steps = std::sync::Arc::new(PendingSteps::default());
        let mfa = || Pending::Mfa {
            user_id: 1,
            device: "d".into(),
            client: "c".into(),
            failures: 0,
        };
        let token = steps.insert(mfa(), Duration::ZERO).unwrap();
        let (answer, answered) = std::sync::mpsc::channel();
        let asked = steps.clone();
        std::thread::spawn(move || {
            let held = asked.hold(&token).is_some();
            let _ = answer.send(held);
        });
        let held = answered
            .recv_timeout(Duration::from_secs(10))
            .expect("asking for a step that ran out never came back");
        assert!(!held, "ran out");
        assert!(steps.insert(mfa(), Duration::from_secs(60)).is_some());
    }

    #[test]
    fn networks() {
        let net = IpNet::parse("192.168.0.0/16").unwrap();
        assert!(net.contains("192.168.4.5".parse().unwrap()));
        assert!(!net.contains("192.169.0.1".parse().unwrap()));
        assert!(
            net.contains("::ffff:192.168.1.1".parse().unwrap()),
            "IPv4-mapped IPv6"
        );
        let one = IpNet::parse("10.1.2.3").unwrap();
        assert!(one.contains("10.1.2.3".parse().unwrap()));
        assert!(!one.contains("10.1.2.4".parse().unwrap()));
        assert!(
            IpNet::parse("fc00::/7")
                .unwrap()
                .contains("fd12::1".parse().unwrap())
        );
        assert!(
            IpNet::parse("0.0.0.0/0")
                .unwrap()
                .contains("8.8.8.8".parse().unwrap())
        );
        for bad in ["", "10.0.0.0/33", "nope", "::/129"] {
            assert!(IpNet::parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn private_addresses_are_local_by_default() {
        let policy = AccountPolicy::default();
        for local in [
            "10.1.2.3",
            "172.16.0.1",
            "172.31.255.254",
            "192.168.1.20",
            "127.0.0.1",
            "::1",
            "169.254.3.4",
            "fe80::1",
            "fd12:3456::1",
            "::ffff:192.168.1.1",
        ] {
            assert!(!policy.is_remote(Some(local.parse().unwrap())), "{local}");
        }
        for remote in ["8.8.8.8", "172.32.0.1", "100.64.0.1", "2001:db8::1"] {
            assert!(policy.is_remote(Some(remote.parse().unwrap())), "{remote}");
        }
        assert!(policy.is_remote(None), "an unknown address is remote");
        let vpn = AccountPolicy {
            local_networks: vec![IpNet::parse("100.64.0.0/10").unwrap()],
            ..AccountPolicy::default()
        };
        assert!(!vpn.is_remote(Some("100.100.1.1".parse().unwrap())));
        assert!(vpn.is_remote(Some("192.168.1.1".parse().unwrap())));
    }

    #[test]
    fn forwarded_for_only_through_trusted_proxies() {
        let trusted = vec![IpNet::parse("10.0.0.0/8").unwrap()];
        let mut headers = HeaderMap::new();
        headers.insert(
            "x-forwarded-for",
            "1.2.3.4, 9.9.9.9, 10.0.0.2".parse().unwrap(),
        );
        let proxy: SocketAddr = "10.0.0.1:5000".parse().unwrap();
        let stranger: SocketAddr = "8.8.8.8:5000".parse().unwrap();
        assert_eq!(
            client_ip(&headers, Some(proxy), &trusted),
            Some("9.9.9.9".parse().unwrap()),
            "the first untrusted hop from the right, not the spoofable leftmost"
        );
        assert_eq!(
            client_ip(&headers, Some(stranger), &trusted),
            Some("8.8.8.8".parse().unwrap()),
            "an untrusted peer can't claim another address"
        );
        assert_eq!(
            client_ip(&HeaderMap::new(), Some(proxy), &trusted),
            Some("10.0.0.1".parse().unwrap())
        );
        assert_eq!(client_ip(&headers, Some(proxy), &[]), Some(proxy.ip()));
        assert_eq!(
            client_ip(&headers, Some(proxy), &IpNet::default_trusted_proxies()),
            Some(proxy.ip()),
            "a private address isn't a proxy unless the admin says so"
        );
        let local: SocketAddr = "127.0.0.1:5000".parse().unwrap();
        headers.insert("x-forwarded-for", "1.2.3.4".parse().unwrap());
        assert_eq!(
            client_ip(&headers, Some(local), &IpNet::default_trusted_proxies()),
            Some("1.2.3.4".parse().unwrap()),
            "a proxy on this machine is trusted by default"
        );
    }

    #[test]
    fn pending_steps_expire_and_are_taken_once() {
        let steps = PendingSteps::default();
        let pending = || Pending::Mfa {
            user_id: 1,
            device: "TV".into(),
            client: "web".into(),
            failures: 0,
        };
        let token = steps.insert(pending(), Duration::from_secs(60)).unwrap();
        assert!(steps.with(&token, |_| ()).is_some());
        assert!(steps.take(&token).is_some());
        assert!(steps.take(&token).is_none(), "taken once");
        let gone = steps.insert(pending(), Duration::ZERO).unwrap();
        assert!(steps.take(&gone).is_none(), "expired");
    }
}
