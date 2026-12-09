import { ApiError } from "./client";

/**
 * Small shared state for live updates (kept out of `events.ts`, which loads after first
 * paint): whether the event stream is connected, so polling hooks can back off while the
 * server pushes changes.
 */
let live = false;

export function isLive(): boolean {
  return live;
}

export function setLive(value: boolean) {
  live = value;
}

/**
 * Event streams close while the server restarts: an open stream keeps the server's graceful
 * shutdown waiting for its whole grace period.
 */
let paused = false;
const pauseListeners = new Set<() => void>();
export const streamsPaused = () => paused;
export function subscribeStreams(l: () => void) {
  pauseListeners.add(l);
  return () => void pauseListeners.delete(l);
}
export function setStreamsPaused(value: boolean) {
  paused = value;
  pauseListeners.forEach((l) => l());
}

const sleep = (ms: number) => new Promise((r) => window.setTimeout(r, ms));

/**
 * After `POST /system/restart`: wait until the server has gone away and answers `/health`
 * again. A restart takes a second or two; if it was never seen down, 4 s of good answers count
 * as done (it was quicker than the first poll).
 */
export async function waitForRestart(timeoutMs = 60_000) {
  const started = Date.now();
  let sawDown = false;
  await sleep(300);
  while (Date.now() - started < timeoutMs) {
    let up: boolean;
    try {
      up = (await fetch("/health", { cache: "no-store" })).ok;
    } catch {
      up = false;
    }
    if (!up) sawDown = true;
    else if (sawDown || Date.now() - started > 4000) return;
    await sleep(400);
  }
  throw new ApiError(0, "restart_timeout", `no answer from /health ${timeoutMs} ms after the restart`);
}
