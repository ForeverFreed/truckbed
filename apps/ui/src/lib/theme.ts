import type { Appearance, components, Theme, ThemeColors } from "@truckbed/api-client";
import type { CSSProperties } from "react";
import { platform } from "@/platform";

/**
 * Wears a theme (DESIGN.md §4.2). The server says which theme the viewer sees (`GET
 * /appearance`): one theme, or a dark and a light one that follow the device. A built-in
 * theme is a block in `styles/themes.css` picked by `data-theme` on <html>; a custom theme's
 * colors are set as custom properties on <html>. `data-scheme` says whether the theme is dark
 * or light. The last answer is kept in localStorage, so the next visit paints in it at once.
 */

const KEY = "truckbed.theme";

/** The built-in themes: each has a block of colors in `styles/`. */
const BUILTIN: Record<components["schemas"]["BuiltinTheme"], true> = { dark: true, light: true, midnight: true, aurora: true };

/** What it takes to wear a theme. */
export type ThemeLook = Pick<Theme, "id" | "scheme" | "colors">;

/** The color token each of a theme's colors sets, in the order the configurator shows them. */
export const COLOR_TOKENS: Record<keyof ThemeColors, string> = {
  bg: "--bg",
  surface1: "--surface-1",
  surface2: "--surface-2",
  surface3: "--surface-3",
  border: "--border",
  text1: "--text-1",
  text2: "--text-2",
  text3: "--text-3",
  accent: "--accent",
  accentHover: "--accent-hover",
  onAccent: "--on-accent",
  accentText: "--accent-text",
  success: "--success",
  warning: "--warning",
  danger: "--danger",
  dangerText: "--danger-text",
  info: "--info",
};
export const COLOR_NAMES = Object.keys(COLOR_TOKENS) as (keyof ThemeColors)[];
/** --bg's channels: the tokens that fade the background in or out are built from them. */
const BG_RGB = "--bg-rgb";

/** `#rrggbb` as the `r g b` of `rgb()`. */
function channels(hex: string): string {
  const n = Number.parseInt(hex.slice(1), 16);
  return `${n >> 16} ${(n >> 8) & 255} ${n & 255}`;
}

/** A custom theme's colors as the custom properties that carry them. */
function colorVars(colors: ThemeColors): Record<string, string> {
  const vars: Record<string, string> = { [BG_RGB]: channels(colors.bg) };
  for (const name of COLOR_NAMES) vars[COLOR_TOKENS[name]] = colors[name];
  return vars;
}

/**
 * What makes an element (and what's inside it) wear a theme: spread it on the element. For
 * previews; the page wears its theme through `setAppearance`.
 */
export function themeProps(theme: ThemeLook): { "data-theme": string; "data-scheme": string; style?: CSSProperties } {
  return { "data-theme": theme.id, "data-scheme": theme.scheme, style: theme.colors ? colorVars(theme.colors) : undefined };
}

/** The theme of an answer that shows now: with a pair, the one for the device's setting. */
function shownTheme(appearance: Appearance, deviceDark: boolean): ThemeLook | undefined {
  const { choice, themes } = appearance;
  const id = !choice.matchDevice ? choice.theme : deviceDark ? choice.darkTheme : choice.lightTheme;
  return themes.find((t) => t.id === id);
}

function wear(theme: ThemeLook) {
  const root = document.documentElement;
  root.setAttribute("data-theme", theme.id);
  root.setAttribute("data-scheme", theme.scheme);
  for (const name of COLOR_NAMES) root.style.removeProperty(COLOR_TOKENS[name]);
  root.style.removeProperty(BG_RGB);
  if (theme.colors) for (const [name, value] of Object.entries(colorVars(theme.colors))) root.style.setProperty(name, value);
  // The browser's own chrome around the page (a phone's address bar, an installed app's title bar).
  const bg = getComputedStyle(root).getPropertyValue("--bg").trim();
  if (bg) document.querySelector('meta[name="theme-color"]')?.setAttribute("content", bg);
  document.querySelector('meta[name="color-scheme"]')?.setAttribute("content", theme.scheme);
}

let current: Appearance | null = null;

function apply() {
  const theme = current && shownTheme(current, platform.colorScheme.dark());
  if (theme) wear(theme);
}

/** Wears what the server answered, and remembers it for the next visit. */
export function setAppearance(appearance: Appearance) {
  current = appearance;
  apply();
  try {
    localStorage.setItem(KEY, JSON.stringify(appearance));
  } catch {
    // Storage is full or off: the next visit starts in the default theme.
  }
}

/** Wears the remembered theme and follows the device's setting from here on. Call before render. */
export function initTheme() {
  // Not when the version that saved the theme had other built-in themes, or fewer colors.
  const canWear = ({ id, colors }: ThemeLook) => (colors ? COLOR_NAMES.every((name) => colors[name]) : Object.prototype.hasOwnProperty.call(BUILTIN, id));
  try {
    const saved = JSON.parse(localStorage.getItem(KEY) ?? "null") as Appearance | null;
    if (saved && Array.isArray(saved.themes) && saved.choice && saved.themes.every(canWear)) current = saved;
  } catch {
    // Not what this version wrote: the server's answer replaces it.
  }
  apply();
  platform.colorScheme.subscribe(apply);
}
