import { browserTimers, type Timers } from "@/lib/timers";
import { onReachableChange, serverReachable } from "./connection";

/**
 * One of the server's event streams (`GET /api/v1/events`), kept open. An `EventSource` reconnects
 * by itself after a lost connection, but an answer that isn't an event stream ends it for good:
 * the 502 of a reverse proxy while the server restarts, say. Then a new one is opened, soon at
 * first and later every `LAST_RETRY_MS`, for as long as the stream is wanted; at once when the
 * server is known to be back or the page is looked at again.
 */
const FIRST_RETRY_MS = 1000;
const LAST_RETRY_MS = 30_000;

export type StreamHandlers = {
  /**
   * The stream is open. `missed`: it was interrupted or refused before, so events may have been
   * missed and what's on screen is to be asked for again.
   */
  ready?: (missed: boolean) => void;
  /** The stream was interrupted or refused; it is opened again without help. */
  lost?: () => void;
  /** The server's own events, by name. */
  events: Record<string, (e: MessageEvent) => void>;
};

/** The parts of an `EventSource` used here. */
export type Source = Pick<EventSource, "readyState" | "close"> & { addEventListener(type: string, listener: (e: MessageEvent) => void): void };

/** `EventSource.CLOSED`: it has given up. */
const CLOSED = 2;

/** The stream itself, without the page around it: `connect` opens a source, `retryNow` doesn't wait for the next try. */
export function createEventStream({ connect, timers, handlers }: { connect: () => Source; timers: Timers; handlers: StreamHandlers }) {
  let source: Source;
  /** The next try, while one is waiting (0: none). */
  let timer = 0;
  let wait = FIRST_RETRY_MS;
  let missed = false;

  const open = () => {
    timer = 0;
    const opened = connect();
    source = opened;
    opened.addEventListener("ready", () => {
      wait = FIRST_RETRY_MS;
      handlers.ready?.(missed);
      missed = false;
    });
    opened.addEventListener("error", () => {
      missed = true;
      if (opened.readyState === CLOSED && !timer) {
        timer = timers.set(open, wait);
        wait = Math.min(wait * 2, LAST_RETRY_MS);
      }
      handlers.lost?.();
    });
    for (const [type, handler] of Object.entries(handlers.events)) opened.addEventListener(type, handler);
  };
  open();

  return {
    retryNow: () => {
      if (!timer) return;
      timers.clear(timer);
      open();
    },
    close: () => {
      timers.clear(timer);
      timer = 0;
      source.close();
    },
  };
}

/** Follows the event stream at `url` until the returned function is called. */
export function followEvents(url: string, handlers: StreamHandlers): () => void {
  if (typeof EventSource === "undefined") return () => {};
  const stream = createEventStream({ connect: () => new EventSource(url), timers: browserTimers, handlers });
  const onVisible = () => {
    if (document.visibilityState === "visible") stream.retryNow();
  };
  const offReachable = onReachableChange(() => {
    if (serverReachable()) stream.retryNow();
  });
  document.addEventListener("visibilitychange", onVisible);
  return () => {
    offReachable();
    document.removeEventListener("visibilitychange", onVisible);
    stream.close();
  };
}
