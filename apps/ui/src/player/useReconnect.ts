import { useEffect, useEffectEvent, useRef, useState } from "react";
import { hasCode } from "@/api/client";
import { serverAnswers } from "@/api/connection";
import { errorDetail } from "@/lib/errors";
import { canKeepPlaying, type PlaybackFailure } from "./decisions";
import type { Player } from "./types";

/**
 * A lost connection (DESIGN.md §8). Nothing is said while the buffer plays; once it's empty the
 * stream is started again up to `RECONNECT_ATTEMPTS` times, `RECONNECT_DELAY_MS` apart, each
 * given `RECONNECT_TIMEOUT_MS` to come back, before the failure message.
 */
export const RECONNECT_ATTEMPTS = 3;
const RECONNECT_DELAY_MS = 2000;
const RECONNECT_TIMEOUT_MS = 15_000;
/** While the buffer still plays, the engine is asked this often to carry on loading. */
const QUIET_RETRY_MS = 3000;
/** A wait for picture this long makes the player ask the server whether it's still there. */
const STALL_PROBE_MS = 8000;

/**
 * The player screen's side of a lost connection: the quiet retries while the buffer plays, the
 * retries shown once it's empty (`reconnect`: `null` while connected, 0 while lost but quiet, 1
 * and up for the retry showing), and a server that stops answering while a file waits for data.
 * `startAgain` starts the stream again where it is; `onFailure` shows the message after the last
 * retry or a start the server refused.
 */
export function useReconnect({
  player,
  failure,
  onFailure,
  startAgain,
}: {
  player: Player | null;
  /** Playback has stopped with a message: no stall watch meanwhile. */
  failure: boolean;
  onFailure: (failure: PlaybackFailure) => void;
  startAgain: () => void;
}) {
  const [reconnect, setReconnect] = useState<number | null>(null);
  const lostDetail = useRef<string | undefined>(undefined);

  /** The connection failed, or failed again: quiet while there's buffer, else the next retry, and the message after the last. */
  const connectionLost = (detail?: string) => {
    if (detail) lostDetail.current = detail;
    if (!reconnect) {
      // An engine that can't carry on loading (a file in the browser's own player) has stopped at
      // the error: its buffer is no use.
      setReconnect(player?.retry && canKeepPlaying(player) ? 0 : 1);
    } else if (reconnect < RECONNECT_ATTEMPTS) {
      setReconnect(reconnect + 1);
    } else {
      setReconnect(null);
      onFailure({ kind: "network", detail: lostDetail.current });
    }
  };
  const lostAgain = useEffectEvent(connectionLost);

  /** Starting the stream failed: one more failed retry if the connection is the trouble, else the server said no. */
  const startFailed = (e: unknown) => {
    if (reconnect !== null && hasCode(e, "network")) {
      connectionLost(errorDetail(e));
      return;
    }
    setReconnect(null);
    onFailure({ kind: hasCode(e, "remote_stream_limit") ? "remoteLimit" : "server", detail: errorDetail(e) });
  };

  // Lost, but the buffer still plays: say nothing, keep asking the engine to carry on, and
  // watch for the buffer growing again (back) or running out (time to show the retries). An
  // engine that should be playing and hasn't moved since it was last asked has stopped, whatever
  // it has buffered.
  useEffect(() => {
    if (reconnect !== 0 || !player) return;
    const mark = player.bufferedEnd;
    /** Where it is while it plays; `null` while it needn't move. */
    const playingAt = () => (player.paused || player.ended ? null : player.currentTime);
    let asked = playingAt();
    const check = () => {
      if (!canKeepPlaying(player)) setReconnect(1);
      else if (!player.error && player.bufferedEnd > mark + 0.5) setReconnect(null);
      else return false;
      return true;
    };
    const off = player.on("state", check);
    const timer = window.setInterval(() => {
      if (check()) return;
      const at = playingAt();
      if (at !== null && at === asked) {
        setReconnect(1);
        return;
      }
      asked = at;
      player.retry?.();
    }, QUIET_RETRY_MS);
    return () => {
      off();
      window.clearInterval(timer);
    };
  }, [reconnect, player]);

  // A retry on show: start the stream again where it stopped. It worked when the new source is
  // ready (or the engine got going by itself); another failure or no answer is the next retry.
  const retryStart = useEffectEvent(() => startAgain());
  useEffect(() => {
    if (!reconnect || !player) return;
    const back = () => setReconnect(null);
    const offs = [
      player.on("ready", back),
      player.on("state", () => {
        if (!player.error && canKeepPlaying(player)) back();
      }),
    ];
    const start = window.setTimeout(retryStart, RECONNECT_DELAY_MS);
    const giveUp = window.setTimeout(lostAgain, RECONNECT_DELAY_MS + RECONNECT_TIMEOUT_MS);
    return () => {
      offs.forEach((off) => off());
      window.clearTimeout(start);
      window.clearTimeout(giveUp);
    };
  }, [reconnect, player]);

  // Browsers playing a file don't report a lost connection, they wait. A wait this long makes
  // the player ask the server itself; no answer is a lost connection with an empty buffer.
  useEffect(() => {
    if (!player || reconnect !== null || failure) return;
    let since: number | null = null;
    let asking = false;
    let gone = false;
    const timer = window.setInterval(() => {
      if (!player.loading || player.error) {
        since = null;
        return;
      }
      since ??= Date.now();
      if (asking || Date.now() - since < STALL_PROBE_MS) return;
      asking = true;
      void serverAnswers(STALL_PROBE_MS).then((answers) => {
        asking = false;
        since = null;
        if (!answers && !gone && player.loading) lostAgain();
      });
    }, 1000);
    return () => {
      gone = true;
      window.clearInterval(timer);
    };
  }, [player, reconnect, failure]);

  return {
    reconnect,
    /** Back to connected: something else (a stop, a restart) takes over. */
    clear: () => setReconnect(null),
    connectionLost,
    startFailed,
  };
}
