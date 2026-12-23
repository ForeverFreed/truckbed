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
    /// When subtitles show at playback start, unless a choice remembered for the series says
    /// otherwise (`docs/decisions.md`, "Default audio and subtitle languages").
    SubtitleMode {
        /// No subtitles; a forced track in the audio's language still shows.
        Off => "off",
        /// Subtitles in the subtitle language, or the file's default subtitle track without one.
        Always => "always",
        /// As `always` when the audio isn't in the subtitle language, else as `off`.
        AudioDiffers => "audio_differs",
    }
}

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
    /// The two-value role of the API's `role` fields, from before roles were configurable:
    /// whether an account is in the built-in Admin role.
    Role {
        /// In the built-in Admin role.
        Admin => "admin",
        /// In any other role.
        User => "user",
    }
}

string_enum! {
    /// The roles every server has. They can't be deleted.
    BuiltinRole {
        /// Full access: every permission, every library, file details. Only its name can
        /// be changed.
        Admin => "admin",
        /// The role new accounts get (sign-up, and accounts made without naming a role).
        Default => "default",
    }
}

string_enum! {
    /// A part of running the server that a role can be allowed to do.
    Permission {
        /// Accounts, roles, invites, other people's devices and playbacks.
        ManageUsers => "manage_users",
        /// Libraries, scans, the library index, metadata refreshes and server file paths.
        ManageLibraries => "manage_libraries",
        /// Server settings, restarts, the log and server problems.
        ManageSettings => "manage_settings",
        /// Installing, approving, configuring and removing plugins.
        ManagePlugins => "manage_plugins",
    }
}

string_enum! {
    /// Where an account's libraries come from.
    LibraryAccess {
        /// The role's libraries.
        Role => "role",
        /// The role's libraries plus the account's own list.
        RolePlus => "role_plus",
        /// Only the account's own list.
        Own => "own",
    }
}

/// The [`Permission`]s a role holds.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Permissions {
    pub manage_users: bool,
    pub manage_libraries: bool,
    pub manage_settings: bool,
    pub manage_plugins: bool,
}

impl Permissions {
    /// No permission: a role that only watches.
    pub const NONE: Self = Self {
        manage_users: false,
        manage_libraries: false,
        manage_settings: false,
        manage_plugins: false,
    };

    /// Every permission: what the built-in Admin role holds.
    pub const ALL: Self = Self {
        manage_users: true,
        manage_libraries: true,
        manage_settings: true,
        manage_plugins: true,
    };

    pub fn has(self, permission: Permission) -> bool {
        match permission {
            Permission::ManageUsers => self.manage_users,
            Permission::ManageLibraries => self.manage_libraries,
            Permission::ManageSettings => self.manage_settings,
            Permission::ManagePlugins => self.manage_plugins,
        }
    }

    pub fn set(&mut self, permission: Permission, on: bool) {
        match permission {
            Permission::ManageUsers => self.manage_users = on,
            Permission::ManageLibraries => self.manage_libraries = on,
            Permission::ManageSettings => self.manage_settings = on,
            Permission::ManagePlugins => self.manage_plugins = on,
        }
    }

    pub fn from_list(list: &[Permission]) -> Self {
        let mut out = Self::NONE;
        for permission in list {
            out.set(*permission, true);
        }
        out
    }

    /// The permissions held, in [`Permission::ALL`]'s order.
    pub fn list(self) -> Vec<Permission> {
        Permission::ALL
            .iter()
            .copied()
            .filter(|p| self.has(*p))
            .collect()
    }

    /// At least one permission is held.
    pub fn any(self) -> bool {
        Permission::ALL.iter().any(|p| self.has(*p))
    }

    /// Every permission in `other` is held here too.
    pub fn covers(self, other: Self) -> bool {
        Permission::ALL
            .iter()
            .all(|p| self.has(*p) || !other.has(*p))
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

string_enum! {
    /// Whether a theme is dark or light.
    ColorScheme {
        Dark => "dark",
        Light => "light",
    }
}

string_enum! {
    /// The themes every server has. Their colors are part of the web UI.
    BuiltinTheme {
        /// TruckBed Dark, the default.
        Dark => "dark",
        Light => "light",
        /// Mid gray.
        Graphite => "graphite",
        /// True black.
        Midnight => "midnight",
        /// Warm light.
        Paper => "paper",
        /// Cool blue dark.
        Fjord => "fjord",
        /// Green dark.
        Forest => "forest",
        /// TruckBed Dark with an amber accent.
        Amber => "amber",
        /// Animated: slow drifting bands of color.
        Aurora => "aurora",
        /// Animated: a warm glow that breathes.
        Ember => "ember",
        /// Animated: drifting points of light.
        Starfield => "starfield",
    }
}

string_enum! {
    /// What can send a notification (Server → Notifications). A destination lists the ones it
    /// wants.
    NotificationEvent {
        /// Someone started watching.
        PlaybackStarted => "playback_started",
        /// A playback ended.
        PlaybackStopped => "playback_stopped",
        /// A scan added titles to a library: one notification per scan.
        TitlesAdded => "titles_added",
        /// Someone created an account through open sign-up (no invite).
        SignUp => "sign_up",
        /// Someone created an account with an invite.
        InviteUsed => "invite_used",
        /// Too many failed sign-ins paused signing in for a name, an address or an account.
        SignInLockout => "sign_in_lockout",
        /// A scan stopped on an error, or a library's folder was unavailable.
        ScanFailed => "scan_failed",
        /// A playback's conversion failed.
        TranscodeFailed => "transcode_failed",
        /// A plugin was turned off after crashing.
        PluginStopped => "plugin_stopped",
    }
}

string_enum! {
    /// How the dashboard groups [`NotificationEvent`]s.
    NotificationGroup {
        Playback => "playback",
        Library => "library",
        Accounts => "accounts",
        Problems => "problems",
    }
}

impl NotificationEvent {
    pub fn group(self) -> NotificationGroup {
        match self {
            Self::PlaybackStarted | Self::PlaybackStopped => NotificationGroup::Playback,
            Self::TitlesAdded => NotificationGroup::Library,
            Self::SignUp | Self::InviteUsed | Self::SignInLockout => NotificationGroup::Accounts,
            Self::ScanFailed | Self::TranscodeFailed | Self::PluginStopped => {
                NotificationGroup::Problems
            }
        }
    }
}

string_enum! {
    /// Where a notification destination sends to.
    DestinationKind {
        /// A Discord channel's webhook.
        Discord => "discord",
        /// A topic on an ntfy server.
        Ntfy => "ntfy",
        /// A Telegram chat, through a bot.
        Telegram => "telegram",
        /// An email address, through the server's email settings.
        Email => "email",
        /// Any URL, as a JSON `POST`.
        Webhook => "webhook",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notification_events_round_trip_and_have_a_group() {
        for event in NotificationEvent::ALL {
            assert_eq!(event.as_str().parse::<NotificationEvent>().unwrap(), *event);
            assert_eq!(
                serde_json::to_value(event).unwrap(),
                serde_json::Value::String(event.as_str().into())
            );
            assert!(NotificationGroup::ALL.contains(&event.group()));
        }
        for kind in DestinationKind::ALL {
            assert_eq!(kind.as_str().parse::<DestinationKind>().unwrap(), *kind);
        }
    }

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

    #[test]
    fn permissions_list_set_and_cover() {
        assert_eq!(Permissions::ALL.list(), Permission::ALL);
        assert_eq!(Permissions::from_list(Permission::ALL), Permissions::ALL);
        assert!(Permissions::NONE.list().is_empty());
        assert!(!Permissions::NONE.any());
        for permission in Permission::ALL {
            let one = Permissions::from_list(&[*permission]);
            assert_eq!(one.list(), [*permission]);
            assert!(one.any());
            assert!(Permissions::ALL.covers(one));
            assert!(one.covers(Permissions::NONE));
            assert!(!Permissions::NONE.covers(one));
            let mut rest = Permissions::ALL;
            rest.set(*permission, false);
            assert!(
                !rest.covers(one),
                "{permission} isn't covered by the others"
            );
        }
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
