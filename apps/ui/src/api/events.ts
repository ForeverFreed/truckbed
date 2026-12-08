import type { ActiveSession, LibraryActivity, LogLine, ServerEvent, User } from "@truckbed/api-client";
import { useQueryClient, type QueryClient, type QueryKey } from "@tanstack/react-query";
import { useEffect, useRef, useSyncExternalStore } from "react";
import { setLive, streamsPaused, subscribeStreams } from "./live";
import { accessKey } from "@/lib/session";
import { keys } from "./queries";

/**
 * Live updates from `GET /api/v1/events` (Server-Sent Events). One stream for the whole app,
 * opened by the shell after first paint. EventSource reconnects by itself; every `ready`
 * after the first (a reconnect) and every `lagged` refetch what's on screen, because events
 * may have been missed in between.
 *
 * The server ends the stream when what the user may see changes (their role, its permissions,
 * file details or libraries). So a reconnect first asks who the user is: when their access
 * changed, the app re-renders for it (pages they lost go away) and only then is everything
 * else refetched, so nothing asks for data the user may no longer have.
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

/** Every cached query but the signed-in user. */
const notMe = (q: { queryKey: QueryKey }) => !(q.queryKey.length === 1 && q.queryKey[0] === keys.me[0]);

/**
 * `access` is the user's `accessKey`; `sees` says which of the server's extra feeds the
 * user's permissions cover (accounts and playbacks, library work).
 */
export function useLiveEvents(userId: number, access: string, sees: { users: boolean; libraries: boolean }) {
  const qc = useQueryClient();
  const paused = usePaused();
  const { users, libraries } = sees;
  // The access the cached data was fetched with.
  const shown = useRef(access);
  useEffect(() => {
    if (shown.current === access) return;
    shown.current = access;
    void qc.invalidateQueries({ predicate: notMe });
  }, [access, qc]);
  useEffect(() => {
    if (paused || typeof EventSource === "undefined") return;
    const source = new EventSource(URL_EVENTS);
    const later = debouncer(qc, 1500);
    let first = true;
    const resync = async () => {
      await qc.refetchQueries({ queryKey: keys.me, exact: true });
      const me = qc.getQueryData<User>(keys.me);
      // Changed access: the effect above refetches once the app shows it.
      if (me && accessKey(me) !== shown.current) return;
      await qc.invalidateQueries({ predicate: notMe });
    };

    source.addEventListener("ready", () => {
      setLive(true);
      if (!first) void resync();
      first = false;
    });
    source.addEventListener("lagged", () => void resync());
    source.addEventListener("error", () => {
      setLive(false);
      // The server may have ended the stream because this user's access changed: ask at once,
      // rather than keep showing what they lost until the stream is back.
      if (!first) void qc.refetchQueries({ queryKey: keys.me, exact: true });
    });
    source.addEventListener("server", (e) => {
      const ev = parse<ServerEvent>(e as MessageEvent);
      if (!ev) return;
      switch (ev.type) {
        // Watch state is per user: whoever manages users gets everyone's events, but only theirs show here.
        case "item_played":
          // Watched on another device: cards, rows and details everywhere.
          if (ev.userId === userId) later(["items"]);
          break;
        case "playback_progress":
          if (ev.userId !== userId) break;
          later(keys.resume);
          later(keys.item(ev.itemId));
          break;
        case "playback_stopped":
          // A playback that ended may have finished a history entry: yours, or anyone's
          // on the Statistics page.
          if (ev.userId === userId || users) later(keys.history);
          break;
        case "watch_history_cleared":
          // Cleared on another device or by an admin: watched marks and positions went too.
          if (ev.userId === userId) later(["items"]);
          if (ev.userId === userId || users) later(keys.history);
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
          if (ev.type === "user_updated" && ev.userId === userId) later(keys.me);
          if (users) later(keys.users);
          break;
        case "appearance_changed":
          // The server's theme, a custom theme, or the server's logo (`/system/info`).
          later(keys.appearance);
          later(keys.themes);
          later(keys.info);
          break;
        case "role_created":
        case "role_updated":
        case "role_deleted":
          // The user's own role may allow other themes now.
          if (ev.type === "role_updated") {
            later(keys.appearance);
            later(keys.themes);
          }
          // A role's name and what it gives show on its accounts and invites too.
          if (!users) break;
          later(keys.roles);
          later(keys.users);
          later(keys.invites);
          break;
        default:
          break;
      }
    });
    if (libraries)
      source.addEventListener("activity", (e) => {
        const a = parse<LibraryActivity>(e as MessageEvent);
        if (a) qc.setQueryData(keys.activity, a);
      });
    if (users)
      source.addEventListener("sessions", (e) => {
        const s = parse<ActiveSession[]>(e as MessageEvent);
        if (s) qc.setQueryData(keys.sessions, s);
      });
    return () => {
      later.cancel();
      source.close();
      setLive(false);
    };
  }, [qc, userId, users, libraries, paused]);
}

/**
 * The live server log (`manage_settings`), while a log view is open: a second stream with `?logs=true`.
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
