import { expect, type Frame, type Page, type Route } from "@playwright/test";
import { signIn } from "./fixtures";

/** What the plugin page specs share: plugin-pages.spec.ts and plugin-pages-layout.spec.ts. */

export const ID = "fakepages";
export const OTHER = "fakeother";
export const SHOTS = "/state/screens/plugin-pages";

export const isPhone = (page: Page) => page.viewportSize()!.width < 900;

type Script = { route: string };
type Extensions = { plugins: { id: string; name: string; slots: unknown[]; pages: { id: string; title: string; route: string }[]; scripts: Script[]; imageHosts: string[] }[] };

const PAGES = [
  { id: "main", title: "Fake page", route: "/page" },
  { id: "bare", title: "Bare page", route: "/bare" },
  { id: "broken", title: "Broken page", route: "/broken" },
  { id: "json", title: "Not a page", route: "/json" },
];

export function extensions(scripts: Script[] = [], other: Script[] = []): Extensions {
  return {
    plugins: [
      { id: ID, name: "Fake pages", slots: [], pages: PAGES, scripts, imageHosts: ["images.example.org", "*", 'bad host"><script>'] },
      ...(other.length ? [{ id: OTHER, name: "Other", slots: [], pages: [], scripts: other, imageHosts: [] }] : []),
    ],
  };
}

/** A full document: doctype, its own <html> and <head>, a picture from its own route. */
const FULL = `<!DOCTYPE html>
<html lang="en" class="from-plugin">
<head><meta charset="utf-8"><title>Plugin's own title</title>
<style>body { background: var(--bg); color: var(--text-1); }</style></head>
<body>
<h1>Fake page heading</h1>
<p id="mode"></p>
<button id="inside" type="button">Inside the page</button>
<img id="pic" data-truckbed-src="/files/pic.png" alt="Fake picture" width="2" height="3">
<script>
  document.getElementById("mode").textContent = document.compatMode;
  window.messages = [];
  window.addEventListener("message", function (e) { window.messages.push(e.data.type + ":" + e.data.id); });
</script>
</body>
</html>`;

/** A bare fragment: no doctype, no <html>. */
const BARE = `<p id="mode"></p><script>document.getElementById("mode").textContent = document.compatMode; window.messages = []; window.addEventListener("message", function (e) { window.messages.push(e.data.type + ":" + e.data.id); });</script>`;

/** A 2×3 PNG. */
const PNG = Buffer.from(
  "89504e470d0a1a0a0000000d4948445200000002000000030802000000368849d60000001049444154789c63b06efa06440c281400 66c00a338bf23ae90000000049454e44ae426082".replace(/ /g, ""),
  "hex",
);

type Fake = {
  /** Every request the routes got: method, path below `/http`, query, body. */
  calls: { method: string; path: string; query: string; body: string; contentType: string }[];
  /** `/ui/extensions` answers this. */
  extensions: Extensions;
  /** How many times `/broken` fails before it answers. */
  brokenFailures: number;
  /** Held requests to `/slow`, released by the test. */
  held: (() => void)[];
};

/** Signed in, with the extensions list and the fake plugin's routes answered from here. */
export async function fake(page: Page, scripts: Script[] = [], other: Script[] = []): Promise<Fake> {
  const state: Fake = { calls: [], extensions: extensions(scripts, other), brokenFailures: 1, held: [] };
  await signIn(page);
  await page.route("**/api/v1/ui/extensions", (route) => route.fulfill({ json: state.extensions }));
  const answer = async (route: Route, plugin: string) => {
    const req = route.request();
    const url = new URL(req.url());
    const path = url.pathname.slice(`/api/v1/plugins/${plugin}/http`.length);
    state.calls.push({ method: req.method(), path: `${plugin}:${path}`, query: url.search.slice(1), body: req.postData() ?? "", contentType: (await req.headerValue("content-type")) ?? "" });
    switch (path) {
      case "/page":
        return route.fulfill({ contentType: "text/html; charset=utf-8", body: FULL });
      case "/bare":
        return route.fulfill({ contentType: "text/html", body: BARE });
      case "/broken":
        if (state.brokenFailures-- > 0) return route.fulfill({ status: 502, json: { code: "plugin_failed", message: "The fake plugin failed on purpose" } });
        return route.fulfill({ contentType: "text/html", body: "<p>Fixed now</p>" });
      case "/json":
        return route.fulfill({ json: { not: "html" } });
      case "/echo":
        return route.fulfill({ json: { method: req.method(), path, query: url.search.slice(1), body: req.postData() ?? "" } });
      case "/missing":
        return route.fulfill({ status: 404, json: { code: "not_found", message: "No such route" } });
      case "/files/pic.png":
        return route.fulfill({ contentType: "image/png", body: PNG });
      case "/slow":
        await new Promise<void>((resolve) => state.held.push(resolve));
        return route.fulfill({ json: { slow: true } }).catch(() => {});
      case "/a.js":
      case "/b.js":
      case "/c.js":
      case "/good.js":
        return route.fulfill({
          contentType: "text/javascript; charset=utf-8",
          body: `(window.__order = window.__order || []).push(${JSON.stringify(`${plugin}${path}`)});`,
        });
      case "/html.js":
        return route.fulfill({ contentType: "text/html", body: "window.__wrongType = true;" });
      case "/fail.js":
        return route.fulfill({ status: 500, json: { code: "plugin_failed", message: "no" } });
      default:
        return route.fulfill({ status: 404, json: { code: "not_found", message: "No such route" } });
    }
  };
  await page.route(`**/api/v1/plugins/${ID}/http/**`, (route) => answer(route, ID));
  await page.route(`**/api/v1/plugins/${OTHER}/http/**`, (route) => answer(route, OTHER));
  return state;
}

/** The plugin page's frame, once its bridge said hello (`truckbed.ready`). */
export async function pageFrame(page: Page, title: string): Promise<Frame> {
  const iframe = page.locator(`iframe[title="${title}"]`);
  await expect(iframe).toBeVisible();
  const frame = await (await iframe.elementHandle())!.contentFrame();
  expect(frame).toBeTruthy();
  await frame!.waitForFunction(() => "truckbed" in window);
  await frame!.evaluate(() => (window as unknown as { truckbed: { ready: Promise<unknown> } }).truckbed.ready);
  return frame!;
}

export type Bridge = {
  fetch: (path: string, o?: object) => Promise<{ ok: boolean; status: number; contentType: string; text: () => Promise<string>; json: () => Promise<unknown> }>;
  navigate: (to: string) => Promise<void>;
  toast: (m: string, kind?: string) => Promise<void>;
  back: () => Promise<void>;
  theme: { colorScheme: string; tokens: Record<string, string> };
  onTheme: (cb: (t: { colorScheme: string }) => void) => () => void;
  locale: string;
  tv: boolean;
};

/**
 * Runs `body` (an async function's body, with `truckbed` in scope) in the frame; a rejection
 * comes back as `{ error }`. Sent as a string: Playwright evaluates it outside the page's
 * policy, which has no `unsafe-eval` for a function built inside the frame.
 */
export function inFrame<T>(frame: Frame, body: string): Promise<T | { error: string }> {
  return frame.evaluate(
    `(async () => { const truckbed = window.truckbed; try { return await (async () => { ${body} })(); } catch (e) { return { error: e instanceof Error ? e.message : String(e) }; } })()`,
  );
}

/** Opens a plugin page the way a viewer does, from the page showing now. */
export async function navTo(page: Page, title: string) {
  if (isPhone(page)) {
    await page.getByRole("navigation", { name: "Main" }).getByRole("link", { name: "Libraries" }).click();
    await page.getByRole("link", { name: new RegExp(`^${title}`) }).click();
  } else {
    await page.getByRole("navigation", { name: "Main" }).getByRole("link", { name: title, exact: true }).click();
  }
  await expect(page).toHaveURL(new RegExp(`/plugin/${ID}/`));
}

export async function openFromNav(page: Page, title: string) {
  await page.goto("/");
  await expect(page.getByRole("navigation", { name: "Main" })).toBeVisible();
  await navTo(page, title);
}
