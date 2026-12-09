import type { components, PlaybackInfo, PlaybackRequest, SessionInfo } from "@truckbed/api-client";
import { api, call } from "./client";

/**
 * Playback sessions: imperative, because they follow the player's lifecycle rather than a
 * view's data. Stops and the last progress report use `keepalive` so they survive the page closing.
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
  /** The playback the report is from; it keeps a direct-play session alive. */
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
  fate: SessionFate;
  /** The message a stop came with. */
  stopMessage: PlayerMessage | null;
  /** Messages for the viewer that arrived since the last report, oldest first. */
  messages: PlayerMessage[];
};

const NOTHING: ProgressAnswer = { fate: "live", stopMessage: null, messages: [] };

/**
 * Reports where the player is and what it's doing. Resolves to what the server says of the
 * named session, and the messages waiting for the viewer; a failed report resolves `live`
 * with none.
 */
export async function reportProgress(itemId: number, report: ProgressReport, keepalive = false): Promise<ProgressAnswer> {
  try {
    const { data } = await api.POST("/api/v1/items/{id}/progress", { params: { path: { id: itemId } }, body: report, keepalive });
    if (!data) return NOTHING;
    const fate: SessionFate = data.sessionStopped
      ? "stopped"
      : data.stopReason === "paused_timeout"
        ? "paused_timeout"
        : data.sessionEnded
          ? "ended"
          : "live";
    return { fate, stopMessage: data.stopMessage ?? null, messages: data.messages };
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
