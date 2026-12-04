//! The recent server log, in memory: the dashboard's live tail reads it, and new lines are
//! broadcast to anyone following. The tracing layer that fills it lives in the server
//! binary; this crate only holds the lines.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use tokio::sync::broadcast;
pub use truckbed_core::logs::{LogLevel, LogLine};

/// Lines kept by default (older ones are dropped).
pub const DEFAULT_CAPACITY: usize = 5000;

#[derive(Debug, Clone)]
pub struct LogBuffer {
    inner: Arc<Mutex<Inner>>,
    tx: broadcast::Sender<Arc<LogLine>>,
}

#[derive(Debug)]
struct Inner {
    lines: VecDeque<Arc<LogLine>>,
    capacity: usize,
    next_seq: u64,
}

impl Default for LogBuffer {
    fn default() -> Self {
        Self::new(DEFAULT_CAPACITY)
    }
}

impl LogBuffer {
    pub fn new(capacity: usize) -> Self {
        let (tx, _) = broadcast::channel(1024);
        Self {
            inner: Arc::new(Mutex::new(Inner {
                lines: VecDeque::with_capacity(capacity.min(1024)),
                capacity: capacity.max(1),
                next_seq: 1,
            })),
            tx,
        }
    }

    /// Adds a line; `seq` is assigned here.
    pub fn push(&self, at: i64, level: LogLevel, target: String, message: String) {
        let line = {
            let mut inner = self.inner.lock().expect("log buffer lock");
            let line = Arc::new(LogLine {
                seq: inner.next_seq,
                at,
                level,
                target,
                message,
            });
            inner.next_seq += 1;
            if inner.lines.len() == inner.capacity {
                inner.lines.pop_front();
            }
            inner.lines.push_back(line.clone());
            line
        };
        let _ = self.tx.send(line);
    }

    /// Lines newer than `after` (a `seq`), at least `min_level`, oldest first; at most `limit`
    /// of the newest matching ones.
    pub fn recent(
        &self,
        after: u64,
        min_level: LogLevel,
        query: Option<&str>,
        limit: usize,
    ) -> Vec<LogLine> {
        let query = query.map(str::to_lowercase).filter(|q| !q.is_empty());
        let inner = self.inner.lock().expect("log buffer lock");
        let mut lines: Vec<LogLine> = inner
            .lines
            .iter()
            .rev()
            .take_while(|l| l.seq > after)
            .filter(|l| l.level >= min_level && matches(l, query.as_deref()))
            .take(limit)
            .map(|l| (**l).clone())
            .collect();
        lines.reverse();
        lines
    }

    /// Lines at `level` or worse since `since` (unix ms).
    pub fn count_since(&self, level: LogLevel, since: i64) -> usize {
        let inner = self.inner.lock().expect("log buffer lock");
        inner
            .lines
            .iter()
            .rev()
            .take_while(|l| l.at >= since)
            .filter(|l| l.level >= level)
            .count()
    }

    pub fn subscribe(&self) -> broadcast::Receiver<Arc<LogLine>> {
        self.tx.subscribe()
    }
}

/// Case-insensitive match on the message or target.
pub fn matches(line: &LogLine, query: Option<&str>) -> bool {
    query.is_none_or(|q| {
        line.message.to_lowercase().contains(q) || line.target.to_lowercase().contains(q)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn keeps_the_newest_lines_and_filters() {
        let buf = LogBuffer::new(3);
        let mut rx = buf.subscribe();
        buf.push(1, LogLevel::Info, "a".into(), "one".into());
        buf.push(2, LogLevel::Error, "b".into(), "two".into());
        buf.push(3, LogLevel::Debug, "a".into(), "three".into());
        buf.push(4, LogLevel::Warn, "c".into(), "Four".into());
        assert_eq!(rx.recv().await.unwrap().seq, 1);

        let all = buf.recent(0, LogLevel::Trace, None, 100);
        assert_eq!(all.iter().map(|l| l.seq).collect::<Vec<_>>(), [2, 3, 4]);
        let warn = buf.recent(0, LogLevel::Warn, None, 100);
        assert_eq!(warn.iter().map(|l| l.seq).collect::<Vec<_>>(), [2, 4]);
        assert_eq!(buf.recent(3, LogLevel::Trace, None, 100).len(), 1);
        assert_eq!(buf.recent(0, LogLevel::Trace, Some("four"), 100)[0].seq, 4);
        assert_eq!(
            buf.recent(0, LogLevel::Trace, None, 1)[0].seq,
            4,
            "newest kept"
        );
        assert_eq!(buf.count_since(LogLevel::Warn, 0), 2);
        assert_eq!(buf.count_since(LogLevel::Warn, 3), 1);
    }
}
