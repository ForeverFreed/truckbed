//! Request and response bodies. These are the public contract (via OpenAPI); database
//! rows never leave the server directly.

use nitrate_core::model::{ImageKind, ItemKind, LibraryKind, Role, StreamKind};
use nitrate_db::items::{ExternalSubtitle, ItemSummary, MediaFile, MediaStream};
use nitrate_db::libraries::Library;
use nitrate_db::users::User;
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};

// ---- auth & users -------------------------------------------------------------------------

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct UserDto {
    pub id: i64,
    pub username: String,
    pub display_name: String,
    pub role: Role,
    /// Access to every library, including ones added later.
    pub all_libraries: bool,
    /// Explicit library grants (ignored when `allLibraries` or admin).
    pub library_ids: Vec<i64>,
    pub disabled: bool,
    pub created_at: i64,
}

impl From<User> for UserDto {
    fn from(u: User) -> Self {
        Self {
            id: u.id,
            username: u.username,
            display_name: u.display_name,
            role: u.role,
            all_libraries: u.all_libraries,
            library_ids: u.library_ids,
            disabled: u.disabled,
            created_at: u.created_at,
        }
    }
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
    /// Client app identifier, e.g. "nitrate-web".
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

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CreateUserRequest {
    pub username: String,
    pub password: String,
    pub display_name: Option<String>,
    #[serde(default = "default_role")]
    pub role: Role,
    #[serde(default = "default_true")]
    pub all_libraries: bool,
    #[serde(default)]
    pub library_ids: Vec<i64>,
}

fn default_role() -> Role {
    Role::User
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct UpdateUserRequest {
    pub display_name: Option<String>,
    /// Sets a new password (admin reset). Logs the user out everywhere.
    pub password: Option<String>,
    pub role: Option<Role>,
    pub all_libraries: Option<bool>,
    pub library_ids: Option<Vec<i64>>,
    pub disabled: Option<bool>,
}

// ---- libraries ----------------------------------------------------------------------------

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct LibraryDto {
    pub id: i64,
    pub name: String,
    pub kind: LibraryKind,
    /// Folders on the server. Only included for admins.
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
    /// Re-fetch metadata for every item, not just new ones.
    #[serde(default)]
    pub refresh_metadata: bool,
}

#[derive(Debug, Clone, Copy, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum TaskPhase {
    Scanning,
    Probing,
    Metadata,
    Keyframes,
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
    /// What the library worker is doing right now.
    pub running: Option<TaskDto>,
    /// Libraries waiting to be scanned.
    pub queued: Vec<i64>,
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
    pub child_count: i64,
    /// Unwatched episodes (series and seasons).
    pub unplayed_count: i64,
    pub user_data: UserDataDto,
    pub created_at: i64,
}

pub fn image_refs(tags: [(ImageKind, Option<i64>); 4]) -> Vec<ImageRef> {
    tags.into_iter()
        .filter_map(|(kind, tag)| tag.map(|tag| ImageRef { kind, tag }))
        .collect()
}

impl From<ItemSummary> for ItemSummaryDto {
    fn from(s: ItemSummary) -> Self {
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
                (ImageKind::Poster, s.poster_tag),
                (ImageKind::Backdrop, s.backdrop_tag),
                (ImageKind::Thumb, s.thumb_tag),
                (ImageKind::Logo, s.logo_tag),
            ]),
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

#[derive(Debug, Clone, Copy, Default, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum SortField {
    #[default]
    Title,
    DateAdded,
    Year,
    Rating,
}

#[derive(Debug, Clone, Copy, Default, Deserialize, ToSchema)]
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
    /// Page size, 1–500 (default 100).
    pub limit: Option<i64>,
    #[serde(default)]
    pub offset: i64,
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
    /// Text to find in titles (case-insensitive).
    pub q: String,
    /// 1–200 (default 50).
    pub limit: Option<i64>,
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

impl From<MediaStream> for StreamDto {
    fn from(s: MediaStream) -> Self {
        Self {
            index: s.index,
            kind: s.kind.unwrap_or(StreamKind::Data),
            codec: s.codec,
            profile: s.profile,
            language: s.language,
            title: s.title,
            is_default: s.is_default,
            is_forced: s.is_forced,
            is_hearing_impaired: s.is_hearing_impaired,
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
pub struct MediaFileDto {
    pub id: i64,
    pub file_name: String,
    /// Full path on the server. Only included for admins.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    pub size: i64,
    pub container: Option<String>,
    pub duration_ms: Option<i64>,
    pub bitrate: Option<i64>,
    /// Set when ffprobe couldn't read the file.
    pub probe_error: Option<String>,
    pub streams: Vec<StreamDto>,
    pub external_subtitles: Vec<ExternalSubtitleDto>,
}

impl MediaFileDto {
    pub fn new(
        f: MediaFile,
        streams: Vec<MediaStream>,
        subs: Vec<ExternalSubtitle>,
        include_path: bool,
    ) -> Self {
        let file_name = std::path::Path::new(&f.path)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        Self {
            id: f.id,
            file_name,
            path: include_path.then_some(f.path),
            size: f.size,
            container: f.container,
            duration_ms: f.duration_ms,
            bitrate: f.bitrate,
            probe_error: f.probe_error,
            streams: streams.into_iter().map(Into::into).collect(),
            external_subtitles: subs.into_iter().map(Into::into).collect(),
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
    /// Which file of the item (default: the first).
    pub file_id: Option<i64>,
}
