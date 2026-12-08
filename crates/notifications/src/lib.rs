//! Notifications: the server tells its owner what happens, in Discord, ntfy, Telegram, by
//! email or through a webhook (`docs/decisions.md`, "Notifications are built in").
//!
//! The [`Notifier`] follows the event bus. For each event that can notify ([`trigger`]) it
//! reads the destinations that want it (rows in the database), builds the message once
//! ([`message`]) and queues it for each of them. A worker delivers the queue ([`delivery`]),
//! so whatever caused a notification is never held up by it.

use std::sync::{Arc, Mutex};

use tokio::sync::broadcast::error::RecvError;
use tokio::sync::watch;
use tokio::task::JoinHandle;
use truckbed_db::Db;
use truckbed_db::notifications::{self as db, Destination};
use truckbed_events::{Event, EventBus};

pub mod delivery;
pub mod format;
pub mod message;

pub use delivery::{
    Answer, Clock, EmailFailure, Engine, Failing, HttpTransport, Options, SmtpSource, SystemClock,
    Transport,
};
pub use format::{Endpoints, http_url, webhook_body};
pub use message::{Message, trigger};

/// Notifications for one server. Cheap to clone.
#[derive(Clone)]
pub struct Notifier(Arc<Inner>);

struct Inner {
    db: Db,
    engine: Arc<Engine>,
    server_name: String,
    stop: watch::Sender<bool>,
    tasks: Mutex<Vec<JoinHandle<()>>>,
}

impl Notifier {
    /// A notifier that sends with `transport` (usually [`HttpTransport`]) on the runtime's
    /// clock. Nothing happens until [`Self::start`].
    pub fn new(db: Db, transport: Arc<dyn Transport>, options: Options) -> Self {
        Self::with_clock(db, transport, Arc::new(SystemClock::default()), options)
    }

    pub fn with_clock(
        db: Db,
        transport: Arc<dyn Transport>,
        clock: Arc<dyn Clock>,
        options: Options,
    ) -> Self {
        let server_name = options.server_name.clone();
        Self(Arc::new(Inner {
            db,
            engine: Arc::new(Engine::new(transport, clock, options)),
            server_name,
            stop: watch::channel(false).0,
            tasks: Mutex::new(Vec::new()),
        }))
    }

    /// Starts following `bus` and delivering. `smtp` gives the server's email settings for
    /// email destinations, read at each delivery.
    pub fn start(&self, bus: &EventBus, smtp: SmtpSource) {
        self.0.engine.set_smtp(smtp);
        let subscriber = tokio::spawn(follow(
            self.0.db.clone(),
            self.0.engine.clone(),
            bus.subscribe(),
            self.0.stop.subscribe(),
        ));
        let worker = tokio::spawn(self.0.engine.clone().run(self.0.stop.subscribe()));
        self.tasks().extend([subscriber, worker]);
    }

    fn tasks(&self) -> std::sync::MutexGuard<'_, Vec<JoinHandle<()>>> {
        self.0.tasks.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Stops following the bus and delivering. The subscriber finishes the event in hand
    /// (its database reads aren't cut off); deliveries in flight get
    /// [`delivery::STOP_GRACE`]; what's still queued is dropped.
    pub async fn stop(&self) {
        self.0.stop.send_replace(true);
        let tasks: Vec<JoinHandle<()>> = self.tasks().drain(..).collect();
        for task in tasks {
            if let Err(e) = task.await {
                tracing::warn!("a notification task stopped abnormally: {e}");
            }
        }
    }

    /// Sends a test message to a destination now, once. `Err`: what went wrong, in words,
    /// without the destination's secret.
    pub async fn test(&self, destination: &Destination) -> Result<(), String> {
        let message = Message::test(
            &self.0.server_name,
            &destination.name,
            truckbed_db::now_ms(),
        );
        self.0.engine.send_now(destination, &message).await
    }

    /// The destination was changed, turned off or deleted: see [`Engine::forget`].
    pub fn forget(&self, destination_id: i64) {
        self.0.engine.forget(destination_id);
    }

    /// Destinations whose last notification couldn't be delivered.
    pub fn failing(&self) -> Vec<Failing> {
        self.0.engine.failing()
    }

    pub fn failure(&self, destination_id: i64) -> Option<Failing> {
        self.0.engine.failure(destination_id)
    }

    /// Notifications dropped because the queue was full.
    pub fn dropped(&self) -> u64 {
        self.0.engine.dropped()
    }
}

/// Turns bus events into queued notifications until told to stop.
async fn follow(
    db: Db,
    engine: Arc<Engine>,
    mut bus: truckbed_events::Receiver,
    mut stop: watch::Receiver<bool>,
) {
    let mut additions = message::Additions::default();
    loop {
        let event = tokio::select! {
            biased;
            _ = stop.wait_for(|stop| *stop) => return,
            event = bus.recv() => event,
        };
        let event = match event {
            Ok(event) => event,
            Err(RecvError::Lagged(missed)) => {
                tracing::warn!(missed, "notifications missed events (the server was busy)");
                continue;
            }
            Err(RecvError::Closed) => return,
        };
        notify(&db, &engine, &mut additions, &event).await;
    }
}

/// Queues the notifications one event causes.
async fn notify(db: &Db, engine: &Engine, additions: &mut message::Additions, event: &Event) {
    additions.note(event);
    // Taken whether or not anyone wants the message, so the list doesn't grow.
    let added = match event {
        Event::LibraryScanFinished { library_id, .. } => additions.take(*library_id),
        _ => Vec::new(),
    };
    let Some(kind) = trigger(event) else {
        return;
    };
    let destinations = match db::subscribed(db, kind).await {
        Ok(destinations) if destinations.is_empty() => return,
        Ok(destinations) => destinations,
        Err(e) => {
            tracing::warn!(event = %kind, "cannot read the notification destinations: {e}");
            return;
        }
    };
    let Some(message) = message::build(db, event, &added, truckbed_db::now_ms()).await else {
        return;
    };
    for destination in destinations {
        engine.enqueue(destination, message.clone());
    }
}

#[cfg(test)]
mod tests;
