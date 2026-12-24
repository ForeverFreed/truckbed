import type { ActiveSession, LibraryActivity, LogLine, ServerEvent, User } from "@truckbed/api-client";
import { useQueryClient, type QueryClient, type QueryKey } from "@tanstack/react-query";
import { useEffect, useEffectEvent, useRef, useSyncExternalStore } from "react";
import { followEvents } from "./eventStream";
import { setLive, streamsPaused, subscribeStreams } from "./live";
import { keyedDebounce } from "@/lib/debounce";
import { accessKey } from "@/lib/session";
import { browserTimers } from "@/lib/timers";
import { keys } from "./keys";
import { pendingWrites, scopes } from "./scopes";

/**
 * Live updates from `GET /api/v1/events` (Server-Sent Events). One stream for the whole app,
 * opened by the shell after first paint and kept open (`./eventStream.ts`). A stream that comes
 * back after an interruption and every `lagged` refetch what's on screen, because events may have
 * been missed in between.
 *
 * The server ends the stream when what the user may see changes (their role, its permissions,
 * file details or libraries). So a reconnect first asks who the user is: when their access
 * changed, the app re-renders for it (pages they lost go away) and only then is everything
 * else refetched, so nothing asks for data the user may no longer have.
 */
const URL_EVENTS = "/api/v1/events";

/**
 * Invalidates a query key once its events pause for 1.5 s, and during a burst that doesn't
 * pause (a long scan adding titles) every 5 s, so the screen keeps up while the scan runs.
 * While watched marks are being saved, titles are left to the last of them, which refetches them
 * all: before that the server's answer lacks the marks still waiting.
 */
const invalidator = (qc: QueryClient) =>
  keyedDebounce(
    (key: QueryKey) => {
      if (key[0] === keys.items.all[0] && pendingWrites(qc, scopes.watched).length > 0) return;
      void qc.invalidateQueries({ queryKey: key });
    },
    { wait: 1500, maxWait: 5000, timers: browserTimers },
  );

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
    if (paused) return;
    const later = invalidator(qc);
    let opened = false;
    const resync = async () => {
      await qc.refetchQueries({ queryKey: keys.me, exact: true });
      const me = qc.getQueryData<User>(keys.me);
      // Changed access: the effect above refetches once the app shows it.
      if (me && accessKey(me) !== shown.current) return;
      await qc.invalidateQueries({ predicate: notMe });
    };
    const onServerEvent = (e: MessageEvent) => {
      const ev = parse<ServerEvent>(e);
      if (!ev) return;
      switch (ev.type) {
        // Watch state is per user: whoever manages users gets everyone's events, but only theirs show here.
        case "item_played":
          // Watched on another device: cards, rows and details everywhere.
          if (ev.userId === userId) later(keys.items.all);
          break;
        case "playback_progress":
          if (ev.userId !== userId) break;
          later(keys.items.resume);
          later(keys.items.detail(ev.itemId));
          break;
        case "playback_stopped":
          // A playback that ended may have finished a history entry: yours, or anyone's
          // on the Statistics page.
          if (ev.userId === userId || users) later(keys.history.all);
          break;
        case "watch_history_cleared":
          // Cleared on another device or by an admin: watched marks and positions went too.
          if (ev.userId === userId) later(keys.items.all);
          if (ev.userId === userId || users) later(keys.history.all);
          break;
        case "item_added":
        case "item_updated":
        case "item_removed":
        case "metadata_refreshed":
          later(keys.items.all);
          break;
        case "library_created":
        case "library_updated":
        case "library_deleted":
        case "library_scan_finished":
          later(keys.libraries);
          later(keys.items.all);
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
    };
    const close = followEvents(URL_EVENTS, {
      ready: (missed) => {
        opened = true;
        setLive(true);
        if (missed) void resync();
      },
      lost: () => {
        setLive(false);
        // The server may have ended the stream because this user's access changed: ask at once,
        // rather than keep showing what they lost until the stream is back.
        if (opened) void qc.refetchQueries({ queryKey: keys.me, exact: true });
      },
      events: {
        lagged: () => void resync(),
        server: onServerEvent,
        // Sent only to those whose role covers them.
        activity: (e) => {
          const a = libraries ? parse<LibraryActivity>(e) : null;
          if (a) qc.setQueryData(keys.activity, a);
        },
        sessions: (e) => {
          const s = users ? parse<ActiveSession[]>(e) : null;
          if (s) qc.setQueryData(keys.sessions, s);
        },
      },
    });
    return () => {
      later.cancel();
      close();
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
  const line = useEffectEvent(onLine);
  const reconnected = useEffectEvent(onReconnect);
  const reopened = useRef(false);
  const paused = usePaused();
  useEffect(() => {
    if (paused) return;
    // A stream opened again after a pause may have missed lines too.
    const again = reopened.current;
    reopened.current = true;
    return followEvents(`${URL_EVENTS}?logs=true`, {
      ready: (missed) => {
        if (missed || again) reconnected();
      },
      events: {
        lagged: () => reconnected(),
        log: (e) => {
          const parsed = parse<LogLine>(e);
          if (parsed) line(parsed);
        },
      },
    });
  }, [paused]);
}
