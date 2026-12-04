//! In-process event bus. Publishers never block; slow subscribers miss old events
//! (they get `RecvError::Lagged`) instead of slowing the server down.

use std::sync::Arc;

pub mod logs;

pub use logs::LogBuffer;

use tokio::sync::broadcast;
pub use truckbed_core::events::Event;

pub type Receiver = broadcast::Receiver<Arc<Event>>;

#[derive(Debug, Clone)]
pub struct EventBus {
    tx: broadcast::Sender<Arc<Event>>,
}

impl Default for EventBus {
    fn default() -> Self {
        Self::new(1024)
    }
}

impl EventBus {
    pub fn new(capacity: usize) -> Self {
        let (tx, _) = broadcast::channel(capacity);
        Self { tx }
    }

    pub fn publish(&self, event: Event) {
        tracing::debug!(?event, "event");
        // No subscribers is fine: nobody cares yet.
        let _ = self.tx.send(Arc::new(event));
    }

    pub fn subscribe(&self) -> Receiver {
        self.tx.subscribe()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn subscribers_receive_published_events() {
        let bus = EventBus::default();
        let mut rx = bus.subscribe();
        bus.publish(Event::UserCreated { user_id: 7 });
        assert_eq!(*rx.recv().await.unwrap(), Event::UserCreated { user_id: 7 });
    }

    #[test]
    fn publishing_without_subscribers_is_fine() {
        EventBus::new(4).publish(Event::UserDeleted { user_id: 1 });
    }
}
