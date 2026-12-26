/**
 * Every TanStack Query key the app uses, in one factory. A key's first segments say what it is
 * part of, so a prefix reaches exactly that part: invalidating `items.all` refetches every title,
 * row and playlist (watched marks show everywhere), `history.all` every history and statistic,
 * `plugins.all` the plugin list with every plugin and its settings. No key is the prefix of
 * another unless it's part of it. A query that can't run yet (no id) keeps its key with
 * `undefined` and passes `skipToken` as its query function.
 */

import type { Period, Whose } from "./history";

export const keys = {
  setup: ["setup"] as const,
  /** The signed-in user alone (some checks match it exactly, `events.ts`). */
  me: ["me"] as const,
  auth: {
    options: ["auth", "options"] as const,
    invite: (token: string | null) => ["auth", "invite", token] as const,
    /** One quick-connect code per attempt. */
    quickConnect: (attempt: number) => ["auth", "quick-connect", attempt] as const,
  },
  /** How the signed-in user signs in (authenticator app, passkeys). */
  security: {
    totp: ["security", "totp"] as const,
    passkeys: ["security", "passkeys"] as const,
  },
  /** The libraries; `activity` (scans and the index) sits under it. */
  libraries: ["libraries"] as const,
  activity: ["libraries", "activity"] as const,
  /** Everything about titles: anything that shows a title's watched mark or position. */
  items: {
    all: ["items"] as const,
    resume: ["items", "resume"] as const,
    latest: (libraryId: number) => ["items", "latest", libraryId] as const,
    libraryPage: (libraryId: number, view: string, page: number) => ["items", "library", libraryId, view, page] as const,
    filterOptions: (libraryId: number) => ["items", "filters", libraryId] as const,
    genreSections: (libraryId: number, view: string) => ["items", "genres", libraryId, view] as const,
    similar: (id: number) => ["items", "similar", id] as const,
    detail: (id: number) => ["items", "detail", id] as const,
    /** The title as one visit to the player found it. */
    toPlay: (id: number) => ["items", "to-play", id] as const,
    children: (id: number | undefined) => ["items", "children", id] as const,
    search: (q: string) => ["items", "search", q] as const,
    quickSearch: (q: string) => ["items", "quick-search", q] as const,
    nextEpisode: (id: number | undefined) => ["items", "next-episode", id] as const,
    trackPreferences: (id: number | undefined) => ["items", "track-preferences", id] as const,
    /** Every cache of a list of titles (`ItemSummary[]`), by the prefix of its keys. */
    titleLists: [["items", "resume"], ["items", "latest"], ["items", "children"], ["items", "similar"], ["items", "search"], ["items", "quick-search"]] as const,
    /** Every page of every library view (`ItemPage`). */
    libraryPages: ["items", "library"] as const,
    /** Every next-episode answer. */
    nextEpisodes: ["items", "next-episode"] as const,
  },
  /** Your playlists: under `items`, so whatever refetches titles refetches them too. */
  playlists: {
    all: ["items", "playlists"] as const,
    list: ["items", "playlists", "list"] as const,
    detail: (id: number | undefined) => ["items", "playlists", "detail", id] as const,
    details: ["items", "playlists", "detail"] as const,
  },
  /** One search for a title's entry. Not under `items`: each asks the metadata provider, so nothing that refetches titles repeats it. */
  matchCandidates: (id: number, search: { nth: number; q?: string; year?: number }) => ["match-candidates", id, search] as const,
  preferences: ["preferences"] as const,
  /** Every account; `inactive` lists sit under it. */
  users: ["users"] as const,
  inactiveUsers: (months: number) => ["users", "inactive", months] as const,
  roles: ["roles"] as const,
  invites: ["invites"] as const,
  settings: ["settings"] as const,
  settingsAudit: ["settings-audit"] as const,
  hardware: ["system", "transcoding"] as const,
  problems: ["system", "problems"] as const,
  info: ["system", "info"] as const,
  logs: (level: string, q: string) => ["system", "logs", level, q] as const,
  metrics: (range: string) => ["system", "metrics", range] as const,
  directories: (path: string) => ["system", "directories", path] as const,
  sessions: ["playback", "sessions"] as const,
  devices: ["devices"] as const,
  views: ["views"] as const,
  appearance: ["appearance"] as const,
  themes: ["themes"] as const,
  notifications: ["notifications", "destinations"] as const,
  notificationOptions: ["notifications", "options"] as const,
  /** Watch history and statistics (`api/history.ts`). */
  history: {
    all: ["history"] as const,
    list: (whose: Whose) => ["history", "list", whose] as const,
    statistics: (whose: Whose, days: Period) => ["history", "statistics", whose, days] as const,
    mostPlayed: (days: Period) => ["history", "most-played", days] as const,
    users: (days: Period) => ["history", "users", days] as const,
  },
  /** Installed plugins (`api/plugins.ts`): `all` is the list, and the prefix of each plugin and its settings. */
  plugins: {
    all: ["plugins"] as const,
    each: ["plugins", "one"] as const,
    one: (id: string) => ["plugins", "one", id] as const,
    settings: (id: string) => ["plugins", "settings", id] as const,
  },
  /** What the signed-in account's plugins add to the app (`api/extensions.ts`). */
  uiExtensions: ["ui", "extensions"] as const,
  /** A slot's results for a query (`api/pluginSlots.ts`). */
  pluginSlot: (pluginId: string, route: string, q: string) => ["pluginSlots", pluginId, route, q] as const,
  /** A plugin page's document (`api/pluginPages.ts`). */
  pluginPage: (pluginId: string, route: string) => ["pluginPage", pluginId, route] as const,
};
