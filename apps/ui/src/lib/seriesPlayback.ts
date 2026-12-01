export type AudioPreference = {
  language: string | null;
  title: string | null;
  channels: number | null;
};

export type SubtitlePreference = {
  language: string | null;
  title: string | null;
  isForced: boolean;
  isHearingImpaired: boolean;
  burn: boolean;
};

export type SeriesTrackPreferences = {
  audio: AudioPreference | null;
  subtitle: SubtitlePreference | null;
};

export type AudioCandidate = {
  index: number;
  language?: string | null;
  title?: string | null;
  channels?: number | null;
  isDefault?: boolean;
};

export type SubtitleCandidate = {
  key: string;
  language?: string | null;
  title?: string | null;
  isForced: boolean;
  isHearingImpaired: boolean;
  format: "text" | "image";
};

const norm = (s: string | null | undefined) => (s ?? "").trim().toLowerCase();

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

/** Pick the stream that best matches a remembered audio choice, or fall back to default. */
export function pickAudioTrack(pref: AudioPreference | null | undefined, tracks: AudioCandidate[]): number | null {
  if (tracks.length === 0) return null;
  const fallback = tracks.find((t) => t.isDefault)?.index ?? tracks[0]!.index;
  if (!pref) return fallback;
  let best = -1;
  let score = 0;
  for (const t of tracks) {
    let s = 0;
    if (pref.language && norm(t.language) === norm(pref.language)) s += 4;
    if (pref.title && norm(t.title) === norm(pref.title)) s += 2;
    if (pref.channels !== null && t.channels === pref.channels) s += 1;
    if (s > score) {
      score = s;
      best = t.index;
    }
  }
  return score >= 4 ? best : fallback;
}

/** Match a remembered subtitle choice; `null` is an explicit Off, `undefined` means no memory. */
export function pickSubtitleTrack(
  pref: SubtitlePreference | null | undefined,
  tracks: SubtitleCandidate[],
): { key: string | null; burn: boolean } {
  if (pref === null) return { key: null, burn: false };
  if (pref === undefined || tracks.length === 0) return { key: null, burn: false };
  let best: SubtitleCandidate | null = null;
  let score = 0;
  for (const t of tracks) {
    let s = 0;
    if (pref.language && norm(t.language) === norm(pref.language)) s += 8;
    if (t.isForced === pref.isForced) s += 2;
    if (t.isHearingImpaired === pref.isHearingImpaired) s += 2;
    if (pref.title && norm(t.title) === norm(pref.title)) s += 4;
    if (s > score) {
      score = s;
      best = t;
    }
  }
  if (!best || score < 8) return { key: null, burn: false };
  return { key: best.key, burn: best.format === "image" || pref.burn };
}

export function countdownPlan(autoplayNext: boolean, hasNext: boolean, seconds = 10) {
  if (!hasNext) return { show: false, autoplay: false, remainingSec: null as number | null };
  return { show: true, autoplay: autoplayNext, remainingSec: autoplayNext ? seconds : null };
}
