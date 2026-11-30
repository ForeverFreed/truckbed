import { createClient, type ApiErrorBody } from "@nitrate/api-client";
import { useEffect, useState, type DependencyList } from "react";

/** The shared API client. The UI is served by the server it talks to, so same origin and the session cookie authenticates every request. */
export const api = createClient();

/** Requests whose 401 means "wrong input", not "session expired". */
const AUTH_PROBES = ["/api/v1/auth/login", "/api/v1/auth/me", "/api/v1/setup"];
let onUnauthorized: () => void = () => {};

/** Called whenever the server answers 401 outside of login: the session is gone. */
export function setUnauthorizedHandler(handler: () => void) {
  onUnauthorized = handler;
}

api.use({
  onResponse({ response }) {
    if (response.status !== 401) return undefined;
    const path = new URL(response.url, location.href).pathname;
    if (!AUTH_PROBES.includes(path)) onUnauthorized();
    return undefined;
  },
});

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
    throw new ApiError(0, "network", "Can't reach the server. Check your connection.");
  }
  const { data, error, response } = result;
  if (!response.ok) {
    if (isErrorBody(error)) throw new ApiError(response.status, error.code, error.message, response);
    throw new ApiError(response.status, "http", `Request failed (HTTP ${response.status})`, response);
  }
  return data as T;
}

export function errorMessage(e: unknown): string {
  if (e instanceof Error) return e.message;
  return String(e);
}

export type ApiState<T> = {
  data: T | undefined;
  error: string | null;
  loading: boolean;
  /** Fetch again, keeping the current data on screen until the new data arrives. */
  reload: () => void;
};

/**
 * Tiny fetch hook: runs `fetcher` whenever `deps` change, ignores stale responses, and
 * exposes loading/error state. `fetcher` receives an AbortSignal.
 */
export function useApi<T>(fetcher: (signal: AbortSignal) => Promise<T>, deps: DependencyList): ApiState<T> {
  const [data, setData] = useState<T | undefined>(undefined);
  const [error, setError] = useState<string | null>(null);
  const [loading, setLoading] = useState(true);
  const [nonce, setNonce] = useState(0);

  useEffect(() => {
    const controller = new AbortController();
    setLoading(true);
    setError(null);
    fetcher(controller.signal).then(
      (value) => {
        if (controller.signal.aborted) return;
        setData(value);
        setLoading(false);
      },
      (e: unknown) => {
        if (controller.signal.aborted) return;
        setError(errorMessage(e));
        setLoading(false);
      },
    );
    return () => controller.abort();
    // `deps` stands in for whatever `fetcher` closes over, like useEffect's own deps.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [...deps, nonce]);

  return { data, error, loading, reload: () => setNonce((n) => n + 1) };
}
