//! The API's integration tests, built as one test binary: every file in this folder is a
//! module of it. A file directly under `tests/` would be a test binary of its own, and each
//! one links the whole server again.

mod common;

mod access;
mod account_emails;
mod accounts;
mod auth;
mod branding;
mod caps;
mod contract;
mod credentials;
mod direct_play;
mod flows;
mod history;
mod items;
mod keyframe_index;
mod languages;
mod library_folders;
mod library_index;
mod limits;
#[cfg(unix)]
mod lost_library;
mod matches;
mod messages;
mod metrics;
mod missing;
mod notifications;
mod ownership;
mod passkey_options;
#[cfg(unix)]
mod paused;
mod playlists;
mod plugins;
mod preferences;
mod reach;
mod revocation;
mod roles;
mod security_routes;
mod settings_areas;
mod settings_files;
mod steps;
mod stream_tokens;
mod themes;
mod transcoding;
mod turns;
mod unknown_fields;
