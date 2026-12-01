import { createClient, type ApiErrorBody } from "@nitrate/api-client";
import { reportReachable, reportUnreachable } from "./connection";

/**
 * The generated API client (DESIGN.md §18: every server call goes through `@/api`). The UI is
 * served by the server it talks to: same origin, and the session cookie authenticates.
 */
export const api = createClient();

/** Requests whose 401 means "wrong input", not "session expired". */
const AUTH_PROBES = ["/api/v1/auth/login", "/api/v1/auth/me", "/api/v1/setup", "/api/v1/auth/password"];
let onUnauthorized: () => void = () => {};

/** Called whenever the server answers 401 outside of the auth probes: the session is gone. */
export function setUnauthorizedHandler(handler: () => void) {
  onUnauthorized = handler;
}

api.use({
  onResponse({ response }) {
    reportReachable();
    if (response.status !== 401) return undefined;
    const path = new URL(response.url, location.href).pathname;
    if (!AUTH_PROBES.includes(path)) onUnauthorized();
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

/** Await an openapi-fetch call and return its data, or throw an `ApiError`. */
export async function call<T>(request: Promise<Result<T>>): Promise<T> {
  let result: Result<T>;
  try {
    result = await request;
  } catch (e) {
    if (e instanceof DOMException && e.name === "AbortError") throw e;
    reportUnreachable();
    throw new ApiError(0, "network", e instanceof Error ? e.message : String(e));
  }
  const { data, error, response } = result;
  if (!response.ok) {
    if (isErrorBody(error)) throw new ApiError(response.status, error.code, error.message, response);
    throw new ApiError(response.status, "http", `HTTP ${response.status}`, response);
  }
  return data as T;
}

export function isApiError(e: unknown, status?: number): e is ApiError {
  return e instanceof ApiError && (status === undefined || e.status === status);
}
