//! Server events. Everything interesting that happens is published as an [`Event`] on the
//! event bus. Server features subscribe today; plugins (Phase 6) and a client WebSocket feed
//! will subscribe to the same stream, so new events are additive and existing ones are
//! never repurposed.

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::model::{ItemKind, LibraryKind};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Event {
    UserCreated {
        user_id: i64,
    },
    UserUpdated {
        user_id: i64,
    },
    UserDeleted {
        user_id: i64,
    },
    LibraryCreated {
        library_id: i64,
        kind: LibraryKind,
    },
    LibraryUpdated {
        library_id: i64,
    },
    LibraryDeleted {
        library_id: i64,
    },
    LibraryScanStarted {
        library_id: i64,
    },
    LibraryScanFinished {
        library_id: i64,
        added: u64,
        updated: u64,
        removed: u64,
        failed: u64,
    },
    ItemAdded {
        item_id: i64,
        library_id: i64,
        kind: ItemKind,
    },
    ItemUpdated {
        item_id: i64,
    },
    ItemRemoved {
        item_id: i64,
        library_id: i64,
    },
    MetadataRefreshed {
        item_id: i64,
    },
    PlaybackProgress {
        user_id: i64,
        item_id: i64,
        position_ms: i64,
    },
    ItemPlayed {
        user_id: i64,
        item_id: i64,
        played: bool,
    },
}
