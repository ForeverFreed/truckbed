//! Delivery: a bounded queue served by one worker task, a few retries, a guard against
//! bursts of the same notification, and each destination's health for the problems list.
//!
//! * **Queue:** [`QUEUE`] notifications wait at most; when it's full the oldest is dropped
//!   (and counted), so whatever causes notifications is never held up.
//! * **Worker:** up to [`CONCURRENCY`] deliveries at once, one per destination at a time, so
//!   a destination that's down and retrying doesn't hold up the others.
//! * **Retries:** after a network error, a `429` (its `Retry-After` honored, up to
//!   [`Options::retry_after_cap`]) or a `5xx`, after each delay in [`Options::backoff`].
//!   Any other answer is final. An email is tried again unless the mail server refused it
//!   for good.
//! * **Burst guard:** the same title and text to the same destination is sent once per
//!   [`Options::burst_window`]; repeats in the window are dropped. It is checked when a
//!   notification is queued.
//! * **Health:** a notification that couldn't be delivered marks its destination failing
//!   until one is delivered, or the destination is changed, turned off or deleted
//!   ([`Engine::forget`]).
//!
//! Time comes from a [`Clock`], so tests run the retries and the burst window without
//! waiting.

use std::collections::{HashMap, HashSet, VecDeque};
use std::hash::{Hash, Hasher};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use futures::future::BoxFuture;
use tokio::sync::{Notify, watch};
use tokio::task::JoinSet;
use truckbed_auth::mail::{MailError, Mailer, OutgoingEmail, SmtpConfig};
use truckbed_db::notifications::Destination;

use crate::format::{self, Endpoints, HttpRequest, Request};
use crate::message::Message;

/// Notifications waiting at most.
pub const QUEUE: usize = 256;
/// Deliveries at once.
pub const CONCURRENCY: usize = 4;
/// Bytes of a service's answer read, for its error message.
const MAX_ANSWER: usize = 4096;
/// Deliveries still running when the server stops get this long to finish.
pub const STOP_GRACE: Duration = Duration::from_secs(3);

/// How deliveries are paced.
#[derive(Debug, Clone, PartialEq)]
pub struct Options {
    /// The waits between attempts: one retry per entry.
    pub backoff: Vec<Duration>,
    /// The longest `Retry-After` honored.
    pub retry_after_cap: Duration,
    /// Identical notifications to one destination are sent once per this window.
    pub burst_window: Duration,
    pub endpoints: Endpoints,
    /// The server's name, which signs emails.
    pub server_name: String,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            backoff: vec![
                Duration::from_secs(2),
                Duration::from_secs(10),
                Duration::from_secs(30),
            ],
            retry_after_cap: Duration::from_secs(60),
            burst_window: Duration::from_secs(5 * 60),
            endpoints: Endpoints::default(),
            server_name: "TruckBed".into(),
        }
    }
}

/// Monotonic time and sleeping, swappable in tests.
pub trait Clock: Send + Sync {
    /// Time since some fixed moment.
    fn now(&self) -> Duration;
    fn sleep(&self, duration: Duration) -> BoxFuture<'static, ()>;
}

/// The runtime's clock.
pub struct SystemClock(std::time::Instant);

impl Default for SystemClock {
    fn default() -> Self {
        Self(std::time::Instant::now())
    }
}

impl Clock for SystemClock {
    fn now(&self) -> Duration {
        self.0.elapsed()
    }

    fn sleep(&self, duration: Duration) -> BoxFuture<'static, ()> {
        Box::pin(tokio::time::sleep(duration))
    }
}

/// What a service answered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Answer {
    pub status: u16,
    /// `Retry-After`, in seconds.
    pub retry_after: Option<Duration>,
    /// Where a redirect that wasn't followed points.
    pub moved_to: Option<reqwest::Url>,
    /// The start of the body.
    pub body: String,
}

impl Answer {
    /// What went wrong, for an answer that isn't a success. A redirect is named by the
    /// service it points at, never by its full address, which may carry a token.
    fn error(&self, asked: &str) -> String {
        let Some(moved_to) = &self.moved_to else {
            return format::service_error(self.status, &self.body);
        };
        let status = self.status;
        let origin = moved_to.origin();
        let to = origin.ascii_serialization();
        if reqwest::Url::parse(asked).is_ok_and(|asked| asked.origin() == origin) {
            format!("HTTP {status}: the service moved to another address on {to}: use that one")
        } else {
            format!("HTTP {status}: the service moved to {to}: use the address there")
        }
    }
}

/// A failed email: `retry` for a server that didn't answer or refused for now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EmailFailure {
    pub retry: bool,
    pub message: String,
}

/// Sends requests: HTTP and the server's own email. Swappable in tests.
#[async_trait::async_trait]
pub trait Transport: Send + Sync {
    /// `Err`: no answer (connection, timeout), with why.
    async fn post(&self, request: &HttpRequest) -> Result<Answer, String>;
    async fn email(
        &self,
        smtp: Option<&SmtpConfig>,
        email: OutgoingEmail,
    ) -> Result<(), EmailFailure>;
}

/// The real transport: `reqwest` with timeouts and a bounded read of the answer; email
/// through the server's mailer. Only a `307` and a `308` are followed, to `http` and `https`
/// URLs: any other redirect turns the `POST` into a `GET` without the notification.
pub struct HttpTransport {
    client: reqwest::Client,
    mailer: Mailer,
}

impl HttpTransport {
    pub fn new(mailer: Mailer) -> Self {
        let redirects = reqwest::redirect::Policy::custom(|attempt| {
            let keeps_the_post = matches!(attempt.status().as_u16(), 307 | 308);
            if !keeps_the_post
                || attempt.previous().len() >= 3
                || !matches!(attempt.url().scheme(), "http" | "https")
            {
                attempt.stop()
            } else {
                attempt.follow()
            }
        });
        let client = reqwest::Client::builder()
            .user_agent(concat!("TruckBed/", env!("CARGO_PKG_VERSION")))
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(20))
            .redirect(redirects)
            .build()
            .unwrap_or_default();
        Self { client, mailer }
    }
}

#[async_trait::async_trait]
impl Transport for HttpTransport {
    async fn post(&self, request: &HttpRequest) -> Result<Answer, String> {
        let mut builder = self.client.post(&request.url).json(&request.body);
        for (name, value) in &request.headers {
            builder = builder.header(*name, value);
        }
        let mut response = builder.send().await.map_err(net_error)?;
        let status = response.status().as_u16();
        let retry_after = response
            .headers()
            .get(reqwest::header::RETRY_AFTER)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.trim().parse::<u64>().ok())
            .map(Duration::from_secs);
        let moved_to = response
            .headers()
            .get(reqwest::header::LOCATION)
            .filter(|_| matches!(status, 301..=303))
            .and_then(|v| v.to_str().ok())
            .and_then(|v| response.url().join(v).ok())
            .filter(|url| matches!(url.scheme(), "http" | "https"));
        let mut body = Vec::new();
        while body.len() < MAX_ANSWER {
            match response.chunk().await {
                Ok(Some(chunk)) => body.extend_from_slice(&chunk),
                // The status is what counts; an unreadable body just says less.
                Ok(None) | Err(_) => break,
            }
        }
        body.truncate(MAX_ANSWER);
        Ok(Answer {
            status,
            retry_after,
            moved_to,
            body: String::from_utf8_lossy(&body).into_owned(),
        })
    }

    async fn email(
        &self,
        smtp: Option<&SmtpConfig>,
        email: OutgoingEmail,
    ) -> Result<(), EmailFailure> {
        self.mailer
            .send(smtp, email)
            .await
            .map_err(|e| EmailFailure {
                retry: matches!(e, MailError::Send(_)),
                message: e.to_string(),
            })
    }
}

/// Why a request got no answer, without its URL.
fn net_error(e: reqwest::Error) -> String {
    if e.is_timeout() {
        return "the service didn't answer in time".into();
    }
    let e = e.without_url();
    let mut message = e.to_string();
    let mut source = std::error::Error::source(&e);
    while let Some(cause) = source {
        message.push_str(": ");
        message.push_str(&cause.to_string());
        source = cause.source();
    }
    message
}

/// Where the server's email settings come from, read at each delivery (they can change while
/// the server runs).
pub type SmtpSource = Arc<dyn Fn() -> Option<SmtpConfig> + Send + Sync>;

/// A destination whose last notification couldn't be delivered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failing {
    pub destination_id: i64,
    pub name: String,
    /// Why, without the destination's secret.
    pub error: String,
}

struct Job {
    destination: Destination,
    message: Message,
    /// The destination's [`Engine::forget`] count when queued: results of jobs from before
    /// a change don't count towards its health.
    epoch: u64,
}

#[derive(Default)]
struct State {
    queue: VecDeque<Job>,
    /// When each recent notification was queued, by destination and content.
    recent: HashMap<(i64, u64), Duration>,
    failing: HashMap<i64, Failing>,
    epochs: HashMap<i64, u64>,
}

/// The queue, the worker's work and each destination's health.
pub struct Engine {
    state: Mutex<State>,
    wake: Notify,
    dropped: AtomicU64,
    suppressed: AtomicU64,
    transport: Arc<dyn Transport>,
    clock: Arc<dyn Clock>,
    smtp: Mutex<Option<SmtpSource>>,
    options: Options,
}

/// How one attempt went.
enum Attempt {
    Sent,
    Retry {
        after: Option<Duration>,
        error: String,
    },
    Failed(String),
}

impl Engine {
    pub fn new(transport: Arc<dyn Transport>, clock: Arc<dyn Clock>, options: Options) -> Self {
        Self {
            state: Mutex::new(State::default()),
            wake: Notify::new(),
            dropped: AtomicU64::new(0),
            suppressed: AtomicU64::new(0),
            transport,
            clock,
            smtp: Mutex::new(None),
            options,
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn set_smtp(&self, smtp: SmtpSource) {
        *self.smtp.lock().unwrap_or_else(|e| e.into_inner()) = Some(smtp);
    }

    fn smtp_config(&self) -> Option<SmtpConfig> {
        let source = self.smtp.lock().unwrap_or_else(|e| e.into_inner()).clone();
        source.and_then(|f| f())
    }

    /// Queues a notification, unless the same one went to this destination within the burst
    /// window. A full queue drops its oldest.
    pub fn enqueue(&self, destination: Destination, message: Message) {
        let now = self.clock.now();
        let window = self.options.burst_window;
        let key = (destination.id, fingerprint(&message));
        {
            let mut state = self.state();
            state
                .recent
                .retain(|_, at| now.saturating_sub(*at) < window);
            if state.recent.contains_key(&key) {
                self.suppressed.fetch_add(1, Ordering::Relaxed);
                tracing::debug!(
                    destination = destination.name,
                    "repeated notification dropped"
                );
                return;
            }
            state.recent.insert(key, now);
            let epoch = state.epochs.get(&destination.id).copied().unwrap_or(0);
            if state.queue.len() >= QUEUE {
                state.queue.pop_front();
                let dropped = self.dropped.fetch_add(1, Ordering::Relaxed) + 1;
                tracing::warn!(dropped, "notification queue full: the oldest was dropped");
            }
            state.queue.push_back(Job {
                destination,
                message,
                epoch,
            });
        }
        self.wake.notify_one();
    }

    /// Notifications dropped because the queue was full.
    pub fn dropped(&self) -> u64 {
        self.dropped.load(Ordering::Relaxed)
    }

    /// Repeats dropped by the burst guard.
    pub fn suppressed(&self) -> u64 {
        self.suppressed.load(Ordering::Relaxed)
    }

    /// Notifications waiting.
    pub fn queued(&self) -> usize {
        self.state().queue.len()
    }

    /// Destinations whose last notification failed, by id.
    pub fn failing(&self) -> Vec<Failing> {
        let mut out: Vec<Failing> = self.state().failing.values().cloned().collect();
        out.sort_by_key(|f| f.destination_id);
        out
    }

    pub fn failure(&self, destination_id: i64) -> Option<Failing> {
        self.state().failing.get(&destination_id).cloned()
    }

    /// The destination changed, was turned off or deleted: its queued notifications go,
    /// it isn't failing any more, and what's in flight for it no longer counts.
    pub fn forget(&self, destination_id: i64) {
        let mut state = self.state();
        state
            .queue
            .retain(|job| job.destination.id != destination_id);
        state.failing.remove(&destination_id);
        *state.epochs.entry(destination_id).or_default() += 1;
    }

    /// The first queued job whose destination has nothing in flight.
    fn take(&self, busy: &HashSet<i64>) -> Option<Job> {
        let mut state = self.state();
        let index = state
            .queue
            .iter()
            .position(|job| !busy.contains(&job.destination.id))?;
        state.queue.remove(index)
    }

    /// Sends one message once, now: the Send test button. A success clears the destination's
    /// failure.
    pub async fn send_now(
        &self,
        destination: &Destination,
        message: &Message,
    ) -> Result<(), String> {
        let result = match self.attempt(destination, message).await {
            Attempt::Sent => Ok(()),
            Attempt::Retry { error, .. } | Attempt::Failed(error) => Err(error),
        };
        if result.is_ok() {
            self.state().failing.remove(&destination.id);
        }
        result.map_err(|e| format::redact(&e, destination.secret.as_deref()))
    }

    /// One try. Errors may still hold the secret; callers redact.
    async fn attempt(&self, destination: &Destination, message: &Message) -> Attempt {
        let request = match format::build(
            destination,
            message,
            &self.options.endpoints,
            &self.options.server_name,
        ) {
            Ok(request) => request,
            Err(e) => return Attempt::Failed(e),
        };
        match request {
            Request::Http(request) => match self.transport.post(&request).await {
                Ok(answer) if (200..300).contains(&answer.status) => Attempt::Sent,
                Ok(answer) if answer.status == 429 || answer.status >= 500 => Attempt::Retry {
                    after: answer
                        .retry_after
                        .map(|d| d.min(self.options.retry_after_cap)),
                    error: answer.error(&request.url),
                },
                Ok(answer) => Attempt::Failed(answer.error(&request.url)),
                Err(e) => Attempt::Retry {
                    after: None,
                    error: e,
                },
            },
            Request::Email(email) => {
                let smtp = self.smtp_config();
                match self.transport.email(smtp.as_ref(), email).await {
                    Ok(()) => Attempt::Sent,
                    Err(EmailFailure {
                        retry: true,
                        message,
                    }) => Attempt::Retry {
                        after: None,
                        error: message,
                    },
                    Err(EmailFailure { message, .. }) => Attempt::Failed(message),
                }
            }
        }
    }

    /// Delivers one queued notification, with its retries, and records how it went.
    async fn deliver(&self, job: Job) {
        let Job {
            destination,
            message,
            epoch,
        } = job;
        let mut waits = self.options.backoff.iter();
        let error = loop {
            match self.attempt(&destination, &message).await {
                Attempt::Sent => break None,
                Attempt::Failed(error) => break Some(error),
                Attempt::Retry { after, error } => match waits.next() {
                    Some(wait) => self.clock.sleep(after.unwrap_or(*wait)).await,
                    None => break Some(error),
                },
            }
        };
        let mut state = self.state();
        if state.epochs.get(&destination.id).copied().unwrap_or(0) != epoch {
            return;
        }
        match error {
            None => {
                state.failing.remove(&destination.id);
            }
            Some(error) => {
                let error = format::redact(&error, destination.secret.as_deref());
                tracing::warn!(
                    destination = destination.name,
                    kind = %destination.kind,
                    "notification not delivered: {error}"
                );
                state.failing.insert(
                    destination.id,
                    Failing {
                        destination_id: destination.id,
                        name: destination.name.clone(),
                        error,
                    },
                );
            }
        }
    }

    /// The worker: runs until `stop` turns `true`, then gives deliveries in flight
    /// [`STOP_GRACE`] and drops the rest.
    pub async fn run(self: Arc<Self>, mut stop: watch::Receiver<bool>) {
        let mut tasks: JoinSet<()> = JoinSet::new();
        let mut running: HashMap<tokio::task::Id, i64> = HashMap::new();
        loop {
            while tasks.len() < CONCURRENCY {
                let busy: HashSet<i64> = running.values().copied().collect();
                let Some(job) = self.take(&busy) else { break };
                let destination = job.destination.id;
                let engine = self.clone();
                let handle = tasks.spawn(async move { engine.deliver(job).await });
                running.insert(handle.id(), destination);
            }
            tokio::select! {
                biased;
                _ = stop.wait_for(|stop| *stop) => break,
                Some(done) = tasks.join_next_with_id(), if !tasks.is_empty() => {
                    let id = match done {
                        Ok((id, ())) => id,
                        Err(e) => e.id(),
                    };
                    running.remove(&id);
                }
                () = self.wake.notified() => {}
            }
        }
        let left = self.queued();
        if tokio::time::timeout(STOP_GRACE, async {
            while tasks.join_next().await.is_some() {}
        })
        .await
        .is_err()
        {
            tracing::warn!("notifications still being delivered were abandoned");
        }
        tasks.abort_all();
        if left > 0 {
            tracing::info!(
                left,
                "the server stopped before these notifications were sent"
            );
        }
    }
}

/// Identifies a notification's content for the burst guard.
fn fingerprint(message: &Message) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    message.event.map(|e| e.as_str()).hash(&mut hasher);
    message.title.hash(&mut hasher);
    message.text.hash(&mut hasher);
    hasher.finish()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Map;
    use std::sync::atomic::AtomicUsize;
    use truckbed_core::model::{DestinationKind, NotificationEvent};

    /// Time that moves only when something sleeps: sleeping returns at once and moves it on.
    #[derive(Default)]
    struct FakeClock {
        now: Mutex<Duration>,
        slept: Mutex<Vec<Duration>>,
    }

    impl FakeClock {
        fn advance(&self, by: Duration) {
            *self.now.lock().unwrap() += by;
        }
        fn slept(&self) -> Vec<Duration> {
            self.slept.lock().unwrap().clone()
        }
    }

    impl Clock for FakeClock {
        fn now(&self) -> Duration {
            *self.now.lock().unwrap()
        }
        fn sleep(&self, duration: Duration) -> BoxFuture<'static, ()> {
            self.slept.lock().unwrap().push(duration);
            self.advance(duration);
            Box::pin(std::future::ready(()))
        }
    }

    /// Answers from a script, one per request (the last one repeats), and keeps what it got.
    struct FakeTransport {
        answers: Mutex<VecDeque<Result<Answer, String>>>,
        last: Mutex<Option<Result<Answer, String>>>,
        posted: Mutex<Vec<HttpRequest>>,
        emails: Mutex<Vec<(Option<SmtpConfig>, OutgoingEmail)>>,
        /// Deliveries wait for a permit; a test holds them all to keep deliveries in flight.
        gate: tokio::sync::Semaphore,
        in_flight: AtomicUsize,
        max_in_flight: AtomicUsize,
        /// Deliveries in flight per URL, and the most there ever were for one.
        per_url: Mutex<HashMap<String, usize>>,
        max_per_url: AtomicUsize,
    }

    const GATE: u32 = 1000;

    impl FakeTransport {
        fn new(answers: Vec<Result<Answer, String>>) -> Arc<Self> {
            Arc::new(Self {
                answers: Mutex::new(answers.into()),
                last: Mutex::new(None),
                posted: Mutex::new(Vec::new()),
                emails: Mutex::new(Vec::new()),
                gate: tokio::sync::Semaphore::new(GATE as usize),
                in_flight: AtomicUsize::new(0),
                max_in_flight: AtomicUsize::new(0),
                per_url: Mutex::new(HashMap::new()),
                max_per_url: AtomicUsize::new(0),
            })
        }
        fn posted(&self) -> Vec<HttpRequest> {
            self.posted.lock().unwrap().clone()
        }
    }

    fn ok() -> Result<Answer, String> {
        status(200)
    }

    fn status(status: u16) -> Result<Answer, String> {
        Ok(Answer {
            status,
            retry_after: None,
            moved_to: None,
            body: String::new(),
        })
    }

    #[async_trait::async_trait]
    impl Transport for FakeTransport {
        async fn post(&self, request: &HttpRequest) -> Result<Answer, String> {
            let now = self.in_flight.fetch_add(1, Ordering::SeqCst) + 1;
            self.max_in_flight.fetch_max(now, Ordering::SeqCst);
            {
                let mut per_url = self.per_url.lock().unwrap();
                let n = per_url.entry(request.url.clone()).or_default();
                *n += 1;
                self.max_per_url.fetch_max(*n, Ordering::SeqCst);
            }
            let _permit = self.gate.acquire().await;
            *self.per_url.lock().unwrap().get_mut(&request.url).unwrap() -= 1;
            self.posted.lock().unwrap().push(request.clone());
            let next = self.answers.lock().unwrap().pop_front();
            let answer = match next {
                Some(answer) => {
                    *self.last.lock().unwrap() = Some(answer.clone());
                    answer
                }
                None => self.last.lock().unwrap().clone().unwrap_or_else(ok),
            };
            self.in_flight.fetch_sub(1, Ordering::SeqCst);
            answer
        }

        async fn email(
            &self,
            smtp: Option<&SmtpConfig>,
            email: OutgoingEmail,
        ) -> Result<(), EmailFailure> {
            self.emails.lock().unwrap().push((smtp.cloned(), email));
            match smtp {
                Some(_) => Ok(()),
                None => Err(EmailFailure {
                    retry: false,
                    message: "email isn't set up on this server".into(),
                }),
            }
        }
    }

    fn webhook(id: i64, url: &str) -> Destination {
        Destination {
            id,
            name: format!("Hook {id}"),
            kind: DestinationKind::Webhook,
            enabled: true,
            events: vec![NotificationEvent::SignUp],
            server_url: None,
            topic: None,
            chat_id: None,
            email: None,
            secret: Some(url.into()),
            created_at: 0,
            updated_at: 0,
        }
    }

    fn message(text: &str) -> Message {
        Message {
            event: Some(NotificationEvent::SignInLockout),
            title: "Sign-in locked".into(),
            text: text.into(),
            time: 0,
            fields: Map::new(),
        }
    }

    fn engine(transport: Arc<FakeTransport>, clock: Arc<FakeClock>) -> Arc<Engine> {
        Arc::new(Engine::new(transport, clock, Options::default()))
    }

    /// Runs queued jobs one after another, as the worker would.
    async fn drain(engine: &Engine) {
        while let Some(job) = engine.take(&HashSet::new()) {
            engine.deliver(job).await;
        }
    }

    const URL: &str = "https://hooks.example.com/hook/sekret-token-123";

    #[tokio::test]
    async fn network_errors_429_and_5xx_are_retried_with_backoff() {
        let clock = Arc::new(FakeClock::default());
        let transport = FakeTransport::new(vec![
            Err("connection refused".into()),
            Ok(Answer {
                status: 429,
                retry_after: Some(Duration::from_secs(7)),
                moved_to: None,
                body: String::new(),
            }),
            status(503),
            ok(),
        ]);
        let engine = engine(transport.clone(), clock.clone());
        engine.enqueue(webhook(1, URL), message("a"));
        drain(&engine).await;
        assert_eq!(transport.posted().len(), 4);
        // The backoff's first wait, Retry-After instead of the second, then the third.
        assert_eq!(
            clock.slept(),
            [
                Duration::from_secs(2),
                Duration::from_secs(7),
                Duration::from_secs(30)
            ]
        );
        assert!(engine.failing().is_empty());
    }

    #[tokio::test]
    async fn retry_after_is_capped() {
        let clock = Arc::new(FakeClock::default());
        let transport = FakeTransport::new(vec![
            Ok(Answer {
                status: 429,
                retry_after: Some(Duration::from_secs(3600)),
                moved_to: None,
                body: String::new(),
            }),
            ok(),
        ]);
        let engine = engine(transport, clock.clone());
        engine.enqueue(webhook(1, URL), message("a"));
        drain(&engine).await;
        assert_eq!(clock.slept(), [Duration::from_secs(60)]);
    }

    #[tokio::test]
    async fn other_4xx_answers_are_final_and_mark_the_destination_failing() {
        let clock = Arc::new(FakeClock::default());
        let transport = FakeTransport::new(vec![Ok(Answer {
            status: 404,
            retry_after: None,
            moved_to: None,
            body: r#"{"message": "Unknown Webhook sekret-token-123"}"#.into(),
        })]);
        let engine = engine(transport.clone(), clock.clone());
        engine.enqueue(webhook(1, URL), message("a"));
        drain(&engine).await;
        assert_eq!(transport.posted().len(), 1, "no retry");
        assert!(clock.slept().is_empty());
        assert_eq!(
            engine.failing(),
            [Failing {
                destination_id: 1,
                name: "Hook 1".into(),
                error: "HTTP 404: Unknown Webhook [redacted]".into(),
            }],
            "the secret is never shown"
        );
    }

    #[tokio::test]
    async fn retries_run_out_and_a_later_success_clears_the_failure() {
        let clock = Arc::new(FakeClock::default());
        let transport = FakeTransport::new(vec![
            status(500),
            status(500),
            status(500),
            status(502),
            ok(),
        ]);
        let engine = engine(transport.clone(), clock.clone());
        engine.enqueue(webhook(1, URL), message("a"));
        drain(&engine).await;
        assert_eq!(transport.posted().len(), 4, "one try and three retries");
        assert_eq!(engine.failure(1).unwrap().error, "HTTP 502");
        engine.enqueue(webhook(1, URL), message("b"));
        drain(&engine).await;
        assert!(engine.failing().is_empty());
    }

    #[tokio::test]
    async fn changing_a_destination_clears_its_failure_and_its_queue() {
        let clock = Arc::new(FakeClock::default());
        let transport = FakeTransport::new(vec![status(400)]);
        let engine = engine(transport.clone(), clock);
        engine.enqueue(webhook(1, URL), message("a"));
        drain(&engine).await;
        assert!(engine.failure(1).is_some());
        engine.enqueue(webhook(1, URL), message("b"));
        engine.enqueue(webhook(2, URL), message("c"));
        engine.forget(1);
        assert!(engine.failing().is_empty());
        assert_eq!(engine.queued(), 1, "only the other destination's");

        // A delivery that was in flight when it changed doesn't mark it again.
        engine.enqueue(webhook(1, URL), message("d"));
        let job = engine.take(&HashSet::from([2])).unwrap();
        engine.forget(1);
        engine.deliver(job).await;
        assert!(engine.failure(1).is_none());
    }

    #[tokio::test]
    async fn identical_notifications_are_sent_once_per_window() {
        let clock = Arc::new(FakeClock::default());
        let transport = FakeTransport::new(vec![]);
        let engine = engine(transport.clone(), clock.clone());
        for _ in 0..20 {
            engine.enqueue(webhook(1, URL), message("attack from 10.0.0.9"));
        }
        // Another destination, or other words, aren't repeats.
        engine.enqueue(webhook(2, URL), message("attack from 10.0.0.9"));
        engine.enqueue(webhook(1, URL), message("attack from 10.0.0.10"));
        assert_eq!(engine.queued(), 3);
        assert_eq!(engine.suppressed(), 19);
        clock.advance(Duration::from_secs(299));
        engine.enqueue(webhook(1, URL), message("attack from 10.0.0.9"));
        assert_eq!(engine.queued(), 3, "still within the window");
        clock.advance(Duration::from_secs(1));
        engine.enqueue(webhook(1, URL), message("attack from 10.0.0.9"));
        assert_eq!(engine.queued(), 4, "the window has passed");
        drain(&engine).await;
        assert_eq!(transport.posted().len(), 4);
    }

    #[tokio::test]
    async fn a_full_queue_drops_its_oldest() {
        let clock = Arc::new(FakeClock::default());
        let transport = FakeTransport::new(vec![]);
        let engine = engine(transport.clone(), clock);
        for n in 0..QUEUE + 3 {
            engine.enqueue(webhook(1, URL), message(&format!("n{n}")));
        }
        assert_eq!(engine.queued(), QUEUE);
        assert_eq!(engine.dropped(), 3);
        let first = engine.take(&HashSet::new()).unwrap();
        assert_eq!(first.message.text, "n3");
    }

    #[tokio::test]
    async fn email_uses_the_servers_settings_when_it_sends() {
        let clock = Arc::new(FakeClock::default());
        let transport = FakeTransport::new(vec![]);
        let engine = engine(transport.clone(), clock.clone());
        let mut d = webhook(1, URL);
        d.kind = DestinationKind::Email;
        d.secret = None;
        d.email = Some("owner@example.com".into());
        // Not set up: final at once.
        engine.enqueue(d.clone(), message("a"));
        drain(&engine).await;
        assert_eq!(
            engine.failure(1).unwrap().error,
            "email isn't set up on this server"
        );
        assert!(clock.slept().is_empty());
        let smtp = SmtpConfig {
            host: "mail.example.com".into(),
            port: 587,
            security: truckbed_auth::mail::SmtpSecurity::StartTls,
            username: None,
            password: None,
            from: "TruckBed <tb@example.com>".into(),
        };
        let source = smtp.clone();
        engine.set_smtp(Arc::new(move || Some(source.clone())));
        engine.enqueue(d, message("b"));
        drain(&engine).await;
        assert!(engine.failure(1).is_none());
        let emails = transport.emails.lock().unwrap().clone();
        assert_eq!(emails.len(), 2);
        assert_eq!(emails[1].0.as_ref(), Some(&smtp));
        assert_eq!(emails[1].1.to, "owner@example.com");
    }

    #[tokio::test]
    async fn send_now_tries_once_and_reports_the_services_words() {
        let clock = Arc::new(FakeClock::default());
        let transport = FakeTransport::new(vec![status(503), ok()]);
        let engine = engine(transport.clone(), clock.clone());
        let d = webhook(1, URL);
        assert_eq!(
            engine.send_now(&d, &message("t")).await,
            Err("HTTP 503".into())
        );
        assert!(clock.slept().is_empty(), "no retries for a test");
        assert!(
            engine.failure(1).is_none(),
            "a test doesn't mark it failing"
        );
        assert_eq!(engine.send_now(&d, &message("t")).await, Ok(()));
    }

    #[tokio::test]
    async fn the_worker_keeps_one_delivery_per_destination_and_stops_when_told() {
        let clock = Arc::new(FakeClock::default());
        let transport = FakeTransport::new(vec![]);
        // Every delivery waits until the gate opens.
        let held = transport.gate.acquire_many(GATE).await.unwrap();
        let engine = engine(transport.clone(), clock);
        let (stop, stopped) = watch::channel(false);
        let worker = tokio::spawn(engine.clone().run(stopped));
        let url = |id: i64| format!("https://hooks.example.com/{id}");
        for n in 0..3 {
            engine.enqueue(
                webhook(1, &url(1)),
                message(&format!("same destination {n}")),
            );
        }
        for id in 2..=6 {
            engine.enqueue(webhook(id, &url(id)), message("others"));
        }
        // Four at once at most, one of them for destination 1.
        tokio::time::timeout(Duration::from_secs(10), async {
            while transport.in_flight.load(Ordering::SeqCst) < CONCURRENCY {
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("the worker started deliveries");
        assert_eq!(engine.queued(), 8 - CONCURRENCY);
        drop(held);
        tokio::time::timeout(Duration::from_secs(10), async {
            while transport.posted().len() < 8 {
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("every notification was delivered");
        assert_eq!(transport.max_in_flight.load(Ordering::SeqCst), CONCURRENCY);
        assert_eq!(
            transport.max_per_url.load(Ordering::SeqCst),
            1,
            "one delivery per destination at a time"
        );
        // A destination's notifications go in order.
        let same: Vec<String> = transport
            .posted()
            .iter()
            .filter(|r| r.url == url(1))
            .map(|r| r.body["text"].as_str().unwrap().to_owned())
            .collect();
        assert_eq!(
            same,
            [
                "same destination 0",
                "same destination 1",
                "same destination 2"
            ]
        );
        stop.send_replace(true);
        tokio::time::timeout(Duration::from_secs(10), worker)
            .await
            .expect("the worker stops")
            .unwrap();
    }

    #[tokio::test]
    async fn stopping_doesnt_wait_for_a_delivery_that_hangs() {
        let clock = Arc::new(FakeClock::default());
        let transport = FakeTransport::new(vec![]);
        let held = transport.gate.acquire_many(GATE).await.unwrap();
        let engine = engine(transport.clone(), clock);
        let (stop, stopped) = watch::channel(false);
        let worker = tokio::spawn(engine.clone().run(stopped));
        engine.enqueue(webhook(1, URL), message("stuck"));
        tokio::time::timeout(Duration::from_secs(10), async {
            while transport.in_flight.load(Ordering::SeqCst) == 0 {
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("the delivery started");
        let started = std::time::Instant::now();
        stop.send_replace(true);
        tokio::time::timeout(STOP_GRACE + Duration::from_secs(5), worker)
            .await
            .expect("the worker stops within its grace")
            .unwrap();
        assert!(started.elapsed() >= STOP_GRACE);
        drop(held);
    }
}
