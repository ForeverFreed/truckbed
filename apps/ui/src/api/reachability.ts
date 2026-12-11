import type { Timers } from "@/lib/timers";

/**
 * Whether the server is reachable, as a store (`./connection.ts` wires it to the page). Marked
 * unreachable, it asks `health` every `retryMs` until an answer comes, and the first one flips
 * it back. One chain of asking at a time, however often it's told to ask now (the browser's
 * `online` event can fire many times while the connection flaps).
 */
export function createReachability(options: {
  /** Asks the server whether it's there: `true` when it answered. */
  health: () => Promise<boolean>;
  timers: Timers;
  retryMs: number;
  /** Called on every change, after the store has it. */
  onChange?: (reachable: boolean) => void;
}) {
  const { health, timers, retryMs, onChange } = options;
  let reachable = true;
  /** The next ask, while one is waiting (0: none). */
  let timer = 0;
  const listeners = new Set<() => void>();

  const set = (value: boolean) => {
    if (reachable === value) return;
    reachable = value;
    onChange?.(value);
    for (const l of listeners) l();
  };

  const cancel = () => {
    timers.clear(timer);
    timer = 0;
  };

  /** Ask again later; replaces a waiting ask, so there's never more than one. */
  const later = () => {
    cancel();
    timer = timers.set(() => {
      timer = 0;
      void probe();
    }, retryMs);
  };

  async function probe() {
    if (await health()) {
      cancel();
      set(true);
    } else later();
  }

  return {
    reachable: () => reachable,
    subscribe: (l: () => void) => {
      listeners.add(l);
      return () => void listeners.delete(l);
    },
    /** A request failed at the network level. */
    reportUnreachable: () => {
      set(false);
      if (!timer) later();
    },
    /** A request got an answer. */
    reportReachable: () => {
      set(true);
    },
    /** Ask now (the browser says it's back online), instead of at the waiting ask. */
    probeNow: () => {
      cancel();
      void probe();
    },
  };
}
