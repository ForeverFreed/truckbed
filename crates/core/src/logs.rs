//! Server log lines, as kept in memory for the dashboard's live log view.

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum LogLevel {
    Trace,
    Debug,
    Info,
    Warn,
    Error,
}

/// One log line.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct LogLine {
    /// Increases by one per line since the server started; use it to ask for newer lines.
    pub seq: u64,
    /// Unix milliseconds.
    pub at: i64,
    pub level: LogLevel,
    /// The part of the server that wrote it, e.g. `truckbed_transcode::session`.
    pub target: String,
    /// The message, followed by its fields as `key=value`.
    pub message: String,
}
