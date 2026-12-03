//! Server events. Everything interesting that happens is published as an [`Event`] on the
//! event bus. Server features, plugins and the clients' live feed (`GET /api/v1/events`)
//! subscribe to the same stream, so new events are additive and existing ones are never
//! repurposed.
//!
//! As JSON, an event's `type` is `snake_case` and its fields are `camelCase`, like every
//! other API body.

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::model::{ItemKind, LibraryKind};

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
