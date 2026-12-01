import type { PlaybackInfo, PlaybackRequest } from "@nitrate/api-client";
import { api, call } from "./client";

/**
 * Playback sessions: imperative, because they follow the player's lifecycle rather than a
 * view's data. Stops and progress reports use `keepalive` so they survive the page closing.
 */
export function startPlayback(itemId: number, body: PlaybackRequest): Promise<PlaybackInfo> {
  return call(api.POST("/api/v1/items/{id}/playback", { params: { path: { id: itemId } }, body }));
}

export function stopPlayback(sessionId: string | null | undefined) {
  if (!sessionId) return;
  void api.DELETE("/api/v1/playback/{session}", { params: { path: { session: sessionId } }, keepalive: true }).catch(() => {});
}

export function reportProgress(itemId: number, positionMs: number, durationMs: number | null, keepalive = false) {
  void api
    .POST("/api/v1/items/{id}/progress", { params: { path: { id: itemId } }, body: { positionMs, durationMs }, keepalive })
    .catch(() => {});
}
