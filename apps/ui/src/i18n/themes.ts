import { i18n } from "./index";

/**
 * English strings for picking a theme (DESIGN.md §4.2): My settings → Display, Server →
 * Appearance and the role dialog. They load with those pages; each module that uses them
 * imports this one, which merges the strings into the default namespace before the page
 * renders. Keys are type-checked like the rest (see `i18next.d.ts`).
 */
export const enThemes = {
  theme: {
    name: {
      dark: "TruckBed Dark",
      light: "Light",
      graphite: "Graphite",
      midnight: "Midnight",
      paper: "Paper",
      fjord: "Fjord",
      forest: "Forest",
      amber: "Amber",
      aurora: "Aurora",
      ember: "Ember",
      starfield: "Starfield",
    },
    animated: "Animated",
    custom: "Custom",
    schemeDark: "Dark",
    schemeLight: "Light",
    pick: "Choose a theme",
    pickDark: "While the device is set to dark",
    pickLight: "While the device is set to light",
    matchDevice: "Match this device",
    matchDeviceHelp: "A dark theme while the device is set to dark, a light one while it is set to light.",
    matchDeviceNeedsBoth: "This needs a dark and a light theme to pick from.",
    animatedHelp: "An animated theme moves the background behind the page. It stays still on TVs, and where the device asks for less motion.",
    whose: "Theme",
    useServer: "The server's theme ({{name}})",
    useServerPair: "The server's themes ({{dark}} and {{light}})",
    useOwn: "My own",
    fixedByRole: "This server's theme is {{name}}. Your role doesn't let you choose your own.",
    fixedByRolePair: "This server's themes are {{dark}} and {{light}}. Your role doesn't let you choose your own.",
    noneAllowed: "Your role lets you choose a theme, but lists none to pick from.",
  },
} as const;

i18n.addResourceBundle("en", "translation", enThemes, true, false);
