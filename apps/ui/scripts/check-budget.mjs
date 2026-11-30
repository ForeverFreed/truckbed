// Fails the build if the UI ships more than the TV performance budget allows.
// Measured gzip-compressed, which is what clients download. See PLAN.md §0.
//   initial JS: the entry chunk plus everything it imports statically (what the first
//               paint waits for; lazy routes are excluded). Read from the Vite manifest.
//   total JS:   every chunk, including lazily loaded routes.
//   CSS:        every stylesheet.
import { existsSync, readdirSync, readFileSync, statSync } from "node:fs";
import { join } from "node:path";
import { gzipSync } from "node:zlib";

const BUDGET_KB = { initialJs: 100, totalJs: 220, css: 20 };
const dist = new URL("../dist/", import.meta.url).pathname;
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

const totals = { initialJs: 0, totalJs: 0, css: 0 };
for (const file of initial) if (file.endsWith(".js")) totals.initialJs += gz(join(dist, file));

const assets = join(dist, "assets");
for (const name of readdirSync(assets)) {
  const path = join(assets, name);
  if (!statSync(path).isFile()) continue;
  if (name.endsWith(".js")) totals.totalJs += gz(path);
  else if (name.endsWith(".css")) totals.css += gz(path);
}

const labels = { initialJs: "initial JS", totalJs: "total JS", css: "CSS" };
let failed = false;
for (const [kind, bytes] of Object.entries(totals)) {
  const kb = bytes / 1024;
  const ok = kb <= BUDGET_KB[kind];
  failed ||= !ok;
  console.log(
    `${ok ? "ok  " : "FAIL"} ${labels[kind]}: ${kb.toFixed(1)} KB gzip (budget ${BUDGET_KB[kind]} KB)`,
  );
}
process.exit(failed ? 1 : 0);
