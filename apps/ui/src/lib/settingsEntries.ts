import type { SettingsView } from "@truckbed/api-client";
import type { TFunction } from "i18next";
import type { Access, Need } from "./session";
import { extraCategories, managedFields } from "./settingsSchema";

/**
 * What the settings areas' search (DESIGN.md §11) and the command palette (§10) can find:
 * every option and managed thing, by page. One list, so both always agree.
 */
export type SearchEntry = { page: string; id: string; title: string; description?: string; terms?: string[] };

/** My settings pages, in sub-nav order. */
export const myPages = (t: TFunction) => [
  { id: "profile", label: t("me.profile") },
  { id: "security", label: t("me.security") },
  { id: "playback", label: t("me.playback") },
  { id: "subtitles", label: t("me.subtitles") },
  { id: "display", label: t("me.display") },
  { id: "devices", label: t("me.devices") },
  { id: "history", label: t("me.history") },
];

/** `fileDetails`: whether the user's role shows them (the badges option is about them). */
export const myEntries = (t: TFunction, fileDetails: boolean): SearchEntry[] => [
  { page: "profile", id: "picture", title: t("me.picture"), terms: [t("me.pictureTerms")] },
  { page: "profile", id: "display-name", title: t("me.displayName"), description: t("me.displayNameHelpShort") },
  { page: "profile", id: "email", title: t("me.email"), description: t("me.emailHelp"), terms: [t("me.emailTerms")] },
  { page: "profile", id: "password", title: t("profile.changePassword"), terms: [t("auth.password")] },
  { page: "security", id: "two-step", title: t("security.twoStep"), description: t("security.twoStepHelp"), terms: [t("security.app"), t("security.newCodes")] },
  { page: "security", id: "passkeys", title: t("security.passkeys"), description: t("security.passkeysHelp") },
  { page: "profile", id: "signout", title: t("profile.signOut") },
  { page: "playback", id: "autoplay", title: t("profile.autoplayNext"), description: t("profile.autoplayNextHelp") },
  { page: "playback", id: "audio-language", title: t("me.audioLanguage"), description: t("me.audioLanguageHelp") },
  { page: "playback", id: "subtitle-mode", title: t("me.subtitleMode"), terms: [t("me.subtitles"), t("me.subtitleModeTerms")] },
  { page: "playback", id: "subtitle-language", title: t("me.subtitleLanguage"), description: t("me.subtitleLanguageHelp"), terms: [t("me.subtitles")] },
  { page: "subtitles", id: "subtitle-size", title: t("me.subtitleSize"), terms: [t("me.subtitles")] },
  { page: "subtitles", id: "subtitle-background", title: t("me.subtitleBackground"), description: t("me.subtitleBackgroundHelp") },
  { page: "subtitles", id: "subtitle-color", title: t("me.subtitleColor"), terms: [t("me.subtitles")] },
  { page: "subtitles", id: "subtitle-edge", title: t("me.subtitleEdge"), description: t("me.subtitleEdgeTerms"), terms: [t("me.subtitles")] },
  { page: "display", id: "theme", title: t("me.theme"), description: t("me.themeHelp") },
  { page: "display", id: "tv-layout", title: t("me.tvLayout"), description: t("me.tvLayoutHelp") },
  ...(fileDetails ? [{ page: "display", id: "badges", title: t("profile.techBadges"), description: t("profile.techBadgesHelp") }] : []),
  { page: "display", id: "shortcuts", title: t("profile.shortcuts"), description: t("profile.shortcutsHelp") },
  { page: "devices", id: "approve-device", title: t("me.approveTitle"), description: t("me.approveHelp"), terms: [t("auth.withCode")] },
  { page: "devices", id: "devices", title: t("me.devicesTitle"), description: t("me.devicesHelp") },
  { page: "devices", id: "signout-others", title: t("me.signOutOthers") },
  { page: "history", id: "history-statistics", title: t("history.statisticsTitle"), description: t("history.statisticsHelp") },
  { page: "history", id: "history-list", title: t("history.listTitle"), description: t("history.listHelp") },
  { page: "history", id: "history-list-clear", title: t("history.clear"), description: t("history.clearHelp") },
];

/**
 * What opens each Server page beside its settings: any one of these is enough. Every page opens
 * too for a setting on it that the user manages (`managedFields`), and shows the parts their
 * role covers. Which area a setting is in comes from the schema, so it isn't listed here.
 * Categories the UI doesn't know are settings pages.
 */
const SERVER_PAGES = {
  general: [],
  appearance: ["appearance"],
  libraries: ["manage_libraries"],
  users: ["manage_users"],
  roles: ["manage_users"],
  transcoding: [],
  playback: [],
  networking: [],
  plugins: ["manage_plugins"],
  notifications: ["notifications"],
  activity: ["manage_libraries", "manage_users"],
  statistics: ["manage_users"],
  metrics: ["metrics"],
  logs: ["logs"],
  about: ["any_area"],
} as const satisfies Record<string, readonly Need[]>;

type ServerPageId = keyof typeof SERVER_PAGES;

/** Whether `id` is a Server page the UI knows (one that some role opens). */
export const isServerPage = (id: string): id is ServerPageId => Object.prototype.hasOwnProperty.call(SERVER_PAGES, id);

/** Server pages the user's role opens, in sub-nav order; categories the UI doesn't know follow. */
export const serverPages = (t: TFunction, view: SettingsView | undefined, can: Access) => {
  const withSettings = new Set(managedFields(view, can).map((f) => f.category));
  const labels: Record<ServerPageId, string> = {
    general: t("server.general"),
    appearance: t("server.appearance"),
    libraries: t("server.libraries"),
    users: t("server.users"),
    roles: t("server.roles"),
    transcoding: t("server.transcoding"),
    playback: t("server.playback"),
    networking: t("server.networking"),
    plugins: t("server.plugins"),
    notifications: t("server.notifications"),
    activity: t("server.activity"),
    statistics: t("server.statistics"),
    metrics: t("server.metrics"),
    logs: t("server.logs"),
    about: t("server.about"),
  };
  const opens = (id: ServerPageId) => {
    const needs: readonly Need[] = SERVER_PAGES[id];
    return needs.some(can) || withSettings.has(id);
  };
  const known = (Object.keys(SERVER_PAGES) as ServerPageId[]).filter(opens).map((id) => ({ id, label: labels[id] }));
  return [...known, ...extraCategories(view, can, isServerPage).map((c) => ({ id: c.id, label: c.title }))];
};

/** Whether the user can restart the server from here: their role allows it, and the server can. */
export const canRestart = (view: SettingsView | undefined, can: Access): boolean => can("server") && view?.canRestart === true;

/** What the Server area's search finds for this user: each entry needs what its page part does. */
export const serverEntries = (t: TFunction, view: SettingsView | undefined, can: Access): SearchEntry[] => {
  const settings: SearchEntry[] = managedFields(view, can).map((f) => ({
    page: f.category,
    id: f.id,
    title: f.title,
    description: f.schema.description,
    terms: [f.key, f.sectionTitle, f.schema["x-env"] ?? ""],
  }));
  const entries: (SearchEntry & { needs: Need })[] = [
    { page: "appearance", id: "server-theme", title: t("server.serverTheme"), description: t("server.serverThemeHelp"), needs: "appearance" },
    { page: "appearance", id: "custom-themes", title: t("server.customThemes"), terms: [t("server.newTheme")], needs: "appearance" },
    { page: "libraries", id: "add-library", title: t("admin.libraries.add"), needs: "manage_libraries" },
    { page: "users", id: "add-user", title: t("admin.users.add"), needs: "manage_users" },
    { page: "users", id: "invite", title: t("admin.invites.create"), description: t("admin.invites.createBody"), terms: [t("admin.invites.title")], needs: "manage_users" },
    { page: "roles", id: "add-role", title: t("admin.roles.add"), description: t("admin.roles.addHelp"), needs: "manage_users" },
    { page: "plugins", id: "install-plugin", title: t("admin.plugins.install"), terms: [t("server.plugins")], needs: "manage_plugins" },
    { page: "notifications", id: "add-destination", title: t("server.addDestination"), description: t("server.addDestinationHelp"), terms: [t("server.notifications")], needs: "notifications" },
    { page: "activity", id: "scan-all", title: t("admin.libraries.scanAll"), terms: [t("activity.scans")], needs: "manage_libraries" },
    { page: "activity", id: "playback", title: t("activity.playbackTitle"), terms: [t("activity.stop"), t("activity.message")], needs: "manage_users" },
    { page: "statistics", id: "most-played", title: t("history.mostPlayed"), description: t("history.mostPlayedHelp"), needs: "manage_users" },
    { page: "statistics", id: "user-statistics", title: t("history.byUser"), description: t("history.byUserHelp"), terms: [t("history.listTitle")], needs: "manage_users" },
    { page: "logs", id: "log", title: t("logs.title"), terms: [t("logs.download")], needs: "logs" },
    ...(canRestart(view, can) ? [{ page: "about", id: "restart", title: t("restart.now"), needs: "server" as const }] : []),
    { page: "about", id: "export", title: t("about.export"), needs: "any_area" },
    { page: "about", id: "import", title: t("about.import"), needs: "any_area" },
    { page: "about", id: "history", title: t("about.historyTitle"), needs: "any_area" },
  ];
  const managed = entries.filter((e) => can(e.needs)).map((e) => ({ page: e.page, id: e.id, title: e.title, description: e.description, terms: e.terms }));
  return [...settings, ...managed];
};
