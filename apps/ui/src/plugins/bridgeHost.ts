import { isApiError } from "@/api/client";
import { callPluginRoute } from "@/api/pluginPages";
import {
  appPath,
  ENVELOPE,
  MAX_ANSWER_BODY,
  MAX_IN_FLIGHT,
  MAX_REQUEST_BODY,
  MAX_TOAST,
  parseFrameMessage,
  pluginPath,
  pluginQuery,
  TOAST_LIMIT,
  VERSION,
  type FrameMessage,
} from "./protocol";
import { pageTheme } from "./themeTokens";

/**
 * The app's side of a plugin page's bridge (`docs/plugins.md`, Pages). It answers only the
 * frame it was made for (`event.source` is that frame's window: the frame's origin is opaque,
 * so it can't be checked), and only messages `parseFrameMessage` accepts. A page reaches its
 * own plugin's routes and nothing else; the app's session never goes into the frame.
 */
export type BridgeOptions = {
  frame: () => HTMLIFrameElement | null;
  pluginId: string;
  pageId: string;
  navigate: (to: string) => void;
  back: () => void;
  toast: (message: string, kind: "info" | "error") => void;
};

export type BridgeHost = {
  /** The window's `message` listener. */
  onMessage: (e: MessageEvent) => void;
  /** Sends the theme when it differs from what the frame has. */
  sendTheme: () => void;
  /** Drops pending requests; nothing more is sent. */
  dispose: () => void;
};

export function createBridgeHost(options: BridgeOptions): BridgeHost {
  const { pluginId, pageId } = options;
  const abort = new AbortController();
  const waiting: (() => void)[] = [];
  const toasts: number[] = [];
  let inFlight = 0;
  let sentTheme = "";
  let started = false;

  const frameWindow = () => options.frame()?.contentWindow ?? null;

  function send(message: Record<string, unknown>, transfer: Transferable[] = []) {
    const target = frameWindow();
    if (!target || abort.signal.aborted) return;
    // The frame's origin is opaque: `*` is the only target that reaches it. Nothing secret is sent.
    target.postMessage({ [ENVELOPE]: VERSION, ...message }, "*", transfer);
  }

  function reply(id: number | undefined, fields: Record<string, unknown>, transfer?: Transferable[]) {
    if (id !== undefined) send({ type: "reply", id, ...fields }, transfer);
  }

  const theme = () => ({ ...pageTheme(), plugin: { id: pluginId }, page: { id: pageId } });

  /** Runs `job` when fewer than `MAX_IN_FLIGHT` requests of this frame are running. */
  async function slot<T>(job: () => Promise<T>): Promise<T> {
    if (inFlight >= MAX_IN_FLIGHT) await new Promise<void>((resolve) => waiting.push(resolve));
    inFlight += 1;
    try {
      return await job();
    } finally {
      inFlight -= 1;
      waiting.shift()?.();
    }
  }

  async function fetchFor(m: Extract<FrameMessage, { type: "fetch" }>) {
    const path = pluginPath(m.path);
    const query = pluginQuery(m.query);
    if (path === null) return reply(m.id, { error: "path: one of the plugin's own routes, starting with a single /" });
    if (query === null) return reply(m.id, { error: "query: no # or control characters" });
    const size = typeof m.body === "string" ? new TextEncoder().encode(m.body).byteLength : (m.body?.byteLength ?? 0);
    if (size > MAX_REQUEST_BODY) return reply(m.id, { error: `body: at most ${MAX_REQUEST_BODY} bytes` });
    try {
      const answer = await slot(() =>
        abort.signal.aborted
          ? Promise.reject(new DOMException("disposed", "AbortError"))
          : callPluginRoute(pluginId, path, { method: m.method, query, contentType: m.contentType, body: m.body, signal: abort.signal }),
      );
      if (answer.body.byteLength > MAX_ANSWER_BODY) return reply(m.id, { error: `answer: more than ${MAX_ANSWER_BODY} bytes` });
      reply(m.id, { ok: answer.ok, status: answer.status, contentType: answer.contentType, body: answer.body }, [answer.body]);
    } catch (e) {
      if (abort.signal.aborted) return;
      reply(m.id, { error: isApiError(e, 0) ? "network: the server can't be reached" : String(e) });
    }
  }

  function toast(m: Extract<FrameMessage, { type: "toast" }>) {
    const text = m.message.trim();
    if (!text || m.message.length > MAX_TOAST) return reply(m.id, { error: `message: 1 to ${MAX_TOAST} characters` });
    const now = Date.now();
    while (toasts.length && now - toasts[0]! > TOAST_LIMIT.windowMs) toasts.shift();
    if (toasts.length >= TOAST_LIMIT.count) return reply(m.id, { error: `toast: at most ${TOAST_LIMIT.count} in ${TOAST_LIMIT.windowMs / 1000} s` });
    toasts.push(now);
    options.toast(text, m.kind);
    reply(m.id, {});
  }

  return {
    onMessage(e) {
      const source = frameWindow();
      if (!source || e.source !== source || abort.signal.aborted) return;
      const m = parseFrameMessage(e.data);
      if (!m) return;
      switch (m.type) {
        case "ready": {
          started = true;
          const init = theme();
          sentTheme = JSON.stringify(init);
          send({ type: "init", id: m.id, ...init });
          return;
        }
        case "fetch":
          void fetchFor(m);
          return;
        case "navigate": {
          const to = appPath(m.to);
          if (to === null) return reply(m.id, { error: "to: a path in the app, starting with a single /" });
          reply(m.id, {});
          options.navigate(to);
          return;
        }
        case "toast":
          return toast(m);
        case "back":
          reply(m.id, {});
          options.back();
          return;
      }
    },
    sendTheme() {
      if (!started) return;
      const next = theme();
      const json = JSON.stringify(next);
      if (json === sentTheme) return;
      sentTheme = json;
      send({ type: "theme", ...next });
    },
    dispose() {
      abort.abort();
      waiting.length = 0;
    },
  };
}
