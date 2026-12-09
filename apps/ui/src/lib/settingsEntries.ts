import type { SettingsView } from "@truckbed/api-client";
import type { TFunction } from "i18next";
import type { Permission } from "./session";
import { extraCategories, settingFields } from "./settingsSchema";

/**
 * What the settings areas' search (DESIGN.md §11) and the command palette (§10) can find:
 * every option and managed thing, by page. One list, so both always agree.
 */
export type SearchEntry = { page: string; id: string; title: string; description?: string; terms?: string[] };

/** Whether the signed-in user's role holds a permission (`usePermissions`). */
type Can = (permission: Permission) => boolean;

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
 * Which permissions open each Server page: any one of them is enough. A page that manages
 * things and also holds settings (libraries, users, plugins) opens for either, and shows the
 * part the user's role covers. Categories the UI doesn't know are settings pages.
 */
const SERVER_PAGES = {
  general: ["manage_settings"],
  appearance: ["manage_settings"],
  libraries: ["manage_libraries", "manage_settings"],
  users: ["manage_users", "manage_settings"],
  roles: ["manage_users"],
  transcoding: ["manage_settings"],
  playback: ["manage_settings"],
  networking: ["manage_settings"],
  plugins: ["manage_plugins", "manage_settings"],
  notifications: ["manage_settings"],
  activity: ["manage_libraries", "manage_users"],
  statistics: ["manage_users"],
  metrics: ["manage_settings"],
  logs: ["manage_settings"],
  about: ["manage_settings"],
} as const satisfies Record<string, readonly Permission[]>;

type ServerPageId = keyof typeof SERVER_PAGES;

/** Whether `id` is a Server page the UI knows (one that some permission opens). */
export const isServerPage = (id: string): id is ServerPageId => Object.prototype.hasOwnProperty.call(SERVER_PAGES, id);

/** Server pages the user's role opens, in sub-nav order; categories the UI doesn't know follow. */
export const serverPages = (t: TFunction, view: SettingsView | undefined, can: Can) => {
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
  const known = (Object.keys(SERVER_PAGES) as ServerPageId[]).filter((id) => SERVER_PAGES[id].some(can)).map((id) => ({ id: id as string, label: labels[id] }));
  return [...known, ...(can("manage_settings") ? extraCategories(view, isServerPage).map((c) => ({ id: c.id, label: c.title })) : [])];
};

/** What the Server area's search finds for this user: each entry needs the permission its page part does. */
export const serverEntries = (t: TFunction, view: SettingsView | undefined, can: Can): SearchEntry[] => {
  const entries: (SearchEntry & { needs: Permission })[] = [
    ...(view
      ? settingFields(view).map((f) => ({
          page: f.category,
          id: f.id,
          title: f.title,
          description: f.schema.description,
          terms: [f.key, f.sectionTitle, f.schema["x-env"] ?? ""],
          needs: "manage_settings" as const,
        }))
      : []),
    { page: "appearance", id: "server-theme", title: t("server.serverTheme"), description: t("server.serverThemeHelp"), needs: "manage_settings" },
    { page: "appearance", id: "custom-themes", title: t("server.customThemes"), terms: [t("server.newTheme")], needs: "manage_settings" },
    { page: "libraries", id: "add-library", title: t("admin.libraries.add"), needs: "manage_libraries" },
    { page: "users", id: "add-user", title: t("admin.users.add"), needs: "manage_users" },
    { page: "users", id: "invite", title: t("admin.invites.create"), description: t("admin.invites.createBody"), terms: [t("admin.invites.title")], needs: "manage_users" },
    { page: "roles", id: "add-role", title: t("admin.roles.add"), description: t("admin.roles.addHelp"), needs: "manage_users" },
    { page: "plugins", id: "install-plugin", title: t("admin.plugins.install"), terms: [t("server.plugins")], needs: "manage_plugins" },
    { page: "notifications", id: "add-destination", title: t("server.addDestination"), description: t("server.addDestinationHelp"), terms: [t("server.notifications")], needs: "manage_settings" },
    { page: "activity", id: "scan-all", title: t("admin.libraries.scanAll"), terms: [t("activity.scans")], needs: "manage_libraries" },
    { page: "activity", id: "playback", title: t("activity.playbackTitle"), terms: [t("activity.stop"), t("activity.message")], needs: "manage_users" },
    { page: "statistics", id: "most-played", title: t("history.mostPlayed"), description: t("history.mostPlayedHelp"), needs: "manage_users" },
    { page: "statistics", id: "user-statistics", title: t("history.byUser"), description: t("history.byUserHelp"), terms: [t("history.listTitle")], needs: "manage_users" },
    { page: "logs", id: "log", title: t("logs.title"), terms: [t("logs.download")], needs: "manage_settings" },
    { page: "about", id: "restart", title: t("restart.now"), needs: "manage_settings" },
    { page: "about", id: "export", title: t("about.export"), needs: "manage_settings" },
    { page: "about", id: "import", title: t("about.import"), needs: "manage_settings" },
    { page: "about", id: "history", title: t("about.historyTitle"), needs: "manage_settings" },
  ];
  return entries.filter((e) => can(e.needs)).map((e) => ({ page: e.page, id: e.id, title: e.title, description: e.description, terms: e.terms }));
};
