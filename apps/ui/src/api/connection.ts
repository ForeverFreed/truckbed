import { onlineManager } from "@tanstack/react-query";
import { useSyncExternalStore } from "react";
import { browserTimers } from "@/lib/timers";
import { createReachability } from "./reachability";

/**
 * Whether the server is reachable (DESIGN.md §9 "Offline"). A request failing at the network
 * level marks it unreachable; while unreachable, `/health` is polled and the first success
 * flips it back. TanStack Query is told through `onlineManager`, so it pauses queries and
 * mutations while offline and refetches when the server comes back (stale data stays visible).
 */

const connection = createReachability({
  health: () => fetch("/health", { cache: "no-store" }).then(
    (res) => res.ok,
    () => false,
  ),
  timers: browserTimers,
  retryMs: 4000,
  onChange: (reachable) => onlineManager.setOnline(reachable),
});

export const reportUnreachable = connection.reportUnreachable;
export const reportReachable = connection.reportReachable;

/**
 * Asks the server whether it's there, now. Any answer counts (an error page from a proxy is
 * an HTTP error, not a lost connection); no answer within `timeoutMs` or a network failure
 * doesn't, and marks the server unreachable.
 */
export async function serverAnswers(timeoutMs: number): Promise<boolean> {
  const abort = new AbortController();
  const timeout = window.setTimeout(() => abort.abort(), timeoutMs);
  try {
    await fetch("/health", { cache: "no-store", signal: abort.signal });
    return true;
  } catch {
    reportUnreachable();
    return false;
  } finally {
    window.clearTimeout(timeout);
  }
}

// The browser knowing it's offline is a strong hint too; back online, ask at once.
window.addEventListener("offline", reportUnreachable);
window.addEventListener("online", connection.probeNow);

export const serverReachable = connection.reachable;
/** Calls the listener on every change of `serverReachable`; returns the unsubscribe. */
export const onReachableChange = connection.subscribe;

export function useServerReachable(): boolean {
  return useSyncExternalStore(onReachableChange, serverReachable);
}
