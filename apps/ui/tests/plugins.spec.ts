import { readFileSync } from "node:fs";
import AxeBuilder from "@axe-core/playwright";
import { expect, test, type Browser, type BrowserContextOptions, type Page, type Route } from "@playwright/test";
import { WCAG_TAGS } from "./axe";
import { settled } from "./wait";

/**
 * Server → Plugins (DESIGN.md §11.2) against the real plugin host: install
 * (a file that isn't a plugin, then the probe test plugin built by dev/scripts/plugins.sh),
 * turning it on through the approval dialog (what it adds to the app, the scripts warning),
 * what it adds to the app (its pages through their navigation entries, its script with
 * `plugins.allow_scripts` on for a moment), its page with settings (save, secret masked, the
 * server's error), tasks (Run now, a failure showing up), turning it off and removing it. The
 * flow runs on one tier (the tiers share one server); it checks every screen it passes through
 * at every tier on the way (axe, no sideways scrolling, screenshots in /state/screens/p6d).
 * Plugins turned off and a crowded list are checked at every tier with the server's answers
 * replaced, so they don't depend on (or change) what's installed.
 */

const SHOTS = "/state/screens/p6d";
const PROBE = process.env.E2E_PROBE_PLUGIN ?? "/state/plugin-target/wasm32-wasip2/release/truckbed_plugin_probe.wasm";
const TV_USER_AGENT =
  "Mozilla/5.0 (Web0S; Linux/SmartTV) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/87.0.4280.88 Safari/537.36 WebAppManager";
/** The tiers of playwright.config.ts, for the screens the one-tier flow passes through. */
const TIERS: [string, BrowserContextOptions][] = [
  ["xs", { viewport: { width: 390, height: 844 }, isMobile: true, hasTouch: true, deviceScaleFactor: 2 }],
  ["md", { viewport: { width: 1024, height: 768 }, hasTouch: true }],
  ["lg", { viewport: { width: 1440, height: 900 } }],
  ["tv", { viewport: { width: 1920, height: 1080 }, userAgent: TV_USER_AGENT }],
];

async function signIn(page: Page) {
  const res = await page.request.post("/api/v1/auth/login", {
    data: { username: process.env.E2E_USER, password: process.env.E2E_PASSWORD, client: "playwright" },
  });
  expect(res.ok()).toBeTruthy();
}

function trackErrors(page: Page) {
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(e.message));
  page.on("console", (m) => {
    // The probe's page tries example.com on purpose: the browser reports the policy stopping it.
    const blockedProbe = /example\.com/.test(m.text()) && /Content Security Policy/.test(m.text());
    if (m.type() === "error" && !/40[0-9]/.test(m.text()) && !blockedProbe) errors.push(m.text());
  });
  return errors;
}

/** `plugins.allow_scripts`, as the server has it now. */
async function setAllowScripts(page: Page, on: boolean) {
  const res = await page.request.put("/api/v1/settings/plugins", { data: { allow_scripts: on }, headers: { "If-Match": "*" } });
  expect(res.ok(), await res.text()).toBeTruthy();
}

/** No sideways scrolling, no axe violations, a screenshot for review. */
async function audit(page: Page, name: string, tier: string) {
  await settled(page);
  const overflow = await page.evaluate(() => document.documentElement.scrollWidth - window.innerWidth);
  expect(overflow, `${name} (${tier}): page scrolls sideways by ${overflow}px`).toBeLessThanOrEqual(0);
  const axe = await new AxeBuilder({ page }).withTags(WCAG_TAGS).analyze();
  const violations = axe.violations.map((v) => `${v.id} (${v.impact}): ${v.nodes.map((n) => n.target.join(" ")).slice(0, 3).join(", ")}`);
  expect(violations, `${name} (${tier}): axe`).toEqual([]);
  await page.screenshot({ path: `${SHOTS}/${name}-${tier}.png`, fullPage: true });
}

/** One screen at every tier, each in a browser of its own (signed in as the e2e admin). */
async function everyTier(browser: Browser, name: string, path: string, ready: (page: Page) => Promise<void>) {
  for (const [tier, options] of TIERS) {
    const context = await browser.newContext({ ...options, baseURL: process.env.E2E_BASE ?? "http://127.0.0.1:8431", locale: "en-US", colorScheme: "dark", reducedMotion: "reduce" });
    const page = await context.newPage();
    const errors = trackErrors(page);
    await signIn(page);
    await page.goto(path);
    await ready(page);
    await audit(page, name, tier);
    expect(errors, `${name} (${tier})`).toEqual([]);
    await context.close();
  }
}

type PluginView = { allowScripts: boolean; plugins: { id: string; state: string; error?: string | null; tasks: { name: string; lastRunAt?: number | null }[] }[] };

const PROBE_DEFAULTS = { url: null, token: null, count: null };

test("plugins: install, approve, settings, tasks, turn off, remove", async ({ page, browser }, info) => {
  test.skip(info.project.name !== "lg", "the tiers share one server: one tier installs the plugin (it screenshots every tier)");
  test.setTimeout(300_000);
  const errors = trackErrors(page);
  await signIn(page);
  const view = async () => (await (await page.request.get("/api/v1/plugins")).json()) as PluginView;
  const probe = async () => (await view()).plugins.find((p) => p.id === "probe");
  // A run that stopped halfway leaves the probe behind: start clean.
  if (await probe()) {
    await page.request.put("/api/v1/plugins/probe/settings", { data: PROBE_DEFAULTS, headers: { "If-Match": "*" } });
    expect((await page.request.delete("/api/v1/plugins/probe")).status()).toBe(204);
  }

  // Nothing installed: the empty state says how, and links the docs.
  const empty = (p: Page) => expect(p.getByRole("heading", { name: "No plugins yet" })).toBeVisible();
  await everyTier(browser, "plugins-empty", "/admin/plugins", empty);
  await page.goto("/admin/plugins");
  await empty(page);
  await expect(page.getByRole("link", { name: "Learn more about plugins" })).toHaveAttribute("href", /docs\/plugins\.md$/);
  // The server's own plugin settings stay on the page.
  await expect(page.getByText("Run plugins", { exact: true })).toBeVisible();
  await expect(page.getByRole("link", { name: "Plugins", exact: true }).first()).toHaveAttribute("aria-current", "page");

  // A file that isn't a plugin: the server's reason, in place.
  const file = page.getByLabel("Choose a plugin file (.wasm)");
  await file.setInputFiles({ name: "notes.wasm", mimeType: "application/wasm", buffer: Buffer.from("this is not a plugin") });
  await expect(page.getByRole("alert").filter({ hasText: "Couldn't install notes.wasm:" })).toBeVisible();
  expect(await probe()).toBeUndefined();

  // The probe: installed, off. Installing compiles the plugin, which takes a while on a server
  // that's busy converting video for the other tests, so wait for the server's answer first.
  const installed = page.waitForResponse((r) => r.request().method() === "POST" && new URL(r.url()).pathname === "/api/v1/plugins", { timeout: 60_000 });
  await file.setInputFiles({ name: "truckbed_plugin_probe.wasm", mimeType: "application/wasm", buffer: readFileSync(PROBE) });
  expect((await installed).ok()).toBeTruthy();
  await expect(page.getByRole("status").filter({ hasText: "Installed Probe 1.2.3" })).toBeVisible();
  const row = page.getByRole("list", { name: "Installed plugins" }).getByRole("listitem").filter({ has: page.getByRole("link", { name: "Probe", exact: true }) });
  await expect(row).toContainText("Off");
  await expect(row).toContainText("Exercises every host function");
  await expect(page.getByRole("alert").filter({ hasText: "Couldn't install" })).toHaveCount(0);
  // Settings an earlier run saved stay in truckbed.toml: back to the defaults.
  expect((await page.request.put("/api/v1/plugins/probe/settings", { data: PROBE_DEFAULTS, headers: { "If-Match": "*" } })).ok()).toBeTruthy();
  expect((await probe())?.state).toBe("disabled");

  const listed = (p: Page) => expect(p.getByRole("link", { name: "Probe", exact: true })).toBeVisible();
  await everyTier(browser, "plugins-off", "/admin/plugins", listed);
  // The approval dialog at every tier (cancelled: nothing is approved).
  await everyTier(browser, "plugins-approve", "/admin/plugins", async (p) => {
    await p.getByRole("button", { name: "Turn on" }).click();
    await expect(p.getByRole("dialog", { name: "Turn on Probe?" })).toBeVisible();
  });
  expect((await probe())?.state).toBe("disabled");

  // Turning it on lists exactly what it asks for, in plain words.
  await row.getByRole("button", { name: "Turn on" }).click();
  const approve = page.getByRole("dialog", { name: "Turn on Probe?" });
  await expect(approve).toContainText("Contact these sites:");
  await expect(approve).toContainText("127.0.0.1");
  await expect(approve).toContainText("Keep its own data on this server");
  await expect(approve).toContainText("New titles are added");
  await expect(approve).toContainText("Library scans finish");
  await expect(approve).toContainText("Answer requests from people signed in to this server, at these addresses:");
  await expect(approve).toContainText("GET, POST, PUT, PATCH, DELETE /echo");
  await expect(approve).toContainText("GET /files/*");
  await expect(approve).toContainText("Only roles that can “Manage plugins”");
  // What it adds to the app, each with the route that serves it, and its scripts behind a warning.
  const adds = approve.getByRole("listitem").filter({ hasText: /^Add to the app, for people signed in/ });
  await expect(adds).toContainText("Results in search, under “Probe results”");
  await expect(adds).toContainText("GET, POST /search");
  await expect(adds).toContainText("A page, “Probe page”");
  await expect(adds).toContainText("A page, “Probe admin”");
  const scripts = approve.getByRole("listitem").filter({ hasText: /^Run its own scripts inside the app/ });
  await expect(scripts).toContainText("GET /ui/script.js");
  await expect(approve).toContainText("Its scripts run with full access");
  await expect(approve).toContainText("Approve only if you trust the plugin's author completely.");
  // Whether the server loads scripts at all (`plugins.allow_scripts`, left as it is).
  const scriptsOff = approve.getByText("Scripts are turned off on this server", { exact: false });
  if ((await view()).allowScripts) await expect(scriptsOff).toHaveCount(0);
  else {
    await expect(scriptsOff).toBeVisible();
    await expect(approve.getByRole("link", { name: "Open Plugin settings" })).toHaveAttribute("href", "/admin/plugins?field=plugins.allow_scripts");
  }
  await approve.getByRole("button", { name: "Turn on" }).click();
  await expect(approve).toBeHidden();
  await expect(row).toContainText("On");
  await expect.poll(async () => (await probe())?.state).toBe("enabled");

  await everyTier(browser, "plugins-on", "/admin/plugins", listed);
  await everyTier(browser, "plugin-detail", "/admin/plugins/probe", (p) => expect(p.getByLabel("Count", { exact: true })).toBeVisible());

  // Its page: back link, what it can do, tasks, settings.
  await row.getByRole("link", { name: "Probe", exact: true }).click();
  await expect(page).toHaveURL(/\/admin\/plugins\/probe$/);
  await expect(page.getByRole("heading", { level: 1, name: "Probe" })).toBeVisible();
  await expect(page.getByRole("link", { name: "Plugins", exact: true }).first()).toBeVisible();
  await expect(page.getByText("Every hour · Hasn't run yet").or(page.getByText(/^Every hour · Last started/))).toBeVisible();
  await expect(page.getByText("Results in search, under “Probe results”")).toBeVisible();
  await expect(page.getByText("Its scripts run with full access")).toBeVisible();
  // Running: what it adds shows up for the app (`GET /ui/extensions`).
  const extensions = (await (await page.request.get("/api/v1/ui/extensions")).json()) as { plugins: { id: string; slots: unknown[]; pages: unknown[] }[] };
  const added = extensions.plugins.find((p) => p.id === "probe");
  expect(added?.slots).toHaveLength(1);
  expect(added?.pages).toHaveLength(2);

  // Its pages (docs/plugins.md, Pages): entries in the navigation, the permission-gated one
  // included for an admin, and the real page using the bridge from its buttons.
  await page.goto("/");
  const nav = page.getByRole("navigation", { name: "Main" });
  await expect(nav.getByRole("link", { name: "Probe admin", exact: true })).toBeVisible();
  await nav.getByRole("link", { name: "Probe page", exact: true }).click();
  await expect(page).toHaveURL("/plugin/probe/probe_page");
  const probePage = page.frameLocator('iframe[title="Probe page"]');
  await expect(probePage.getByText("Bridge: ready")).toBeVisible();
  await expect(probePage.locator("#scheme")).toHaveText("dark");
  await expect(probePage.getByRole("img", { name: "Probe poster" })).toHaveAttribute("src", /^blob:/);
  await expect.poll(() => probePage.getByRole("img", { name: "Probe poster" }).evaluate((img: HTMLImageElement) => img.complete && img.naturalWidth)).toBe(2);
  await probePage.getByRole("button", { name: "Fetch /echo" }).click();
  await expect(probePage.locator("#fetch-status")).toHaveText("fetch: 200 GET /echo x=1");
  await probePage.getByRole("button", { name: "Fetch example.com directly" }).click();
  await expect(probePage.locator("#direct-status")).toHaveText("direct: blocked");
  await probePage.getByRole("button", { name: "Show a toast" }).click();
  await expect(page.getByRole("status").filter({ hasText: "Hello from the probe" })).toBeVisible();
  await expect(probePage.locator("#toast-status")).toHaveText("toast: shown");
  await probePage.getByRole("button", { name: "Go to search" }).click();
  await expect(page).toHaveURL("/search");
  await nav.getByRole("link", { name: "Probe admin", exact: true }).click();
  await expect(page.frameLocator('iframe[title="Probe admin"]').getByText("Probe admin page")).toBeVisible();
  // The real page at every tier: axe (inside the frame too), no sideways scrolling, screenshots.
  await everyTier(browser, "plugin-probe-page", "/plugin/probe/probe_page", (p) => expect(p.frameLocator('iframe[title="Probe page"]').getByText("Bridge: ready")).toBeVisible());
  // An account without `manage_plugins` gets the page but not the admin one.
  const viewer = await browser.newContext({ baseURL: process.env.E2E_BASE ?? "http://127.0.0.1:8431", viewport: { width: 1440, height: 900 }, locale: "en-US" });
  const viewerPage = await viewer.newPage();
  expect((await viewerPage.request.post("/api/v1/auth/login", { data: { username: "viewer-lg", password: process.env.E2E_PASSWORD, client: "playwright" } })).ok()).toBeTruthy();
  await viewerPage.goto("/");
  const viewerNav = viewerPage.getByRole("navigation", { name: "Main" });
  await expect(viewerNav.getByRole("link", { name: "Probe page", exact: true })).toBeVisible();
  await expect(viewerNav.getByRole("link", { name: "Probe admin", exact: true })).toHaveCount(0);
  await viewerPage.goto("/plugin/probe/probe_admin");
  await expect(viewerPage.getByRole("heading", { name: "There's nothing here" })).toBeVisible();
  await viewer.close();

  // Its script (docs/plugins.md, Scripts): approved with the plugin, loaded only while the
  // server allows scripts. The setting goes back to what it was, whatever happens.
  const scriptsWere = (await view()).allowScripts;
  const probeScript = () => page.evaluate(() => (window as { __truckbedProbeScript?: boolean }).__truckbedProbeScript === true);
  if (!scriptsWere) {
    await page.reload();
    await expect(page.getByRole("navigation", { name: "Main" })).toBeVisible();
    await settled(page);
    expect(await probeScript()).toBe(false);
  }
  try {
    await setAllowScripts(page, true);
    await page.goto("/");
    await expect.poll(probeScript).toBe(true);
  } finally {
    await setAllowScripts(page, scriptsWere);
  }
  await page.goto("/admin/plugins/probe");

  const saveBar = page.getByRole("region", { name: "Unsaved changes" });
  const count = page.getByLabel("Count", { exact: true });
  await expect(count).toHaveValue("3");
  await count.fill("7");
  await page.getByLabel("Token", { exact: true }).fill("s3cret-token");
  await expect(saveBar).toContainText("2 unsaved changes");
  await saveBar.getByRole("button", { name: "Save changes" }).click();
  await expect(page.getByRole("status").filter({ hasText: "Saved. The plugin restarted with them." })).toBeVisible();
  await expect(saveBar).toHaveCount(0);
  const saved = async () => ((await (await page.request.get("/api/v1/plugins/probe/settings")).json()) as { values: Record<string, unknown> }).values;
  expect(await saved()).toMatchObject({ count: 7, token: "********" });
  // The secret reads back masked: never shown, only that one is saved.
  await expect(page.getByLabel("Token", { exact: true })).toHaveValue("");
  await expect(page.locator("#setting-plugin\\.token")).toContainText("A value is saved; it isn't shown.");

  // Out of range: said on blur, nothing sent.
  await count.fill("50");
  await count.blur();
  await expect(page.getByText("Enter a number from 1 to 10.")).toBeVisible();
  // What the server says about a value it refuses reaches the page too (the request is
  // changed on its way, since the form itself won't send 50).
  await count.fill("9");
  const refuse = (route: Route) =>
    route.request().method() === "PUT" ? route.continue({ postData: JSON.stringify({ count: 50 }) }) : route.continue();
  await page.route("**/api/v1/plugins/probe/settings", refuse);
  await saveBar.getByRole("button", { name: "Save changes" }).click();
  await expect(saveBar).toContainText("These settings weren't saved:");
  await expect(saveBar).toContainText(/count/i);
  await page.unroute("**/api/v1/plugins/probe/settings", refuse);
  await saveBar.getByRole("button", { name: "Discard" }).click();
  await expect(count).toHaveValue("7");
  expect(await saved()).toMatchObject({ count: 7 });

  // Tasks: started in the background; a failure shows up as the plugin's error.
  await page.getByRole("button", { name: "Run now: Echo the settings" }).click();
  await expect(page.getByRole("status").filter({ hasText: "Started “Echo the settings”" })).toBeVisible();
  await page.getByRole("button", { name: "Run now: Fail" }).click();
  await expect(page.getByRole("status").filter({ hasText: "Started “Fail”" })).toBeVisible();
  await expect.poll(async () => (await probe())?.error ?? "", { timeout: 15_000 }).toContain("probe failed");
  await page.reload();
  await expect(page.getByText("Its last run failed.")).toBeVisible();
  await page.getByRole("button", { name: "Details" }).first().click();
  await expect(page.getByText(/probe failed/)).toBeVisible();
  await expect(page.getByText(/^Every hour · Last started/)).toBeVisible();

  // Turn off (no confirmation: turning on again is one step away).
  await page.getByRole("button", { name: "Turn off" }).click();
  await expect(page.getByRole("button", { name: "Turn on" })).toBeVisible();
  await expect.poll(async () => (await probe())?.state).toBe("disabled");

  // Remove: the confirmation names the consequence.
  expect((await page.request.put("/api/v1/plugins/probe/settings", { data: PROBE_DEFAULTS, headers: { "If-Match": "*" } })).ok()).toBeTruthy();
  await page.reload();
  await page.getByRole("button", { name: "More actions for Probe" }).click();
  await page.getByRole("menuitem", { name: "Remove plugin" }).click();
  const remove = page.getByRole("dialog", { name: "Remove plugin “Probe”?" });
  await expect(remove).toContainText("the data it stored");
  await remove.getByRole("button", { name: "Remove plugin" }).click();
  await expect(page).toHaveURL(/\/admin\/plugins$/);
  await expect(page.getByRole("status").filter({ hasText: "Removed Probe" })).toBeVisible();
  await empty(page);
  expect(await probe()).toBeUndefined();
  expect(errors).toEqual([]);
});

// ---- states that don't depend on what's installed (the server's answer replaced) ----------

const LONG = "A plugin with a remarkably long name that keeps going well past what fits on one line of any screen";
const caps = (n: number) => ({
  network: n % 3 === 0 ? ["*"] : ["api.example.org", "images.example.org"],
  storage: n % 2 === 0,
  events: ["item_added", "item_played", "library_scan_finished"],
  routes: true,
  ui: n % 2 === 0,
  scripts: n === 0 || n === 2,
});
const ui = (n: number) => ({
  slots: n % 2 === 0 ? [{ slot: "search_results", title: n === 0 ? "Results from a service with a long name" : "Fake results", route: "/search" }] : [],
  pages: n % 2 === 0 ? [{ id: "requests", title: n === 0 ? "Requests waiting for review" : "Requests", route: "/search" }] : [],
  scripts: n === 0 || n === 2 ? [{ route: "/search" }] : [],
});
const routes = (n: number) => [
  { path: n === 0 ? `/${"a-remarkably-long-route-segment/".repeat(4)}*` : "/search", methods: ["GET"], permission: null },
  { path: "/requests/*", methods: ["GET", "POST", "PUT", "PATCH", "DELETE"], permission: "manage_users" },
];
const STATES = ["enabled", "disabled", "needs_approval", "misconfigured"] as const;
function fakePlugin(n: number) {
  const state = STATES[n % 4]!;
  return {
    id: `fake_${n}`,
    name: n === 0 ? LONG : `Fake plugin ${n}`,
    version: n === 0 ? "2026.12.02-beta.1+build.98765" : `1.${n}.0`,
    description: n === 0 ? `${LONG}. ${LONG}. ${LONG}.` : "Does one small thing.",
    author: "Someone",
    homepage: "https://example.org/plugins/fake",
    provides: n % 2 === 0 ? ["events", "metadata", "routes", "tasks", "ui"] : ["events", "metadata", "routes", "tasks"],
    state,
    capabilities: caps(n),
    granted: { network: [], storage: false, events: ["item_added"], routes: false, ui: false, scripts: false },
    error: n % 5 === 1 ? `task failed: ${"connection refused (os error 111) ".repeat(20)}` : state === "misconfigured" ? "count: 50 is greater than the maximum of 10" : null,
    file: `fake_${n}_${"very_long_file_name_".repeat(n === 0 ? 6 : 1)}.wasm`,
    size: 123_456 + n,
    installedAt: Date.now() - 86_400_000 * 30,
    updatedAt: Date.now() - 3_600_000,
    tasks: [
      { name: "sync", title: n === 0 ? `${LONG} task` : "Sync", intervalMinutes: 1440, lastRunAt: Date.now() - 120_000 },
      { name: "test", title: "Send a test message", intervalMinutes: null, lastRunAt: null },
    ],
    routes: routes(n),
    ui: ui(n),
    hasSettings: false,
  };
}
const crowded = (allowScripts = false) => ({
  enabled: true,
  allowScripts,
  directory: `/config/data/${"deeply/nested/".repeat(8)}plugins`,
  plugins: Array.from({ length: 24 }, (_, n) => fakePlugin(n)),
  broken: [
    { file: `old_${"really_long_name_".repeat(6)}.wasm`, error: "not a WebAssembly component: ".repeat(10) },
    { file: "notes.wasm", error: "magic header not detected" },
  ],
});

test("plugins turned off say how to turn them on", async ({ page }, info) => {
  const errors = trackErrors(page);
  await signIn(page);
  await page.route("**/api/v1/plugins", (route) => route.fulfill({ json: { enabled: false, directory: null, plugins: [], broken: [] } }));
  await page.goto("/admin/plugins");
  await expect(page.getByRole("heading", { name: "Plugins are turned off" })).toBeVisible();
  await expect(page.getByRole("button", { name: "Install plugin" })).toHaveCount(0);
  await expect(page.getByText("Run plugins", { exact: true })).toBeVisible();
  await audit(page, "plugins-disabled", info.project.name);
  expect(errors).toEqual([]);
});

/** Signed in, with the server's plugin list replaced by the crowded one. */
async function crowdedPlugins(page: Page, allowScripts = false) {
  await signIn(page);
  await page.route("**/api/v1/plugins", (route) => (route.request().method() === "GET" ? route.fulfill({ json: crowded(allowScripts) }) : route.continue()));
  await page.route("**/api/v1/plugins/fake_0", (route) => route.fulfill({ json: fakePlugin(0) }));
}

// One screen per test: each has its own audit (axe and a full-page screenshot of 24 rows),
// and three of them in one test left no room in the test's time limit on a small machine.
test("a crowded plugins list fits every screen", async ({ page }, info) => {
  const errors = trackErrors(page);
  await crowdedPlugins(page);
  await page.goto("/admin/plugins");
  await expect(page.getByRole("list", { name: "Installed plugins" }).getByRole("listitem")).toHaveCount(24);
  await expect(page.getByRole("heading", { name: "Files that couldn't be loaded" })).toBeVisible();
  await expect(page.getByText("Needs approval").first()).toBeVisible();
  await expect(page.getByText("Needs settings").first()).toBeVisible();
  await audit(page, "plugins-crowded", info.project.name);
  expect(errors).toEqual([]);
});

test("approving a plugin marks what's new since it was approved", async ({ page }, info) => {
  const errors = trackErrors(page);
  await crowdedPlugins(page);
  await page.goto("/admin/plugins");
  await page.getByRole("button", { name: "Review and approve" }).first().click();
  const dialog = page.getByRole("dialog", { name: /^Approve Fake plugin 2/ });
  await expect(dialog).toContainText("Contact these sites:");
  await expect(dialog.getByText("New", { exact: true }).first()).toBeVisible();
  // Approved before: item_added. New: the hosts, storage, item_played, answering requests.
  await expect(dialog.getByText("New titles are added", { exact: true })).toBeVisible();
  await expect(dialog.getByRole("listitem").filter({ hasText: /^Someone finishes watching/ })).toContainText("New");
  const answering = dialog.getByRole("listitem").filter({ hasText: /^Answer requests from people signed in/ });
  await expect(answering).toContainText("New");
  await expect(answering).toContainText("GET /search");
  await expect(answering).toContainText("Anyone signed in");
  await expect(answering).toContainText("GET, POST, PUT, PATCH, DELETE /requests/*");
  await expect(answering).toContainText("Only roles that can “Manage users”");
  // Adding to the app and scripts: new too, and scripts behind the warning.
  const adds = dialog.getByRole("listitem").filter({ hasText: /^Add to the app, for people signed in/ });
  await expect(adds).toContainText("New");
  await expect(adds).toContainText("Results in search, under “Fake results”");
  await expect(adds).toContainText("A page, “Requests”");
  const scripts = dialog.getByRole("listitem").filter({ hasText: /^Run its own scripts inside the app/ });
  await expect(scripts).toContainText("New");
  await expect(scripts).toContainText("GET /search");
  await expect(dialog).toContainText("Its scripts run with full access");
  await expect(dialog).toContainText("Fake plugin 2's scripts run inside the app for everyone who signs in");
  await expect(dialog).toContainText("Scripts are turned off on this server, so these won't be loaded until you turn on “Allow plugin scripts” in Plugin settings.");
  await audit(page, "plugins-review", info.project.name);
  // The way to the setting closes the dialog and points at the setting on this page.
  await dialog.getByRole("link", { name: "Open Plugin settings" }).click();
  await expect(dialog).toBeHidden();
  await expect(page).toHaveURL(/\/admin\/plugins\?field=plugins\.allow_scripts$/);
  await expect(page.locator("#setting-plugins\\.allow_scripts")).toContainText("Allow plugin scripts");
  expect(errors).toEqual([]);
});

test("with plugin scripts allowed, the warning stays and the setting isn't mentioned", async ({ page }) => {
  const errors = trackErrors(page);
  await crowdedPlugins(page, true);
  await page.goto("/admin/plugins");
  await page.getByRole("button", { name: "Review and approve" }).first().click();
  const dialog = page.getByRole("dialog", { name: /^Approve Fake plugin 2/ });
  await expect(dialog).toContainText("Its scripts run with full access");
  await expect(dialog.getByText("Scripts are turned off on this server", { exact: false })).toHaveCount(0);
  await expect(dialog.getByRole("link", { name: "Open Plugin settings" })).toHaveCount(0);
  await page.keyboard.press("Escape");
  await expect(dialog).toBeHidden();
  expect(errors).toEqual([]);
});

test("a plugin page with long names fits every screen", async ({ page }, info) => {
  const errors = trackErrors(page);
  await crowdedPlugins(page);
  await page.goto("/admin/plugins/fake_0");
  await expect(page.getByRole("heading", { level: 1, name: LONG })).toBeVisible();
  await expect(page.getByText("Contact any site")).toBeVisible();
  await expect(page.getByText("Answer requests from people signed in to this server, at these addresses:")).toBeVisible();
  await expect(page.getByText("Results in search, under “Results from a service with a long name”")).toBeVisible();
  await expect(page.getByText("Its scripts run with full access")).toBeVisible();
  await expect(page.getByText("Every day · Last started 2 minutes ago")).toBeVisible();
  await expect(page.getByText("Only when started here · Hasn't run yet")).toBeVisible();
  await audit(page, "plugin-long", info.project.name);
  expect(errors).toEqual([]);
});

test("plugin problems are said in plain words and link to the plugin", async ({ page }) => {
  const errors = trackErrors(page);
  await signIn(page);
  await page.route("**/api/v1/system/problems", (route) =>
    route.fulfill({
      json: [
        { code: "plugin_stopped", severity: "warning", params: { plugin: "Probe", pluginId: "probe" }, detail: "wasm trap: unreachable" },
        { code: "plugin_needs_approval", severity: "warning", params: { plugin: "Webhook", pluginId: "webhook" } },
        { code: "plugin_file_invalid", severity: "warning", params: { file: "notes.wasm" }, detail: "magic header not detected" },
        { code: "plugins_unavailable", severity: "error", params: { path: "/data/plugins" }, detail: "permission denied" },
      ],
    }),
  );
  await page.goto("/admin/general");
  await page.getByRole("button", { name: "4 server problems" }).click();
  const panel = page.getByRole("dialog", { name: "Server problems" });
  await expect(panel).toContainText("Probe crashed 3 times in a row, so it was turned off.");
  await expect(panel).toContainText("Webhook asks for more than you approved");
  await expect(panel).toContainText("notes.wasm in the plugins folder isn't a plugin this server can run.");
  await expect(panel).toContainText("their folder /data/plugins can't be used");
  await expect(panel.getByRole("link", { name: "Go to the plugin" })).toHaveAttribute("href", "/admin/plugins/probe");
  await expect(panel.getByRole("link", { name: "Review it" })).toHaveAttribute("href", "/admin/plugins/webhook");
  await expect(panel.getByRole("link", { name: "Go to plugins" }).first()).toHaveAttribute("href", "/admin/plugins");
  expect(errors).toEqual([]);
});
