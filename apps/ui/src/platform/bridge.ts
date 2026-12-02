import type { ClientCapabilities } from "@nitrate/api-client";
import type { Player } from "@/player/types";

/**
 * The bridge a native shell (Tauri, webOS, Tizen, Android TV, mobile) injects as
 * `window.nitrateShell` before the server-hosted UI loads (PLAN.md §0, 2026-12-02). Every
 * member but `version` and `name` is optional: the UI checks for a member before using it
 * and falls back to the browser's behaviour, so an older shell keeps working.
 *
 * Versioning: `version` is the bridge's major version. A major bump means a member changed
 * meaning; adding members doesn't need one. The UI accepts bridges from
 * `MIN_BRIDGE_VERSION` up, which stays one major behind `BRIDGE_VERSION`, because shell
 * updates lag behind server updates. A newer major than the UI knows is accepted too (an
 * older server); its members are still feature-detected one by one.
 *
 * Plain data and functions only: no pure logic in here depends on `window`, so tests can
 * import it without a page.
 */
export type ShellBridge = {
  version: number;
  /** For diagnostics and the playback info overlay, e.g. "android-tv". */
  name: string;
  /** The device is a TV: 10-foot mode's "Automatic" turns on without a TV user agent. */
  tv?: boolean;
  /** A native player for the video surface. The `<video>` element is the browser's; a native player may leave it empty. */
  createPlayer?(video: HTMLVideoElement): Player;
  /** What `createPlayer`'s player can decode, sent to the server's playback decision. */
  playbackCapabilities?(): ClientCapabilities;
  /** Extra remote Back keys beyond the browser's (webOS 461, Tizen 10009, BrowserBack…). */
  isBackKey?(e: KeyboardEvent): boolean;
  /** Full screen handled by the shell (e.g. the app window), instead of the element's. */
  fullscreen?: PlatformFullscreen;
  /** The player opened (`true`) or closed: claim or release the remote's media keys (Tizen `registerKey`). They arrive as `Media*` key events. */
  mediaKeys?(active: boolean): void;
};

export type PlatformFullscreen = {
  active(): boolean;
  toggle(el: HTMLElement | null): void;
  /** Calls `fn` on every change; returns the unsubscribe. */
  subscribe(fn: () => void): () => void;
};

/** The bridge version this UI is written against. */
export const BRIDGE_VERSION = 1;
/** The oldest bridge this UI still drives. Stays one major behind `BRIDGE_VERSION`. */
export const MIN_BRIDGE_VERSION = 1;

/** A usable bridge from whatever is at `window.nitrateShell`, or `null` (none, malformed, or too old). */
export function resolveBridge(value: unknown): ShellBridge | null {
  if (!value || typeof value !== "object") return null;
  const b = value as Partial<ShellBridge>;
  if (typeof b.version !== "number" || typeof b.name !== "string") return null;
  if (b.version < MIN_BRIDGE_VERSION) {
    console.warn(`nitrate: shell bridge v${b.version} is older than v${MIN_BRIDGE_VERSION}; using the browser instead`);
    return null;
  }
  return b as ShellBridge;
}
