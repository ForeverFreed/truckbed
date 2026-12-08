import { useQuery } from "@tanstack/react-query";
import { api, ApiError } from "./client";
import { reportUnreachable } from "./connection";

/**
 * A plugin's own routes (`/api/v1/plugins/{id}/http{path}`, `docs/plugins.md` Routes), called
 * for what it adds to the app: a page's document (`usePluginDocument`), the requests a page
 * makes through its bridge and the scripts the app loads (`callPluginRoute`). The viewer's
 * session goes with every call, like any other API call.
 */

export type PluginMethod = "GET" | "POST" | "PUT" | "PATCH" | "DELETE";

/** A route's answer as the plugin gave it: any status, its content type and the bytes. */
export type PluginAnswer = { ok: boolean; status: number; contentType: string; body: ArrayBuffer };

export type PluginRequest = {
  method?: PluginMethod;
  /** The query, without `?`, as it is sent. */
  query?: string;
  contentType?: string;
  body?: string | ArrayBuffer;
  signal?: AbortSignal;
};

const ROUTE = "/api/v1/plugins/{id}/http/{path}";

/**
 * Calls one of plugin `pluginId`'s routes. `path` starts with `/` and is already percent-encoded
 * as in a URL (the callers check it); it's sent as it is, `/`s included. Answers whatever the
 * status; a network failure throws `ApiError` 0 like any other call.
 */
export async function callPluginRoute(pluginId: string, path: string, request: PluginRequest = {}): Promise<PluginAnswer> {
  const { method = "GET", query = "", contentType, body, signal } = request;
  // The client would encode `/` in the path parameter; the route's path goes as it is.
  const pathSerializer = (pathname: string) => pathname.replace("{id}", encodeURIComponent(pluginId)).replace("/{path}", path);
  let errorBody: Promise<ArrayBuffer> | null = null;
  const init = {
    params: { path: { id: pluginId, path: path.slice(1) } },
    querySerializer: () => query,
    pathSerializer,
    parseAs: "arrayBuffer" as const,
    signal,
    // Errors' bodies too: the client reads those as text, the copy keeps their bytes.
    fetch: async (req: Request) => {
      const res = await fetch(req);
      if (!res.ok) errorBody = res.clone().arrayBuffer();
      return res;
    },
  };
  const withBody = {
    body: "",
    bodySerializer: () => body,
    headers: { "Content-Type": contentType ?? (typeof body === "string" ? "text/plain;charset=utf-8" : "application/octet-stream") },
  };
  let data: unknown;
  let response: Response;
  try {
    const withAny = body === undefined ? init : { ...init, ...withBody };
    // A DELETE has no body (the API's contract has none for it).
    ({ data, response } =
      method === "GET"
        ? await api.GET(ROUTE, init)
        : method === "DELETE"
          ? await api.DELETE(ROUTE, init)
          : method === "POST"
            ? await api.POST(ROUTE, withAny)
            : method === "PUT"
              ? await api.PUT(ROUTE, withAny)
              : await api.PATCH(ROUTE, withAny));
  } catch (e) {
    if (e instanceof DOMException && e.name === "AbortError") throw e;
    reportUnreachable();
    throw new ApiError(0, "network", e instanceof Error ? e.message : String(e));
  }
  const bytes = response.ok ? data : await (errorBody ?? Promise.resolve(undefined));
  return {
    ok: response.ok,
    status: response.status,
    contentType: response.headers.get("Content-Type") ?? "",
    body: bytes instanceof ArrayBuffer ? bytes : new ArrayBuffer(0),
  };
}

/** The server's own error (`{ code, message }`) in an answer, as an `ApiError`. */
export function answerError(answer: PluginAnswer): ApiError {
  let code = "http";
  let message = `HTTP ${answer.status}`;
  if (answer.contentType.startsWith("application/json")) {
    try {
      const parsed: unknown = JSON.parse(new TextDecoder().decode(answer.body));
      if (typeof parsed === "object" && parsed !== null && "code" in parsed && "message" in parsed && typeof parsed.code === "string" && typeof parsed.message === "string") {
        code = parsed.code;
        message = parsed.message;
      }
    } catch {
      // Not the server's error body: the status says it.
    }
  }
  return new ApiError(answer.status, code, message);
}

/** The most a page's document or a script may be. */
export const MAX_DOCUMENT = 2 << 20;

/**
 * A route's answer as text: 2xx, at most `MAX_DOCUMENT`, a content type `accept` takes, valid
 * UTF-8. Anything else throws an `ApiError` saying which (`code`: the server's, or
 * `too_large`, `wrong_type`, `not_text`).
 */
export async function pluginText(pluginId: string, route: string, accept: (mime: string) => boolean, signal?: AbortSignal): Promise<string> {
  const answer = await callPluginRoute(pluginId, route, { signal });
  if (!answer.ok) throw answerError(answer);
  if (answer.body.byteLength > MAX_DOCUMENT) throw new ApiError(answer.status, "too_large", `The answer is ${answer.body.byteLength} bytes; at most ${MAX_DOCUMENT} are taken.`);
  const mime = answer.contentType.split(";")[0]!.trim().toLowerCase();
  if (!accept(mime)) throw new ApiError(answer.status, "wrong_type", `The answer is ${answer.contentType || "untyped"}.`);
  try {
    return new TextDecoder("utf-8", { fatal: true }).decode(answer.body);
  } catch {
    throw new ApiError(answer.status, "not_text", "The answer isn't UTF-8 text.");
  }
}

/**
 * A plugin page's document: its route's HTML, fetched once per visit of the page (a refetch
 * would reload the page and lose what the viewer did there). No automatic retries: a crash
 * counts towards the server turning the plugin off. The error state's Retry refetches.
 */
export function usePluginDocument(pluginId: string, route: string) {
  return useQuery({
    queryKey: ["pluginPage", pluginId, route],
    queryFn: ({ signal }) => pluginText(pluginId, route, (mime) => mime === "text/html", signal),
    staleTime: Infinity,
    gcTime: 0,
    retry: false,
    refetchOnWindowFocus: false,
    refetchOnReconnect: false,
  });
}
