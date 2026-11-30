// Fails the build if the UI ships more JavaScript than the TV performance budget allows.
// Measured gzip-compressed, which is what clients download. See PLAN.md §0.
import { readdirSync, readFileSync, statSync } from "node:fs";
import { join } from "node:path";
import { gzipSync } from "node:zlib";

const BUDGET_KB = { js: 90, css: 15 };
const dir = new URL("../dist/assets/", import.meta.url).pathname;

const totals = { js: 0, css: 0 };
for (const name of readdirSync(dir)) {
  const ext = name.split(".").pop();
  if (!(ext in totals)) continue;
  const path = join(dir, name);
  if (!statSync(path).isFile()) continue;
  totals[ext] += gzipSync(readFileSync(path), { level: 9 }).length;
}

let failed = false;
for (const [kind, bytes] of Object.entries(totals)) {
  const kb = bytes / 1024;
  const ok = kb <= BUDGET_KB[kind];
  failed ||= !ok;
  console.log(`${ok ? "ok  " : "FAIL"} ${kind}: ${kb.toFixed(1)} KB gzip (budget ${BUDGET_KB[kind]} KB)`);
}
process.exit(failed ? 1 : 0);
