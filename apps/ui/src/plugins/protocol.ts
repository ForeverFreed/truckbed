import { BACK_CODES, BACK_KEYS } from "@/platform";

/**
 * The page bridge's protocol (`docs/plugins.md`, Pages): the messages a plugin page's frame and
 * the app exchange with `postMessage`. Both sides read their constants from here: the app's
 * side (`bridgeHost.ts`) directly, the script injected into the frame (`frameScript.ts`)
 * through the configuration it is started with, so the two can't drift.
 */

/** The envelope's key and version: `{ truckbed: 1, id?, type, ... }`. */
export const ENVELOPE = "truckbed";
export const VERSION = 1;

/** The methods a page may use for its own routes. */
export const METHODS = ["GET", "POST", "PUT", "PATCH", "DELETE"] as const;
export type Method = (typeof METHODS)[number];

/** Request bodies a page sends: at most 1 MiB, the server's own limit for a route. */
export const MAX_REQUEST_BODY = 1 << 20;
/** Answers handed to a page: at most 16 MiB, what a route may answer. */
export const MAX_ANSWER_BODY = 16 << 20;
/** Requests of one frame in flight at once; more wait their turn. */
export const MAX_IN_FLIGHT = 6;
/** A toast's text, in characters. */
export const MAX_TOAST = 200;
/** Toasts a page may show: this many per window. */
export const TOAST_LIMIT = { count: 5, windowMs: 10_000 } as const;

/** What the frame's script needs to know, as JSON. */
export const FRAME_CONFIG = {
  key: ENVELOPE,
  version: VERSION,
  methods: METHODS,
  maxBody: MAX_REQUEST_BODY,
  // A remote's Back key, as `platform.isBackKey` knows it (Escape counts too inside a page).
  backKeys: ["Escape", ...BACK_KEYS],
  backCodes: BACK_CODES,
};
export type FrameConfig = typeof FRAME_CONFIG;

/** A request from the frame, checked (`parseFrameMessage`). */
export type FrameMessage =
  | { type: "ready"; id?: number }
  | { type: "back"; id?: number }
  | { type: "navigate"; id?: number; to: string }
  | { type: "toast"; id?: number; message: string; kind: "info" | "error" }
  | { type: "fetch"; id?: number; method: Method; path: string; query: string; contentType?: string; body?: string | ArrayBuffer };

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

const isMethod = (value: unknown): value is Method => METHODS.some((m) => m === value);

/**
 * The frame's message, or `null` for anything that isn't exactly one: the envelope, a known
 * type and each field of the right type. Unknown extra fields are ignored. Limits (body size,
 * text length) are checked here too, so the handlers only see what they may act on.
 */
export function parseFrameMessage(data: unknown): FrameMessage | null {
  if (!isRecord(data) || data[ENVELOPE] !== VERSION || typeof data.type !== "string") return null;
  const rawId = data.id;
  if (rawId !== undefined && !(typeof rawId === "number" && Number.isSafeInteger(rawId) && rawId >= 0)) return null;
  const id = rawId;
  switch (data.type) {
    case "ready":
    case "back":
      return { type: data.type, id };
    case "navigate":
      return typeof data.to === "string" ? { type: "navigate", id, to: data.to } : null;
    case "toast": {
      const { message, kind = "info" } = data;
      if (typeof message !== "string" || (kind !== "info" && kind !== "error")) return null;
      return { type: "toast", id, message, kind };
    }
    case "fetch": {
      const { method = "GET", path, query = "", contentType, body } = data;
      if (!isMethod(method) || typeof path !== "string" || typeof query !== "string") return null;
      if (contentType !== undefined && typeof contentType !== "string") return null;
      if (body !== undefined && typeof body !== "string" && !(body instanceof ArrayBuffer)) return null;
      return { type: "fetch", id, method, path, query, contentType, body };
    }
    default:
      return null;
  }
}

/**
 * A page's own route path, as the app sends it on: `/` and segments, percent-encoded as in a
 * URL. `null` when it isn't one: not starting with a single `/`, an empty segment (`//`), a
 * `.` or `..` segment (encoded or not), a backslash, an encoded `/` or `\`, a query or
 * fragment, or a character a path can't hold.
 */
export function pluginPath(path: string): string | null {
  if (!path.startsWith("/") || path.length > 2000) return null;
  if (path === "/") return path;
  const segments = path.slice(1).split("/");
  for (const segment of segments) {
    if (!/^(?:[A-Za-z0-9\-._~!$&'()*+,;=:@]|%[0-9A-Fa-f]{2})+$/.test(segment)) return null;
    let decoded: string;
    try {
      decoded = decodeURIComponent(segment);
    } catch {
      return null;
    }
    if (decoded === "." || decoded === ".." || decoded.includes("/") || decoded.includes("\\")) return null;
  }
  return path;
}

/**
 * A query string for a page's request (without `?`), or `null` when it can't be one: a `#` or
 * a control character. What a query can't hold as it is (a space) the browser encodes.
 */
export function pluginQuery(query: string): string | null {
  const q = query.startsWith("?") ? query.slice(1) : query;
  if (q.length > 8000 || q.includes("#")) return null;
  for (let i = 0; i < q.length; i += 1) if (q.charCodeAt(i) < 0x20 || q.charCodeAt(i) === 0x7f) return null;
  return q;
}

/**
 * An in-app address a page may navigate to: a path starting with a single `/`, no backslash,
 * no scheme, nothing the router would read as another origin. `null` otherwise.
 */
export function appPath(to: string): string | null {
  if (!to.startsWith("/") || to.startsWith("//") || to.includes("\\") || to.length > 2000) return null;
  // Control characters and spaces: browsers strip or encode them, which could make `/ /x` a `//x`.
  for (let i = 0; i < to.length; i += 1) if (to.charCodeAt(i) <= 0x20 || to.charCodeAt(i) === 0x7f) return null;
  return to;
}
