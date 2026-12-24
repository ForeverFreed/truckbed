import type { components } from "@truckbed/api-client";
import { sameLanguage } from "./languages";

export type AudioPreference = components["schemas"]["AudioPreference"];
export type SubtitlePreference = components["schemas"]["SubtitlePreference"];
export type SeriesTrackPreferences = components["schemas"]["SeriesTrackPreferences"];
/** The default languages that apply to the viewer (`User.languageDefaults`): their own, else their role's. */
export type LanguageDefaults = components["schemas"]["LanguageDefaults"];

export type AudioCandidate = {
  index: number;
  language?: string | null;
  title?: string | null;
  channels?: number | null;
  isDefault?: boolean;
  isCommentary?: boolean;
};

export type SubtitleCandidate = {
  key: string;
  language?: string | null;
  title?: string | null;
  isForced: boolean;
  isHearingImpaired: boolean;
  isDefault?: boolean;
  isCommentary?: boolean;
  format: "text" | "image";
};

const norm = (s: string | null | undefined) => (s ?? "").trim().toLowerCase();

/** The region or script of a tag, lower-case: `pt-BR` → `br`; empty without one. */
const region = (tag: string) => norm(tag).split(/[-_]/).slice(1).join("-");

/**
 * How well a track's language tag matches a remembered one: 2 for the same language, whichever
 * form of its code the file uses (`ger`, `deu`, `de`), 1 when only the region or script differs
 * (`pt-PT` for `pt-BR`), else 0. A track marked undetermined matches only the same mark.
 */
function languageMatch(remembered: string | null | undefined, tag: string | null | undefined): 0 | 1 | 2 {
  if (!remembered || !tag) return 0;
  if (norm(remembered) === norm(tag)) return 2;
  if (!sameLanguage(remembered, tag)) return 0;
  return region(remembered) === region(tag) ? 2 : 1;
}

export function toAudioPreference(stream: AudioCandidate): AudioPreference {
  return { language: stream.language ?? null, title: stream.title ?? null, channels: stream.channels ?? null };
}

export function toSubtitlePreference(track: SubtitleCandidate, burn: boolean): SubtitlePreference {
  return {
    language: track.language ?? null,
    title: track.title ?? null,
    isForced: track.isForced,
    isHearingImpaired: track.isHearingImpaired,
    burn: burn || track.format === "image",
  };
}

/**
 * The audio track to start with: the one matching a remembered choice for the series, else the
 * first track in the default audio language that isn't a commentary (one flagged default
 * first), else the file's default track.
 */
export function pickAudioTrack(pref: AudioPreference | null | undefined, tracks: AudioCandidate[], defaults?: LanguageDefaults | null): number | null {
  if (tracks.length === 0) return null;
  const fallback = tracks.find((t) => t.isDefault)?.index ?? tracks[0]!.index;
  if (pref) {
    let best = -1;
    let score = 0;
    for (const t of tracks) {
      let s = 4 * languageMatch(pref.language, t.language);
      if (pref.title && norm(t.title) === norm(pref.title)) s += 2;
      if (pref.channels != null && t.channels === pref.channels) s += 1;
      if (s > score) {
        score = s;
        best = t.index;
      }
    }
    if (score >= 4) return best;
  }
  const wanted = defaults?.audioLanguage;
  if (wanted) {
    const matches = tracks.filter((t) => !t.isCommentary && sameLanguage(t.language, wanted));
    const pick = matches.find((t) => t.isDefault) ?? matches[0];
    if (pick) return pick.index;
  }
  return fallback;
}

/** No subtitles. */
const NONE = { key: null, burn: false } as const;

const shown = (track: SubtitleCandidate) => ({ key: track.key, burn: track.format === "image" });

/**
 * The best full track in a language: not forced-only; a commentary last, then one for the
 * hearing impaired, then an image format. `null` when the language has none.
 */
function fullTrackIn(tracks: SubtitleCandidate[], language: string): SubtitleCandidate | null {
  let best: SubtitleCandidate | null = null;
  let score = -1;
  for (const t of tracks) {
    if (t.isForced || !sameLanguage(t.language, language)) continue;
    const s = (t.isCommentary ? 0 : 4) + (t.isHearingImpaired ? 0 : 2) + (t.format === "text" ? 1 : 0);
    if (s > score) {
      score = s;
      best = t;
    }
  }
  return best;
}

/**
 * The subtitles to start with. A remembered choice for the series wins: `null` is an explicit
 * Off, `undefined` means there is none. Without one (or when it matches no track here), the
 * default languages decide (docs/decisions.md, "Default audio and subtitle languages"); with no
 * subtitle mode set there are no subtitles. `audioLanguage` is the language of the audio track
 * that plays.
 */
export function pickSubtitleTrack(
  pref: SubtitlePreference | null | undefined,
  tracks: SubtitleCandidate[],
  defaults?: LanguageDefaults | null,
  audioLanguage?: string | null,
): { key: string | null; burn: boolean } {
  if (pref === null || tracks.length === 0) return NONE;
  if (pref !== undefined) {
    let best: SubtitleCandidate | null = null;
    let score = 0;
    for (const t of tracks) {
      let s = 8 * languageMatch(pref.language, t.language);
      if (t.isForced === pref.isForced) s += 2;
      if (t.isHearingImpaired === pref.isHearingImpaired) s += 2;
      if (pref.title && norm(t.title) === norm(pref.title)) s += 4;
      if (s > score) {
        score = s;
        best = t;
      }
    }
    if (best && score >= 8) return { key: best.key, burn: best.format === "image" || pref.burn };
  }
  const mode = defaults?.subtitleMode;
  if (!mode) return NONE;
  const language = defaults.subtitleLanguage;
  // An untagged audio track counts as another language than the subtitles'.
  const wanted = mode === "always" || (mode === "audio_differs" && Boolean(language) && !sameLanguage(audioLanguage, language));
  if (wanted) {
    const full = language ? fullTrackIn(tracks, language) : (tracks.find((t) => t.isDefault) ?? tracks[0]!);
    if (full) return shown(full);
  }
  // No full subtitles: a forced track in the audio's language still shows.
  const forced = tracks.find((t) => t.isForced && sameLanguage(t.language, audioLanguage));
  return forced ? shown(forced) : NONE;
}

export function countdownPlan(autoplayNext: boolean, hasNext: boolean, seconds = 10) {
  if (!hasNext) return { show: false, autoplay: false, remainingSec: null as number | null };
  return { show: true, autoplay: autoplayNext, remainingSec: autoplayNext ? seconds : null };
}
