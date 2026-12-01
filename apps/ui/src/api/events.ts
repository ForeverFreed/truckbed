import type { ActiveSession, LibraryActivity, LogLine, ServerEvent } from "@nitrate/api-client";
import { useQueryClient, type QueryClient, type QueryKey } from "@tanstack/react-query";
import { useEffect, useRef, useSyncExternalStore } from "react";
import { setLive, streamsPaused, subscribeStreams } from "./live";
import { keys } from "./queries";

/**
 * Live updates from `GET /api/v1/events` (Server-Sent Events). One stream for the whole app,
 * opened by the shell after first paint. EventSource reconnects by itself; every `ready`
 * after the first (a reconnect) and every `lagged` refetch what's on screen, because events
 * may have been missed in between.
 */
const URL_EVENTS = "/api/v1/events";

/** Invalidate a query key at most once per `ms`, after the last request (bursts during scans). */
function debouncer(qc: QueryClient, ms: number) {
  const pending = new Map<string, { key: QueryKey; timer: number }>();
  const run = (key: QueryKey) => {
    const id = JSON.stringify(key);
    const prev = pending.get(id);
    if (prev) window.clearTimeout(prev.timer);
    const timer = window.setTimeout(() => {
      pending.delete(id);
      void qc.invalidateQueries({ queryKey: key });
    }, ms);
    pending.set(id, { key, timer });
  };
  run.cancel = () => pending.forEach((p) => window.clearTimeout(p.timer));
  return run;
}

function parse<T>(e: MessageEvent): T | null {
  try {
    return JSON.parse(String(e.data)) as T;
  } catch {
    return null;
  }
}

const usePaused = () => useSyncExternalStore(subscribeStreams, streamsPaused);

export function useLiveEvents(userId: number, admin: boolean) {
  const qc = useQueryClient();
  const paused = usePaused();
  useEffect(() => {
    if (paused || typeof EventSource === "undefined") return;
    const source = new EventSource(URL_EVENTS);
    const later = debouncer(qc, 1500);
    let first = true;

    source.addEventListener("ready", () => {
      setLive(true);
      if (!first) void qc.invalidateQueries();
      first = false;
    });
    source.addEventListener("lagged", () => void qc.invalidateQueries());
    source.addEventListener("error", () => setLive(false));
    source.addEventListener("server", (e) => {
      const ev = parse<ServerEvent>(e as MessageEvent);
      if (!ev) return;
      switch (ev.type) {
        // Watch state is per user: admins get everyone's events, but only theirs show here.
        case "item_played":
          // Watched on another device: cards, rows and details everywhere.
          if (ev.user_id === userId) later(["items"]);
          break;
        case "playback_progress":
          if (ev.user_id !== userId) break;
          later(keys.resume);
          later(keys.item(ev.item_id));
          break;
        case "item_added":
        case "item_updated":
        case "item_removed":
        case "metadata_refreshed":
          later(["items"]);
          break;
        case "library_created":
        case "library_updated":
        case "library_deleted":
        case "library_scan_finished":
          later(keys.libraries);
          later(["items"]);
          break;
        case "user_created":
        case "user_updated":
        case "user_deleted":
          // Your own name or picture, changed on another device.
          if (ev.type === "user_updated" && ev.user_id === userId) later(keys.me);
          if (admin) later(keys.users);
          break;
        default:
          break;
      }
    });
    if (admin) {
      source.addEventListener("activity", (e) => {
        const a = parse<LibraryActivity>(e as MessageEvent);
        if (a) qc.setQueryData(keys.activity, a);
      });
      source.addEventListener("sessions", (e) => {
        const s = parse<ActiveSession[]>(e as MessageEvent);
        if (s) qc.setQueryData(keys.sessions, s);
      });
    }
    return () => {
      later.cancel();
      source.close();
      setLive(false);
    };
  }, [qc, userId, admin, paused]);
}

/**
 * The live server log (admins), while a log view is open: a second stream with `?logs=true`.
 * `onLine` gets every new line; `onReconnect` is called when the stream reopens after a drop
 * (lines may have been missed: refetch).
 */
export function useLogStream(onLine: (line: LogLine) => void, onReconnect: () => void) {
  const handlers = useRef({ onLine, onReconnect });
  const reopened = useRef(false);
  useEffect(() => {
    handlers.current = { onLine, onReconnect };
  });
  const paused = usePaused();
  useEffect(() => {
    if (paused || typeof EventSource === "undefined") return;
    const source = new EventSource(`${URL_EVENTS}?logs=true`);
    // A reopened stream (after a pause) may have missed lines too.
    let first = !reopened.current;
    reopened.current = true;
    source.addEventListener("ready", () => {
      if (!first) handlers.current.onReconnect();
      first = false;
    });
    source.addEventListener("lagged", () => handlers.current.onReconnect());
    source.addEventListener("log", (e) => {
      const line = parse<LogLine>(e as MessageEvent);
      if (line) handlers.current.onLine(line);
    });
    return () => source.close();
  }, [paused]);
}
