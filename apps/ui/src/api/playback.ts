import type { components, PlaybackInfo, PlaybackRequest, SessionInfo } from "@truckbed/api-client";
import { useQueryClient } from "@tanstack/react-query";
import { browserTimers } from "@/lib/timers";
import { api, call } from "./client";
import { keys } from "./keys";
import { createReportQueue } from "./reportQueue";

/**
 * Playback sessions: imperative, because they follow the player's lifecycle rather than a
 * view's data. Stops and the last progress report use `keepalive` so they survive the page closing;
 * stopping a session that has ended already does nothing.
 * A title's progress reports are sent one at a time (`./reportQueue.ts`): the server saves what
 * arrives last, so two on their way at once could leave the older position.
 */
export function startPlayback(itemId: number, body: PlaybackRequest): Promise<PlaybackInfo> {
  return call(api.POST("/api/v1/items/{id}/playback", { params: { path: { id: itemId } }, body }));
}

export function stopPlayback(sessionId: string | null | undefined) {
  if (!sessionId) return;
  void api.DELETE("/api/v1/playback/{session}", { params: { path: { session: sessionId } }, keepalive: true }).catch(() => {});
}

/** What a player says it is doing, in a progress report. */
export type PlaybackState = components["schemas"]["PlaybackState"];

export type ProgressReport = {
  positionMs: number;
  durationMs: number | null;
  /** The playback the report is from; it keeps a direct-play session alive, and any session while it is paused. */
  sessionId: string | null;
  state: PlaybackState;
};

/**
 * What a report learned of its session: `ended` by itself (it went quiet, the server
 * restarted), `stopped` by someone else, or ended because it was paused too long.
 */
export type SessionFate = "live" | "ended" | "stopped" | "paused_timeout";

/** A message to the viewer from someone who manages the server. */
export type PlayerMessage = components["schemas"]["PlayerMessage"];

export type ProgressAnswer = {
  /** The server has the report: `false` when it failed, or a newer one took its place. */
  received: boolean;
  fate: SessionFate;
  /** The message a stop came with. */
  stopMessage: PlayerMessage | null;
  /** Messages for the viewer that arrived since the last report, oldest first. */
  messages: PlayerMessage[];
};

const NOTHING: ProgressAnswer = { received: false, fate: "live", stopMessage: null, messages: [] };

/** A report without an answer is given up after this long, and the next one goes out. */
const REPORT_TIMEOUT_MS = 15_000;

const newQueue = (itemId: number) =>
  createReportQueue<{ report: ProgressReport; keepalive: boolean }, ProgressAnswer>({
    send: ({ report, keepalive }, signal) => sendReport(itemId, report, keepalive, signal),
    replaced: NOTHING,
    timers: browserTimers,
    timeoutMs: REPORT_TIMEOUT_MS,
  });

/** Per title, while reports are on their way or waiting: the queue, and when all of them are over. */
const underway = new Map<number, { queue: ReturnType<typeof newQueue>; all: Promise<unknown> }>();

/** Resolves once every report made for the title so far is answered or has failed. */
export const reportsSettled = (itemId: number): Promise<unknown> => underway.get(itemId)?.all ?? Promise.resolve();

/**
 * Reports where the player is and what it's doing, after the title's report on its way, if there
 * is one; a newer report takes the place of one still waiting. Resolves to what the server says
 * of the named session, and the messages waiting for the viewer; a report that failed or was
 * replaced resolves `live` with none.
 */
export function reportProgress(itemId: number, report: ProgressReport, keepalive = false): Promise<ProgressAnswer> {
  const queue = underway.get(itemId)?.queue ?? newQueue(itemId);
  const answer = queue.report({ report, keepalive });
  const all = Promise.all([reportsSettled(itemId), answer]);
  underway.set(itemId, { queue, all });
  void all.then(() => {
    if (underway.get(itemId)?.all === all) underway.delete(itemId);
  });
  return answer;
}

/** The page is closing: a report still waiting is sent now, because no answer reaches this page any more. */
export const flushReports = (itemId: number) => underway.get(itemId)?.queue.flush((r) => ({ ...r, keepalive: true }));

/**
 * For the player as it closes: refreshes everything about titles once its last report is in. The
 * app's live events aren't followed while the player is open (the shell isn't there), so its
 * position, watched mark and place in Continue watching are out of date everywhere else. Works
 * on the query cache, so it outlives the player.
 */
export function useRefreshAfterPlayback() {
  const qc = useQueryClient();
  return (itemId: number) => void reportsSettled(itemId).then(() => qc.invalidateQueries({ queryKey: keys.items.all }));
}

async function sendReport(itemId: number, report: ProgressReport, keepalive: boolean, signal: AbortSignal): Promise<ProgressAnswer> {
  try {
    const { data } = await api.POST("/api/v1/items/{id}/progress", { params: { path: { id: itemId } }, body: report, keepalive, signal });
    if (!data) return NOTHING;
    const fate: SessionFate = data.sessionStopped
      ? "stopped"
      : data.stopReason === "paused_timeout"
        ? "paused_timeout"
        : data.sessionEnded
          ? "ended"
          : "live";
    return { received: true, fate, stopMessage: data.stopMessage ?? null, messages: data.messages };
  } catch {
    return NOTHING;
  }
}

/**
 * A session's renditions: encoder speed and which ones can't keep up; `null` when asking
 * failed. The player asks every few seconds to steer its quality, so a failed answer is
 * skipped and the next one counts. A network failure still marks the server unreachable.
 */
export function sessionInfo(sessionId: string): Promise<SessionInfo | null> {
  return call(api.GET("/api/v1/playback/{session}", { params: { path: { session: sessionId } } })).catch(() => null);
}
