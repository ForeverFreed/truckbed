import { resolveBridge, type PlatformFullscreen, type ShellBridge } from "./bridge";

/**
 * Where the UI runs (PLAN.md Track C0): a plain browser, or a native shell that injected a
 * bridge (`./bridge.ts`). Everything that depends on the device goes through here: TV
 * detection, the remote's Back key, full screen and media keys. Playback capabilities are
 * in `./capabilities.ts` (loaded with the pages that need them) and the player in
 * `@/player`. The browser's behaviour is the default; a shell overrides what it provides.
 */

/** TV engines: LG webOS, Samsung Tizen, generic smart TVs, Android/Google TV, Fire TV, Sony. */
const TV_AGENT = /Web0S|webOS|Tizen|SMART-TV|SmartTV|Android TV|GoogleTV|Google TV|\bAFT[A-Z]|BRAVIA|HbbTV/i;
/** Remote Back: webOS (461), Tizen (10009). */
const BACK_CODES = [461, 10009];
const BACK_KEYS = ["GoBack", "XF86Back", "BrowserBack"];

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

/** The shell's bridge, read once (shells inject it before the UI's scripts run). */
export const shell: ShellBridge | null = resolveBridge((window as { nitrateShell?: unknown }).nitrateShell);

export const platform = {
  /** "browser", or the shell's name. */
  name: shell?.name ?? "browser",
  /** Whether this device is a TV (10-foot mode's "Automatic"). */
  isTvDevice: (ua = navigator.userAgent) => shell?.tv ?? TV_AGENT.test(ua),
  /** A remote's Back key (or Backspace outside a text field). */
  isBackKey: (e: KeyboardEvent) =>
    BACK_KEYS.includes(e.key) || BACK_CODES.includes(e.keyCode) || (e.key === "Backspace" && !isText(e.target as HTMLElement)) || shell?.isBackKey?.(e) === true,
  fullscreen: shell?.fullscreen ?? browserFullscreen,
  /** The player claims the remote's media keys while it's open. */
  mediaKeys: (active: boolean) => shell?.mediaKeys?.(active),
};
