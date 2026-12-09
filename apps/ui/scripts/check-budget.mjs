// Reports what the UI ships against the TV performance budgets, measured gzip-compressed (what
// clients download), and fails on built CSS that Chromium 85 can't use. The size budgets are
// REPORT-ONLY until the app is closer to finished (docs/decisions.md, "Size budgets are
// report-only"): going over prints `over` but doesn't fail. Set TRUCKBED_ENFORCE_BUDGETS=1 to make
// them fail again.
//   initial JS: the entry chunk plus everything it imports statically (what the first
//               paint waits for; lazy routes are excluded). Read from the Vite manifest.
//   total JS:   every chunk, including lazily loaded routes, except the HLS engine and the
//               admin-only screens.
//   admin JS:   chunks only admins ever load (the Server area and the problems indicator).
//               Everyday clients, TVs included, never fetch them, so they're budgeted apart
//               and can't hide growth in what everyone downloads (DESIGN.md §16).
//   on-demand JS: the power-user layer (DESIGN.md §10), fetched only when someone opens it:
//               the command palette, the shortcut sheet, "More filters", the bulk action bar,
//               the smart-view dialog. A remote-driven TV never loads them.
//   account JS: pages a device opens once in a while, not every day: first-run setup, the
//               signed-out pages besides sign-in (sign-up, reset and confirmation links, sign in
//               with a code), the passkey helper and account API, and My settings → Security.
//               PROPOSED, pending a decision (docs/roadmap.md, "Open questions"): without it the
//               account pages put total JS over 300 KB while a TV's everyday download is unchanged.
//   HLS engine: hls.js and the web player's glue for it (src/player/hls.ts, which the bundler
//               merges with it), fetched only to play a transcoded/remuxed stream in a browser
//               without native HLS. Kept separate so it can't hide growth in the app itself.
//   CSS:        every stylesheet.
//   fonts:      the latin-subset woff2 files every page uses (latin-ext and other subsets
//               download only for titles that need them, via unicode-range). Not gzipped:
//               woff2 is already compressed.
import { existsSync, readdirSync, readFileSync, statSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { gzipSync } from "node:zlib";

// docs/decisions.md, "Size budgets are report-only": set for the DESIGN.md stack, with admin and
// on-demand JS budgeted apart from total JS; DESIGN.md §16 caps initial JS at 200.
const BUDGET_KB = { initialJs: 180, totalJs: 300, adminJs: 60, onDemandJs: 30, accountJs: 40, hlsEngine: 130, css: 30, fonts: 80 };
// Lazy roots that only admins reach (see `admin JS` above).
const ADMIN_ROOTS = ["src/routes/settings/ServerSettings.tsx", "src/components/ProblemsIndicator.tsx"];
// Lazy roots of the power-user layer (see `on-demand JS` above).
const ON_DEMAND_ROOTS = [
  "src/components/CommandPalette.tsx",
  "src/components/ShortcutSheet.tsx",
  "src/components/FilterBuilder.tsx",
  "src/components/BulkBar.tsx",
  "src/components/SmartViewDialog.tsx",
];
// Lazy roots of pages a device opens once in a while (see `account JS` above).
const ACCOUNT_ROOTS = [
  "src/routes/Setup.tsx",
  "src/routes/auth/Signup.tsx",
  "src/routes/auth/ForgotPassword.tsx",
  "src/routes/auth/ResetPassword.tsx",
  "src/routes/auth/VerifyEmail.tsx",
  "src/routes/auth/QuickConnect.tsx",
  "src/routes/settings/Security.tsx",
  "src/routes/settings/ForcedSetup.tsx",
  "src/lib/webauthn.ts",
  "src/api/account.ts",
];
const dist = fileURLToPath(new URL("../dist/", import.meta.url));
const manifestPath = join(dist, ".vite/manifest.json");

const gz = (path) => gzipSync(readFileSync(path), { level: 9 }).length;

if (!existsSync(manifestPath)) {
  console.error(`FAIL no Vite manifest at ${manifestPath}; run the UI build first`);
  process.exit(1);
}
const manifest = JSON.parse(readFileSync(manifestPath, "utf8"));

// Walk the static import graph from every entry chunk.
const initial = new Set();
const visit = (key) => {
  const chunk = manifest[key];
  if (!chunk || initial.has(chunk.file)) return;
  initial.add(chunk.file);
  for (const dep of chunk.imports ?? []) visit(dep);
};
for (const [key, chunk] of Object.entries(manifest)) if (chunk.isEntry) visit(key);

// Chunks built from hls.js or its glue module (by their source module in the manifest).
const HLS_ROOTS = ["src/player/hls.ts"];
const hlsFiles = new Set(
  Object.entries(manifest)
    .filter(([key, chunk]) => key.includes("node_modules/hls.js/") || chunk.src?.includes("node_modules/hls.js/") || HLS_ROOTS.includes(key))
    .map(([, chunk]) => chunk.file.split("/").pop()),
);

// A root names a source file. A module imported both lazily and statically can end up in a
// shared chunk keyed by its name (`_account-….js`) rather than its path: match those too.
const baseName = (path) => path.split("/").pop().replace(/\.[jt]sx?$/, "");
const keysOf = (roots) =>
  Object.keys(manifest).filter((key) =>
    roots.some((r) => key === r || manifest[key].src === r || (key.startsWith("_") && manifest[key].name === baseName(r))),
  );

// Everything an everyday client can load (static and lazy imports, not entering admin roots),
// then whatever the admin roots add on top.
const reach = (roots, stop) => {
  const seen = new Set();
  const stopKeys = new Set(keysOf([...stop]));
  const walk = (key) => {
    const chunk = manifest[key];
    if (!chunk || seen.has(key) || stopKeys.has(key)) return;
    seen.add(key);
    for (const dep of [...(chunk.imports ?? []), ...(chunk.dynamicImports ?? [])]) walk(dep);
  };
  roots.forEach((r) => (manifest[r] ? walk(r) : keysOf([r]).forEach((k) => stopKeys.has(k) || walk(k))));
  return new Set([...seen].map((k) => manifest[k].file.split("/").pop()));
};
const entries = Object.keys(manifest).filter((k) => manifest[k].isEntry);
const everyday = reach(entries, new Set([...ADMIN_ROOTS, ...ON_DEMAND_ROOTS, ...ACCOUNT_ROOTS]));
const onDemandFiles = new Set([...reach(ON_DEMAND_ROOTS, new Set([...ADMIN_ROOTS, ...ACCOUNT_ROOTS]))].filter((f) => !everyday.has(f)));
const accountFiles = new Set([...reach(ACCOUNT_ROOTS, new Set(ADMIN_ROOTS))].filter((f) => !everyday.has(f) && !onDemandFiles.has(f)));
const adminFiles = new Set([...reach(ADMIN_ROOTS, new Set())].filter((f) => !everyday.has(f) && !onDemandFiles.has(f) && !accountFiles.has(f)));
for (const [what, roots] of [["admin", ADMIN_ROOTS], ["on-demand", ON_DEMAND_ROOTS], ["account", ACCOUNT_ROOTS]])
  if (roots.some((r) => keysOf([r]).length === 0)) console.log(`note a ${what} root is missing from the manifest: ${roots.filter((r) => keysOf([r]).length === 0).join(", ")}`);

const totals = { initialJs: 0, totalJs: 0, adminJs: 0, onDemandJs: 0, accountJs: 0, hlsEngine: 0, css: 0, fonts: 0 };
for (const file of initial) if (file.endsWith(".js")) totals.initialJs += gz(join(dist, file));

const assets = join(dist, "assets");
for (const name of readdirSync(assets)) {
  const path = join(assets, name);
  if (!statSync(path).isFile()) continue;
  if (name.endsWith(".js") && hlsFiles.has(name)) totals.hlsEngine += gz(path);
  else if (name.endsWith(".js") && adminFiles.has(name)) totals.adminJs += gz(path);
  else if (name.endsWith(".js") && onDemandFiles.has(name)) totals.onDemandJs += gz(path);
  else if (name.endsWith(".js") && accountFiles.has(name)) totals.accountJs += gz(path);
  else if (name.endsWith(".js")) totals.totalJs += gz(path);
  else if (name.endsWith(".css")) totals.css += gz(path);
  else if (name.endsWith(".woff2") && /-latin-\d+-/.test(name)) totals.fonts += statSync(path).size;
}

if (hlsFiles.size === 0) console.log("note no hls.js chunk found");
const labels = { initialJs: "initial JS", totalJs: "total JS", adminJs: "admin JS", onDemandJs: "on-demand JS", accountJs: "account JS", hlsEngine: "HLS engine", css: "CSS", fonts: "fonts (latin)" };
let failed = false;
const enforce = process.env.TRUCKBED_ENFORCE_BUDGETS === "1";
for (const [kind, bytes] of Object.entries(totals)) {
  const kb = bytes / 1024;
  const ok = kb <= BUDGET_KB[kind];
  if (enforce) failed ||= !ok;
  console.log(
    `${ok ? "ok  " : enforce ? "FAIL" : "over"} ${labels[kind]}: ${kb.toFixed(1)} KB${kind === "fonts" ? "" : " gzip"} (budget ${BUDGET_KB[kind]} KB)`,
  );
}
// Chromium 85 (DESIGN.md §18.1) guards on the built CSS. Lightning CSS lowers
// direction-dependent properties (inset-inline-start, logical radii) to
// `:not(:lang(ar),…)` selectors, which Chromium 85 can't parse: those rules silently do
// nothing on 2022 TVs. stylelint bans the sources; this catches anything that slips through.
for (const name of readdirSync(assets)) {
  if (!name.endsWith(".css")) continue;
  const css = readFileSync(join(assets, name), "utf8");
  const at = css.indexOf(":lang(");
  if (at >= 0) {
    failed = true;
    const rule = css.slice(css.lastIndexOf("}", at) + 1, at).slice(0, 80);
    console.log(`FAIL ${name}: \`:lang()\` fallback Chromium 85 drops, near "${rule}". Use left/right plus [dir="rtl"].`);
  }
  // Chromium 87 shorthands Lightning CSS couldn't lower (it can't with var() values).
  for (const m of css.matchAll(/[;{]((?:padding|margin|scroll-padding|scroll-margin)-(?:inline|block)|inset(?:-inline|-block)?):[^;}]*/g)) {
    failed = true;
    console.log(`FAIL ${name}: \`${m[0].slice(1)}\` is a shorthand Chromium 85 drops. Use the longhands.`);
  }
}
process.exit(failed ? 1 : 0);