import { i18n } from "./index";

/**
 * English strings for the default audio and subtitle languages (DESIGN.md §11): My settings →
 * Playback and the role dialog. They load with those pages; each module that uses them imports
 * this one, which merges the strings into the default namespace before the page renders. Keys
 * are type-checked like the rest (see `i18next.d.ts`).
 */
export const enLanguages = {
  languages: {
    title: "Default languages",
    roleHelp: "What this role's users start with. Users can choose their own in My settings, and a choice made in the player for a series is kept for that series.",
    none: "None",
    noDefault: "No default",
    roleDefault: "My role's default ({{value}})",
    roleNone: "My role's default (none)",
    modeOff: "Off",
    modeOffHelp: "Forced subtitles in the audio's language, for signs and foreign lines, still show.",
    modeAlways: "Always",
    modeAudioDiffers: "Only when the audio isn't in the subtitle language",
    noModeHelp: "Subtitles show only when someone picks them in the player.",
    needsLanguage: "Choose a subtitle language below, or no subtitles show.",
  },
} as const;

i18n.addResourceBundle("en", "translation", enLanguages, true, false);
