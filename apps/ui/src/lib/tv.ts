import { useSyncExternalStore } from "react";

/**
 * 10-foot mode (DESIGN.md §12.4): bigger type, cards and focus, overscan-safe margins, and
 * remote-control navigation (`spatialNav.ts`). It belongs to the device, not the user (one
 * person watches on a phone and a TV), so it lives in localStorage: Automatic (on for TV
 * browsers), On or Off. `?tv=1` / `?tv=0` / `?tv=auto` in any URL sets it too, for testing.
 * Applied as `data-tv` on <html>, which switches the token overrides in tokens.css.
 */
export type TvLayout = "auto" | "on" | "off";

const KEY = "nitrate.tv";
/** TV engines: LG webOS, Samsung Tizen, generic smart TVs, Android/Google TV, Fire TV, Sony. */
const TV_AGENT = /Web0S|webOS|Tizen|SMART-TV|SmartTV|Android TV|GoogleTV|Google TV|\bAFT[A-Z]|BRAVIA|HbbTV/i;

const listeners = new Set<() => void>();

export const isTvAgent = (ua = navigator.userAgent) => TV_AGENT.test(ua);

export function tvLayout(): TvLayout {
  const v = localStorage.getItem(KEY);
  return v === "on" || v === "off" ? v : "auto";
}

/** Whether 10-foot mode is on right now (cheap; read it in event handlers, not render). */
export const isTv = () => document.documentElement.hasAttribute("data-tv");

function apply() {
  const layout = tvLayout();
  const on = layout === "on" || (layout === "auto" && isTvAgent());
  document.documentElement.toggleAttribute("data-tv", on);
}

export function setTvLayout(layout: TvLayout) {
  if (layout === "auto") localStorage.removeItem(KEY);
  else localStorage.setItem(KEY, layout);
  apply();
  for (const l of listeners) l();
}

/** Reads `?tv=` (and drops it from the address), then applies the mode. Call before render. */
export function initTvLayout() {
  const url = new URL(window.location.href);
  const param = url.searchParams.get("tv");
  if (param !== null) {
    setTvLayout(param === "1" || param === "on" ? "on" : param === "0" || param === "off" ? "off" : "auto");
    url.searchParams.delete("tv");
    window.history.replaceState(window.history.state, "", url.pathname + url.search + url.hash);
  } else apply();
}

export function useTvLayout(): TvLayout {
  return useSyncExternalStore(
    (l) => {
      listeners.add(l);
      return () => listeners.delete(l);
    },
    tvLayout,
  );
}
