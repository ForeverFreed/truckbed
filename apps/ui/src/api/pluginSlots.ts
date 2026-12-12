import type { components } from "@truckbed/api-client";
import { keepPreviousData, useMutation, useQueries, useQueryClient } from "@tanstack/react-query";
import { toast } from "@/components/Toast";
import { i18n } from "@/i18n";
import {
  MAX_ANSWER_BYTES,
  MIN_QUERY,
  parseActionAnswer,
  parseJson,
  parseMessage,
  parseResults,
  type SlotItem,
} from "@/lib/pluginSlot";
import { api, ApiError, call } from "./client";
import { keys } from "./keys";

/**
 * Plugin slots (`docs/plugins.md`, Slots): a plugin's route answers JSON that the app's own
 * components draw. The answers are untrusted: `lib/pluginSlot.ts` reads them, these hooks only
 * call the route and keep the results. The route is the plugin's own (`plugin_http_get` /
 * `plugin_http_post` in the contract), whose path keeps its `/` and whose query and body the
 * contract leaves open, so the calls set the path, the query and the JSON body themselves.
 */

type Schemas = components["schemas"];
type UiSlot = Schemas["UiSlotDto"];
type PluginUiExtensions = Schemas["PluginUiExtensionsDto"];

/** One slot of one plugin, as the page draws it. */
export type SlotSource = { plugin: PluginUiExtensions; slot: UiSlot };

/**
 * A slot's route answered something other than results: the plugin said no (`message`, its
 * own text, when it gave one), or its answer isn't what slots answer (`malformed`).
 */
export class SlotError extends Error {
  constructor(
    readonly status: number,
    readonly pluginMessage: string | null,
    readonly malformed = false,
  ) {
    super(malformed ? "the plugin's answer isn't slot results" : `the plugin answered ${status}`);
  }
}

/** Actions of one slot run one after another. */
const slotScope = (pluginId: string, route: string) => `plugin-slot:${pluginId}:${route}`;

/** The contract's path with the plugin's id and its route, the route's `/` kept as they are. */
const routePath = (pluginId: string, route: string) => (pathname: string) =>
  pathname.replace("{id}", encodeURIComponent(pluginId)).replace("{path}", route.replace(/^\//, ""));
const queryOf = (q: string) => () => `q=${encodeURIComponent(q)}`;

/** The body, at most `MAX_ANSWER_BYTES` of it: a larger answer is an error, and isn't read further. */
async function readCapped(body: ReadableStream<Uint8Array> | null | undefined): Promise<string> {
  if (!body) return "";
  const reader = body.getReader();
  const chunks: Uint8Array[] = [];
  let size = 0;
  for (;;) {
    const { done, value } = await reader.read();
    if (done) break;
    size += value.byteLength;
    if (size > MAX_ANSWER_BYTES) {
      void reader.cancel();
      throw new SlotError(200, null, true);
    }
    chunks.push(value);
  }
  const all = new Uint8Array(size);
  let at = 0;
  for (const chunk of chunks) {
    all.set(chunk, at);
    at += chunk.byteLength;
  }
  return new TextDecoder().decode(all);
}

type Answer<T> = Promise<{ data?: T; error?: unknown; response: Response }>;

/**
 * The route's answer as text. The server's own errors (its `ApiErrorBody`: not signed in, the
 * plugin is off or failed) stay `ApiError`s; any other status is the plugin's, a `SlotError`
 * with its `message`.
 */
async function answerOf(request: Answer<ReadableStream<Uint8Array> | null>): Promise<string> {
  let error: unknown;
  try {
    return await readCapped(
      await call(
        request.then((r) => {
          error = r.error;
          return r;
        }),
      ),
    );
  } catch (e) {
    if (e instanceof ApiError && e.code === "http") throw new SlotError(e.status, parseMessage(error));
    throw e;
  }
}

/**
 * `items` without the ones whose `match` names a title in a library the viewer can see, asked
 * in one `POST /items/match` for the whole list. Without any `match` nothing is asked. A lookup
 * that fails leaves every item in: the plugin's results matter more than a title shown twice.
 */
async function withoutLibraryTitles(items: SlotItem[], signal: AbortSignal): Promise<SlotItem[]> {
  const matched = items.flatMap((item) => (item.match ? [{ id: item.id, match: item.match }] : []));
  if (matched.length === 0) return items;
  let found: (number | null)[];
  try {
    found = (await call(api.POST("/api/v1/items/match", { body: { items: matched.map((m) => m.match) }, signal }))).matches;
  } catch (e) {
    if (signal.aborted) throw e;
    return items;
  }
  const inLibrary = new Set(matched.filter((_, i) => typeof found[i] === "number").map((m) => m.id));
  return items.filter((item) => !inLibrary.has(item.id));
}

function fetchResults({ plugin, slot }: SlotSource, q: string, signal: AbortSignal): Promise<SlotItem[]> {
  return answerOf(
    api.GET("/api/v1/plugins/{id}/http/{path}", {
      params: { path: { id: plugin.id, path: slot.route } },
      pathSerializer: routePath(plugin.id, slot.route),
      querySerializer: queryOf(q),
      headers: { Accept: "application/json" },
      parseAs: "stream",
      signal,
    }),
  ).then((body) => {
    const items = parseResults(parseJson(body));
    if (!items) throw new SlotError(200, null, true);
    return withoutLibraryTitles(items, signal);
  });
}

/** Whether a query is long enough to ask plugins with (`MIN_QUERY` characters, trimmed). */
export const asksPlugins = (q: string) => q.trim().length >= MIN_QUERY;

/**
 * The results of every `search_results` slot for `q`, one query each, in the order given.
 * Each loads (and fails) on its own; none is asked while `q` is too short. A new `q` cancels
 * the request for the old one. A query's results are without the titles the viewer's
 * libraries have, so it loads until the lookup has answered too and keeps its answer as long.
 */
export function useSlotResults(sources: SlotSource[], q: string) {
  const enabled = asksPlugins(q);
  return useQueries({
    queries: sources.map((source) => ({
      queryKey: keys.pluginSlot(source.plugin.id, source.slot.route, q),
      queryFn: ({ signal }: { signal: AbortSignal }) => fetchResults(source, q, signal),
      enabled,
      staleTime: 60_000,
      // A plugin that failed is asked again by Retry, not behind the viewer's back.
      retry: false,
      placeholderData: keepPreviousData,
    })),
  });
}

/** A section is still loading: asked, and nothing (or only the last query's results) to show yet. */
export const slotLoading = (r: { isFetching: boolean; isPending: boolean; isPlaceholderData: boolean }) =>
  r.isFetching && (r.isPending || r.isPlaceholderData);

/** An action on one item: which, on what, for the query whose results show it. */
export type SlotActionVars = { item: string; action: string; q: string };

/**
 * Runs actions of one slot (`POST {route}`), one at a time. Success toasts the plugin's
 * message and puts its replacement item (same id only) into the results; failure toasts its
 * message, or a plain one.
 */
export function useSlotAction({ plugin, slot }: SlotSource) {
  const qc = useQueryClient();
  return useMutation({
    scope: { id: slotScope(plugin.id, slot.route) },
    mutationFn: async ({ item, action, q }: SlotActionVars) => {
      const body = await answerOf(
        api.POST("/api/v1/plugins/{id}/http/{path}", {
          params: { path: { id: plugin.id, path: slot.route } },
          pathSerializer: routePath(plugin.id, slot.route),
          querySerializer: queryOf(q),
          body: JSON.stringify({ action, item }),
          bodySerializer: (json) => json,
          headers: { "Content-Type": "application/json", Accept: "application/json" },
          parseAs: "stream",
        }),
      );
      return parseActionAnswer(parseJson(body));
    },
    onSuccess: ({ message, item }, { item: id, q }) => {
      if (item && item.id === id) {
        qc.setQueryData<SlotItem[]>(keys.pluginSlot(plugin.id, slot.route, q), (items) => items?.map((i) => (i.id === id ? item : i)));
      }
      // The plugin's own words, else a plain one unless the changed item shows what happened.
      if (message) toast({ title: message });
      else if (!item) toast({ title: i18n.t("pluginSlots.done") });
    },
    onError: (e) => {
      toast({ title: (e instanceof SlotError && e.pluginMessage) || i18n.t("pluginSlots.actionFailed"), tone: "error" });
    },
  });
}
