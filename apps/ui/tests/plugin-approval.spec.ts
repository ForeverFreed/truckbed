import { readFile } from "node:fs/promises";
import path from "node:path";
import { expect, type Page } from "@playwright/test";
import { signIn } from "./fixtures";
import { hold, refuse } from "./hold";
import { test } from "./test";

/**
 * Approving a plugin (DESIGN.md §11.2): everything it asks for is said in words, and what became
 * of turning it on is said even after the page was left. The plugin is made up here.
 */

const plugin = (events: string[]) => ({
  id: "listener",
  name: "Listener",
  version: "1.0.0",
  description: "Listens.",
  author: "Someone",
  homepage: null,
  provides: ["events"],
  state: "disabled",
  capabilities: { network: [], storage: false, events, routes: false, ui: false, scripts: false },
  granted: { network: [], storage: false, events: [], routes: false, ui: false, scripts: false },
  error: null,
  file: "listener.wasm",
  size: 1000,
  installedAt: Date.now(),
  updatedAt: Date.now(),
  tasks: [],
  routes: [],
  ui: { slots: [], pages: [], scripts: [] },
  hasSettings: false,
});

/** Signed in at the plugins page, with one plugin that asks for `events`, and its approval open. */
async function openApproval(page: Page, events: string[]) {
  await signIn(page);
  await page.route("**/api/v1/plugins", (route) =>
    route.fulfill({ json: { enabled: true, allowScripts: false, directory: "/config/data/plugins", plugins: [plugin(events)], broken: [] } }),
  );
  await page.goto("/admin/plugins");
  await page.getByRole("button", { name: "Turn on" }).click();
  const dialog = page.getByRole("dialog", { name: /Listener/ });
  await expect(dialog).toBeVisible();
  return dialog;
}

/** The kinds a plugin can ask for, from the server's own list. */
async function eventKinds(testDir: string) {
  const source = await readFile(path.join(testDir, "../../../crates/plugin-host/src/manifest.rs"), "utf8");
  const list = /EVENT_KINDS: &\[&str\] = &\[([^\]]*)\]/.exec(source)?.[1] ?? "";
  return Array.from(list.matchAll(/"(\w+)"/g), (m) => m[1]!);
}

test("every event a plugin can ask for is named in words", async ({ page }, info) => {
  const kinds = await eventKinds(info.project.testDir);
  expect(kinds.length, "kinds found in the server's list").toBeGreaterThan(20);
  const dialog = await openApproval(page, kinds);
  await expect(dialog.getByText("Someone creates their own account", { exact: true })).toBeVisible();
  await expect(dialog.getByText("Someone gets a message while they watch", { exact: true })).toBeVisible();
  // What an unknown kind looks like: its raw name.
  await expect(dialog.getByText(/^Server event/)).toHaveCount(0);
});

test("an event kind the app doesn't know is shown by its name", async ({ page }) => {
  const dialog = await openApproval(page, ["moon_landed"]);
  await expect(dialog.getByText("Server event \u201cmoon_landed\u201d", { exact: true })).toBeVisible();
});

test("turning a plugin on that fails after the page was left is said", async ({ page }) => {
  const dialog = await openApproval(page, ["item_added"]);
  const enable = await hold(page, "**/api/v1/plugins/listener/enable", "POST");
  await dialog.getByRole("button", { name: /^(Approve|Turn on)/ }).click();
  await expect.poll(() => enable.asked.length).toBe(1);
  await dialog.getByRole("button", { name: "Cancel" }).click();
  await expect(dialog).toBeHidden();
  await page.getByRole("navigation", { name: "Main" }).getByRole("link", { name: "Home", exact: true }).click();
  await expect(page.getByRole("main").getByRole("heading", { level: 1, name: "Home" })).toBeVisible();
  enable.release(refuse(500, "internal", "disk on fire"));
  await expect(page.getByRole("region", { name: /^Notifications/ }).getByRole("listitem").filter({ hasText: "The server ran into a problem." })).toBeVisible();
});

test("a plugin that asks for more meanwhile keeps its approval open and says so", async ({ page }) => {
  const dialog = await openApproval(page, ["item_added"]);
  await page.route("**/api/v1/plugins/listener/enable", refuse(409, "capabilities_changed", "it asks for more"));
  await dialog.getByRole("button", { name: /^(Approve|Turn on)/ }).click();
  await expect(dialog.getByRole("alert")).toContainText("Listener");
  // Opened again, the message is gone.
  await dialog.getByRole("button", { name: "Cancel" }).click();
  await expect(dialog).toBeHidden();
  await page.getByRole("button", { name: "Turn on" }).click();
  await expect(dialog).toBeVisible();
  await expect(dialog.getByRole("alert")).toHaveCount(0);
});
