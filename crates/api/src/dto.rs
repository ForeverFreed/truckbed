//! Request and response bodies. These are the public contract (via OpenAPI); database
//! rows never leave the server directly.

use serde::{Deserialize, Serialize};
use truckbed_core::language::LanguageDefaults;
use truckbed_core::model::SubtitleMode;
use truckbed_core::model::{
    BuiltinRole, BuiltinTheme, ColorScheme, ImageKind, ItemKind, LibraryAccess, LibraryKind,
    Permission, Role, SettingsArea, StreamKind,
};
use truckbed_core::theme::{ThemeChoice, ThemeColors, ThemeId};
use truckbed_db::items::{
    Chapter, ChildSummary, ExternalSubtitle, ItemSummary, MediaFile, MediaStream,
};
use truckbed_db::libraries::Library;
use truckbed_db::users::User;
use utoipa::{IntoParams, ToSchema};

// ---- auth & users -------------------------------------------------------------------------

/// An account. `GET /auth/me` and the sign-in answers return the signed-in user's own, so a
/// client can decide from `permissions` and `fileDetails` what to show.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct UserDto {
    pub id: i64,
    pub username: String,
    pub display_name: String,
    /// `admin` for an account in the built-in Admin role, `user` for every other role. From
    /// before roles were configurable: read `roleId` and `permissions` instead.
    pub role: Role,
    /// The account's role (`GET /roles`).
    pub role_id: i64,
    pub role_name: String,
    /// What the role lets the account manage. `manage_settings` is listed exactly when the
    /// role holds every settings area: read `settingsAreas` instead. Both lists are empty for
    /// a role that only watches.
    pub permissions: Vec<Permission>,
    /// The parts of the server's settings the role lets the account see and change.
    pub settings_areas: Vec<SettingsArea>,
    /// The role shows file details (size, bitrate, codecs). When `false`, the server leaves
    /// them out of what it sends this account and refuses sorting and filtering by them.
    pub file_details: bool,
    /// The role gives the account playlists. When `false`, the playlist routes answer 403
    /// and a client shows nothing about playlists; the account's playlists are kept.
    pub playlists: bool,
    /// Where the account's libraries come from: the role (`role`), the role plus
    /// `ownLibraryIds` (`role_plus`), or only `ownLibraryIds` (`own`).
    pub library_access: LibraryAccess,
    /// The account's own library list. Kept, but not used, while `libraryAccess` is `role`.
    pub own_library_ids: Vec<i64>,
    /// What the account can see, after combining the role with `libraryAccess`: `true` for
    /// every library, including ones added later. Always `true` for a role with full
    /// library access (the built-in Admin role, or one that holds `manage_libraries`).
    pub all_libraries: bool,
    /// The libraries the account can see when `allLibraries` is `false` (the role's list,
    /// the account's own, or both); empty when it is `true`.
    pub library_ids: Vec<i64>,
    pub disabled: bool,
    pub created_at: i64,
    /// The account's last signed-in request or sign-in (unix ms, recorded at most once a
    /// minute); `null` if it was never used. Signing its devices out keeps it.
    pub last_active_at: Option<i64>,
    /// The profile picture, when there is one. Changes whenever the picture does.
    pub avatar_url: Option<String>,
    /// Address for password resets and invitations.
    pub email: Option<String>,
    /// The address's owner confirmed it (or someone who manages users set it).
    pub email_verified: bool,
    /// Signed up and hasn't confirmed their email address yet: can't sign in.
    pub awaiting_email: bool,
    /// An authenticator app is set up.
    pub totp_enabled: bool,
    /// Registered passkeys.
    pub passkeys: i64,
    /// The server requires a second sign-in step this user hasn't set up yet; until then
    /// only setting one up works. Only reported for the signed-in user.
    pub mfa_setup_required: bool,
    /// The default audio and subtitle languages that apply to the signed-in user: each of
    /// their own (`PUT /me/preferences`), else their role's, else `null`. A choice the player
    /// remembered for a series wins over these. Only reported for the signed-in user; `null`
    /// for anyone else.
    pub language_defaults: Option<LanguageDefaults>,
    /// The role's default languages alone, for a settings page that offers "use my role's".
    /// Only reported for the signed-in user; `null` for anyone else.
    pub role_language_defaults: Option<LanguageDefaults>,
}

impl From<User> for UserDto {
    fn from(u: User) -> Self {
        Self {
            role: u.legacy_role(),
            id: u.id,
            username: u.username,
            display_name: u.display_name,
            role_id: u.role_id,
            role_name: u.role_name,
            permissions: u.permissions.list(),
            settings_areas: u.permissions.settings.list(),
            file_details: u.file_details,
            playlists: u.playlists,
            library_access: u.library_access,
            own_library_ids: u.own_library_ids,
            all_libraries: u.all_libraries,
            library_ids: u.library_ids,
            disabled: u.disabled,
            created_at: u.created_at,
            last_active_at: u.last_active_at,
            avatar_url: u
                .avatar_at
                .map(|at| format!("{}/users/{}/avatar?v={at}", truckbed_core::API_PREFIX, u.id)),
            email: u.email,
            email_verified: u.email_verified,
            awaiting_email: u.awaiting_email,
            totp_enabled: u.totp_enabled,
            passkeys: u.passkeys,
            mfa_setup_required: false,
            language_defaults: None,
            role_language_defaults: None,
        }
    }
}

/// A role: what its accounts can see and manage. Every account has exactly one.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct RoleDto {
    pub id: i64,
    /// Unique, whatever the case.
    pub name: String,
    /// `admin` and `default` for the two roles every server has; `null` for a role someone
    /// made. Built-in roles can't be deleted. Only the name of the `admin` role can change:
    /// it always has every permission, every library and file details. The `default` role
    /// is the one new accounts get (sign-up, and accounts made without naming a role).
    pub builtin: Option<BuiltinRole>,
    /// The role's accounts see every library, including ones added later. Always `true` for
    /// a role that holds `manage_libraries`.
    pub all_libraries: bool,
    /// The role's libraries, when `allLibraries` is `false`.
    pub library_ids: Vec<i64>,
    /// The role's accounts see file details (size, bitrate, codecs) in the library and on
    /// details pages.
    pub file_details: bool,
    /// What the role's accounts may manage. `manage_settings` is listed exactly when the role
    /// holds every settings area: read `settingsAreas` instead.
    pub permissions: Vec<Permission>,
    /// The parts of the server's settings the role's accounts may see and change. Always every
    /// one for the `admin` role, ones added later included.
    pub settings_areas: Vec<SettingsArea>,
    /// The role's accounts choose their own theme. When `false` they see the server's.
    pub choose_theme: bool,
    /// They may pick any theme, including ones added later.
    pub all_themes: bool,
    /// The themes they may pick, when `allThemes` is `false`.
    #[schema(value_type = Vec<String>)]
    pub theme_ids: Vec<ThemeId>,
    /// Default audio and subtitle languages for the role's accounts; an account's own
    /// setting wins over each.
    pub languages: LanguageDefaults,
    /// The role's accounts have playlists. Turning it off hides them without deleting them.
    pub playlists: bool,
    /// How many remote playbacks (from outside `server.local_networks`) one of the role's
    /// accounts may run at once; 0 for no limit. Always 0 for the `admin` role.
    pub remote_streams: u32,
    /// Accounts in the role. A role with accounts (or invites) can't be deleted.
    pub user_count: i64,
}

impl From<truckbed_db::roles::Role> for RoleDto {
    fn from(r: truckbed_db::roles::Role) -> Self {
        Self {
            id: r.id,
            name: r.name,
            builtin: r.builtin,
            all_libraries: r.all_libraries,
            library_ids: r.library_ids,
            file_details: r.file_details,
            permissions: r.permissions.list(),
            settings_areas: r.permissions.settings.list(),
            choose_theme: r.themes.choose,
            all_themes: r.themes.all,
            theme_ids: r.themes.ids,
            languages: r.languages,
            playlists: r.playlists,
            remote_streams: r.remote_streams,
            user_count: r.user_count,
        }
    }
}

/// A new role. A role can only be given permissions and settings areas the person creating it
/// holds.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CreateRoleRequest {
    /// 1-64 characters, unique whatever the case.
    pub name: String,
    /// Every library, including ones added later. Default: true. Must be true for a role
    /// with `manage_libraries`.
    #[serde(default = "default_true")]
    pub all_libraries: bool,
    /// The role's libraries, for `allLibraries: false`.
    #[serde(default)]
    pub library_ids: Vec<i64>,
    /// Show file details (size, bitrate, codecs). Default: true.
    #[serde(default = "default_true")]
    pub file_details: bool,
    /// Default: none. `manage_settings` stands for every settings area, and means nothing when
    /// `settingsAreas` is sent.
    #[serde(default)]
    pub permissions: Vec<Permission>,
    /// The parts of the server's settings it may see and change. Left out: every one with
    /// `manage_settings` in `permissions`, none without.
    pub settings_areas: Option<Vec<SettingsArea>>,
    /// The role's accounts choose their own theme. Default: true.
    #[serde(default = "default_true")]
    pub choose_theme: bool,
    /// They may pick any theme, including ones added later. Default: true.
    #[serde(default = "default_true")]
    pub all_themes: bool,
    /// The themes they may pick, for `allThemes: false`.
    #[serde(default)]
    #[schema(value_type = Vec<String>)]
    pub theme_ids: Vec<ThemeId>,
    /// Default audio and subtitle languages for its accounts. Default: none. A language is
    /// any form of an ISO 639 code (`de`, `ger`, `deu`, `de-AT`) and is stored as ISO 639-2/B.
    #[serde(default)]
    pub languages: LanguageDefaults,
    /// The role's accounts have playlists. Default: true.
    #[serde(default = "default_true")]
    pub playlists: bool,
    /// Remote playbacks one of its accounts may run at once, 0 to 100; 0 (the default) for
    /// no limit.
    #[serde(default)]
    #[schema(maximum = 100)]
    pub remote_streams: u32,
}

/// Changes to a role; fields left out stay as they are. A field sent with the value it
/// already has changes nothing, so a whole role can be sent back.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct UpdateRoleRequest {
    pub name: Option<String>,
    pub all_libraries: Option<bool>,
    /// Replaces the role's library list.
    pub library_ids: Option<Vec<i64>>,
    pub file_details: Option<bool>,
    /// Replaces the role's permissions. Sent without `settingsAreas`, it replaces the settings
    /// areas too: `manage_settings` in it gives every area, and without it the role has none.
    pub permissions: Option<Vec<Permission>>,
    /// Replaces the role's settings areas, whatever `permissions` says about
    /// `manage_settings`.
    pub settings_areas: Option<Vec<SettingsArea>>,
    pub choose_theme: Option<bool>,
    pub all_themes: Option<bool>,
    /// Replaces the role's theme list.
    #[schema(value_type = Option<Vec<String>>)]
    pub theme_ids: Option<Vec<ThemeId>>,
    /// Replaces all three default languages; a field sent as `null` (or left out) clears it.
    pub languages: Option<LanguageDefaults>,
    pub playlists: Option<bool>,
    /// Remote playbacks one of its accounts may run at once, 0 to 100; 0 for no limit.
    #[schema(maximum = 100)]
    pub remote_streams: Option<u32>,
}

// ---- themes -------------------------------------------------------------------------------

/// A theme. A built-in theme's colors are part of the web UI; a custom theme carries its
/// own.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ThemeDto {
    /// A built-in theme's name (`dark`, `aurora`), or `custom-<n>` for a custom theme.
    #[schema(value_type = String)]
    pub id: ThemeId,
    /// A custom theme's name, unique whatever the case; a built-in theme's English name.
    pub name: String,
    pub builtin: bool,
    /// Dark or light. With `matchDevice`, a dark theme is worn while the device is set to
    /// dark and a light one while it is set to light.
    pub scheme: ColorScheme,
    /// The background behind the page moves. On TVs and with reduced motion it stays still.
    pub animated: bool,
    /// A custom theme's colors; `null` for a built-in theme.
    pub colors: Option<ThemeColors>,
}

impl From<BuiltinTheme> for ThemeDto {
    fn from(theme: BuiltinTheme) -> Self {
        Self {
            id: theme.into(),
            name: theme.name().to_owned(),
            builtin: true,
            scheme: theme.scheme(),
            animated: theme.animated(),
            colors: None,
        }
    }
}

impl From<truckbed_db::themes::CustomTheme> for ThemeDto {
    fn from(theme: truckbed_db::themes::CustomTheme) -> Self {
        Self {
            id: theme.theme_id(),
            scheme: theme.colors.scheme(),
            name: theme.name,
            builtin: false,
            animated: false,
            colors: Some(theme.colors),
        }
    }
}

/// Whose choice a theme is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum AppearanceSource {
    /// The server's theme.
    Server,
    /// The signed-in person's own.
    User,
}

/// The theme a client wears.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AppearanceDto {
    pub choice: ThemeChoice,
    pub source: AppearanceSource,
    /// The themes `choice` shows: one, or the dark and the light one with `matchDevice`.
    pub themes: Vec<ThemeDto>,
}

/// Every theme, and what the signed-in person may do with them.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ThemeCatalog {
    /// The built-in themes, then the custom ones by name.
    pub themes: Vec<ThemeDto>,
    /// The server's theme.
    pub server: ThemeChoice,
    /// Your role lets you choose your own theme (`theme` in `PUT /me/preferences`).
    pub can_choose: bool,
    /// The themes you may pick; empty when `canChoose` is `false`.
    #[schema(value_type = Vec<String>)]
    pub allowed: Vec<ThemeId>,
}

/// A new custom theme.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CreateThemeRequest {
    /// 1-64 characters, unique whatever the case.
    pub name: String,
    pub colors: ThemeColors,
}

/// Changes to a custom theme; fields left out stay as they are.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct UpdateThemeRequest {
    pub name: Option<String>,
    /// Replaces every color.
    pub colors: Option<ThemeColors>,
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SetupStatus {
    /// `true` until the first admin account exists.
    pub setup_required: bool,
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SetupRequest {
    /// One-time token from the server log or `<config>/setup-token`.
    pub setup_token: String,
    pub username: String,
    pub password: String,
    pub display_name: Option<String>,
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct LoginRequest {
    pub username: String,
    pub password: String,
    /// Shown in the device list, e.g. "Living room TV".
    pub device_name: Option<String>,
    /// Client app identifier, e.g. "truckbed-web".
    pub client: Option<String>,
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct LoginResponse {
    /// Bearer token. Browsers also get it as an HttpOnly cookie.
    pub token: String,
    pub user: UserDto,
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ChangePasswordRequest {
    pub current_password: String,
    pub new_password: String,
}

/// Changes to your own profile; fields left out stay as they are.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct UpdateMeRequest {
    /// The name other people see: 1-64 characters.
    pub display_name: Option<String>,
    /// Your email address; `""` removes it. A new address must be confirmed through the
    /// link sent to it (when email is set up) before reset links go there.
    pub email: Option<String>,
    /// Your current password. Needed when `email` changes the address.
    pub current_password: Option<String>,
}

/// A new account. Its role must be one whose permissions the person creating it holds.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CreateUserRequest {
    pub username: String,
    pub password: String,
    pub display_name: Option<String>,
    /// The account's role. Default: the default role.
    pub role_id: Option<i64>,
    /// From before roles were configurable, and ignored when `roleId` is sent: `admin` is
    /// the built-in Admin role, `user` the default role.
    pub role: Option<Role>,
    /// Where the account's libraries come from. Default: `role`. A role with full library
    /// access (the built-in Admin role, or one with `manage_libraries`) only takes `role`.
    pub library_access: Option<LibraryAccess>,
    /// From before roles were configurable, and ignored when `libraryAccess` is sent:
    /// `true` (the default) is `libraryAccess: "role"`, `false` is `"own"`.
    pub all_libraries: Option<bool>,
    /// The account's own library list, used by `role_plus` and `own`.
    #[serde(default)]
    pub library_ids: Vec<i64>,
    /// Counts as confirmed: the person creating the account vouches for it.
    pub email: Option<String>,
}

fn default_true() -> bool {
    true
}

/// Changes to an account; fields left out stay as they are.
///
/// The fields from before roles were configurable (`role`, `allLibraries`) change something
/// only when they differ from what the account's `role`, `allLibraries` and `libraryIds`
/// say now, so a client that sends back the account as it read it changes nothing.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct UpdateUserRequest {
    pub display_name: Option<String>,
    /// Sets a new password. Logs the user out everywhere.
    pub password: Option<String>,
    /// Moves the account to this role. Nobody but a member of the built-in Admin role can
    /// change their own role.
    pub role_id: Option<i64>,
    /// Ignored when `roleId` is sent. `admin` moves an account that isn't in the built-in
    /// Admin role into it; `user` moves one that is to the default role.
    pub role: Option<Role>,
    /// Where the account's libraries come from. A role with full library access only takes
    /// `role`; an account moved into such a role goes back to `role` by itself.
    pub library_access: Option<LibraryAccess>,
    /// Ignored when `libraryAccess` is sent. `true` sets `libraryAccess: "role"` for an
    /// account that doesn't see every library now. `false` sets `"own"` with `libraryIds`
    /// (left out: the libraries it sees now), unless that is what it sees already.
    pub all_libraries: Option<bool>,
    /// Replaces the account's own library list (`ownLibraryIds`).
    pub library_ids: Option<Vec<i64>>,
    pub disabled: Option<bool>,
    /// A new address (confirmed, since someone who manages users set it); `""` removes it.
    pub email: Option<String>,
    /// `true` confirms the address by hand, and lets an account that's waiting for its
    /// email confirmation sign in.
    pub email_verified: Option<bool>,
}

// ---- libraries ----------------------------------------------------------------------------

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct LibraryDto {
    pub id: i64,
    pub name: String,
    pub kind: LibraryKind,
    /// Folders on the server. Only included with the `manage_libraries` permission.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub paths: Option<Vec<String>>,
    pub last_scan_at: Option<i64>,
    pub created_at: i64,
}

impl LibraryDto {
    pub fn new(lib: Library, include_paths: bool) -> Self {
        Self {
            id: lib.id,
            name: lib.name,
            kind: lib.kind,
            paths: include_paths.then_some(lib.paths),
            last_scan_at: lib.last_scan_at,
            created_at: lib.created_at,
        }
    }
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CreateLibraryRequest {
    pub name: String,
    pub kind: LibraryKind,
    /// Absolute folder paths as seen by the server (inside the container, if any).
    pub paths: Vec<String>,
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct UpdateLibraryRequest {
    pub name: Option<String>,
    pub paths: Option<Vec<String>>,
}

#[derive(Debug, Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query)]
pub struct ScanParams {
    /// Re-fetch metadata for every item, not just new ones, and analyze the files again that
    /// couldn't be.
    #[serde(default)]
    pub refresh_metadata: bool,
}

#[derive(Debug, Clone, Copy, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum TaskPhase {
    Scanning,
    Metadata,
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct TaskDto {
    pub library_id: i64,
    pub phase: TaskPhase,
    pub done: u64,
    pub total: u64,
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct LibraryActivity {
    /// The scan running right now.
    pub running: Option<TaskDto>,
    /// Libraries waiting to be scanned.
    pub queued: Vec<i64>,
    /// The full index of the files, which runs beside scans.
    pub index: IndexActivity,
}

/// The library index: the server reading every file, first for its tracks, then for its
/// keyframes. It runs in the background after scans until an admin pauses it.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct IndexActivity {
    pub state: IndexState,
    /// What it's reading files for right now.
    pub phase: Option<IndexPhase>,
    /// Why it reads nothing although files are left (its state is `running`). It goes on
    /// after the next scan. `None`: it didn't stop.
    pub stopped: Option<IndexStopped>,
    /// Files in every library.
    pub files: u64,
    /// Files whose tracks are known (or that couldn't be read).
    pub analyzed: u64,
    /// Files indexed for seeking. `None`: that index is turned off
    /// (`library.extract_keyframes`).
    pub keyframes: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum IndexState {
    /// Reading files, or waiting to: see `stopped`.
    Running,
    /// An admin paused it; it stays paused until resumed.
    Paused,
    /// Every file is read.
    Done,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub enum IndexStopped {
    /// ffprobe can't be started.
    FfprobeMissing,
    /// The files left can't be read for now: a disk is away, or ffprobe was stopped or took
    /// too long.
    FilesUnreadable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum IndexPhase {
    /// Tracks, duration and chapters.
    Analyzing,
    /// Keyframes, for seeking and quality switching: a read of each whole file.
    Keyframes,
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct DirectoryParams {
    /// Folder to list. Empty: the file-system roots.
    pub path: Option<String>,
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DirectoryListing {
    pub path: String,
    pub parent: Option<String>,
    pub directories: Vec<DirectoryEntry>,
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DirectoryEntry {
    pub name: String,
    pub path: String,
}

// ---- items --------------------------------------------------------------------------------

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ImageRef {
    pub kind: ImageKind,
    /// Changes whenever the image changes; pass it as `?tag=` for long-lived caching.
    pub tag: i64,
    /// `#rrggbb` average color, to fill the box while the image loads (absent until the
    /// server has computed it).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct UserDataDto {
    pub position_ms: i64,
    pub played: bool,
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ItemSummaryDto {
    pub id: i64,
    pub library_id: i64,
    pub parent_id: Option<i64>,
    pub kind: ItemKind,
    pub title: String,
    pub year: Option<i32>,
    /// Season number (seasons) or episode number (episodes).
    pub index_number: Option<i32>,
    /// Last episode of a multi-episode file.
    pub index_number_end: Option<i32>,
    pub premiere_date: Option<String>,
    pub runtime_ms: Option<i64>,
    pub community_rating: Option<f64>,
    pub images: Vec<ImageRef>,
    /// Technical facts for optional badges (DESIGN.md §6.2) and list columns. For a caller
    /// whose role hides file details, everything in it but `missingMetadata` is `null`.
    pub media: MediaFacts,
    pub child_count: i64,
    /// Unwatched episodes (series and seasons).
    pub unplayed_count: i64,
    pub user_data: UserDataDto,
    pub created_at: i64,
}

/// The largest video among an item's files (for a series, any episode's), and its size.
/// File details: all `null` but `missingMetadata` for a caller whose role hides them
/// (`fileDetails: false` on their account).
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MediaFacts {
    pub resolution: Option<Resolution>,
    pub width: Option<i64>,
    pub height: Option<i64>,
    /// ffprobe codec name, e.g. `hevc`.
    pub video_codec: Option<String>,
    /// `hdr10` | `hlg` | `dolby_vision`.
    pub hdr: Option<String>,
    /// Bytes on disk (all files). `null` for a caller whose role hides file details.
    pub size: Option<i64>,
    /// No overview, or no poster (movies, series).
    pub missing_metadata: bool,
}

/// Resolution class; width counts too (a 1920×800 film is `fhd`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum Resolution {
    Sd,
    Hd,
    Fhd,
    Uhd,
}

impl Resolution {
    pub fn of(width: Option<i64>, height: Option<i64>) -> Option<Self> {
        let (w, h) = (width.unwrap_or(0), height?);
        Some(if w >= 3200 || h >= 2000 {
            Self::Uhd
        } else if w >= 1800 || h >= 1000 {
            Self::Fhd
        } else if w >= 1200 || h >= 700 {
            Self::Hd
        } else {
            Self::Sd
        })
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "sd" => Some(Self::Sd),
            "hd" => Some(Self::Hd),
            "fhd" => Some(Self::Fhd),
            "uhd" => Some(Self::Uhd),
            _ => None,
        }
    }

    pub fn to_db(self) -> truckbed_db::items::Resolution {
        match self {
            Self::Sd => truckbed_db::items::Resolution::Sd,
            Self::Hd => truckbed_db::items::Resolution::Hd,
            Self::Fhd => truckbed_db::items::Resolution::FullHd,
            Self::Uhd => truckbed_db::items::Resolution::Uhd,
        }
    }

    pub fn from_db(r: truckbed_db::items::Resolution) -> Self {
        match r {
            truckbed_db::items::Resolution::Sd => Self::Sd,
            truckbed_db::items::Resolution::Hd => Self::Hd,
            truckbed_db::items::Resolution::FullHd => Self::Fhd,
            truckbed_db::items::Resolution::Uhd => Self::Uhd,
        }
    }
}

/// Summaries as this user may see them ([`ItemSummaryDto::for_user`]).
pub fn summaries(rows: Vec<ItemSummary>, user: &User) -> Vec<ItemSummaryDto> {
    rows.into_iter()
        .map(|row| ItemSummaryDto::for_user(row, user))
        .collect()
}

pub fn image_refs(images: [(ImageKind, Option<i64>, Option<String>); 4]) -> Vec<ImageRef> {
    images
        .into_iter()
        .filter_map(|(kind, tag, color)| {
            tag.map(|tag| ImageRef {
                kind,
                tag,
                // "" marks an image whose color couldn't be computed.
                color: color.filter(|c| !c.is_empty()),
            })
        })
        .collect()
}

impl ItemSummaryDto {
    /// The summary as this user may see it: without the technical facts when their role
    /// hides file details.
    pub fn for_user(s: ItemSummary, user: &User) -> Self {
        let details = user.file_details;
        Self {
            id: s.id,
            library_id: s.library_id,
            parent_id: s.parent_id,
            kind: s.kind.0,
            title: s.title,
            year: s.year,
            index_number: s.index_number,
            index_number_end: s.index_number_end,
            premiere_date: s.premiere_date,
            runtime_ms: s.runtime_ms,
            community_rating: s.community_rating,
            images: image_refs([
                (ImageKind::Poster, s.poster_tag, s.poster_color),
                (ImageKind::Backdrop, s.backdrop_tag, s.backdrop_color),
                (ImageKind::Thumb, s.thumb_tag, s.thumb_color),
                (ImageKind::Logo, s.logo_tag, None),
            ]),
            media: MediaFacts {
                resolution: Resolution::of(s.video_width, s.video_height).filter(|_| details),
                width: s.video_width.filter(|_| details),
                height: s.video_height.filter(|_| details),
                video_codec: s.video_codec.filter(|_| details),
                hdr: s.hdr.filter(|_| details),
                size: details.then_some(s.total_size),
                missing_metadata: s.missing_metadata,
            },
            child_count: s.child_count,
            unplayed_count: s.unplayed_count,
            user_data: UserDataDto {
                position_ms: s.position_ms,
                played: s.played,
            },
            created_at: s.created_at,
        }
    }
}

/// What a library view is sorted by. Titles without the value sort last in either direction
/// (except by size, where they count as 0 bytes).
/// - `release_date`: the premiere date; a title with only a year counts as that year's
///   1 January.
/// - `resolution`: the largest picture among the title's files (a series: among its
///   episodes'): its class (SD, 720p, 1080p, 4K, as the resolution filter counts them), then
///   its width, then its height.
///
/// `size` and `resolution` are file details: refused (403) for a caller whose role hides
/// them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum SortField {
    #[default]
    Title,
    DateAdded,
    ReleaseDate,
    Rating,
    Runtime,
    Size,
    Resolution,
}

impl SortField {
    /// Sorting by it shows a file detail (size, bitrate, codecs).
    pub fn is_file_detail(self) -> bool {
        match self {
            Self::Size | Self::Resolution => true,
            Self::Title | Self::DateAdded | Self::ReleaseDate | Self::Rating | Self::Runtime => {
                false
            }
        }
    }
}

/// How a library view groups its titles.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum GroupBy {
    /// One list.
    #[default]
    None,
    /// A section per genre (`GET /libraries/{id}/items/genres`), each listed with the
    /// items list's `genre` or `noGenre`.
    Genre,
}

/// The 403 for sorting or filtering by a file detail when the caller's role hides them: the
/// order and the matches would tell what the fields don't.
pub fn file_details_hidden() -> crate::error::ApiError {
    crate::error::ApiError::forbidden(
        "your role doesn't show file details, so it can't sort or filter by them",
    )
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum SortOrder {
    #[default]
    Asc,
    Desc,
}

#[derive(Debug, Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query)]
pub struct ListItemsParams {
    #[serde(default)]
    pub sort: SortField,
    #[serde(default)]
    pub order: SortOrder,
    /// Case-insensitive title search.
    pub search: Option<String>,
    /// `true`: watched only; `false`: not yet watched.
    pub played: Option<bool>,
    /// Comma-separated resolution classes (`sd,hd,fhd,uhd`); any of them matches. This,
    /// `codec`, `hdr`, `minSize` and `maxSize` filter by file details: 403 for a caller
    /// whose role hides them.
    pub resolution: Option<String>,
    /// Comma-separated video codecs (ffprobe names: `h264,hevc`); any of them matches.
    pub codec: Option<String>,
    /// `true`: HDR only; `false`: SDR only.
    pub hdr: Option<bool>,
    /// Added in the last N days.
    pub added_within_days: Option<i64>,
    /// Total size on disk, bytes.
    pub min_size: Option<i64>,
    pub max_size: Option<i64>,
    /// `true`: items missing an overview or poster.
    pub missing_metadata: Option<bool>,
    /// The filter builder's rules: a `FilterGroup` as JSON.
    pub filter: Option<String>,
    /// Only titles with this genre (1–200 characters), compared without regard to the case of
    /// ASCII letters: one section of a view grouped by genre.
    pub genre: Option<String>,
    /// `true`: only titles without a genre (the last section of a view grouped by genre). Not
    /// together with `genre`.
    pub no_genre: Option<bool>,
    /// Page size, 1–500 (default 100).
    pub limit: Option<i64>,
    #[serde(default)]
    pub offset: i64,
}

/// What a library's filter menus can offer: only values that occur in it. For a caller
/// whose role hides file details, `resolutions` and `videoCodecs` are empty and `hdr` is
/// `false`.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct LibraryFilterOptions {
    pub resolutions: Vec<Resolution>,
    pub video_codecs: Vec<String>,
    /// Any HDR video in the library.
    pub hdr: bool,
    /// Genres of the library's titles (for the filter builder).
    pub genres: Vec<String>,
}

/// One section of a library view grouped by genre.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct GenreSectionDto {
    /// The heading. Genres that differ only in the case of ASCII letters are one section,
    /// spelled as the variant that sorts first byte by byte (capitals first: `Sci-Fi` over
    /// `sci-fi`). `null`: the titles without a genre, always the last section.
    pub genre: Option<String>,
    /// Titles in it. A title with several genres is in each of their sections.
    pub count: i64,
}

/// A library view's genre sections, alphabetical (`GET /libraries/{id}/items/genres`).
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct GenreSections {
    pub sections: Vec<GenreSectionDto>,
    /// Titles in the view, each counted once.
    pub total: i64,
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ItemPage {
    pub items: Vec<ItemSummaryDto>,
    pub total: i64,
    pub offset: i64,
    pub limit: i64,
}

#[derive(Debug, Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query)]
pub struct HomeParams {
    /// Only items from this library.
    pub library_id: Option<i64>,
    /// 1–100 (default 20).
    pub limit: Option<i64>,
}

#[derive(Debug, Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query)]
pub struct SearchParams {
    /// Text to find in titles, without regard to case and accents.
    pub q: String,
    /// 1–200 (default 50).
    pub limit: Option<i64>,
}

/// Titles to look for in the libraries (`POST /items/match`), each by its ids at providers
/// such as TMDB.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MatchRequest {
    /// At most 50.
    pub items: Vec<MatchWanted>,
}

/// One title to look for.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MatchWanted {
    pub kind: MatchKind,
    /// Provider (1-32 of `a-z`, `0-9` and `_`, such as `tmdb` or `imdb`) to the title's id
    /// there (1-64 characters). At most 8. A title with any of them matches.
    pub ids: std::collections::BTreeMap<String, String>,
}

/// What a looked-for title is. Seasons and episodes aren't looked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum MatchKind {
    Movie,
    Series,
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MatchResult {
    /// For each looked-for title, in order: the id of a movie or series of that kind with any
    /// of its ids, in a library the caller can see (the lowest id when several are), or null.
    pub matches: Vec<Option<i64>>,
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ParentRef {
    pub id: i64,
    pub kind: ItemKind,
    pub title: String,
    pub index_number: Option<i32>,
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ExternalId {
    pub provider: String,
    pub value: String,
}

/// A stream of a file. For a caller whose role hides file details, only what a player needs
/// to offer tracks and versions stays: `index`, `kind`, `language`, `title`, the `is...`
/// flags, a video stream's `width` and `height`, and a subtitle stream's `codec`. Every
/// other field is `null`.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct StreamDto {
    pub index: i32,
    pub kind: StreamKind,
    pub codec: Option<String>,
    pub profile: Option<String>,
    pub language: Option<String>,
    pub title: Option<String>,
    pub is_default: bool,
    pub is_forced: bool,
    pub is_hearing_impaired: bool,
    pub is_commentary: bool,
    pub width: Option<i32>,
    pub height: Option<i32>,
    pub frame_rate: Option<f64>,
    pub bit_depth: Option<i32>,
    /// `hdr10`, `hlg` or `dolby_vision`.
    pub hdr: Option<String>,
    pub channels: Option<i32>,
    pub channel_layout: Option<String>,
    pub sample_rate: Option<i32>,
    pub bitrate: Option<i64>,
}

impl StreamDto {
    /// The stream with (`details`) or without its file details.
    pub fn new(s: MediaStream, details: bool) -> Self {
        let kind = s.kind.unwrap_or(StreamKind::Data);
        if !details {
            // The picture size labels versions and bounds the quality menu; a subtitle's
            // format says whether a player can draw it.
            let video = kind == StreamKind::Video;
            return Self {
                index: s.index,
                kind,
                codec: s.codec.filter(|_| kind == StreamKind::Subtitle),
                profile: None,
                language: s.language,
                title: s.title,
                is_default: s.is_default,
                is_forced: s.is_forced,
                is_hearing_impaired: s.is_hearing_impaired,
                is_commentary: s.is_commentary,
                width: s.width.filter(|_| video),
                height: s.height.filter(|_| video),
                frame_rate: None,
                bit_depth: None,
                hdr: None,
                channels: None,
                channel_layout: None,
                sample_rate: None,
                bitrate: None,
            };
        }
        Self {
            index: s.index,
            kind,
            codec: s.codec,
            profile: s.profile,
            language: s.language,
            title: s.title,
            is_default: s.is_default,
            is_forced: s.is_forced,
            is_hearing_impaired: s.is_hearing_impaired,
            is_commentary: s.is_commentary,
            width: s.width,
            height: s.height,
            frame_rate: s.frame_rate,
            bit_depth: s.bit_depth,
            hdr: s.hdr,
            channels: s.channels,
            channel_layout: s.channel_layout,
            sample_rate: s.sample_rate,
            bitrate: s.bitrate,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ExternalSubtitleDto {
    pub id: i64,
    pub codec: String,
    pub language: Option<String>,
    pub is_forced: bool,
    pub is_hearing_impaired: bool,
}

impl From<ExternalSubtitle> for ExternalSubtitleDto {
    fn from(s: ExternalSubtitle) -> Self {
        Self {
            id: s.id,
            codec: s.codec,
            language: s.language,
            is_forced: s.is_forced,
            is_hearing_impaired: s.is_hearing_impaired,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ChapterDto {
    pub start_ms: i64,
    pub end_ms: i64,
    pub title: Option<String>,
}

impl From<Chapter> for ChapterDto {
    fn from(c: Chapter) -> Self {
        Self {
            start_ms: c.start_ms,
            end_ms: c.end_ms,
            title: c.title,
        }
    }
}

/// One file (version) of an item. For a caller whose role hides file details, `fileName`,
/// `path`, `size`, `container`, `bitrate` and `probeError` are left out (`null`), and the
/// streams carry less (see `StreamDto`); `id`, `durationMs`, the subtitles and the chapters
/// stay.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MediaFileDto {
    pub id: i64,
    /// `null` for a caller whose role hides file details.
    pub file_name: Option<String>,
    /// Full path on the server. Only included with the `manage_libraries` permission (and
    /// file details).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// Bytes. `null` for a caller whose role hides file details.
    pub size: Option<i64>,
    pub container: Option<String>,
    pub duration_ms: Option<i64>,
    pub bitrate: Option<i64>,
    /// Set when ffprobe refused the file.
    pub probe_error: Option<String>,
    pub streams: Vec<StreamDto>,
    pub external_subtitles: Vec<ExternalSubtitleDto>,
    pub chapters: Vec<ChapterDto>,
}

impl MediaFileDto {
    pub fn new(
        f: MediaFile,
        streams: Vec<MediaStream>,
        subs: Vec<ExternalSubtitle>,
        chapters: Vec<Chapter>,
        user: &User,
    ) -> Self {
        let details = user.file_details;
        let file_name = std::path::Path::new(&f.path)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        // Where a file is on the server is for people who manage the libraries.
        let include_path = details && user.can(Permission::ManageLibraries);
        Self {
            id: f.id,
            file_name: details.then_some(file_name),
            path: include_path.then_some(f.path),
            size: details.then_some(f.size),
            container: f.container.filter(|_| details),
            duration_ms: f.duration_ms,
            bitrate: f.bitrate.filter(|_| details),
            probe_error: f.probe_error.filter(|_| details),
            streams: streams
                .into_iter()
                .map(|s| StreamDto::new(s, details))
                .collect(),
            external_subtitles: subs.into_iter().map(Into::into).collect(),
            chapters: chapters.into_iter().map(Into::into).collect(),
        }
    }
}

/// A season or episode in its parent's list: the summary plus the overview shown beside it.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ChildItemDto {
    #[serde(flatten)]
    pub summary: ItemSummaryDto,
    pub overview: Option<String>,
}

impl ChildItemDto {
    /// See [`ItemSummaryDto::for_user`].
    pub fn for_user(c: ChildSummary, user: &User) -> Self {
        Self {
            summary: ItemSummaryDto::for_user(c.summary, user),
            overview: c.overview,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ItemDetailDto {
    #[serde(flatten)]
    pub summary: ItemSummaryDto,
    pub original_title: Option<String>,
    pub overview: Option<String>,
    pub tagline: Option<String>,
    pub official_rating: Option<String>,
    pub genres: Vec<String>,
    pub studios: Vec<String>,
    pub external_ids: Vec<ExternalId>,
    /// Nearest first: season, then series (for episodes).
    pub parents: Vec<ParentRef>,
    pub files: Vec<MediaFileDto>,
    pub play_count: i64,
    pub last_played_at: Option<i64>,
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ProgressRequest {
    pub position_ms: i64,
    /// Lets the server mark the item played near the end (credits).
    pub duration_ms: Option<i64>,
    /// The playback this report is from (`sessionId` of the playback info). It keeps a
    /// direct-play session alive.
    pub session_id: Option<String>,
    /// What the player is doing. A change to or from `paused` is published as
    /// `playback_paused` or `playback_resumed`.
    pub state: Option<truckbed_core::model::PlaybackState>,
}

/// The watch state after a progress report.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ProgressDto {
    pub position_ms: i64,
    pub played: bool,
    /// The report named a playback that isn't live any more (it went quiet, an admin
    /// stopped it, or the server restarted). Start playback again to carry on.
    pub session_ended: bool,
    /// The session ended because someone else stopped it. The player says so instead of
    /// carrying on by itself; the viewer can start it again.
    pub session_stopped: bool,
    /// Why the session ended, when the player should say so rather than carry on by
    /// itself: `stopped` by someone else (`sessionStopped`), or `paused_timeout` (it was
    /// paused for longer than the server allows). The viewer can start it again.
    pub stop_reason: Option<StopReason>,
    /// The message the stop came with, if any.
    pub stop_message: Option<PlayerMessage>,
    /// Messages for the viewer that arrived since the last report, oldest first. Each is
    /// sent once.
    pub messages: Vec<PlayerMessage>,
}

/// Why the server ended a playback its player still names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum StopReason {
    /// Someone who manages users stopped it.
    Stopped,
    /// It was paused for longer than `playback.paused_timeout_minutes`.
    PausedTimeout,
}

/// A message to a playback's viewer from someone who manages users.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PlayerMessage {
    /// Unique while the server runs.
    pub id: i64,
    pub text: String,
    /// When it was sent, unix ms.
    pub sent_at: i64,
    /// The sender's display name.
    pub sender_name: String,
}

/// The longest message to a player, in characters.
pub const MESSAGE_MAX_CHARS: usize = 500;

/// A message to send to a player.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MessageRequest {
    /// 1 to 500 characters, once spaces at either end are trimmed.
    pub text: String,
}

/// How many playbacks a message to everyone watching reached.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MessageSent {
    pub sent: u32,
}

/// Stopping a playback, optionally with a message to its viewer.
#[derive(Debug, Default, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StopRequest {
    /// Shown to the viewer with the "stopped" notice: 1 to 500 characters, once spaces at
    /// either end are trimmed. Empty or missing: none.
    #[serde(default)]
    pub message: Option<String>,
}

#[derive(Debug, Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query)]
pub struct ImageParams {
    /// Scale down to at most this width (rounded up to a standard size).
    pub max_width: Option<u32>,
    /// The image's tag; when present the response is cached for a year.
    pub tag: Option<i64>,
}

#[derive(Debug, Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query)]
pub struct StreamParams {
    /// The file the session plays (default: that one).
    pub file_id: Option<i64>,
    /// The direct-play session the URL belongs to (the playback info's `url` carries it).
    /// The file is served only while that session is live.
    pub session: String,
}

// ---- preferences --------------------------------------------------------------------------

/// Per-user UI preferences (DESIGN.md §10–11). Stored server-side so they follow the user
/// to every device. Missing fields take their defaults, except the three language fields,
/// which keep their saved values (see `PUT /me/preferences`); unknown fields are dropped.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", default)]
pub struct UserPreferences {
    /// Show 4K/HDR badges on cards.
    pub show_tech_badges: bool,
    pub density: Density,
    /// Start the next episode automatically, after a countdown.
    pub autoplay_next: bool,
    pub subtitle_size: SubtitleSize,
    /// Dark box behind subtitles.
    pub subtitle_background: bool,
    /// Color of subtitle text.
    pub subtitle_color: SubtitleColor,
    /// Edge around subtitle letters, for contrast without (or with) the box.
    pub subtitle_edge: SubtitleEdge,
    /// Single-letter keyboard shortcuts (DESIGN.md §10).
    pub keyboard_shortcuts: bool,
    /// Your own theme; `null` for the server's. Only a role that lets its accounts choose
    /// takes one, and only themes the role allows. `GET /appearance` says what you wear.
    pub theme: Option<ThemeChoice>,
    /// The audio language to pick at playback start, as an ISO 639 code (any form: `de`,
    /// `ger`, `deu`; stored as ISO 639-2/B). `null` for your role's.
    pub audio_language: Option<String>,
    /// The subtitle language to pick, in the same form. `null` for your role's.
    pub subtitle_language: Option<String>,
    /// When subtitles show. `null` for your role's.
    pub subtitle_mode: Option<SubtitleMode>,
    /// Open/closed state of disclosure panels, by panel id (e.g. `techDetails`).
    #[schema(value_type = std::collections::BTreeMap<String, bool>)]
    pub disclosure: std::collections::BTreeMap<String, bool>,
    /// View settings per library, keyed by library id.
    #[schema(value_type = std::collections::BTreeMap<String, LibraryViewPrefs>)]
    pub libraries: std::collections::BTreeMap<String, LibraryViewPrefs>,
}

impl Default for UserPreferences {
    fn default() -> Self {
        Self {
            show_tech_badges: false,
            density: Density::Comfortable,
            autoplay_next: true,
            subtitle_size: SubtitleSize::Medium,
            subtitle_background: true,
            subtitle_color: SubtitleColor::White,
            subtitle_edge: SubtitleEdge::Outline,
            keyboard_shortcuts: true,
            theme: None,
            audio_language: None,
            subtitle_language: None,
            subtitle_mode: None,
            disclosure: Default::default(),
            libraries: Default::default(),
        }
    }
}

/// The theme choice in a stored preferences document. A name that is no theme can't be worn:
/// a choice that shows one is no choice, and one it doesn't show becomes that field's default.
fn stored_theme(mut stored: serde_json::Value) -> Option<ThemeChoice> {
    let fields = stored.as_object_mut()?;
    let pair = fields.get("matchDevice") == Some(&serde_json::Value::Bool(true));
    for (field, shown) in [("theme", !pair), ("darkTheme", pair), ("lightTheme", pair)] {
        let names_a_theme = |name: &serde_json::Value| {
            let name = name.as_str().map(str::parse::<ThemeId>);
            matches!(name, Some(Ok(_)))
        };
        if fields.get(field).is_some_and(|name| !names_a_theme(name)) {
            if shown {
                return None;
            }
            fields.remove(field);
        }
    }
    serde_json::from_value(stored).ok()
}

impl UserPreferences {
    /// Reads a stored document; `None` when it isn't one. Its theme choice is read on its own
    /// ([`stored_theme`]): a theme that is gone costs nobody the rest of their preferences.
    pub fn from_stored(data: &str) -> Option<Self> {
        let mut document: serde_json::Value = serde_json::from_str(data).ok()?;
        let theme = document.get_mut("theme").map(serde_json::Value::take);
        let mut prefs: Self = serde_json::from_value(document).ok()?;
        prefs.theme = theme.and_then(stored_theme);
        Some(prefs)
    }

    /// The three language defaults, as they are stored here.
    pub fn languages(&self) -> LanguageDefaults {
        LanguageDefaults {
            audio_language: self.audio_language.clone(),
            subtitle_language: self.subtitle_language.clone(),
            subtitle_mode: self.subtitle_mode,
        }
    }

    /// Puts each language in its stored form; a message for a value that is no language code.
    pub fn canonicalize(&mut self) -> Result<(), String> {
        let languages = self.languages().canonical()?;
        self.audio_language = languages.audio_language;
        self.subtitle_language = languages.subtitle_language;
        Ok(())
    }

    /// Bounds that keep one user's document small.
    pub fn validate(&self) -> Result<(), String> {
        if self.disclosure.len() > 200 || self.disclosure.keys().any(|k| k.len() > 64) {
            return Err("too many disclosure entries".into());
        }
        if self.libraries.len() > 500 || self.libraries.keys().any(|k| k.parse::<i64>().is_err()) {
            return Err("libraries must be keyed by library id".into());
        }
        for lib in self.libraries.values() {
            if lib.columns.len() > 30
                || lib.filters.codecs.len() > 30
                || lib.filters.resolutions.len() > 4
            {
                return Err("too many columns or filter values".into());
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum Density {
    #[default]
    Comfortable,
    Compact,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum SubtitleSize {
    Small,
    #[default]
    Medium,
    Large,
}

/// Subtitle text colors: the usual caption palette, each readable on the dark box.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum SubtitleColor {
    #[default]
    White,
    Yellow,
    Cyan,
    Green,
}

/// How subtitle letters are edged (the usual caption edge styles).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum SubtitleEdge {
    None,
    /// A dark outline all round.
    #[default]
    Outline,
    /// A soft shadow down and to the right.
    Shadow,
    /// Lit from above: a dark edge below.
    Raised,
    /// Pressed in: a dark edge above.
    Depressed,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum LibraryView {
    #[default]
    Grid,
    List,
}

/// How one library is shown: remembered per user (DESIGN.md §5.2).
#[derive(Debug, Clone, Default, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", default)]
pub struct LibraryViewPrefs {
    pub view: LibraryView,
    pub sort: SortField,
    pub order: SortOrder,
    pub group: GroupBy,
    pub filters: LibraryFilters,
    /// Visible list-view columns, in order (empty: the defaults).
    pub columns: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", default)]
pub struct LibraryFilters {
    pub played: Option<bool>,
    pub resolutions: Vec<Resolution>,
    pub codecs: Vec<String>,
    pub hdr: Option<bool>,
    pub added_within_days: Option<i64>,
    pub missing_metadata: Option<bool>,
}

// ---- "More filters" and smart views (DESIGN.md §10) ---------------------------------------

/// The filter builder's rules: every rule and nested group must match (`all`) or at least one
/// (`any`). At most 50 rules in all, nested 3 deep. Sent to `GET /libraries/{id}/items` as
/// the `filter` query parameter (JSON).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct FilterGroup {
    #[serde(rename = "match")]
    pub match_: FilterMatch,
    #[serde(default)]
    pub rules: Vec<FilterRule>,
    #[serde(default)]
    #[schema(no_recursion)]
    pub groups: Vec<FilterGroup>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum FilterMatch {
    All,
    Any,
}

/// One rule. Which `op`s and which `value` type each field takes:
/// - `title`: `contains`/`notContains`, text;
/// - `genre`, `codec`: `is`/`isNot`, text (`codec`: an ffprobe name such as `hevc`);
/// - `resolution`: `is`/`isNot`, `sd`/`hd`/`fhd`/`uhd`;
/// - `year`: `is`/`isNot`/`gt`/`lt`, integer;
/// - `rating`: `gt`/`lt`, number (0–10);
/// - `runtime` (minutes), `size` (bytes): `gt`/`lt`, integer;
/// - `added` (days ago): `lt` (within N days) / `gt` (longer ago), integer;
/// - `hdr`, `played`, `missingMetadata`: `is`, boolean.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct FilterRule {
    pub field: FilterField,
    pub op: FilterOp,
    pub value: serde_json::Value,
}

/// What a filter rule looks at. `resolution`, `codec`, `hdr` and `size` are file details:
/// a filter that uses one is refused (403) for a caller whose role hides them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub enum FilterField {
    Title,
    Genre,
    Year,
    Rating,
    Runtime,
    Resolution,
    Codec,
    Hdr,
    Added,
    Size,
    Played,
    MissingMetadata,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub enum FilterOp {
    Is,
    IsNot,
    Contains,
    NotContains,
    Gt,
    Lt,
}

impl FilterField {
    /// Filtering by it shows a file detail (size, bitrate, codecs).
    pub fn is_file_detail(self) -> bool {
        match self {
            Self::Resolution | Self::Codec | Self::Hdr | Self::Size => true,
            Self::Title
            | Self::Genre
            | Self::Year
            | Self::Rating
            | Self::Runtime
            | Self::Added
            | Self::Played
            | Self::MissingMetadata => false,
        }
    }
}

const MAX_FILTER_RULES: usize = 50;
const MAX_FILTER_DEPTH: usize = 3;

impl FilterGroup {
    /// A rule here, or in a nested group, looks at a file detail.
    pub fn uses_file_details(&self) -> bool {
        self.rules.iter().any(|r| r.field.is_file_detail())
            || self.groups.iter().any(Self::uses_file_details)
    }

    /// Checks the rules and turns them into the database's filter (a message on bad input).
    pub fn to_db(&self) -> Result<truckbed_db::items::FilterExpr, String> {
        let mut rules = 0;
        self.convert(1, &mut rules)
    }

    fn convert(
        &self,
        depth: usize,
        rules: &mut usize,
    ) -> Result<truckbed_db::items::FilterExpr, String> {
        use truckbed_db::items::FilterExpr;
        if depth > MAX_FILTER_DEPTH {
            return Err(format!(
                "filter groups nest at most {MAX_FILTER_DEPTH} deep"
            ));
        }
        *rules += self.rules.len();
        if *rules > MAX_FILTER_RULES {
            return Err(format!("a filter has at most {MAX_FILTER_RULES} rules"));
        }
        let mut parts = self
            .rules
            .iter()
            .map(|r| r.to_db().map(FilterExpr::Rule))
            .collect::<Result<Vec<_>, _>>()?;
        for g in &self.groups {
            parts.push(g.convert(depth + 1, rules)?);
        }
        Ok(match self.match_ {
            FilterMatch::All => FilterExpr::All(parts),
            FilterMatch::Any => FilterExpr::Any(parts),
        })
    }
}

impl FilterRule {
    fn to_db(&self) -> Result<truckbed_db::items::FilterRule, String> {
        use truckbed_db::items::{Cmp, FilterRule as R};
        let field = serde_json::to_value(self.field).unwrap_or_default();
        let field = field.as_str().unwrap_or("?");
        let bad_op = || format!("{field} can't use {:?}", self.op);
        let text = || -> Result<String, String> {
            match self.value.as_str().map(str::trim) {
                Some(v) if !v.is_empty() && v.chars().count() <= 200 => Ok(v.to_owned()),
                _ => Err(format!("{field} needs a text value (1–200 characters)")),
            }
        };
        let int = || -> Result<i64, String> {
            self.value
                .as_i64()
                .filter(|v| *v >= 0)
                .ok_or_else(|| format!("{field} needs a whole number, 0 or more"))
        };
        let boolean = || {
            self.value
                .as_bool()
                .ok_or_else(|| format!("{field} needs true or false"))
        };
        let negated = || match self.op {
            FilterOp::Is => Ok(false),
            FilterOp::IsNot => Ok(true),
            _ => Err(bad_op()),
        };
        let compare = |allowed: &[FilterOp]| -> Result<Cmp, String> {
            if !allowed.contains(&self.op) {
                return Err(bad_op());
            }
            Ok(match self.op {
                FilterOp::Is => Cmp::Eq,
                FilterOp::IsNot => Cmp::Ne,
                FilterOp::Gt => Cmp::Gt,
                _ => Cmp::Lt,
            })
        };
        let only_is = || {
            if self.op == FilterOp::Is {
                Ok(())
            } else {
                Err(bad_op())
            }
        };
        use FilterOp::{Gt, Is, IsNot, Lt};
        Ok(match self.field {
            FilterField::Title => match self.op {
                FilterOp::Contains => R::Title(text()?, false),
                FilterOp::NotContains => R::Title(text()?, true),
                _ => return Err(bad_op()),
            },
            FilterField::Genre => R::Genre(text()?, negated()?),
            FilterField::Codec => R::Codec(text()?.to_lowercase(), negated()?),
            FilterField::Resolution => {
                let r = text()?;
                let r = Resolution::parse(&r)
                    .ok_or_else(|| format!("unknown resolution {r:?} (sd, hd, fhd, uhd)"))?;
                R::Resolution(r.to_db(), negated()?)
            }
            FilterField::Year => R::Year(compare(&[Is, IsNot, Gt, Lt])?, int()?),
            FilterField::Rating => {
                let cmp = compare(&[Gt, Lt])?;
                let v = self
                    .value
                    .as_f64()
                    .filter(|v| (0.0..=10.0).contains(v))
                    .ok_or_else(|| "rating needs a number from 0 to 10".to_owned())?;
                R::Rating(cmp, v)
            }
            FilterField::Runtime => R::RuntimeMinutes(compare(&[Gt, Lt])?, int()?),
            FilterField::Size => R::SizeBytes(compare(&[Gt, Lt])?, int()?),
            FilterField::Added => R::AddedDays(compare(&[Gt, Lt])?, int()?),
            FilterField::Hdr => {
                only_is()?;
                R::Hdr(boolean()?)
            }
            FilterField::Played => {
                only_is()?;
                R::Played(boolean()?)
            }
            FilterField::MissingMetadata => {
                only_is()?;
                R::MissingMetadata(boolean()?)
            }
        })
    }
}

/// What a smart view shows: a library view's sort, grouping, search, chips and filter-builder
/// rules.
#[derive(Debug, Clone, Default, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", default)]
pub struct SavedQuery {
    pub sort: SortField,
    pub order: SortOrder,
    pub group: GroupBy,
    /// Title search.
    pub search: Option<String>,
    pub filters: LibraryFilters,
    pub filter: Option<FilterGroup>,
}

/// A saved library view, listed in its owner's sidebar.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SmartViewDto {
    pub id: i64,
    pub library_id: i64,
    pub name: String,
    pub query: SavedQuery,
}

#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SmartViewRequest {
    pub library_id: i64,
    /// 1–80 characters.
    pub name: String,
    pub query: SavedQuery,
}

/// Every match of a library view, in its order (for selecting all).
#[derive(Debug, Serialize, ToSchema)]
pub struct ItemIds {
    pub ids: Vec<i64>,
}

// ---- playlists ----------------------------------------------------------------------------

/// A playlist: one account's own ordered list of movies and episodes.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PlaylistDto {
    pub id: i64,
    pub name: String,
    /// Titles in it you can see. Titles in libraries you can't see stay in the playlist but
    /// aren't counted or listed.
    pub item_count: i64,
    /// Their running times added up (0 for a title without one).
    pub runtime_ms: i64,
    pub created_at: i64,
    /// When it was renamed or its titles last changed.
    pub updated_at: i64,
}

/// One title in a playlist.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PlaylistEntryDto {
    /// A movie or an episode. Its id names the entry: a title is in a playlist once.
    pub item: ItemSummaryDto,
    /// An episode's series; `null` for a movie.
    pub series_title: Option<String>,
    /// An episode's season number; `null` for a movie.
    pub season_number: Option<i32>,
}

/// A playlist and its titles, in playing order.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PlaylistDetailDto {
    pub playlist: PlaylistDto,
    pub entries: Vec<PlaylistEntryDto>,
}

/// A new playlist, or a playlist's new name.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PlaylistRequest {
    /// 1-80 characters, on one line. Names needn't be unique.
    pub name: String,
}

/// Titles to add to a playlist.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AddToPlaylistRequest {
    /// Movies, episodes, seasons and series, in the order to add them. A season or series
    /// adds its episodes in order.
    pub item_ids: Vec<i64>,
    /// The entry the new ones go before; `null`, or a title that isn't in the playlist,
    /// adds them at the end.
    #[serde(default)]
    pub before: Option<i64>,
}

/// What adding titles to a playlist did.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AddToPlaylistResponse {
    /// Movies and episodes added.
    pub added: i64,
    /// Ones it already held, which stayed where they were.
    pub already_there: i64,
}

/// Where an entry moves.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MoveEntryRequest {
    /// The entry it goes before; `null` moves it to the end.
    #[serde(default)]
    pub before: Option<i64>,
}

// ---- system: problems, devices, live events, bulk actions ----------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    /// Something doesn't work (e.g. a library folder is gone).
    Error,
    /// Works, but worse than it could (e.g. converting on the processor, GPU failed).
    Warning,
}

/// A server-wide problem an admin can act on. Clients show text for `code` (with `params`
/// filled in); `detail` is the technical reason, for a "Details" disclosure.
#[derive(Debug, Clone, PartialEq, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Problem {
    /// `gpu_unavailable`, `ffmpeg_missing`, `ffprobe_missing`, `library_folder_missing`,
    /// `library_folders_overlap`, `scan_failures`, `library_titles_missing`,
    /// `errors_logged`, `restart_required`, `email_links_unavailable`, `plugins_unavailable`,
    /// `plugin_needs_approval`, `plugin_misconfigured`, `plugin_stopped`, `plugin_file_invalid`,
    /// `notification_failing`, `setting_fallback` (the server started with a setting's
    /// default). New codes may be added; show a generic text for unknown ones.
    pub code: String,
    pub severity: Severity,
    /// Values for the message, e.g. `library` and `path`.
    pub params: std::collections::BTreeMap<String, String>,
    pub detail: Option<String>,
}

impl Problem {
    pub fn new(code: &str, severity: Severity) -> Self {
        Self {
            code: code.to_owned(),
            severity,
            params: Default::default(),
            detail: None,
        }
    }

    pub fn param(mut self, key: &str, value: impl Into<String>) -> Self {
        self.params.insert(key.to_owned(), value.into());
        self
    }

    pub fn detail(mut self, detail: impl Into<String>) -> Self {
        self.detail = Some(detail.into());
        self
    }
}

#[derive(Debug, Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query)]
pub struct LogParams {
    /// Only lines newer than this `seq` (for polling).
    pub after: Option<u64>,
    /// Least severe level to include (default `trace`: everything kept).
    pub level: Option<truckbed_core::logs::LogLevel>,
    /// Case-insensitive text to look for in the message or target.
    pub q: Option<String>,
    /// At most this many of the newest matching lines (default 1000, max 5000).
    pub limit: Option<usize>,
}

/// A signed-in device (one session).
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DeviceDto {
    pub id: i64,
    /// As the device named itself at sign-in, e.g. "Firefox on Linux".
    pub device_name: String,
    /// The app, e.g. `truckbed-web`.
    pub client: String,
    pub created_at: i64,
    pub last_seen_at: i64,
    /// The device making this request.
    pub current: bool,
}

/// A playback in progress, for the admin sessions view.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ActiveSession {
    #[serde(flatten)]
    pub info: truckbed_transcode::SessionInfo,
    pub username: Option<String>,
    /// The movie or episode.
    pub item_title: Option<String>,
    /// For episodes: the series.
    pub series_title: Option<String>,
    /// For episodes: season and episode numbers.
    pub season_number: Option<i32>,
    pub episode_number: Option<i32>,
    /// Where the player last reported it was, in ms.
    pub position_ms: Option<i64>,
    pub runtime_ms: Option<i64>,
    /// What the player last said it was doing.
    pub state: truckbed_core::model::PlaybackState,
    /// When the playback started, unix ms. A change of quality or track doesn't restart it.
    pub started_at: i64,
    /// The signed-in device's name and its client app.
    pub device: String,
    pub client: String,
    /// The client's address, through trusted proxies.
    pub address: Option<String>,
    /// From outside `server.local_networks` (or an unknown address), decided when the
    /// playback started: it counts toward its account's remote stream limit and gets the
    /// remote bitrate limit.
    pub remote: bool,
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct BulkPlayedRequest {
    /// Items (movies, episodes, seasons or series); at most 1000.
    pub ids: Vec<i64>,
    pub played: bool,
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct BulkIdsRequest {
    /// At most 1000.
    pub ids: Vec<i64>,
}

/// One item a bulk action couldn't handle.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct BulkFailure {
    pub id: i64,
    /// Same codes as single-item errors, e.g. `not_found`.
    pub code: String,
    pub message: String,
}

/// What a bulk action did: it carries on past failures and reports them here.
#[derive(Debug, Default, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct BulkResult {
    pub succeeded: Vec<i64>,
    pub failed: Vec<BulkFailure>,
}

/// A request body that is a file sent as it is (`format: binary`), e.g. an image or a plugin.
pub struct BinaryBody(#[allow(dead_code)] Vec<u8>);

/// `format: binary` with no `type`: the bytes aren't a JSON string, so a client generator
/// types them as any value (a `Blob` in the browser) rather than as `string`.
impl utoipa::PartialSchema for BinaryBody {
    fn schema() -> utoipa::openapi::RefOr<utoipa::openapi::schema::Schema> {
        use utoipa::openapi::schema::{KnownFormat, ObjectBuilder, SchemaFormat, SchemaType};
        ObjectBuilder::new()
            .schema_type(SchemaType::AnyValue)
            .format(Some(SchemaFormat::KnownFormat(KnownFormat::Binary)))
            .description(Some(
                "A request body that is a file sent as it is (`format: binary`), e.g. an image or a plugin.",
            ))
            .into()
    }
}

impl ToSchema for BinaryBody {}

/// A notification destination (Server → Notifications). Its secret (the webhook URL, bot
/// token or access token) is never sent back: `secretSet` says whether it has one.
#[derive(Debug, Clone, PartialEq, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct NotificationDestination {
    pub id: i64,
    pub name: String,
    pub kind: truckbed_core::model::DestinationKind,
    pub enabled: bool,
    /// What it's told about, in [`NotificationOptions::events`]' order.
    pub events: Vec<truckbed_core::model::NotificationEvent>,
    /// ntfy: the server's URL.
    pub server_url: Option<String>,
    /// ntfy: the topic.
    pub topic: Option<String>,
    /// Telegram: the chat's id (or `@channel`).
    pub chat_id: Option<String>,
    /// Email: the recipient.
    pub email: Option<String>,
    /// Whether the webhook URL (Discord, webhook), bot token (Telegram) or access token
    /// (ntfy) is set.
    pub secret_set: bool,
    /// Why its last notification couldn't be delivered; `null` while it works.
    pub last_error: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

/// A new notification destination. Which fields it needs depends on `kind`; the others are
/// ignored.
#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CreateDestinationRequest {
    /// 1-64 characters, unique.
    pub name: String,
    pub kind: truckbed_core::model::DestinationKind,
    #[serde(default = "yes")]
    pub enabled: bool,
    #[serde(default)]
    pub events: Vec<truckbed_core::model::NotificationEvent>,
    /// ntfy: the server's URL (`https://ntfy.sh` or your own).
    pub server_url: Option<String>,
    /// ntfy: the topic.
    pub topic: Option<String>,
    /// Telegram: the chat's id, or `@channel`.
    pub chat_id: Option<String>,
    /// Email: the recipient.
    pub email: Option<String>,
    /// Discord and webhook: the URL. Telegram: the bot token. ntfy: an access token
    /// (optional).
    pub secret: Option<String>,
}

fn yes() -> bool {
    true
}

/// Changes to a notification destination; what's left out stays. Its kind can't change.
#[derive(Debug, Clone, Default, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct UpdateDestinationRequest {
    pub name: Option<String>,
    pub enabled: Option<bool>,
    pub events: Option<Vec<truckbed_core::model::NotificationEvent>>,
    pub server_url: Option<String>,
    pub topic: Option<String>,
    pub chat_id: Option<String>,
    pub email: Option<String>,
    /// A new secret. Left out or empty: the secret stays as it is, which a new `serverUrl`
    /// doesn't allow.
    pub secret: Option<String>,
    /// Removes the secret: an ntfy destination's access token, the only one that's optional.
    #[serde(default)]
    pub clear_secret: bool,
}

/// An event a destination can be told about.
#[derive(Debug, Clone, PartialEq, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct NotificationEventInfo {
    pub event: truckbed_core::model::NotificationEvent,
    pub group: truckbed_core::model::NotificationGroup,
}

/// What the notifications page offers.
#[derive(Debug, Clone, PartialEq, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct NotificationOptions {
    /// Every event that can notify, in the order to show them.
    pub events: Vec<NotificationEventInfo>,
    /// Every kind of destination, in the order to show them.
    pub kinds: Vec<truckbed_core::model::DestinationKind>,
    /// Email destinations work only once the server's email is set up (`email.smtp_host`).
    pub email_available: bool,
}

/// How a test notification went.
#[derive(Debug, Clone, PartialEq, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct NotificationTestResult {
    pub ok: bool,
    /// What went wrong, in the service's words where it gave any.
    pub error: Option<String>,
}
