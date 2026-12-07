//! Enumerations shared by the database, the API and clients.

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

macro_rules! string_enum {
    ($(#[$meta:meta])* $name:ident { $($(#[$vmeta:meta])* $variant:ident => $s:literal),+ $(,)? }) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, ToSchema)]
        #[serde(rename_all = "snake_case")]
        pub enum $name {
            $($(#[$vmeta])* $variant),+
        }

        impl $name {
            pub const ALL: &'static [$name] = &[$($name::$variant),+];

            pub fn as_str(self) -> &'static str {
                match self {
                    $($name::$variant => $s),+
                }
            }
        }

        impl std::str::FromStr for $name {
            type Err = UnknownVariant;

            fn from_str(s: &str) -> Result<Self, Self::Err> {
                match s {
                    $($s => Ok($name::$variant),)+
                    _ => Err(UnknownVariant { kind: stringify!($name), value: s.to_owned() }),
                }
            }
        }

        impl std::fmt::Display for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str(self.as_str())
            }
        }
    };
}

/// A string from the database or a request didn't match any known variant.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnknownVariant {
    pub kind: &'static str,
    pub value: String,
}

impl std::fmt::Display for UnknownVariant {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "unknown {} `{}`", self.kind, self.value)
    }
}

impl std::error::Error for UnknownVariant {}

string_enum! {
    /// What a library contains. Decides how its folders are interpreted.
    LibraryKind {
        Movies => "movies",
        Shows => "shows",
    }
}

string_enum! {
    /// Kind of a library item.
    ItemKind {
        Movie => "movie",
        Series => "series",
        Season => "season",
        Episode => "episode",
    }
}

impl ItemKind {
    /// Items that are played directly (have media files).
    pub fn is_playable(self) -> bool {
        matches!(self, ItemKind::Movie | ItemKind::Episode)
    }
}

string_enum! {
    /// Account role.
    Role {
        /// Full control of the server.
        Admin => "admin",
        /// Watches content in the libraries they have access to.
        User => "user",
    }
}

string_enum! {
    /// Artwork kinds an item can have.
    ImageKind {
        Poster => "poster",
        Backdrop => "backdrop",
        /// Episode still / landscape thumbnail.
        Thumb => "thumb",
        Logo => "logo",
    }
}

string_enum! {
    /// Kind of a stream inside a media file.
    StreamKind {
        Video => "video",
        Audio => "audio",
        Subtitle => "subtitle",
        Attachment => "attachment",
        Data => "data",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_through_strings_and_serde() {
        for kind in ItemKind::ALL {
            assert_eq!(kind.as_str().parse::<ItemKind>().unwrap(), *kind);
            assert_eq!(
                serde_json::to_value(kind).unwrap(),
                serde_json::Value::String(kind.as_str().into())
            );
        }
        assert!("album".parse::<ItemKind>().is_err());
    }
}

/// How a file reaches the player.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum PlayMode {
    /// The original file, as-is.
    Direct,
    /// HLS with the video stream-copied (audio may be converted).
    Remux,
    /// HLS with re-encoded video.
    Transcode,
}

/// What a player is doing, as it reports it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum PlaybackState {
    Playing,
    Paused,
    /// Waiting for data: starting up, after a seek, or out of buffer.
    Buffering,
}
