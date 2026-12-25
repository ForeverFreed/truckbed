// Pure decisions the player screen makes about a stream: which qualities to offer, which
// renditions to hold or cap, whether the engine can carry on without the server, and whether a
// progress report says anything new. No React and no page: the logic specs test them directly.
import type { PlaybackState, PlayerMessage } from "@/api/playback";
import type { Player, PlayerLevel } from "./types";

/** Quality caps offered in the menu. `auto`: the best this browser plays. */
export const QUALITIES = [
  { id: "auto", maxHeight: null, maxBitrate: null },
  { id: "1080", maxHeight: 1080, maxBitrate: 8_000_000 },
  { id: "720", maxHeight: 720, maxBitrate: 4_000_000 },
  { id: "480", maxHeight: 480, maxBitrate: 2_000_000 },
  { id: "360", maxHeight: 360, maxBitrate: 1_000_000 },
] as const;
export type QualityId = (typeof QUALITIES)[number]["id"];

/**
 * Whether to offer a resolution for a source this tall: only clearly below it (the server's
 * ABR ladder uses the same 90% rule), since Auto already plays the source's own size. Unknown
 * heights offer everything.
 */
export function offersCap(height: number, sourceHeight: number | null | undefined): boolean {
  return !sourceHeight || height <= sourceHeight * 0.9;
}

/**
 * The highest rendition Auto may pick when the server can't encode some in realtime (`slow`):
 * the best one that keeps up, or -1 for no cap. Levels are ordered by bitrate, lowest first.
 */
export function levelCap(levels: readonly PlayerLevel[], renditions: readonly { height: number; slow: boolean }[]): number {
  const slow = new Set(renditions.filter((r) => r.slow).map((r) => r.height));
  let cap = -1;
  levels.forEach((l, i) => {
    if (!slow.has(l.height)) cap = i;
  });
  return slow.size === 0 || cap === levels.length - 1 ? -1 : Math.max(0, cap);
}

/** The best rendition at or under `maxHeight` (levels lowest bitrate first), or -1 if none is. */
export function bestLevelAtMost(levels: readonly PlayerLevel[], maxHeight: number): number {
  let best = -1;
  levels.forEach((l, i) => {
    if (l.height <= maxHeight) best = i;
  });
  return best;
}

/** What the engine is doing, as progress reports say it. The last one, of a finished title, says paused. */
export function playbackState(p: Pick<Player, "paused" | "ended" | "loading">): PlaybackState {
  if (p.paused || p.ended) return "paused";
  return p.loading ? "buffering" : "playing";
}

/** The engine can go on without the server for now: it has buffer ahead, or has finished. */
export function canKeepPlaying(p: Pick<Player, "ended" | "loading" | "bufferedEnd" | "currentTime" | "duration">): boolean {
  if (p.ended) return true;
  if (p.loading) return false;
  return p.bufferedEnd > p.currentTime + 1 || (p.duration > 0 && p.bufferedEnd >= p.duration - 0.5);
}

/** The last progress report sent (`state: null`: none yet, the position is where the stream started). */
export type SentReport = { positionMs: number; state: PlaybackState | null };

/** Whether a report says something the last one didn't: a new state, or a position at least a second away. */
export function reportIsNews(last: SentReport, positionMs: number, state: PlaybackState): boolean {
  return !((last.state === null || state === last.state) && Math.abs(positionMs - last.positionMs) < 1000);
}

/**
 * Whether there is anything to report at 0:00: a pause, because the reports of a paused player are
 * what keeps its playback, and (`saidPaused`) what follows a pause that was reported. A stream that
 * is starting up is at 0:00 too, and says `paused` until its first frame plays: that is no pause.
 */
export function reportsAtStart(p: Pick<Player, "paused" | "ended" | "loading">, saidPaused: boolean): boolean {
  return saidPaused || (playbackState(p) === "paused" && !p.loading);
}

/** Why playback stopped, as the player screen tells it (`PlayerFailure`). */
export type PlaybackFailure = {
  kind: "unsupported" | "network" | "server" | "remoteLimit" | "stopped" | "pausedTimeout" | "outdated";
  detail?: string;
  /** The message someone stopped the session with. */
  message?: PlayerMessage | null;
};
