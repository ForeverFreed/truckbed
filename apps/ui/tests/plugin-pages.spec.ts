import { expect, test, type Frame, type Page, type Route } from "@playwright/test";
import AxeBuilder from "@axe-core/playwright";
import { WCAG_TAGS } from "./axe";
import { signIn } from "./fixtures";
import { idle, settled } from "./wait";

/**
 * Plugin pages and scripts in the app (docs/plugins.md, Pages and Scripts; DESIGN.md §5.1),
 * with the server's answers replaced: `GET /ui/extensions` names a fake plugin, and its routes
 * answer from here. The tiers share one server, so nothing here installs or changes anything.
 * The real probe plugin's page and script are covered by tests/plugins.alone.spec.ts.
 */

const ID = "fakepages";
const OTHER = "fakeother";
const SHOTS = "/state/screens/plugin-pages";

const isPhone = (page: Page) => page.viewportSize()!.width < 900;

type Script = { route: string };
type Extensions = { plugins: { id: string; name: string; slots: unknown[]; pages: { id: string; title: string; route: string }[]; scripts: Script[]; imageHosts: string[] }[] };

const PAGES = [
  { id: "main", title: "Fake page", route: "/page" },
  { id: "bare", title: "Bare page", route: "/bare" },
  { id: "broken", title: "Broken page", route: "/broken" },
  { id: "json", title: "Not a page", route: "/json" },
];

function extensions(scripts: Script[] = [], other: Script[] = []): Extensions {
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
async function fake(page: Page, scripts: Script[] = [], other: Script[] = []): Promise<Fake> {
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
async function pageFrame(page: Page, title: string): Promise<Frame> {
  const iframe = page.locator(`iframe[title="${title}"]`);
  await expect(iframe).toBeVisible();
  const frame = await (await iframe.elementHandle())!.contentFrame();
  expect(frame).toBeTruthy();
  await frame!.waitForFunction(() => "truckbed" in window);
  await frame!.evaluate(() => (window as unknown as { truckbed: { ready: Promise<unknown> } }).truckbed.ready);
  return frame!;
}

type Bridge = {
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
function inFrame<T>(frame: Frame, body: string): Promise<T | { error: string }> {
  return frame.evaluate(
    `(async () => { const truckbed = window.truckbed; try { return await (async () => { ${body} })(); } catch (e) { return { error: e instanceof Error ? e.message : String(e) }; } })()`,
  );
}

/** Opens a plugin page the way a viewer does, from the page showing now. */
async function navTo(page: Page, title: string) {
  if (isPhone(page)) {
    await page.getByRole("navigation", { name: "Main" }).getByRole("link", { name: "Libraries" }).click();
    await page.getByRole("link", { name: new RegExp(`^${title}`) }).click();
  } else {
    await page.getByRole("navigation", { name: "Main" }).getByRole("link", { name: title, exact: true }).click();
  }
  await expect(page).toHaveURL(new RegExp(`/plugin/${ID}/`));
}

async function openFromNav(page: Page, title: string) {
  await page.goto("/");
  await expect(page.getByRole("navigation", { name: "Main" })).toBeVisible();
  await navTo(page, title);
}

test("a plugin page has a navigation entry that opens it in a sandboxed frame", async ({ page }, info) => {
  await fake(page);
  await openFromNav(page, "Fake page");
  await expect(page).toHaveURL(`/plugin/${ID}/main`);
  const frame = await pageFrame(page, "Fake page");
  await expect(page.frameLocator('iframe[title="Fake page"]').getByRole("heading", { name: "Fake page heading" })).toBeVisible();
  await expect(page.getByRole("heading", { level: 1, name: "Fake page" })).toBeVisible();
  await expect(page).toHaveTitle(/^Fake page · /);
  if (isPhone(page)) {
    // Reached through the Libraries tab, which stays current; the top bar leads back to it.
    await expect(page.getByRole("navigation", { name: "Main" }).getByRole("link", { name: "Libraries" })).toHaveAttribute("aria-current", "page");
    await expect(page.getByRole("link", { name: "Back to Libraries" })).toBeVisible();
  } else {
    await expect(page.getByRole("navigation", { name: "Main" }).getByRole("link", { name: "Fake page", exact: true })).toHaveAttribute("aria-current", "page");
  }
  // The frame: exactly these permissions, no referrer, no features, named by the page's title.
  const iframe = page.locator('iframe[title="Fake page"]');
  await expect(iframe).toHaveAttribute("sandbox", "allow-scripts allow-forms");
  await expect(iframe).toHaveAttribute("referrerpolicy", "no-referrer");
  expect(await iframe.getAttribute("allow")).toBeNull();
  expect(await iframe.getAttribute("src")).toBeNull();
  // The app's policy and the bridge come before the plugin's markup; the plugin's <html> attributes survive.
  expect(await frame.evaluate(() => document.querySelector('meta[http-equiv="Content-Security-Policy"]')?.getAttribute("content"))).toBe(
    "default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; img-src data: blob: https://images.example.org; media-src data: blob:; font-src data:; connect-src 'none'; form-action 'none'; base-uri 'none'",
  );
  expect(await frame.evaluate(() => document.head.firstElementChild?.getAttribute("http-equiv"))).toBe("Content-Security-Policy");
  expect(await frame.evaluate(() => [document.compatMode, document.documentElement.lang, document.documentElement.className, document.title])).toEqual([
    "CSS1Compat",
    "en",
    "from-plugin",
    "Plugin's own title",
  ]);
  // Its origin is opaque: no cookies, no storage, nothing of the app's.
  expect(await frame.evaluate(() => window.origin)).toBe("null");
  // The picture from its own route, through the bridge.
  const pic = page.frameLocator('iframe[title="Fake page"]').getByRole("img", { name: "Fake picture" });
  await expect(pic).toHaveAttribute("src", /^blob:/);
  await expect.poll(() => pic.evaluate((img: HTMLImageElement) => img.complete && img.naturalWidth)).toBe(2);
  await settled(page);
  const axe = await new AxeBuilder({ page }).withTags(WCAG_TAGS).analyze();
  expect(axe.violations.map((v) => `${v.id}: ${v.nodes.map((n) => n.target.join(" ")).join(", ")}`)).toEqual([]);
  expect(await page.evaluate(() => document.documentElement.scrollWidth - window.innerWidth)).toBeLessThanOrEqual(0);
  // The frame fills the page: the window itself doesn't scroll.
  expect(await page.evaluate(() => document.documentElement.scrollHeight - window.innerHeight)).toBeLessThanOrEqual(0);
  await page.mouse.move(0, 0);
  await page.screenshot({ path: `${SHOTS}/page-${info.project.name}.png` });
});

test("a page that isn't listed is not found", async ({ page }) => {
  const state = await fake(page);
  await page.goto(`/plugin/${ID}/nope`);
  await expect(page.getByRole("heading", { name: "There's nothing here" })).toBeVisible();
  await page.goto(`/plugin/${OTHER}/main`);
  await expect(page.getByRole("heading", { name: "There's nothing here" })).toBeVisible();
  expect(state.calls).toEqual([]);
});

test("without plugin pages there's no entry for them", async ({ page }) => {
  await signIn(page);
  await page.route("**/api/v1/ui/extensions", (route) => route.fulfill({ json: { plugins: [] } }));
  await page.goto(isPhone(page) ? "/libraries" : "/");
  await settled(page);
  await expect(page.getByRole("list", { name: "Plugin pages" })).toHaveCount(0);
  await expect(page.getByRole("heading", { name: "Plugin pages" })).toHaveCount(0);
});

test("a bare fragment renders in standards mode with the bridge", async ({ page }) => {
  await fake(page);
  await page.goto(`/plugin/${ID}/bare`);
  const frame = await pageFrame(page, "Bare page");
  await expect(page.frameLocator('iframe[title="Bare page"]').locator("#mode")).toHaveText("CSS1Compat");
  expect(await frame.evaluate(() => document.querySelector('meta[http-equiv="Content-Security-Policy"]') !== null)).toBe(true);
});

test("a page can't reach the network by itself", async ({ page }) => {
  await fake(page);
  // Anything that does leave the browser for the other site is caught here.
  const reached: string[] = [];
  await page.route("https://other.example/**", (route) => {
    reached.push(route.request().url());
    return route.abort();
  });
  const answered: string[] = [];
  page.on("response", (r) => answered.push(r.url()));
  const failed: string[] = [];
  page.on("requestfailed", (r) => failed.push(`${r.url()} ${r.failure()?.errorText}`));
  await page.goto(`/plugin/${ID}/main`);
  const frame = await pageFrame(page, "Fake page");
  // Four attempts, each refused by the policy; the policy's reports are the event to wait for.
  await frame.evaluate(() => {
    const w = window as unknown as { violations: string[] };
    w.violations = [];
    document.addEventListener("securitypolicyviolation", (e) => w.violations.push(e.violatedDirective));
    const img = document.createElement("img");
    img.src = "https://other.example/picture.png";
    document.body.append(img);
    const script = document.createElement("script");
    script.src = "https://other.example/script.js";
    document.body.append(script);
    void fetch("https://other.example/api").catch(() => {});
    void fetch("/api/v1/me").catch(() => {});
  });
  await frame.waitForFunction(() => (window as unknown as { violations: string[] }).violations.length >= 4);
  expect((await frame.evaluate(() => (window as unknown as { violations: string[] }).violations)).sort()).toEqual(["connect-src", "connect-src", "img-src", "script-src-elem"]);
  // A request that does go out afterwards, so nothing blocked is still on its way.
  expect(await inFrame(frame, `const r = await truckbed.fetch("/echo"); return r.status;`)).toBe(200);
  expect(reached).toEqual([]);
  expect(answered.filter((u) => u.includes("other.example") || new URL(u).pathname === "/api/v1/me")).toEqual([]);
  // The browser names the picture and the script, and says the policy stopped them.
  for (const f of failed.filter((u) => u.includes("other.example"))) expect(f).toMatch(/ (csp|net::ERR_BLOCKED_BY_CSP)$/);
});

test("the bridge's fetch reaches only the page's own plugin's routes", async ({ page }) => {
  const state = await fake(page);
  await page.goto(`/plugin/${ID}/main`);
  const frame = await pageFrame(page, "Fake page");
  const before = state.calls.length;
  const answer = await inFrame<{ status: number; ok: boolean; contentType: string; body: unknown }>(
    frame,
    `const r = await truckbed.fetch("/echo?a=1", { method: "post", query: { b: "2" }, headers: { "Content-Type": "text/plain" }, body: "hello" });
     return { status: r.status, ok: r.ok, contentType: r.contentType, body: await r.json() };`,
  );
  expect(answer).toEqual({ status: 200, ok: true, contentType: "application/json", body: { method: "POST", path: "/echo", query: "a=1&b=2", body: "hello" } });
  expect(state.calls.slice(before)).toEqual([{ method: "POST", path: `${ID}:/echo`, query: "a=1&b=2", body: "hello", contentType: "text/plain" }]);
  // A route's error answer is an answer, not a failure.
  expect(await inFrame(frame, `const r = await truckbed.fetch("/missing"); return [r.ok, r.status, (await r.json()).code];`)).toEqual([false, 404, "not_found"]);
  // Paths that would leave the plugin's routes are refused before anything is sent.
  const refused = ["//other.example/x", "/../x", "/a/../../x", "/%2e%2e/x", `/../../${OTHER}/http/page`, "/a%2Fb", "https://other.example/x", "x", "/a\\\\b", "/a//b", "/a b"];
  const count = state.calls.length;
  for (const path of refused) {
    const result = await inFrame(frame, `await truckbed.fetch(${JSON.stringify(path)}); return "sent";`);
    expect(result, path).toEqual({ error: expect.stringMatching(/^path:/) });
  }
  expect(await inFrame(frame, `await truckbed.fetch("/echo", { method: "TRACE" }); return "sent";`)).toEqual({ error: expect.any(String) });
  // The next good request is the only one the routes see.
  expect(await inFrame(frame, `return (await truckbed.fetch("/echo")).status;`)).toBe(200);
  expect(state.calls.slice(count).map((c) => c.path)).toEqual([`${ID}:/echo`]);
});

test("a page's request the browser can't make fails for the page alone", async ({ page }) => {
  await fake(page);
  await page.goto(`/plugin/${ID}/main`);
  const frame = await pageFrame(page, "Fake page");
  /** Whether the app ever thought the server unreachable. */
  const offline = await page.evaluateHandle(() => {
    const seen = { times: 0 };
    new MutationObserver(() => (seen.times += Number(document.documentElement.hasAttribute("data-offline")))).observe(document.documentElement, { attributeFilter: ["data-offline"] });
    return seen;
  });
  // Not a header's value: the browser refuses it before anything is sent, so it says nothing of the server.
  const refused = await inFrame(frame, `await truckbed.fetch("/echo", { method: "POST", body: "a", headers: { "content-type": "a\\nb" } }); return "sent";`);
  expect(refused).toEqual({ error: expect.stringMatching(/header/i) });
  // The answer to the next request comes after anything the first one set off.
  expect(await inFrame(frame, `return (await truckbed.fetch("/echo")).status;`)).toBe(200);
  await idle(page);
  expect(await offline.evaluate((seen) => seen.times), "the app never showed its offline state").toBe(0);
});

test("the theme's tokens reach the page and follow the app's theme", async ({ page }) => {
  await fake(page);
  await page.goto(`/plugin/${ID}/main`);
  const frame = await pageFrame(page, "Fake page");
  const appToken = (name: string) => page.evaluate((n) => getComputedStyle(document.documentElement).getPropertyValue(n).trim(), name);
  const frameToken = (name: string) => frame.evaluate((n) => getComputedStyle(document.documentElement).getPropertyValue(n).trim(), name);
  for (const name of ["--bg", "--text-1", "--accent", "--space-4", "--radius-md", "--font-ui"]) expect(await frameToken(name), name).toBe(await appToken(name));
  expect(await frameToken("--text-body")).toContain("Atkinson Hyperlegible Next");
  // Layout tokens aren't part of it.
  expect(await frameToken("--sidebar-w")).toBe("");
  expect(await inFrame(frame, `return [truckbed.theme.colorScheme, truckbed.locale, truckbed.tv];`)).toEqual(["dark", "en", isTvTier(page)]);
  expect(await frame.evaluate(() => document.documentElement.style.getPropertyValue("color-scheme"))).toBe("dark");
  await frame.evaluate(() => {
    const w = window as unknown as { schemes: string[]; truckbed: Bridge };
    w.schemes = [];
    w.truckbed.onTheme((t) => w.schemes.push(t.colorScheme));
  });
  // The app wears another theme (what lib/theme.ts does): the page follows.
  const before = await appToken("--bg");
  await page.evaluate(() => {
    document.documentElement.setAttribute("data-theme", "light");
    document.documentElement.setAttribute("data-scheme", "light");
  });
  const light = await appToken("--bg");
  expect(light).not.toBe(before);
  await expect.poll(() => frameToken("--bg")).toBe(light);
  expect(await frame.evaluate(() => (window as unknown as { schemes: string[] }).schemes)).toEqual(["light"]);
  expect(await frame.evaluate(() => document.documentElement.style.getPropertyValue("color-scheme"))).toBe("light");
  await page.screenshot({ path: `${SHOTS}/page-light-${test.info().project.name}.png` });
});

/** Whether this tier is the TV's (10-foot mode on). */
const isTvTier = (page: Page) => page.viewportSize()!.width >= 1920;

test("navigate goes to places in the app, and only there", async ({ page }) => {
  await fake(page);
  await page.goto(`/plugin/${ID}/main`);
  const frame = await pageFrame(page, "Fake page");
  for (const to of ["https://other.example/", "//other.example/x", "javascript:alert(1)", "search", "/\\other.example", " /search"]) {
    expect(await inFrame(frame, `await truckbed.navigate(${JSON.stringify(to)}); return "went";`), to).toEqual({ error: expect.stringMatching(/^to:/) });
  }
  await expect(page).toHaveURL(`/plugin/${ID}/main`);
  await inFrame(frame, `await truckbed.navigate("/search?q=pattern"); return null;`).catch(() => null);
  await expect(page).toHaveURL("/search?q=pattern");
});

test("toasts are shown as text and limited", async ({ page }) => {
  await fake(page);
  await page.goto(`/plugin/${ID}/main`);
  const frame = await pageFrame(page, "Fake page");
  expect(await inFrame(frame, `await truckbed.toast("<b>Bold</b> claim"); return "ok";`)).toBe("ok");
  const toast = page.getByRole("status").filter({ hasText: "<b>Bold</b> claim" });
  await expect(toast).toBeVisible();
  await expect(toast.locator("b")).toHaveCount(0);
  expect(await inFrame(frame, `await truckbed.toast(${JSON.stringify("x".repeat(201))}); return "ok";`)).toEqual({ error: expect.stringMatching(/^message:/) });
  // Five in ten seconds; the sixth is refused.
  const results = await inFrame<string[]>(
    frame,
    `const out = [];
     for (let i = 2; i <= 6; i++) out.push(await truckbed.toast("Toast " + i, "error").then(() => "ok", (e) => e.message));
     return out;`,
  );
  expect(results).toEqual(["ok", "ok", "ok", "ok", expect.stringMatching(/^toast: at most 5/)]);
});

test("Escape inside the page goes back, unless the page used it", async ({ page }) => {
  await fake(page);
  await page.goto("/search");
  await expect(page.getByRole("navigation", { name: "Main" })).toBeVisible();
  // In the app's own history, so there's somewhere to go back to.
  await navTo(page, "Fake page");
  const from = isPhone(page) ? "/libraries" : "/search";
  const frame = await pageFrame(page, "Fake page");
  await page.frameLocator('iframe[title="Fake page"]').getByRole("heading", { name: "Fake page heading" }).click();
  // The page keeps Escape for itself: nothing happens (a later message round trip shows the frame's handlers ran).
  await frame.evaluate(() => window.addEventListener("keydown", (e) => e.key === "Escape" && e.preventDefault(), { once: true }));
  await page.keyboard.press("Escape");
  await inFrame(frame, `return (await truckbed.fetch("/echo")).status;`);
  await idle(page);
  await expect(page).toHaveURL(`/plugin/${ID}/main`);
  await page.keyboard.press("Escape");
  await expect(page).toHaveURL(from);
});

test("Tab and the D-pad move into the page; Back leaves it", async ({ page }, info) => {
  await fake(page);
  await page.goto("/search");
  await expect(page.getByRole("navigation", { name: "Main" })).toBeVisible();
  await navTo(page, "Fake page");
  const from = isPhone(page) ? "/libraries" : "/search";
  const frame = await pageFrame(page, "Fake page");
  const inFrameFocus = () => frame.evaluate(() => [document.hasFocus(), document.activeElement?.id ?? ""]);
  if (info.project.name === "tv") {
    // A new page focuses <main>; the D-pad's first press enters the page's frame (its way in).
    await page.evaluate(() => document.getElementById("main")?.focus());
    await page.keyboard.press("ArrowDown");
    await expect.poll(() => page.evaluate(() => document.activeElement?.tagName)).toBe("IFRAME");
    expect((await inFrameFocus())[0]).toBe(true);
    // From here the keys are the page's own: the app's spatial navigation doesn't reach in.
    await page.keyboard.press("ArrowLeft");
    await idle(page);
    expect(await page.evaluate(() => document.activeElement?.tagName)).toBe("IFRAME");
  } else {
    // Tab goes from the page's title straight to the first control inside the frame.
    await page.getByRole("heading", { level: 1, name: "Fake page" }).click();
    await page.keyboard.press("Tab");
    await expect.poll(inFrameFocus).toEqual([true, "inside"]);
  }
  // Back (Escape inside the page) leaves it.
  await page.keyboard.press("Escape");
  await expect(page).toHaveURL(from);
});

test("messages from anything but the page's frame are ignored", async ({ page }) => {
  await fake(page);
  await page.goto(`/plugin/${ID}/main`);
  const frame = await pageFrame(page, "Fake page");
  // From the app's own window, and from another frame with a script.
  await page.evaluate(() => {
    window.postMessage({ truckbed: 1, id: 1, type: "toast", message: "Smuggled from the top" }, "*");
    window.postMessage({ truckbed: 1, id: 2, type: "navigate", to: "/search" }, "*");
    const other = document.createElement("iframe");
    other.setAttribute("sandbox", "allow-scripts");
    other.srcdoc = `<script>parent.postMessage({ truckbed: 1, id: 1, type: "toast", message: "Smuggled from a frame" }, "*"); parent.postMessage({ truckbed: 1, type: "back" }, "*");</script>`;
    document.body.append(other);
  });
  // Malformed messages from the page's own frame are dropped too.
  await frame.evaluate(() => {
    parent.postMessage({ truckbed: 2, id: 5, type: "toast", message: "Wrong version" }, "*");
    parent.postMessage({ truckbed: 1, id: "5", type: "toast", message: "Id as text" }, "*");
    parent.postMessage({ truckbed: 1, id: 6, type: "toast", message: 5 }, "*");
    parent.postMessage("toast", "*");
  });
  await inFrame(frame, `await truckbed.toast("From the page"); return null;`);
  await expect(page.getByRole("status").filter({ hasText: "From the page" })).toBeVisible();
  await idle(page);
  for (const text of ["Smuggled from the top", "Smuggled from a frame", "Wrong version", "Id as text"]) await expect(page.getByText(text)).toHaveCount(0);
  await expect(page).toHaveURL(`/plugin/${ID}/main`);
});

test("another page gets a new frame, and the old one's answers don't reach it", async ({ page }) => {
  const state = await fake(page);
  await page.goto(`/plugin/${ID}/main`);
  const first = await pageFrame(page, "Fake page");
  void first.evaluate(() => (window as unknown as { truckbed: Bridge }).truckbed.fetch("/slow")).catch(() => {});
  await expect.poll(() => state.held.length).toBe(1);
  void inFrame(first, `await truckbed.navigate("/plugin/${ID}/bare"); return null;`).catch(() => null);
  const second = await pageFrame(page, "Bare page");
  state.held.forEach((release) => release());
  expect(await inFrame(second, `return (await truckbed.fetch("/echo")).status;`)).toBe(200);
  // The new frame heard its own init and its own reply, nothing of the old one's.
  const heard = await second.evaluate(() => (window as unknown as { messages: string[] }).messages);
  expect(heard.filter((m) => m.startsWith("reply:"))).toHaveLength(1);
  expect(heard.filter((m) => m.startsWith("init:"))).toHaveLength(1);
});

test("a page whose route fails shows an error with Try again", async ({ page }) => {
  await fake(page);
  await page.goto(`/plugin/${ID}/broken`);
  const error = page.getByRole("alert").filter({ hasText: "“Broken page” didn't load" });
  await expect(error).toBeVisible();
  await expect(error).toContainText("The fake plugin failed on purpose");
  await page.screenshot({ path: `${SHOTS}/error-${test.info().project.name}.png` });
  await error.getByRole("button", { name: "Try again" }).click();
  await expect(page.frameLocator('iframe[title="Broken page"]').getByText("Fixed now")).toBeVisible();
  // An answer that isn't HTML isn't framed.
  await page.goto(`/plugin/${ID}/json`);
  await expect(page.getByRole("alert").filter({ hasText: "“Not a page” didn't load" })).toBeVisible();
  await expect(page.locator("iframe")).toHaveCount(0);
});

// ---- scripts --------------------------------------------------------------------------------

test("listed scripts load once each, in the list's order", async ({ page }) => {
  const state = await fake(page, [{ route: "/a.js" }, { route: "/b.js" }], [{ route: "/c.js" }]);
  await page.goto("/");
  await page.waitForFunction(() => ((window as unknown as { __order?: string[] }).__order ?? []).length >= 3);
  expect(await page.evaluate(() => (window as unknown as { __order: string[] }).__order)).toEqual([`${ID}/a.js`, `${ID}/b.js`, `${OTHER}/c.js`]);
  // Moving around the app doesn't load them again.
  await navTo(page, "Fake page");
  await pageFrame(page, "Fake page");
  await settled(page);
  expect(state.calls.filter((c) => c.path.endsWith(".js")).map((c) => c.path)).toEqual([`${ID}:/a.js`, `${ID}:/b.js`, `${OTHER}:/c.js`]);
  expect(await page.evaluate(() => (window as unknown as { __order: string[] }).__order)).toHaveLength(3);
  await expect(page.locator("script[data-truckbed-plugin]")).toHaveCount(3);
});

test("no scripts listed: nothing is asked for", async ({ page }) => {
  const sent: string[] = [];
  page.on("request", (r) => sent.push(new URL(r.url()).pathname));
  const state = await fake(page);
  await page.goto("/");
  await expect(page.getByRole("heading", { name: /^Recently added/ }).first()).toBeVisible();
  await settled(page);
  expect(sent).toContain("/api/v1/ui/extensions");
  expect(state.calls).toEqual([]);
  await expect(page.locator("script[data-truckbed-plugin]")).toHaveCount(0);
});

test("a script that isn't JavaScript or fails is skipped, and the app still works", async ({ page }) => {
  const warnings: string[] = [];
  page.on("console", (m) => m.type() === "warning" && warnings.push(m.text()));
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(e.message));
  await fake(page, [{ route: "/html.js" }, { route: "/fail.js" }, { route: "/good.js" }]);
  await page.goto("/");
  await page.waitForFunction(() => ((window as unknown as { __order?: string[] }).__order ?? []).length >= 1);
  expect(await page.evaluate(() => (window as unknown as { __order: string[] }).__order)).toEqual([`${ID}/good.js`]);
  expect(await page.evaluate(() => "__wrongType" in window)).toBe(false);
  expect(warnings.filter((w) => w.includes("wasn't loaded"))).toHaveLength(2);
  expect(errors).toEqual([]);
  await expect(page.getByRole("heading", { name: /^Recently added/ }).first()).toBeVisible();
  await openFromNav(page, "Fake page");
  await pageFrame(page, "Fake page");
});

test("a script taken off the list reloads the page once", async ({ page }) => {
  const state = await fake(page, [{ route: "/a.js" }]);
  // Server → Plugins with nothing installed; its Rescan folder asks for the list again.
  const none = { enabled: true, allowScripts: false, directory: "/plugins", plugins: [], broken: [] };
  await page.route("**/api/v1/plugins", (route) => (route.request().method() === "GET" ? route.fulfill({ json: none }) : route.continue()));
  await page.route("**/api/v1/plugins/rescan", (route) => route.fulfill({ json: none }));
  let loads = 0;
  page.on("load", () => (loads += 1));
  await page.goto("/admin/plugins");
  await page.waitForFunction(() => ((window as unknown as { __order?: string[] }).__order ?? []).length === 1);
  const before = loads;
  state.extensions = extensions([]);
  await page.getByRole("button", { name: "Rescan folder" }).click();
  await expect.poll(() => loads).toBe(before + 1);
  await expect(page.getByRole("button", { name: "Rescan folder" })).toBeVisible();
  expect(await page.evaluate(() => "__order" in window)).toBe(false);
  // Settled on the new list: no second reload.
  await settled(page);
  await idle(page);
  expect(loads).toBe(before + 1);
});

test("signing out reloads a page that ran scripts", async ({ page }) => {
  await fake(page, [{ route: "/a.js" }]);
  let loads = 0;
  page.on("load", () => (loads += 1));
  await page.goto("/");
  await page.waitForFunction(() => ((window as unknown as { __order?: string[] }).__order ?? []).length === 1);
  const before = loads;
  await page.keyboard.press("Control+k");
  const palette = page.getByRole("dialog");
  await palette.getByRole("combobox").fill("Sign out");
  await palette.getByRole("option", { name: "Sign out", exact: true }).click();
  await expect(page.getByRole("button", { name: "Sign in", exact: true })).toBeVisible();
  await expect.poll(() => loads).toBe(before + 1);
  expect(await page.evaluate(() => "__order" in window)).toBe(false);
});
