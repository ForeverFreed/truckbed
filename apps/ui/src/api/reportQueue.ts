import type { Timers } from "@/lib/timers";

/**
 * Sends one report at a time, so an older one can't be saved after a newer one. While one is on
 * its way only the newest of the others waits: it says everything the ones before it did. A report
 * without an answer after `timeoutMs` is given up, so a connection that hangs doesn't hold up the
 * rest. `send` never rejects; it settles when its signal aborts.
 */
export function createReportQueue<Report, Answer>(options: {
  send: (report: Report, signal: AbortSignal) => Promise<Answer>;
  /** What a report that was replaced by a newer one before it was sent resolves to. */
  replaced: Answer;
  timers: Timers;
  timeoutMs: number;
}) {
  const { send, replaced, timers, timeoutMs } = options;
  let underway: AbortController | null = null;
  let waiting: { report: Report; resolve: (answer: Answer) => void } | null = null;

  const run = async (report: Report, resolve: (answer: Answer) => void) => {
    const abort = new AbortController();
    underway = abort;
    const timer = timers.set(() => abort.abort(), timeoutMs);
    resolve(await send(report, abort.signal));
    timers.clear(timer);
    // `flush` may have sent another one past this one.
    if (underway === abort) next();
  };

  const next = () => {
    underway = null;
    const report = waiting;
    waiting = null;
    if (report) void run(report.report, report.resolve);
  };

  return {
    /** Sends the report now or in its turn; resolves to its answer. */
    report: (report: Report): Promise<Answer> =>
      new Promise((resolve) => {
        if (!underway) {
          void run(report, resolve);
          return;
        }
        waiting?.resolve(replaced);
        waiting = { report, resolve };
      }),
    /**
     * Sends the one waiting at once, in place of the one on its way: for a page that can't wait
     * for an answer any more. `prepare` makes it a request that outlives the page.
     */
    flush: (prepare: (report: Report) => Report) => {
      if (!waiting) return;
      waiting.report = prepare(waiting.report);
      underway?.abort();
      next();
    },
  };
}
