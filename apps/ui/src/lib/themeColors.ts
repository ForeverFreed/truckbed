import type { ThemeColors } from "@truckbed/api-client";
import { COLOR_NAMES, COLOR_TOKENS, type ThemeLook } from "./theme";
import rules from "./themeRules.json";

/**
 * A theme's colors as values (docs/decisions.md, "Themes"), for the theme configurator: the
 * colors a built-in theme's CSS block sets, and how well text can be read in a set of
 * colors. The rules are the ones the built-in themes are held to (`scripts/check-themes.mjs`).
 */

export type ColorName = keyof ThemeColors;

export const isHex = (value: string) => /^#[0-9a-f]{6}$/i.test(value);

/** A computed color (`rgb(212, 0, 0)`) written as `#rrggbb`. */
function hexOf(computed: string): string {
  const channels = computed.match(/\d+(\.\d+)?/g)?.slice(0, 3) ?? [];
  if (channels.length < 3) return computed;
  return `#${channels.map((c) => Math.round(Number(c)).toString(16).padStart(2, "0")).join("")}`;
}

/**
 * The colors a theme has: a custom theme's own, or the ones a built-in theme's block gives an
 * element that wears it. Each is read as a computed color, not as the token's text: the build
 * writes a token's value in its shortest form (`#fff` for `#ffffff`).
 */
export function colorsOf(theme: ThemeLook): ThemeColors {
  if (theme.colors) return theme.colors;
  const probe = document.createElement("div");
  probe.setAttribute("data-theme", theme.id);
  probe.hidden = true;
  // Forced colors (DESIGN.md §13) would put the system's in place of the theme's.
  probe.style.forcedColorAdjust = "none";
  document.body.append(probe);
  const style = getComputedStyle(probe);
  const colors = {} as ThemeColors;
  for (const name of COLOR_NAMES) {
    probe.style.color = `var(${COLOR_TOKENS[name]})`;
    colors[name] = hexOf(style.color);
  }
  probe.remove();
  return colors;
}

function luminance(hex: string): number {
  const n = Number.parseInt(hex.slice(1), 16);
  const channel = (c: number) => (c / 255 <= 0.04045 ? c / 255 / 12.92 : ((c / 255 + 0.055) / 1.055) ** 2.4);
  return 0.2126 * channel(n >> 16) + 0.7152 * channel((n >> 8) & 255) + 0.0722 * channel(n & 255);
}

/** The WCAG 2 contrast ratio of two `#rrggbb` colors, 1 to 21. */
function contrast(a: string, b: string): number {
  const [lighter, darker] = [luminance(a), luminance(b)].sort((x, y) => y - x) as [number, number];
  return (lighter + 0.05) / (darker + 0.05);
}

/** Text that falls short of the contrast it needs on something it sits on. */
export type ContrastIssue = { text: ColorName; on: ColorName; ratio: number; least: number };

type Rule = { least: number; text: string; on: string[] };

function failing(colors: ThemeColors, list: Rule[]): ContrastIssue[] {
  const issues: ContrastIssue[] = [];
  for (const { least, text, on } of list) {
    for (const ground of on) {
      const [fg, bg] = [colors[text as ColorName], colors[ground as ColorName]];
      if (!isHex(fg) || !isHex(bg)) continue;
      const ratio = contrast(fg, bg);
      if (ratio < least) issues.push({ text: text as ColorName, on: ground as ColorName, ratio, least });
    }
  }
  return issues;
}

/** Where a set of colors falls short of the contrast rules: a theme can be saved with these. */
export const contrastIssues = (colors: ThemeColors) => failing(colors, rules.contrast);

/** Where the main text can't be read at all: the server refuses such a theme. */
export const unreadable = (colors: ThemeColors) => failing(colors, [rules.readable]);

/** Dark or light, as the server decides it: light when black text reads better on the background than white. */
export const schemeOf = (colors: ThemeColors): "dark" | "light" => (isHex(colors.bg) && luminance(colors.bg) > 0.179 ? "light" : "dark");
