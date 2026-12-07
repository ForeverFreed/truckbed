// Holds the built-in themes (src/styles/tokens.css for the default, src/styles/themes.css for
// the rest) to their rules. Runs with the UI lint. A theme must:
//   - be one of the server's built-in themes (`BuiltinTheme` in openapi.json), and every one of
//     those must have a block;
//   - set exactly the colour tokens the default theme sets, each colour as #rrggbb;
//   - give `--bg-rgb` the channels of `--bg`;
//   - pass the contrast rules of src/lib/themeRules.json (WCAG 2 ratios, DESIGN.md §13);
//   - keep text readable over what an animated theme draws behind the page.
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";

const read = (path) => readFileSync(fileURLToPath(new URL(path, import.meta.url)), "utf8");

// The contrast rules, shared with the theme configurator's warnings (src/lib/themeColors.ts).
// They name colours as the API does (`surface1`, `accentHover`); `token` gives the CSS name.
const rules = JSON.parse(read("../src/lib/themeRules.json"));
const token = (color) => `--${color.replace(/([A-Z])/g, "-$1").replace(/(\d)/, "-$1").toLowerCase()}`;
/** Tokens of a theme that aren't one colour. */
const NOT_A_COLOR = ["--bg-rgb", "--backdrop", "--backdrop-far"];

/** `{ "--token": "value" }` of the rule whose selector list has `selector`. */
function block(css, selector) {
  const stripped = css.replace(/\/\*[\s\S]*?\*\//g, "");
  for (const match of stripped.matchAll(/([^{}]+)\{([^{}]*)\}/g)) {
    const selectors = match[1].split(",").map((s) => s.trim());
    if (!selectors.includes(selector)) continue;
    const tokens = {};
    for (const declaration of match[2].split(";")) {
      const at = declaration.indexOf(":");
      const name = declaration.slice(0, at).trim();
      if (at > 0 && name.startsWith("--")) tokens[name] = declaration.slice(at + 1).trim().replace(/\s+/g, " ");
    }
    if (Object.keys(tokens).includes("--bg")) return tokens;
  }
  return null;
}

const rgb = (hex) => [1, 3, 5].map((i) => Number.parseInt(hex.slice(i, i + 2), 16));

function luminance([r, g, b]) {
  const channel = (c) => (c / 255 <= 0.04045 ? c / 255 / 12.92 : ((c / 255 + 0.055) / 1.055) ** 2.4);
  return 0.2126 * channel(r) + 0.7152 * channel(g) + 0.0722 * channel(b);
}

function contrast(a, b) {
  const [lighter, darker] = [luminance(a), luminance(b)].sort((x, y) => y - x);
  return (lighter + 0.05) / (darker + 0.05);
}

/**
 * The lightest the backdrop gets: every glow at its strongest, laid over the background on
 * the same spot. Points of light a few pixels wide (a `circle Npx` gradient) aren't counted:
 * no text sits on one.
 */
function backdropPeak(theme) {
  let peak = rgb(theme["--bg"]);
  for (const token of ["--backdrop", "--backdrop-far"]) {
    for (const gradient of theme[token].split("radial-gradient(").slice(1)) {
      if (/^circle \d+px/.test(gradient)) continue;
      let strongest = null;
      for (const stop of gradient.matchAll(/rgb\((\d+) (\d+) (\d+) \/ (\d+)%\)/g)) {
        const [r, g, b, alpha] = stop.slice(1).map(Number);
        if (!strongest || alpha > strongest.alpha) strongest = { color: [r, g, b], alpha };
      }
      if (strongest) peak = peak.map((c, i) => c + (strongest.color[i] - c) * (strongest.alpha / 100));
    }
  }
  return peak;
}

const tokensCss = read("../src/styles/tokens.css");
const themesCss = read("../src/styles/themes.css");
const openapi = JSON.parse(read("../../../openapi.json"));
const ids = openapi.components.schemas.BuiltinTheme.enum;
const problems = [];

const themes = {};
for (const id of ids) {
  const theme = block(id === "dark" ? tokensCss : themesCss, `[data-theme="${id}"]`);
  if (theme) themes[id] = theme;
  else problems.push(`${id}: the server lists this theme, but no [data-theme="${id}"] block sets its colours`);
}
for (const match of (tokensCss + themesCss).matchAll(/\[data-theme="([a-z0-9-]+)"\]/g)) {
  if (!ids.includes(match[1])) problems.push(`${match[1]}: has a block, but the server's BuiltinTheme doesn't list it`);
}

const expected = Object.keys(themes.dark ?? {}).sort();
for (const [id, theme] of Object.entries(themes)) {
  const names = Object.keys(theme).sort();
  for (const name of expected) if (!names.includes(name)) problems.push(`${id}: ${name} isn't set`);
  for (const name of names) if (!expected.includes(name)) problems.push(`${id}: ${name} isn't a token the default theme sets`);
  const colors = names.filter((name) => !NOT_A_COLOR.includes(name));
  const malformed = colors.filter((name) => !/^#[0-9a-f]{6}$/.test(theme[name]));
  for (const name of malformed) problems.push(`${id}: ${name} must be #rrggbb in lower case, not ${theme[name]}`);
  if (malformed.length || names.length !== expected.length) continue;

  if (theme["--bg-rgb"] !== rgb(theme["--bg"]).join(" ")) problems.push(`${id}: --bg-rgb must be ${rgb(theme["--bg"]).join(" ")}, the channels of --bg`);
  for (const { least, text, on } of rules.contrast) {
    for (const ground of on) {
      const ratio = contrast(rgb(theme[token(text)]), rgb(theme[token(ground)]));
      if (ratio < least) problems.push(`${id}: ${token(text)} on ${token(ground)} is ${ratio.toFixed(2)}:1, needs ${least}:1`);
    }
  }
  if (theme["--backdrop"] !== "none" || theme["--backdrop-far"] !== "none") {
    const peak = backdropPeak(theme);
    for (const { least, text } of rules.onBackdrop) {
      const ratio = contrast(rgb(theme[token(text)]), peak);
      if (ratio < least) problems.push(`${id}: ${token(text)} on the backdrop's lightest spot is ${ratio.toFixed(2)}:1, needs ${least}:1`);
    }
  }
}

if (problems.length) {
  console.error(`themes: ${problems.length} problem(s)\n  ${problems.join("\n  ")}`);
  process.exit(1);
}
console.log(`themes: ${Object.keys(themes).length} built-in themes hold their token list and contrast rules`);
