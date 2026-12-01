import { onlineManager } from "@tanstack/react-query";
import { useSyncExternalStore } from "react";

/**
 * Whether the server is reachable (DESIGN.md §9 "Offline"). A request failing at the network
 * level marks it unreachable; while unreachable, `/health` is polled and the first success
 * flips it back. TanStack Query is told through `onlineManager`, so it pauses queries and
 * mutations while offline and refetches when the server comes back (stale data stays visible).
 */

const RETRY_MS = 4000;
let reachable = true;
let timer = 0;
const listeners = new Set<() => void>();

function set(value: boolean) {
  if (reachable === value) return;
  reachable = value;
  onlineManager.setOnline(value);
  for (const l of listeners) l();
}

async function probe() {
  try {
    const res = await fetch("/health", { cache: "no-store" });
    if (res.ok) {
      timer = 0;
      set(true);
      return;
    }
  } catch {
    // still unreachable
  }
  timer = window.setTimeout(probe, RETRY_MS);
}

export function reportUnreachable() {
  set(false);
  if (!timer) timer = window.setTimeout(probe, RETRY_MS);
}

export function reportReachable() {
  set(true);
}

// The browser knowing it's offline is a strong hint too.
window.addEventListener("offline", reportUnreachable);
window.addEventListener("online", () => void probe());

export function useServerReachable(): boolean {
  return useSyncExternalStore(
    (l) => {
      listeners.add(l);
      return () => listeners.delete(l);
    },
    () => reachable,
  );
}
