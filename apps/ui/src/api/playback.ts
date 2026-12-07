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

/** What a report learned of its session: `ended` by itself (it went quiet, the server restarted), or `stopped` by someone else. */
export type SessionFate = "live" | "ended" | "stopped";

/**
 * Reports where the player is and what it's doing. Resolves to what the server says of the
 * named session; a failed report resolves `live`.
 */
export async function reportProgress(itemId: number, report: ProgressReport, keepalive = false): Promise<SessionFate> {
  try {
    const { data } = await api.POST("/api/v1/items/{id}/progress", { params: { path: { id: itemId } }, body: report, keepalive });
    if (data?.sessionStopped) return "stopped";
    return data?.sessionEnded ? "ended" : "live";
  } catch {
    return "live";
  }
}

/** A session's renditions: encoder speed and which ones can't keep up. */
export async function sessionInfo(sessionId: string): Promise<SessionInfo | null> {
  const { data } = await api.GET("/api/v1/playback/{session}", { params: { path: { session: sessionId } } }).catch(() => ({ data: undefined }));
  return data ?? null;
}
