import type { ClientCapabilities } from "@truckbed/api-client";
import type { Player } from "@/player/types";

/**
 * The bridge a native shell (Tauri, webOS, Tizen, Android TV, mobile) injects as
 * `window.truckbedShell` before the server-hosted UI loads (docs/decisions.md, "TV and mobile apps
 * load the UI from the server"). Every member but `version` and `name` is optional: the UI checks
 * for a member before using it and falls back to the browser's behaviour, so an older shell keeps
 * working.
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
  /**
   * A native player for the video surface (see `Player` in `@/player/types` for what it must
   * do). The `<video>` element is the page's; a native player may leave it empty, and with
   * `Player.surface: "under-page"` the player screen hides it.
   */
  createPlayer?(video: HTMLVideoElement): Player;
  /**
   * What `createPlayer`'s player can decode, sent to the server's playback decision. Gets the
   * browser's own detection, so a shell can extend it (`{ ...detected, maxAudioChannels: 8,
   * subtitleFormats: ["ass", "pgs"] }`) or replace it. Called synchronously on every playback
   * start: a shell whose answer comes from native code must work it out ahead of time (and
   * again before firing the `capabilities` event), not wait for it here.
   */
  playbackCapabilities?(detected: ClientCapabilities): ClientCapabilities;
  /**
   * The shell's player can't send the page's session cookie (it's HttpOnly) or an
   * `Authorization` header. The player screen then asks the server for a stream token per
   * playback and adds `st=<token>` to the URL it passes to `Player.load` and to every subtitle
   * URL in it; playlists fetched with the token carry it on to the URIs they list. The token
   * works for that playback's URLs only, ends with its session (or after 24 hours), and is
   * never issued unless asked for. Other requests (artwork) still need the cookie.
   */
  streamToken?: boolean;
  /**
   * Insets (CSS pixels) the page must keep clear: status bar, notch, gesture bar. For
   * edge-to-edge WebViews where `env(safe-area-inset-*)` reports nothing. Read at start-up and
   * again on the `safeArea` event; the UI puts them in `--shell-safe-top/right/bottom/left`
   * on `<html>`. Without it the UI uses `env(safe-area-inset-*)`.
   */
  safeArea?(): SafeAreaInsets;
  /** Lets the viewer pick another server (the shell's own server picker): "Switch server" in the account menu. */
  changeServer?(): void;
  /**
   * Whether picture-in-picture would make sense now: `true` while a source with a picture is
   * playing (not paused, ended, failed or loading-failed), `false` otherwise and when the
   * player screen closes. Called on changes only. A hint: the shell decides whether to enter
   * PiP (e.g. on Home with auto-PiP on); the UI never asks for it.
   */
  pipHint?(eligible: boolean): void;
  /** Extra remote Back keys beyond the browser's (webOS 461, Tizen 10009, BrowserBack…). */
  isBackKey?(e: KeyboardEvent): boolean;
  /**
   * The shell draws the phone tab bar itself, outside the page, so it stays put whatever the
   * page does and answers a finger the way the platform's own bars do. The UI then shows none
   * of its own and leaves no room for one: the shell ends the page above its bar.
   */
  tabBar?: ShellTabBar;
  /** Full screen handled by the shell (e.g. the app window), instead of the element's. */
  fullscreen?: PlatformFullscreen;
  /** The player opened (`true`) or closed: claim or release the remote's media keys (Tizen `registerKey`). They arrive as `Media*` key events. */
  mediaKeys?(active: boolean): void;
  /**
   * Shell-to-page events. The page subscribes once per listener and calls the returned
   * function to unsubscribe. The shell calls `fn` with no arguments: the data is read through
   * the matching member (e.g. `safeArea()`). Events the UI doesn't know are ignored, so a
   * shell may send ones a newer UI understands.
   */
  on?(event: ShellEvent, fn: () => void): () => void;
};

/**
 * - `safeArea`: the insets changed (rotation, a keyboard or system bar): `safeArea()` is read again;
 * - `capabilities`: what the device can play changed (an HDMI sink or AV receiver connected or
 *   left, an audio route changed). An open player screen restarts the playback where it is, with
 *   fresh `playbackCapabilities()`.
 */
export type ShellEvent = "safeArea" | "capabilities";

/**
 * One tab of the phone tab bar. `icon` names the picture: a shell that doesn't know a name
 * (a tab added by a newer UI) shows a plain mark with the label.
 */
export type ShellTab = { id: string; label: string; icon: "home" | "search" | "libraries" | "profile" };

export type ShellTabBar = {
  /**
   * Show these tabs, with `current` marked (`null`: the page is under none of them); or, with
   * `null`, show no bar: the UI's shell isn't on screen (signed out, the player) or the layout
   * has a sidebar instead. Called on every change.
   */
  set(state: { tabs: ShellTab[]; current: string | null } | null): void;
  /**
   * Calls `fn` with a tab's `id` when the viewer taps it, the current one included; returns
   * the unsubscribe. The page does the navigating and answers with `set`; the shell may mark
   * the tapped tab at once.
   */
  onSelect(fn: (id: string) => void): () => void;
};

/** CSS pixels from each edge of the viewport. */
export type SafeAreaInsets = { top: number; right: number; bottom: number; left: number };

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

/** A usable bridge from whatever is at `window.truckbedShell`, or `null` (none, malformed, or too old). */
export function resolveBridge(value: unknown): ShellBridge | null {
  if (!value || typeof value !== "object") return null;
  const b = value as Partial<ShellBridge>;
  if (typeof b.version !== "number" || typeof b.name !== "string") return null;
  if (b.version < MIN_BRIDGE_VERSION) {
    console.warn(`truckbed: shell bridge v${b.version} is older than v${MIN_BRIDGE_VERSION}; using the browser instead`);
    return null;
  }
  return b as ShellBridge;
}
