//! Domain types shared by the TruckBed server and its clients.
//!
//! Everything here is plain data: no I/O, no async runtime, so it can be compiled into
//! `client-core` (native and WASM) later without dragging server dependencies along.

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

pub mod events;
pub mod language;
pub mod logs;
pub mod model;
pub mod theme;

/// Whether two secrets are the same, in a time that depends only on their length.
pub fn constant_time_eq(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// Version of the TruckBed server crate set (workspace version).
pub const SERVER_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Major version of the HTTP API. Bumped only on breaking changes; routes live under
/// `/api/v{API_VERSION}`.
pub const API_VERSION: u32 = 1;

/// Where the versioned routes live: `/api/v{API_VERSION}`.
pub const API_PREFIX: &str = "/api/v1";

/// Public, unauthenticated information about a server. Clients use it to show which
/// server they are connecting to before login (e.g. on a TV pairing screen).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ServerInfo {
    /// Display name chosen by the server owner.
    pub name: String,
    /// Server version (semver).
    pub version: String,
    /// Major API version served under `/api/v{n}`.
    pub api_version: u32,
    /// Operating system the server runs on (`linux`, `windows`, ...).
    pub os: String,
    /// CPU architecture (`x86_64`, `aarch64`, ...).
    pub arch: String,
    /// The owner's logo (`GET /system/logo`, a PNG), shown instead of TruckBed's mark;
    /// `null` without one. The URL changes whenever the logo does.
    #[serde(default)]
    pub logo_url: Option<String>,
}

impl ServerInfo {
    pub fn current(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            version: SERVER_VERSION.to_owned(),
            api_version: API_VERSION,
            os: std::env::consts::OS.to_owned(),
            arch: std::env::consts::ARCH.to_owned(),
            logo_url: None,
        }
    }
}

/// Response body of `GET /health`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct Health {
    pub status: HealthStatus,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum HealthStatus {
    Ok,
}

/// Error body returned by every API endpoint on failure.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct ApiErrorBody {
    /// Stable, machine-readable error code (e.g. `not_found`).
    pub code: String,
    /// Human-readable message. Not stable; don't match on it.
    pub message: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_prefix_names_the_version() {
        assert_eq!(API_PREFIX, format!("/api/v{API_VERSION}"));
    }

    #[test]
    fn secrets_compare_whole() {
        assert!(constant_time_eq("abc", "abc"));
        assert!(!constant_time_eq("abc", "abd"));
        assert!(!constant_time_eq("abc", "ab"));
        assert!(!constant_time_eq("", "a"));
    }
}
