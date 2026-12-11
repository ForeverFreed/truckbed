import { resolveBridge, type PlatformFullscreen, type ShellBridge, type ShellEvent } from "./bridge";

/**
 * Where the UI runs (docs/decisions.md, "Player and Platform interfaces"): a plain browser, or a
 * native shell that injected a bridge (`./bridge.ts`). Everything that depends on the device goes
 * through here: TV detection, the remote's Back key, full screen, the tab bar, media keys, safe-area insets, the
 * light or dark setting, the server switcher, the picture-in-picture hint and the shell's events. Playback capabilities are in
 * `./capabilities.ts` (loaded with the pages that need them) and the player in `@/player`. The
 * browser's behaviour is the default; a shell overrides what it provides.
 */

/** TV engines: LG webOS, Samsung Tizen, generic smart TVs, Android/Google TV, Fire TV, Sony. */
const TV_AGENT = /Web0S|webOS|Tizen|SMART-TV|SmartTV|Android TV|GoogleTV|Google TV|\bAFT[A-Z]|BRAVIA|HbbTV/i;
/** Remote Back: webOS (461), Tizen (10009). A plugin page's frame forwards these too (`@/plugins/protocol`). */
export const BACK_CODES = [461, 10009];
export const BACK_KEYS = ["GoBack", "XF86Back", "BrowserBack"];

/** A field the user types in (keys belong to it). */
export const isText = (el: HTMLElement) => el.isContentEditable || /^(INPUT|TEXTAREA|SELECT)$/.test(el.tagName);

const browserFullscreen: PlatformFullscreen = {
  active: () => Boolean(document.fullscreenElement),
  toggle(el) {
    if (document.fullscreenElement) void document.exitFullscreen().catch(() => {});
    else void el?.requestFullscreen?.().catch(() => {});
  },
  subscribe(fn) {
    document.addEventListener("fullscreenchange", fn);
    return () => document.removeEventListener("fullscreenchange", fn);
  },
};

/** The device is set to light. Engines that can't say (2022 TVs) count as dark. */
const LIGHT = "(prefers-color-scheme: light)";

/** The shell's bridge, read once (shells inject it before the UI's scripts run). */
export const shell: ShellBridge | null = resolveBridge((window as { truckbedShell?: unknown }).truckbedShell);

export const platform = {
  /** "browser", or the shell's name. */
  name: shell?.name ?? "browser",
  /** Whether this device is a TV (10-foot mode's "Automatic"). */
  isTvDevice: (ua = navigator.userAgent) => shell?.tv ?? TV_AGENT.test(ua),
  /** A remote's Back key (or Backspace outside a text field). */
  isBackKey: (e: KeyboardEvent) =>
    BACK_KEYS.includes(e.key) || BACK_CODES.includes(e.keyCode) || (e.key === "Backspace" && !isText(e.target as HTMLElement)) || shell?.isBackKey?.(e) === true,
  fullscreen: shell?.fullscreen ?? browserFullscreen,
  /** The shell's own phone tab bar, or `null` where the UI draws it (`ShellBridge.tabBar`). */
  tabBar: shell?.tabBar ?? null,
  /** The player claims the remote's media keys while it's open. */
  mediaKeys: (active: boolean) => shell?.mediaKeys?.(active),
  /** The shell's player needs a stream token in its URLs (`ShellBridge.streamToken`). */
  streamToken: shell?.streamToken === true,
  /** Opens the shell's server picker, or `null` outside a shell that has one. */
  changeServer: shell?.changeServer ? () => shell?.changeServer?.() : null,
  /** Whether picture-in-picture would make sense now (the shell decides). */
  pipHint: (eligible: boolean) => shell?.pipHint?.(eligible),
  /** The device's light or dark setting, for a theme that follows it (`lib/theme.ts`). */
  colorScheme: {
    dark: () => !window.matchMedia(LIGHT).matches,
    subscribe(fn: () => void): () => void {
      const query = window.matchMedia(LIGHT);
      // addListener: Safari < 14 and old TV engines lack addEventListener on MediaQueryList.
      if (query.addEventListener) query.addEventListener("change", fn);
      else query.addListener(fn);
      return () => {
        if (query.removeEventListener) query.removeEventListener("change", fn);
        else query.removeListener(fn);
      };
    },
  },
  /** Subscribes to a shell event; returns the unsubscribe (a no-op without a shell). */
  on: (event: ShellEvent, fn: () => void): (() => void) => shell?.on?.(event, fn) ?? (() => {}),
};

const SIDES = ["top", "right", "bottom", "left"] as const;

/**
 * The shell's safe-area insets as `--shell-safe-*` on `<html>` (tokens.css turns them into
 * `--safe-*`, falling back to `env(safe-area-inset-*)`), kept up to date on its `safeArea`
 * event. Nothing happens without a shell that reports insets.
 */
export function initShellSafeArea() {
  const read = shell?.safeArea?.bind(shell);
  if (!read) return;
  const apply = () => {
    const insets = read();
    for (const side of SIDES) {
      const px = Number(insets?.[side]);
      if (Number.isFinite(px) && px >= 0) document.documentElement.style.setProperty(`--shell-safe-${side}`, `${px}px`);
      else document.documentElement.style.removeProperty(`--shell-safe-${side}`);
    }
  };
  apply();
  platform.on("safeArea", apply);
}
