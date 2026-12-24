import { ApiError, retryAfter } from "@/api/client";
import { i18n } from "@/i18n";

/** Whether the signed-in user can read the server log (`manage_settings`): set by the app root. */
let readsServerLog = false;

export function setReadsServerLog(on: boolean) {
  readsServerLog = on;
}

/**
 * Plain-language text for a failure (DESIGN.md §14: what happened + what to do, no jargon).
 * The server's technical message goes under "Details" via `errorDetail`. A server failure
 * points at the server log only for someone who can read it.
 */
export function errorText(e: unknown): string {
  if (!(e instanceof ApiError)) return i18n.t("errors.generic");
  // The app's own codes, for failures no server error body describes.
  if (e.code === "restart_timeout") return i18n.t("errors.restartTimeout");
  if (e.code === "unexpected_answer") return i18n.t("errors.unexpectedAnswer");
  switch (e.status) {
    case 0:
      return i18n.t("errors.network");
    case 401:
      return i18n.t("errors.signedOut");
    case 403:
      return i18n.t("errors.forbidden");
    case 404:
      return i18n.t("errors.notFound");
    case 409:
      return i18n.t("errors.conflict");
    case 429:
      return i18n.t("errors.rateLimited");
    case 503:
      return i18n.t("errors.unavailable");
    default:
      if (e.status < 500) return i18n.t("errors.generic");
      return readsServerLog ? i18n.t("errors.serverWithLog") : i18n.t("errors.server");
  }
}

/** Whether the server refused what was entered (400) and says why: its message names the problem. */
const isRefusal = (e: unknown): e is ApiError => e instanceof ApiError && e.status === 400 && e.code !== "http";

/** For a form: the server's own reason when it refused the input, else `errorText`. */
export function refusalText(e: unknown): string {
  return isRefusal(e) ? i18n.t("errors.refused", { reason: e.message }) : errorText(e);
}

/** The technical reason, for the "Details" disclosure. */
export function errorDetail(e: unknown): string | undefined {
  if (e instanceof ApiError) return e.status ? `${e.status} ${e.code}: ${e.message}` : e.message;
  if (e instanceof Error) return e.message;
  if (e === undefined || e === null) return undefined;
  // Something thrown that isn't an Error: a string as it is, anything else as JSON (an object's
  // own text would be "[object Object]").
  if (typeof e === "string") return e;
  try {
    return JSON.stringify(e);
  } catch {
    return undefined;
  }
}

/** "Too many failed attempts. Try again in N minutes." for a 429 (from `Retry-After`), else null. */
export function tooManyText(e: unknown): string | null {
  if (!(e instanceof ApiError) || e.status !== 429) return null;
  const wait = retryAfter(e);
  return wait ? i18n.t("auth.tooManyAttemptsWait", { count: Math.max(1, Math.ceil(wait / 60)) }) : i18n.t("errors.rateLimited");
}
