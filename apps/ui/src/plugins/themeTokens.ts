import { i18n } from "@/i18n";
import { COLOR_TOKENS } from "@/lib/theme";
import { isTv } from "@/lib/tv";

/**
 * What a plugin page gets of the app's look (`docs/plugins.md`, Pages): the public design
 * tokens with the values the app wears right now (the theme's colours, type, spacing, radii),
 * whether the theme is dark or light, the language and whether 10-foot mode is on.
 */
export type PageTheme = { tokens: Record<string, string>; colorScheme: "dark" | "light"; locale: string; tv: boolean };

/** The public tokens besides the theme's colours: every type, spacing and radius token. */
const PUBLIC = /^--(font|text|space|radius)-/;

let names: string[] | null = null;

/** The tokens tokens.css declares on `:root`, read from the stylesheets once. */
function tokenNames(): string[] {
  if (names) return names;
  const found = new Set<string>(Object.values(COLOR_TOKENS));
  for (const sheet of Array.from(document.styleSheets)) {
    let rules: CSSRuleList;
    try {
      rules = sheet.cssRules;
    } catch {
      continue;
    }
    for (const rule of Array.from(rules)) {
      if (!(rule instanceof CSSStyleRule) || !rule.selectorText.split(",").some((s) => s.trim() === ":root")) continue;
      for (const name of Array.from(rule.style)) if (PUBLIC.test(name)) found.add(name);
    }
  }
  names = Array.from(found).sort();
  return names;
}

export function pageTheme(): PageTheme {
  const root = document.documentElement;
  const style = getComputedStyle(root);
  const tokens: Record<string, string> = {};
  for (const name of tokenNames()) {
    const value = style.getPropertyValue(name).trim();
    if (value) tokens[name] = value;
  }
  return { tokens, colorScheme: root.getAttribute("data-scheme") === "light" ? "light" : "dark", locale: i18n.language, tv: isTv() };
}

/** Calls `listener` whenever what `pageTheme` reads may have changed: the theme, 10-foot mode, the language. */
export function onPageThemeChange(listener: () => void): () => void {
  const observer = new MutationObserver(listener);
  observer.observe(document.documentElement, { attributes: true, attributeFilter: ["data-theme", "data-scheme", "style", "data-tv", "lang"] });
  return () => observer.disconnect();
}
