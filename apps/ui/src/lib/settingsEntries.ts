import type { SettingsView } from "@truckbed/api-client";
import type { TFunction } from "i18next";
import { extraCategories, settingFields } from "./settingsSchema";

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
];

export const myEntries = (t: TFunction): SearchEntry[] => [
  { page: "profile", id: "picture", title: t("me.picture"), terms: [t("me.pictureTerms")] },
  { page: "profile", id: "display-name", title: t("me.displayName"), description: t("me.displayNameHelpShort") },
  { page: "profile", id: "email", title: t("me.email"), description: t("me.emailHelp"), terms: [t("me.emailTerms")] },
  { page: "profile", id: "password", title: t("profile.changePassword"), terms: [t("auth.password")] },
  { page: "security", id: "two-step", title: t("security.twoStep"), description: t("security.twoStepHelp"), terms: [t("security.app"), t("security.newCodes")] },
  { page: "security", id: "passkeys", title: t("security.passkeys"), description: t("security.passkeysHelp") },
  { page: "profile", id: "signout", title: t("profile.signOut") },
  { page: "playback", id: "autoplay", title: t("profile.autoplayNext"), description: t("profile.autoplayNextHelp") },
  { page: "subtitles", id: "subtitle-size", title: t("me.subtitleSize"), terms: [t("me.subtitles")] },
  { page: "subtitles", id: "subtitle-background", title: t("me.subtitleBackground"), description: t("me.subtitleBackgroundHelp") },
  { page: "subtitles", id: "subtitle-color", title: t("me.subtitleColor"), terms: [t("me.subtitles")] },
  { page: "subtitles", id: "subtitle-edge", title: t("me.subtitleEdge"), description: t("me.subtitleEdgeTerms"), terms: [t("me.subtitles")] },
  { page: "display", id: "tv-layout", title: t("me.tvLayout"), description: t("me.tvLayoutHelp") },
  { page: "display", id: "badges", title: t("profile.techBadges"), description: t("profile.techBadgesHelp") },
  { page: "display", id: "shortcuts", title: t("profile.shortcuts"), description: t("profile.shortcutsHelp") },
  { page: "devices", id: "approve-device", title: t("me.approveTitle"), description: t("me.approveHelp"), terms: [t("auth.withCode")] },
  { page: "devices", id: "devices", title: t("me.devicesTitle"), description: t("me.devicesHelp") },
  { page: "devices", id: "signout-others", title: t("me.signOutOthers") },
];

/** Server pages, in sub-nav order; categories the UI doesn't know follow. */
export const serverPages = (t: TFunction, view: SettingsView | undefined) => [
  { id: "general", label: t("server.general") },
  { id: "libraries", label: t("server.libraries") },
  { id: "users", label: t("server.users") },
  { id: "transcoding", label: t("server.transcoding") },
  { id: "networking", label: t("server.networking") },
  { id: "plugins", label: t("server.plugins") },
  { id: "activity", label: t("server.activity") },
  { id: "logs", label: t("server.logs") },
  { id: "about", label: t("server.about") },
  ...extraCategories(view).map((c) => ({ id: c.id, label: c.title })),
];

export const serverEntries = (t: TFunction, view: SettingsView | undefined): SearchEntry[] => [
  ...(view
    ? settingFields(view).map((f) => ({
        page: f.category,
        id: f.id,
        title: f.title,
        description: f.schema.description,
        terms: [f.key, f.sectionTitle, f.schema["x-env"] ?? ""],
      }))
    : []),
  { page: "libraries", id: "add-library", title: t("admin.libraries.add") },
  { page: "users", id: "add-user", title: t("admin.users.add") },
  { page: "users", id: "invite", title: t("admin.invites.create"), description: t("admin.invites.createBody"), terms: [t("admin.invites.title")] },
  { page: "plugins", id: "install-plugin", title: t("admin.plugins.install"), terms: [t("server.plugins")] },
  { page: "activity", id: "scan-all", title: t("admin.libraries.scanAll"), terms: [t("activity.scans")] },
  { page: "activity", id: "playback", title: t("activity.playbackTitle"), terms: [t("activity.stop")] },
  { page: "logs", id: "log", title: t("logs.title"), terms: [t("logs.download")] },
  { page: "about", id: "restart", title: t("restart.now") },
  { page: "about", id: "export", title: t("about.export") },
  { page: "about", id: "import", title: t("about.import") },
  { page: "about", id: "history", title: t("about.historyTitle") },
];
