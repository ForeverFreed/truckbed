import { expect } from "@playwright/test";
import { type Bridge, extensions, fake, ID, inFrame, navTo, openFromNav, OTHER, pageFrame, SHOTS } from "./plugin-pages";
import { test } from "./test";
import { idle, settled } from "./wait";

/**
 * Plugin pages and scripts in the app (docs/plugins.md, Pages and Scripts; DESIGN.md §5.1),
 * with the server's answers replaced: `GET /ui/extensions` names a fake plugin, and its routes
 * answer from here. The tiers share one server, so nothing here installs or changes anything.
 * The real probe plugin's page and script are covered by tests/plugins.alone.spec.ts, and what
 * a page is at each layout tier by plugin-pages-layout.spec.ts.
 */

test("a page that isn't listed is not found", async ({ page }) => {
  const state = await fake(page);
  await page.goto(`/plugin/${ID}/nope`);
  await expect(page.getByRole("heading", { name: "There's nothing here" })).toBeVisible();
  await page.goto(`/plugin/${OTHER}/main`);
  await expect(page.getByRole("heading", { name: "There's nothing here" })).toBeVisible();
  expect(state.calls).toEqual([]);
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

test("a page's text and bytes arrive as it sent them", async ({ page }) => {
  await fake(page);
  await page.goto(`/plugin/${ID}/main`);
  const frame = await pageFrame(page, "Fake page");
  const text = "text/plain;charset=utf-8";
  for (const [body, bytes, contentType] of [
    [`"héllo"`, [...Buffer.from("héllo")], text],
    // Not UTF-8, and only a part of its buffer.
    [`new Uint8Array([1, 0, 255, 104]).subarray(1)`, [0, 255, 104], "application/octet-stream"],
    [`""`, [], text],
  ] as const) {
    const sent = page.waitForRequest((r) => r.method() === "PUT");
    expect(await inFrame(frame, `return (await truckbed.fetch("/echo", { method: "PUT", body: ${body} })).status;`), body).toBe(200);
    const request = await sent;
    expect([...(request.postDataBuffer() ?? [])], body).toEqual(bytes);
    expect(await request.headerValue("content-type"), body).toBe(contentType);
  }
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
