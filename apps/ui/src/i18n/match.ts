import { i18n } from "./index";

/**
 * English strings for the Fix match dialog (DESIGN.md §7.4). They load with it; each module that
 * uses them imports this one, which merges the strings into the default namespace before the
 * dialog renders. Keys are type-checked like the rest (see `i18next.d.ts`).
 */
export const enMatch = {
  match: {
    title: "Fix match",
    query: "Title or id",
    queryHelp: "An id works too, for example tmdbid-603.",
    queryRequired: "Enter a title or an id.",
    year: "Year",
    yearHelp: "Four digits.",
    yearWrong: "Enter a year from 1000 to 9999, or leave it empty.",
    search: "Search",
    /** Names the list of what a search found. */
    entries: "Entries to pick from",
    found_one: "{{count}} entry found",
    found_other: "{{count}} entries found",
    /** An entry with its year. */
    entry: "{{title}} ({{year}})",
    current: "Current",
    nfoTitle: "An NFO file beside this title names it \u201c{{name}}\u201d. It keeps that name, whichever entry you pick.",
    none: "Nothing found for \u201c{{query}}\u201d",
    noneHelp: "Try another title, or leave the year out.",
    picked: "Matched with \u201c{{entry}}\u201d",
    movieFollows: "Its artwork follows in a moment.",
    seriesFollows: "Its artwork, seasons and episodes follow in a moment.",
    takeBack: "Back to automatic matching",
    takenBack: "\u201c{{title}}\u201d is matched automatically again",
    off: "Fetching details from TMDB is turned off",
    offFix: "Turn it on in the server's settings to search.",
    offAsk: "Ask your server admin to turn it on.",
    keyRefused: "TMDB refuses this server's API key",
    keyFix: "Check the key in the server's settings.",
    keyAsk: "Ask your server admin to check the key.",
    openSetting: "Open the setting",
    unreachable: "TMDB isn't answering",
    unreachableHelp: "It can't be reached or is busy. Try again in a moment.",
    refreshing: "This title is being refreshed",
    refreshingHelp: "Try again in a moment.",
    entryGone: "TMDB no longer has this entry",
    entryGoneHelp: "Search again to see what it has.",
    searchAgain: "Search again",
  },
} as const;

i18n.addResourceBundle("en", "translation", enMatch, true, false);
