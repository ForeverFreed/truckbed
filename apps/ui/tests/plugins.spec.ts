import { expect, type Page } from "@playwright/test";
import { signIn } from "./fixtures";
import { auditPlugin, trackPluginErrors } from "./plugins";
import { test } from "./test";

/**
 * Server → Plugins (DESIGN.md §11.2) with the server's answers replaced, at every tier: plugins
 * turned off, a crowded list, the approval dialog's changes since the last approval, a plugin
 * page with long names, and plugin problems. They don't depend on (or change) what's installed.
 * The real probe plugin's flow is in plugins.alone.spec.ts.
 */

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
  const errors = trackPluginErrors(page);
  await signIn(page);
  await page.route("**/api/v1/plugins", (route) => route.fulfill({ json: { enabled: false, directory: null, plugins: [], broken: [] } }));
  await page.goto("/admin/plugins");
  await expect(page.getByRole("heading", { name: "Plugins are turned off" })).toBeVisible();
  await expect(page.getByRole("button", { name: "Install plugin" })).toHaveCount(0);
  await expect(page.getByText("Run plugins", { exact: true })).toBeVisible();
  await auditPlugin(page, "plugins-disabled", info.project.name);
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
  const errors = trackPluginErrors(page);
  await crowdedPlugins(page);
  await page.goto("/admin/plugins");
  await expect(page.getByRole("list", { name: "Installed plugins" }).getByRole("listitem")).toHaveCount(24);
  await expect(page.getByRole("heading", { name: "Files that couldn't be loaded" })).toBeVisible();
  await expect(page.getByText("Needs approval").first()).toBeVisible();
  await expect(page.getByText("Needs settings").first()).toBeVisible();
  await auditPlugin(page, "plugins-crowded", info.project.name);
  expect(errors).toEqual([]);
});

test("approving a plugin marks what's new since it was approved", async ({ page }, info) => {
  const errors = trackPluginErrors(page);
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
  await auditPlugin(page, "plugins-review", info.project.name);
  // The way to the setting closes the dialog and points at the setting on this page.
  await dialog.getByRole("link", { name: "Open Plugin settings" }).click();
  await expect(dialog).toBeHidden();
  await expect(page).toHaveURL(/\/admin\/plugins\?field=plugins\.allow_scripts$/);
  await expect(page.locator("#setting-plugins\\.allow_scripts")).toContainText("Allow plugin scripts");
  expect(errors).toEqual([]);
});

test("with plugin scripts allowed, the warning stays and the setting isn't mentioned", async ({ page }) => {
  const errors = trackPluginErrors(page);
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
  const errors = trackPluginErrors(page);
  await crowdedPlugins(page);
  await page.goto("/admin/plugins/fake_0");
  await expect(page.getByRole("heading", { level: 1, name: LONG })).toBeVisible();
  await expect(page.getByText("Contact any site")).toBeVisible();
  await expect(page.getByText("Answer requests from people signed in to this server, at these addresses:")).toBeVisible();
  await expect(page.getByText("Results in search, under “Results from a service with a long name”")).toBeVisible();
  await expect(page.getByText("Its scripts run with full access")).toBeVisible();
  await expect(page.getByText("Every day · Last started 2 minutes ago")).toBeVisible();
  await expect(page.getByText("Only when started here · Hasn't run yet")).toBeVisible();
  await auditPlugin(page, "plugin-long", info.project.name);
  expect(errors).toEqual([]);
});

test("plugin problems are said in plain words and link to the plugin", async ({ page }) => {
  const errors = trackPluginErrors(page);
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
  // An icon-and-count button: its name is also its tooltip.
  const trigger = page.getByRole("button", { name: "4 server problems" });
  await trigger.focus();
  await expect(page.getByRole("tooltip", { name: "4 server problems" })).toBeVisible();
  await trigger.click();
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
