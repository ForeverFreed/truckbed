import { FRAME_CONFIG, type FrameConfig } from "./protocol";

/**
 * The script the app puts at the top of a plugin page's document (`docs/plugins.md`, Pages):
 * `window.truckbed`, the page's side of the bridge. It runs inside the sandboxed frame, so it
 * is written as one self-contained function (nothing from outside it is in scope there), kept
 * small and to what Chromium 85 runs, and started with `FRAME_CONFIG`: the protocol's
 * constants come from `protocol.ts`, the same module the app's side reads.
 */
export function frameScript(): string {
  // `<` escaped: the configuration can't end the script element it sits in.
  const config = JSON.stringify(FRAME_CONFIG).replace(/</g, "\\u003c");
  return `(${frameMain.toString()})(${config});`;
}

type Pending = { resolve: (data: Record<string, unknown>) => void; reject: (e: Error) => void };
type Theme = { colorScheme: string; tokens: Record<string, string> };
type FetchOptions = { method?: string; query?: string | Record<string, string> | URLSearchParams; headers?: Record<string, string>; body?: unknown };

/** Runs in the frame. Self-contained: no imports, no outer variables. */
function frameMain(c: FrameConfig) {
  const parentWindow = window.parent;
  const pending: Record<number, Pending> = {};
  const themeListeners: ((theme: Theme) => void)[] = [];
  const images: Record<string, Promise<string>> = {};
  let nextId = 1;
  let applied: string[] = [];
  let readyResolve: (api: unknown) => void = function () {};
  const ready = new Promise(function (resolve) {
    readyResolve = resolve;
  });

  function post(message: Record<string, unknown>, transfer?: Transferable[]) {
    message[c.key] = c.version;
    parentWindow.postMessage(message, "*", transfer || []);
  }

  function ask(type: string, fields: Record<string, unknown>, transfer?: Transferable[]): Promise<Record<string, unknown>> {
    return new Promise(function (resolve, reject) {
      const id = nextId++;
      pending[id] = { resolve: resolve, reject: reject };
      fields.type = type;
      fields.id = id;
      post(fields, transfer);
    });
  }

  const api = {
    version: c.version,
    ready: ready,
    theme: null as Theme | null,
    locale: "",
    tv: false,
    /** One of the plugin's own routes, through the app with the viewer's session. */
    fetch: function (path: string, options?: FetchOptions) {
      const o = options || {};
      let query = !o.query ? "" : typeof o.query === "string" ? o.query : new URLSearchParams(o.query).toString();
      path = String(path);
      const at = path.indexOf("?");
      if (at >= 0) {
        query = path.slice(at + 1) + (query ? "&" + query.replace(/^\?/, "") : "");
        path = path.slice(0, at);
      }
      let contentType: string | undefined;
      const headers = o.headers || {};
      for (const name of Object.keys(headers)) if (name.toLowerCase() === "content-type") contentType = String(headers[name]);
      let body = o.body;
      if (ArrayBuffer.isView(body)) body = body.buffer.slice(body.byteOffset, body.byteOffset + body.byteLength);
      if (body !== undefined && typeof body !== "string" && !(body instanceof ArrayBuffer)) return Promise.reject(new TypeError("body: a string or an ArrayBuffer"));
      const size = typeof body === "string" ? new Blob([body]).size : body instanceof ArrayBuffer ? body.byteLength : 0;
      if (size > c.maxBody) return Promise.reject(new RangeError("body: at most " + c.maxBody + " bytes"));
      const method = String(o.method || "GET").toUpperCase();
      if (!c.methods.some(function (m) {
        return m === method;
      }))
        return Promise.reject(new TypeError("method: one of " + c.methods.join(", ")));
      return ask("fetch", { method: method, path: path, query: query, contentType: contentType, body: body }).then(function (data) {
        const bytes = data.body instanceof ArrayBuffer ? data.body : new ArrayBuffer(0);
        return {
          ok: data.ok === true,
          status: typeof data.status === "number" ? data.status : 0,
          contentType: typeof data.contentType === "string" ? data.contentType : "",
          arrayBuffer: function () {
            return Promise.resolve(bytes.slice(0));
          },
          text: function () {
            return Promise.resolve(new TextDecoder().decode(bytes));
          },
          json: function () {
            return Promise.resolve(JSON.parse(new TextDecoder().decode(bytes)));
          },
        };
      });
    },
    /** A `blob:` URL of a picture from one of the plugin's own routes, for `<img src>`. */
    imageUrl: function (path: string): Promise<string> {
      if (!images[path])
        images[path] = api.fetch(path).then(function (r) {
          if (!r.ok) throw new Error("HTTP " + r.status);
          return r.arrayBuffer().then(function (bytes) {
            return URL.createObjectURL(new Blob([bytes], { type: r.contentType }));
          });
        });
      return images[path];
    },
    navigate: function (to: string) {
      return ask("navigate", { to: String(to) }).then(function () {});
    },
    toast: function (message: string, kind?: string) {
      return ask("toast", { message: String(message), kind: kind || "info" }).then(function () {});
    },
    back: function () {
      return ask("back", {}).then(function () {});
    },
    onTheme: function (listener: (theme: Theme) => void) {
      themeListeners.push(listener);
      return function () {
        const at = themeListeners.indexOf(listener);
        if (at >= 0) themeListeners.splice(at, 1);
      };
    },
  };

  /** The theme's tokens as custom properties on <html>, its light or dark as `color-scheme`. */
  function applyTheme(data: Record<string, unknown>) {
    const tokens: Record<string, string> = {};
    const given = data.tokens;
    if (given && typeof given === "object") for (const [name, value] of Object.entries(given)) if (typeof value === "string") tokens[name] = value;
    const scheme = data.colorScheme === "light" ? "light" : "dark";
    const style = document.documentElement.style;
    for (const name of applied) if (!(name in tokens)) style.removeProperty(name);
    applied = [];
    for (const [name, value] of Object.entries(tokens)) {
      if (name.indexOf("--") !== 0) continue;
      applied.push(name);
      style.setProperty(name, value);
    }
    style.setProperty("color-scheme", scheme);
    // 10-foot mode: type ×1.5, as in the app (its tokens are in rem).
    if (data.tv === true) style.setProperty("font-size", "150%");
    else style.removeProperty("font-size");
    api.theme = { colorScheme: scheme, tokens: tokens };
    api.tv = data.tv === true;
    if (typeof data.locale === "string") api.locale = data.locale;
    for (const listener of themeListeners.slice()) {
      try {
        listener(api.theme);
      } catch (e) {
        setTimeout(function () {
          throw e;
        });
      }
    }
  }

  window.addEventListener("message", function (e: MessageEvent<unknown>) {
    if (e.source !== parentWindow) return;
    const message = e.data;
    if (!message || typeof message !== "object") return;
    const data = message as Record<string, unknown>;
    if (data[c.key] !== c.version) return;
    if (data.type === "reply") {
      const id = Number(data.id);
      const request = pending[id];
      if (!request) return;
      delete pending[id];
      if (typeof data.error === "string") request.reject(new Error(data.error));
      else request.resolve(data);
    } else if (data.type === "init" || data.type === "theme") {
      applyTheme(data);
      if (data.type === "init") readyResolve(api);
    }
  });

  /** `<img data-truckbed-src="/path">`: the picture from the plugin's own route. */
  const resolved = new WeakMap<Element, string>();
  function resolveImage(img: Element) {
    const path = img.getAttribute("data-truckbed-src");
    if (!path || resolved.get(img) === path) return;
    resolved.set(img, path);
    api.imageUrl(path).then(
      function (url) {
        if (resolved.get(img) === path) img.setAttribute("src", url);
      },
      function () {
        img.dispatchEvent(new Event("error"));
      },
    );
  }
  function scan(root: ParentNode) {
    root.querySelectorAll("img[data-truckbed-src]").forEach(resolveImage);
  }
  new MutationObserver(function (records) {
    for (const record of records) {
      if (record.type === "attributes" && record.target instanceof Element) resolveImage(record.target);
      record.addedNodes.forEach(function (node) {
        if (!(node instanceof Element)) return;
        if (node.tagName === "IMG") resolveImage(node);
        else if (node.firstElementChild) scan(node);
      });
    }
  }).observe(document.documentElement, { childList: true, subtree: true, attributes: true, attributeFilter: ["data-truckbed-src"] });

  // Escape and a remote's Back, when the page didn't use the key itself: the app goes back.
  // Checked once every listener has run (a page may handle the key after this one).
  window.addEventListener("keydown", function (e) {
    if (c.backKeys.indexOf(e.key) < 0 && c.backCodes.indexOf(e.keyCode) < 0) return;
    setTimeout(function () {
      if (!e.defaultPrevented) post({ type: "back" });
    });
  });

  Object.defineProperty(window, "truckbed", { value: api, enumerable: true });
  post({ type: "ready", id: 0 });
}
