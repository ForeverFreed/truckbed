import { createClient, type ApiErrorBody } from "@truckbed/api-client";
import { reportReachable, reportUnreachable } from "./connection";

/**
 * The generated API client (DESIGN.md §18: every server call goes through `@/api`). The UI is
 * served by the server it talks to: same origin, and the session cookie authenticates.
 */
export const api = createClient();

/**
 * Requests whose 401 means "wrong input" (a password, a code, an expired sign-in step), not
 * "session expired": everything under `/auth/` (sign-in, sign-up, links, quick connect) and setup.
 */
const isAuthProbe = (path: string) => path.startsWith("/api/v1/auth/") || path === "/api/v1/setup";
let onUnauthorized: () => void = () => {};
let onMfaSetupRequired: () => void = () => {};

/** Called whenever the server answers 401 outside of the auth probes: the session is gone. */
export function setUnauthorizedHandler(handler: () => void) {
  onUnauthorized = handler;
}

/**
 * Called when the server answers 403 `mfa_setup_required`: the sign-in policy now asks this
 * user for a second step (it can change while they're signed in), so `me` needs refetching.
 */
export function setMfaSetupRequiredHandler(handler: () => void) {
  onMfaSetupRequired = handler;
}

api.use({
  async onResponse({ response }) {
    reportReachable();
    if (response.status === 403) {
      const body: unknown = await response
        .clone()
        .json()
        .catch(() => null);
      if (isErrorBody(body) && body.code === "mfa_setup_required") onMfaSetupRequired();
      return undefined;
    }
    if (response.status !== 401) return undefined;
    const path = new URL(response.url, location.href).pathname;
    if (!isAuthProbe(path)) onUnauthorized();
    return undefined;
  },
});

/**
 * A failed request. `code` is the server's machine-readable code (or `network`/`http`);
 * `message` is the server's technical text, shown only under "Details" (DESIGN.md §14).
 */
export class ApiError extends Error {
  constructor(
    readonly status: number,
    readonly code: string,
    message: string,
    readonly response?: Response,
  ) {
    super(message);
  }
}

function isErrorBody(value: unknown): value is ApiErrorBody {
  return (
    typeof value === "object" &&
    value !== null &&
    typeof (value as { code?: unknown }).code === "string" &&
    typeof (value as { message?: unknown }).message === "string"
  );
}

type Result<T> = { data?: T; error?: unknown; response: Response };

/**
 * A request's promise rejected. Only fetch's `TypeError` means no answer came (AGENTS.md
 * "Offline state"): that marks the server unreachable and throws a `network` `ApiError`.
 * Anything else got an answer, or never left the page (an abort, a body that isn't the JSON
 * it should be, a middleware's own error), and is rethrown as it is.
 */
export function requestFailed(e: unknown): never {
  if (!(e instanceof TypeError)) throw e;
  reportUnreachable();
  throw new ApiError(0, "network", e.message);
}

/** Await an openapi-fetch call and return its data, or throw an `ApiError`. */
export async function call<T>(request: Promise<Result<T>>): Promise<T> {
  let result: Result<T>;
  try {
    result = await request;
  } catch (e) {
    requestFailed(e);
  }
  const { data, error, response } = result;
  if (!response.ok) {
    if (isErrorBody(error)) throw new ApiError(response.status, error.code, error.message, response);
    throw new ApiError(response.status, "http", `HTTP ${response.status}`, response);
  }
  return data as T;
}

/** Like `call`, with the response status, for endpoints whose answers differ by status (200/202). */
export async function callStatus<T>(request: Promise<Result<T>>): Promise<{ data: T; status: number }> {
  let status = 0;
  const data = await call(
    request.then((r) => {
      status = r.response.status;
      return r;
    }),
  );
  return { data, status };
}

/** Whether `e` is an `ApiError` with this machine-readable `code`. */
export function hasCode(e: unknown, code: string): e is ApiError {
  return e instanceof ApiError && e.code === code;
}

/** Seconds from a 429's `Retry-After`, if it said. */
export function retryAfter(e: unknown): number | null {
  if (!(e instanceof ApiError)) return null;
  const n = Number(e.response?.headers.get("Retry-After"));
  return n > 0 ? n : null;
}

export function isApiError(e: unknown, status?: number): e is ApiError {
  return e instanceof ApiError && (status === undefined || e.status === status);
}
