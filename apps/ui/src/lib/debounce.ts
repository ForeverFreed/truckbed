import type { Timers } from "./timers";

/**
 * Collapses bursts of requests per key: `fire(key)` runs once the requests for that key pause
 * for `wait` ms, and at the latest `maxWait` ms after the first request of the burst, so a
 * burst that never pauses still fires every `maxWait` ms. Keys are told apart by their JSON.
 * `cancel` drops everything waiting.
 */
export function keyedDebounce<K>(fire: (key: K) => void, options: { wait: number; maxWait: number; timers: Timers }) {
  const { wait, maxWait, timers } = options;
  const pending = new Map<string, { key: K; quiet: number; latest: number }>();
  const flush = (id: string) => {
    const p = pending.get(id);
    if (!p) return;
    timers.clear(p.quiet);
    timers.clear(p.latest);
    pending.delete(id);
    fire(p.key);
  };
  const request = (key: K) => {
    const id = JSON.stringify(key);
    const p = pending.get(id);
    if (p) {
      timers.clear(p.quiet);
      p.quiet = timers.set(() => flush(id), wait);
    } else pending.set(id, { key, quiet: timers.set(() => flush(id), wait), latest: timers.set(() => flush(id), maxWait) });
  };
  request.cancel = () => {
    for (const p of pending.values()) {
      timers.clear(p.quiet);
      timers.clear(p.latest);
    }
    pending.clear();
  };
  return request;
}
