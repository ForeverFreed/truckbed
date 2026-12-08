//! Server events. Everything interesting that happens is published as an [`Event`] on the
//! event bus. Server features, plugins and the clients' live feed (`GET /api/v1/events`)
//! subscribe to the same stream, so new events are additive and existing ones are never
//! repurposed.
//!
//! As JSON, an event's `type` is `snake_case` and its fields are `camelCase`, like every
//! other API body.

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::model::{ItemKind, LibraryKind, PlayMode};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Event {
    #[serde(rename_all = "camelCase")]
    UserCreated { user_id: i64 },
    #[serde(rename_all = "camelCase")]
    UserUpdated { user_id: i64 },
    #[serde(rename_all = "camelCase")]
    UserDeleted { user_id: i64 },
    #[serde(rename_all = "camelCase")]
    RoleCreated { role_id: i64 },
    /// A role's name, permissions, file details or libraries changed: what its accounts may
    /// see and do changed with it.
    #[serde(rename_all = "camelCase")]
    RoleUpdated { role_id: i64 },
    #[serde(rename_all = "camelCase")]
    RoleDeleted { role_id: i64 },
    /// The server's theme or logo changed, or a custom theme was added, changed or deleted:
    /// what someone sees may have changed with it.
    AppearanceChanged,
    #[serde(rename_all = "camelCase")]
    LibraryCreated { library_id: i64, kind: LibraryKind },
    #[serde(rename_all = "camelCase")]
    LibraryUpdated { library_id: i64 },
    #[serde(rename_all = "camelCase")]
    LibraryDeleted { library_id: i64 },
    #[serde(rename_all = "camelCase")]
    LibraryScanStarted { library_id: i64 },
    #[serde(rename_all = "camelCase")]
    LibraryScanFinished {
        library_id: i64,
        added: u64,
        updated: u64,
        removed: u64,
        failed: u64,
    },
    #[serde(rename_all = "camelCase")]
    ItemAdded {
        item_id: i64,
        library_id: i64,
        kind: ItemKind,
    },
    #[serde(rename_all = "camelCase")]
    ItemUpdated { item_id: i64 },
    #[serde(rename_all = "camelCase")]
    ItemRemoved { item_id: i64, library_id: i64 },
    #[serde(rename_all = "camelCase")]
    MetadataRefreshed { item_id: i64 },
    #[serde(rename_all = "camelCase")]
    PlaybackProgress {
        user_id: i64,
        item_id: i64,
        position_ms: i64,
    },
    #[serde(rename_all = "camelCase")]
    ItemPlayed {
        user_id: i64,
        item_id: i64,
        played: bool,
    },
    /// Someone started watching. A change of quality, audio or subtitles carries on the
    /// same playback under a new `sessionId` and starts no new one.
    #[serde(rename_all = "camelCase")]
    PlaybackStarted {
        session_id: String,
        user_id: i64,
        item_id: i64,
        mode: PlayMode,
        /// The signed-in device's name and the client app, as on the devices list.
        device: String,
        client: String,
        /// The client's address, through trusted proxies.
        address: Option<String>,
    },
    #[serde(rename_all = "camelCase")]
    PlaybackPaused {
        session_id: String,
        user_id: i64,
        item_id: i64,
        position_ms: Option<i64>,
    },
    #[serde(rename_all = "camelCase")]
    PlaybackResumed {
        session_id: String,
        user_id: i64,
        item_id: i64,
        position_ms: Option<i64>,
    },
    /// The playback ended: the player left, an admin stopped it, or it went quiet.
    #[serde(rename_all = "camelCase")]
    PlaybackStopped {
        session_id: String,
        user_id: i64,
        item_id: i64,
        /// The last position the player reported.
        position_ms: Option<i64>,
        /// When it started, unix ms.
        started_at: i64,
    },
    /// A user's watch history was cleared, and with it every watched mark and resume
    /// position of theirs.
    #[serde(rename_all = "camelCase")]
    WatchHistoryCleared { user_id: i64 },
    /// Someone who manages users sent a message to a playback's viewer. The text isn't in the
    /// event: the player gets it from its next progress report, so it reports at once.
    #[serde(rename_all = "camelCase")]
    PlaybackMessage { session_id: String, user_id: i64 },
    /// Someone created their own account: with an invite (`inviteId`), or through open
    /// sign-up (`None`). Accounts created by someone who manages users, and the first admin,
    /// publish only `user_created`.
    #[serde(rename_all = "camelCase")]
    UserSignedUp {
        user_id: i64,
        invite_id: Option<i64>,
    },
    /// Too many failed sign-ins: sign-in is refused for a while for the name typed, the
    /// client's address or the account. Published once, when the attempt that starts the
    /// lock fails. `name` is what was typed (at most 64 characters), `address` the client's
    /// address through trusted proxies, `userId` the account the name belongs to, if any.
    #[serde(rename_all = "camelCase")]
    SignInLockedOut {
        name: String,
        address: Option<String>,
        user_id: Option<i64>,
    },
    /// A scan stopped on an error (`error`), or some of the library's folders couldn't be
    /// read (`unavailableFolders`), so their titles were kept as they were. The second case
    /// follows the scan's `library_scan_finished`.
    #[serde(rename_all = "camelCase")]
    LibraryScanFailed {
        library_id: i64,
        unavailable_folders: u64,
        error: Option<String>,
    },
    /// A playback's conversion failed for good (after any fallback to another encoder).
    /// `error` is ffmpeg's last line of output.
    #[serde(rename_all = "camelCase")]
    TranscodeFailed {
        session_id: String,
        user_id: i64,
        item_id: i64,
        error: String,
    },
    /// A plugin was turned off after crashing several times in a row.
    #[serde(rename_all = "camelCase")]
    PluginStopped { plugin_id: String, error: String },
    /// The server is stopping (`restart`: and will start again). The last event on every
    /// live feed before it closes; it is never published on the bus, so plugins don't get
    /// it. `message` is the owner's text for the people watching (`playback.shutdown_message`);
    /// `None`: the client says it its own way.
    #[serde(rename_all = "camelCase")]
    ServerStopping {
        restart: bool,
        message: Option<String>,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_has_a_snake_case_type_and_camel_case_fields() {
        let json = serde_json::to_value(Event::PlaybackProgress {
            user_id: 1,
            item_id: 2,
            position_ms: 3,
        })
        .unwrap();
        assert_eq!(
            json,
            serde_json::json!({
                "type": "playback_progress",
                "userId": 1,
                "itemId": 2,
                "positionMs": 3,
            })
        );
    }
}
