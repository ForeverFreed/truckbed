import type { components } from "@truckbed/api-client";

/**
 * What a plugin's `search_results` slot answers (docs/plugins.md, Slots), read from untrusted
 * JSON. Nothing here trusts the plugin: every field is checked from `unknown`, malformed items
 * are dropped (the rest still show), unknown fields are ignored, and texts are cut to the
 * lengths below. The strings are only ever shown as text. Pure, so the unit tests import it.
 */

/** Most items a section shows. */
export const MAX_ITEMS = 50;
/** Most actions on one item. */
const MAX_ACTIONS = 3;
/** Longest item or action id; a longer one drops the item or action (it's sent back, so it can't be cut). */
const MAX_ID = 200;
/** Longest texts, in characters; longer ones are cut with "…". */
const MAX_TEXT = { title: 200, subtitle: 200, status: 40, label: 40, message: 300 } as const;
/** Largest answer read, in bytes; a larger one is an error. */
export const MAX_ANSWER_BYTES = 512 * 1024;
/** Fewest characters (trimmed) of a query a plugin is asked with. */
export const MIN_QUERY = 2;
/** Most entries of a `match`'s `ids` read; the server takes no more for one title. */
const MAX_MATCH_IDS = 8;
/** A provider in `match.ids`, as the server takes it. */
const PROVIDER = /^[a-z0-9_]{1,32}$/;
/** Longest id in `match.ids`, in characters. */
const MAX_MATCH_ID = 64;

type SlotAction = { id: string; label: string };
/** Which title an item is, as `POST /items/match` looks for it. */
type SlotMatch = components["schemas"]["MatchWanted"];
export type SlotItem = {
  id: string;
  title: string;
  subtitle: string | null;
  image: string | null;
  status: string | null;
  actions: SlotAction[];
  match: SlotMatch | null;
};
export type ActionAnswer = { message: string | null; item: SlotItem | null };

type Fields = { [key: string]: unknown };

const isObject = (v: unknown): v is Fields => typeof v === "object" && v !== null && !Array.isArray(v);

/** `max` characters at most (whole code points), the cut marked with "…". */
export function clip(text: string, max: number): string {
  const chars = Array.from(text);
  return chars.length <= max ? text : `${chars.slice(0, max - 1).join("")}…`;
}

/** A non-empty text (control characters become spaces, ends trimmed), cut to `max`; else null. */
function text(v: unknown, max: number): string | null {
  if (typeof v !== "string") return null;
  let clean = "";
  for (const ch of v) {
    const code = ch.charCodeAt(0);
    clean += code < 0x20 || code === 0x7f ? " " : ch;
  }
  clean = clean.trim();
  return clean ? clip(clean, max) : null;
}

/** An id as sent: a non-empty string of at most `MAX_ID` characters, else null. */
function id(v: unknown): string | null {
  return typeof v === "string" && v.length > 0 && v.length <= MAX_ID ? v : null;
}

function action(v: unknown): SlotAction | null {
  if (!isObject(v)) return null;
  const actionId = id(v.id);
  const label = text(v.label, MAX_TEXT.label);
  return actionId && label ? { id: actionId, label } : null;
}

/**
 * Which title an item is: a `kind` of `movie` or `series` and its `ids` (provider to id). Of
 * the first `MAX_MATCH_IDS` entries of `ids`, the ones the server would refuse are left out;
 * null without a kind or any usable id (the item is kept, as if it had no `match`).
 */
function match(v: unknown): SlotMatch | null {
  if (!isObject(v) || (v.kind !== "movie" && v.kind !== "series") || !isObject(v.ids)) return null;
  const ids = Object.entries(v.ids)
    .slice(0, MAX_MATCH_IDS)
    .filter((entry): entry is [string, string] => {
      const [provider, value] = entry;
      return PROVIDER.test(provider) && typeof value === "string" && value.length > 0 && Array.from(value).length <= MAX_MATCH_ID;
    });
  // `fromEntries` defines each key as its own field, `__proto__` too.
  return ids.length > 0 ? { kind: v.kind, ids: Object.fromEntries(ids) } : null;
}

/** One item, or null when it's malformed (no usable id or title). Wrong optional fields are left out. */
export function parseItem(v: unknown): SlotItem | null {
  if (!isObject(v)) return null;
  const itemId = id(v.id);
  const title = text(v.title, MAX_TEXT.title);
  if (!itemId || !title) return null;
  const actions: SlotAction[] = [];
  if (Array.isArray(v.actions)) {
    for (const raw of v.actions) {
      const a = action(raw);
      if (a && !actions.some((b) => b.id === a.id)) actions.push(a);
      if (actions.length === MAX_ACTIONS) break;
    }
  }
  return {
    id: itemId,
    title,
    subtitle: text(v.subtitle, MAX_TEXT.subtitle),
    image: typeof v.image === "string" && v.image.length <= 2048 ? v.image : null,
    status: text(v.status, MAX_TEXT.status),
    actions,
    match: match(v.match),
  };
}

/** The results: `{ "items": [...] }`. Null when the answer isn't that shape (an error). */
export function parseResults(v: unknown): SlotItem[] | null {
  if (!isObject(v) || !Array.isArray(v.items)) return null;
  const items: SlotItem[] = [];
  for (const raw of v.items) {
    const item = parseItem(raw);
    // A repeated id would be two results the viewer can't tell apart: the first one counts.
    if (item && !items.some((i) => i.id === item.id)) items.push(item);
    if (items.length === MAX_ITEMS) break;
  }
  return items;
}

/** The plugin's `message` from any answer body, cut to length; null without one. */
export function parseMessage(v: unknown): string | null {
  return isObject(v) ? text(v.message, MAX_TEXT.message) : null;
}

/** A 2xx answer to an action: its message and the replacement item, each when well-formed. */
export function parseActionAnswer(v: unknown): ActionAnswer {
  return { message: parseMessage(v), item: isObject(v) && v.item !== undefined ? parseItem(v.item) : null };
}

/** JSON, or `undefined` when the text isn't JSON. */
export function parseJson(body: string): unknown {
  try {
    const value: unknown = JSON.parse(body);
    return value;
  } catch {
    return undefined;
  }
}

/** Where a plugin's own routes are served (docs/plugins.md, Routes). */
const pluginHttpBase = (pluginId: string) => `/api/v1/plugins/${encodeURIComponent(pluginId)}/http`;

/**
 * The `src` for an item's `image`, or null when it may not be shown: a path of the plugin's
 * own routes (one leading `/`; no `//`, `\`, `.` or `..` segments, encoded or not), or an
 * `https` URL on one of the plugin's approved hosts (`*`: any), compared like the server does
 * (`Capabilities::allows_host`: the host, ignoring case).
 */
export function slotImageSrc(pluginId: string, image: string | null, imageHosts: readonly string[]): string | null {
  if (!image || /[\s\\]/.test(image)) return null;
  if (image.startsWith("/")) {
    if (image.includes("//") || /%(2f|5c)/i.test(image)) return null;
    const base = pluginHttpBase(pluginId);
    let url: URL;
    try {
      url = new URL(base + image, "http://origin.invalid");
    } catch {
      return null;
    }
    // The URL parser resolves `..` and `%2e%2e` segments: whatever climbs out of the plugin's routes is refused.
    const path = url.pathname;
    if (!path.startsWith(`${base}/`) || path !== (base + image).split(/[?#]/)[0]) return null;
    return base + image;
  }
  let url: URL;
  try {
    url = new URL(image);
  } catch {
    return null;
  }
  if (url.protocol !== "https:" || url.username || url.password || !url.hostname) return null;
  const host = url.hostname.toLowerCase();
  const allowed = imageHosts.some((h) => h === "*" || h.toLowerCase() === host);
  return allowed ? url.href : null;
}
