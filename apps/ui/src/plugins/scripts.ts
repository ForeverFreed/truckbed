import { pluginText } from "@/api/pluginPages";

/**
 * Plugin scripts (`docs/plugins.md`, Scripts): for plugins the server's owner trusts
 * completely, the server lists them only with `plugins.allow_scripts` on and the plugin's
 * scripts approved. Each runs once per page load, in the list's order, as a classic script
 * from a `blob:` URL. There is no script API: a script gets the page and the HTTP API.
 *
 * A script can't be unloaded. When one that ran is no longer listed (the setting turned off,
 * the plugin removed, the account signed out or another signed in), the page reloads, once.
 */

export type ScriptRef = { plugin: string; route: string };

/** The content types a script may have. */
const JAVASCRIPT = new Set(["text/javascript", "application/javascript", "application/x-javascript", "text/ecmascript", "application/ecmascript"]);
/** When the page last reloaded to drop scripts: not again within this time (a list that keeps changing). */
const RELOAD_KEY = "truckbed.pluginScripts.reloadedAt";
const RELOAD_GAP_MS = 30_000;

const keyOf = (s: ScriptRef) => `${s.plugin}\n${s.route}`;
/** Scripts asked for once this page load (loaded or failed): never asked for again. */
const tried = new Set<string>();
/** Scripts put in the page: these can't be taken out again. */
const ran = new Set<string>();
let wanted = new Set<string>();
let queue: Promise<void> = Promise.resolve();
let reloading = false;

/** Brings the page in line with the scripts the server lists now (`[]` when signed out). */
export function syncScripts(scripts: ScriptRef[]) {
  wanted = new Set(scripts.map(keyOf));
  if (Array.from(ran).some((k) => !wanted.has(k))) {
    reload();
    return;
  }
  for (const script of scripts) {
    const key = keyOf(script);
    if (tried.has(key)) continue;
    tried.add(key);
    queue = queue.then(() => load(script, key));
  }
}

async function load(script: ScriptRef, key: string) {
  let url = "";
  try {
    const text = await pluginText(script.plugin, script.route, (mime) => JAVASCRIPT.has(mime));
    // Taken off the list while it was on its way: not run.
    if (!wanted.has(key) || reloading) return;
    url = URL.createObjectURL(new Blob([text], { type: "text/javascript" }));
    const el = document.createElement("script");
    el.src = url;
    el.async = false;
    el.dataset.truckbedPlugin = script.plugin;
    ran.add(key);
    await new Promise<void>((resolve) => {
      el.onload = el.onerror = () => resolve();
      document.head.appendChild(el);
    });
  } catch (e) {
    // One plugin's broken script doesn't stop the app or the other scripts.
    console.warn(`The script ${script.route} of plugin ${script.plugin} wasn't loaded:`, e);
  } finally {
    if (url) URL.revokeObjectURL(url);
  }
}

function reload() {
  if (reloading) return;
  let last = 0;
  try {
    last = Number(sessionStorage.getItem(RELOAD_KEY) ?? 0);
  } catch {
    // Storage off: the gap can't be kept, but one reload per page still holds.
  }
  if (Date.now() - last < RELOAD_GAP_MS) {
    console.warn("A plugin script is no longer listed, but the page reloaded for that a moment ago: it stays until the next reload.");
    return;
  }
  reloading = true;
  try {
    sessionStorage.setItem(RELOAD_KEY, String(Date.now()));
  } catch {
    // As above.
  }
  window.location.reload();
}
