/** Timer functions, passed in where waiting logic is tested with a fake clock. */
export type Timers = {
  set(fn: () => void, ms: number): number;
  clear(id: number): void;
};

/** The page's own timers. */
export const browserTimers: Timers = {
  set: (fn, ms) => window.setTimeout(fn, ms),
  clear: (id) => window.clearTimeout(id),
};
