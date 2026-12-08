// Typed client for the TruckBed API. Types come from src/schema.d.ts, which is generated
// from openapi.json by `dev/truckbed codegen`; CI fails if either is stale.
import createFetchClient, { type ClientOptions } from "openapi-fetch";
import type { components, paths } from "./schema";

export type { components, paths };
type Schemas = components["schemas"];

export type ServerInfo = Schemas["ServerInfo"];
export type ApiErrorBody = Schemas["ApiErrorBody"];
export type User = Schemas["UserDto"];
export type LanguageDefaults = Schemas["LanguageDefaults"];
export type SubtitleMode = Schemas["SubtitleMode"];
export type Role = Schemas["Role"];
export type Library = Schemas["LibraryDto"];
export type LibraryKind = Schemas["LibraryKind"];
export type LibraryActivity = Schemas["LibraryActivity"];
export type Task = Schemas["TaskDto"];
export type TaskPhase = Schemas["TaskPhase"];
export type ItemSummary = Schemas["ItemSummaryDto"];
export type ChildItem = Schemas["ChildItemDto"];
export type ItemDetail = Schemas["ItemDetailDto"];
export type ItemKind = Schemas["ItemKind"];
export type ItemPage = Schemas["ItemPage"];
export type ImageKind = Schemas["ImageKind"];
export type ImageRef = Schemas["ImageRef"];
export type MediaFile = Schemas["MediaFileDto"];
export type MediaStream = Schemas["StreamDto"];
export type ExternalSubtitle = Schemas["ExternalSubtitleDto"];
export type ParentRef = Schemas["ParentRef"];
export type SortField = Schemas["SortField"];
export type SortOrder = Schemas["SortOrder"];
export type GroupBy = Schemas["GroupBy"];
export type GenreSections = Schemas["GenreSections"];
export type GenreSection = Schemas["GenreSectionDto"];
export type DirectoryListing = Schemas["DirectoryListing"];
export type CreateUserRequest = Schemas["CreateUserRequest"];
export type UpdateUserRequest = Schemas["UpdateUserRequest"];
export type ClientCapabilities = Schemas["ClientCapabilities"];
export type PlaybackRequest = Schemas["PlaybackRequest"];
export type PlaybackInfo = Schemas["PlaybackInfo"];
export type PlayMode = Schemas["PlayMode"];
export type PlaybackReason = Schemas["Reason"];
export type SubtitleTrack = Schemas["SubtitleTrack"];
export type HardwareInfo = Schemas["HardwareInfo"];
export type SettingsView = Schemas["SettingsView"];
export type UserPreferences = Schemas["UserPreferences"];
export type SessionInfo = Schemas["SessionInfo"];
export type LibraryViewPrefs = Schemas["LibraryViewPrefs"];
export type LibraryFilters = Schemas["LibraryFilters"];
export type LibraryView = Schemas["LibraryView"];
export type LibraryFilterOptions = Schemas["LibraryFilterOptions"];
export type Resolution = Schemas["Resolution"];
export type MediaFacts = Schemas["MediaFacts"];
export type ActiveSession = Schemas["ActiveSession"];
export type Device = Schemas["DeviceDto"];
export type LogLine = Schemas["LogLine"];
export type LogLevel = Schemas["LogLevel"];
export type Problem = Schemas["Problem"];
export type SettingsAuditEntry = Schemas["SettingsAuditEntry"];
export type ServerEvent = Schemas["Event"];
export type FilterGroup = Schemas["FilterGroup"];
export type FilterRule = Schemas["FilterRule"];
export type FilterField = Schemas["FilterField"];
export type FilterOp = Schemas["FilterOp"];
export type FilterMatch = Schemas["FilterMatch"];
export type SavedQuery = Schemas["SavedQuery"];
export type SmartView = Schemas["SmartViewDto"];
export type Playlist = Schemas["PlaylistDto"];
export type PlaylistEntry = Schemas["PlaylistEntryDto"];
export type PlaylistDetail = Schemas["PlaylistDetailDto"];
export type AddToPlaylistResult = Schemas["AddToPlaylistResponse"];
export type BulkResult = Schemas["BulkResult"];
export type Theme = Schemas["ThemeDto"];
export type ThemeChoice = Schemas["ThemeChoice"];
export type ThemeColors = Schemas["ThemeColors"];
export type ThemeCatalog = Schemas["ThemeCatalog"];
export type Appearance = Schemas["AppearanceDto"];

/** Create a client. `baseUrl` is the server origin, e.g. `https://media.example.com`; omit it in the browser to talk to the origin that served the UI. */
export function createClient(options: ClientOptions = {}) {
  return createFetchClient<paths>(options);
}

export type TruckBedClient = ReturnType<typeof createClient>;

/**
 * URL of an item's artwork, or `null` when the item has no image of that kind.
 * Always sized (`maxWidth`) and tagged, so the response can be cached immutably.
 */
export function itemImageUrl(
  item: { id: number; images: ImageRef[] },
  kind: ImageKind,
  maxWidth: number,
  baseUrl = "",
): string | null {
  const ref = item.images.find((i) => i.kind === kind);
  if (!ref) return null;
  return `${baseUrl}/api/v1/items/${item.id}/images/${kind}?maxWidth=${maxWidth}&tag=${ref.tag}`;
}

/** Direct-play URL of an item's media file (HTTP Range supported). Usable as a `<video src>`. */
export function itemStreamUrl(itemId: number, fileId?: number, baseUrl = ""): string {
  const query = fileId === undefined ? "" : `?fileId=${fileId}`;
  return `${baseUrl}/api/v1/items/${itemId}/stream${query}`;
}