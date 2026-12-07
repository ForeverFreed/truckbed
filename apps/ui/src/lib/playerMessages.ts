import type { PlayerMessage } from "@/api/playback";

/** The most messages the player holds for the viewer; older ones go first. */
export const MAX_SHOWN = 10;

/**
 * Adds messages that arrived with a progress report behind the ones still waiting to be
 * dismissed: each once (by id), in the order they were sent, at most `MAX_SHOWN`.
 */
export function queueMessages(queue: readonly PlayerMessage[], incoming: readonly PlayerMessage[]): readonly PlayerMessage[] {
  const known = new Set(queue.map((m) => m.id));
  const added: PlayerMessage[] = [];
  for (const m of incoming) {
    if (known.has(m.id)) continue;
    known.add(m.id);
    added.push(m);
  }
  if (added.length === 0) return queue;
  const all = [...queue, ...added].sort((a, b) => a.sentAt - b.sentAt || a.id - b.id);
  return all.slice(-MAX_SHOWN);
}
