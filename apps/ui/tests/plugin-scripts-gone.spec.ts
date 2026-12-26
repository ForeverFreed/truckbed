import { expect, type Page } from "@playwright/test";
import { hold } from "./hold";
import { extensions, fake, ID } from "./plugin-pages";
import { test } from "./test";
import { idle, settled } from "./wait";

/**
 * Plugin scripts whose loader is gone after a server update (docs/plugins.md, Scripts; DESIGN.md §9,
 * part of the shell missing): a toast says so once and offers Reload, the app works without them, and
 * the next change of the list tries again. The list and the scripts are faked (`plugin-pages.ts`).
 */

const LOADER = "**/assets/scripts-*.js";
const message = (page: Page) => page.getByRole("region", { name: /^Notifications/ }).getByRole("listitem").filter({ hasText: "TruckBed needs a reload" });
/** The scripts that ran, in order. */
const ran = (page: Page) => page.evaluate(() => (window as Window & { __order?: string[] }).__order ?? []);

/** Server → Plugins with nothing installed, with `scripts` listed and their loader gone. */
async function open(page: Page, scripts: string[]) {
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(e.message));
  const state = await fake(page, scripts.map((route) => ({ route })));
  const none = { enabled: true, allowScripts: true, directory: "/plugins", plugins: [], broken: [] };
  await page.route("**/api/v1/plugins", (route) => (route.request().method() === "GET" ? route.fulfill({ json: none }) : route.continue()));
  await page.route("**/api/v1/plugins/rescan", (route) => route.fulfill({ json: none }));
  const loader = await hold(page, LOADER);
  loader.release((route) => route.fulfill({ status: 404, contentType: "text/plain", body: "Not found" }));
  await page.goto("/admin/plugins");
  const rescan = page.getByRole("button", { name: "Rescan folder" });
  await expect(rescan).toBeVisible();
  return {
    errors,
    loader,
    /** The server lists `next` from here on, and the page asks for the list again. */
    listChanges: async (next: string[]) => {
      state.extensions = extensions(next.map((route) => ({ route })));
      const asked = page.waitForResponse((r) => new URL(r.url()).pathname === "/api/v1/ui/extensions");
      await rescan.click();
      expect((await asked).status()).toBe(200);
      await settled(page);
    },
  };
}

test("a toast says so and offers Reload, which brings the scripts back", async ({ page }) => {
  const { errors, loader } = await open(page, ["/a.js"]);
  await expect(message(page)).toBeVisible();
  expect(loader.asked.length).toBeGreaterThan(0);
  await expect(page.getByRole("alert").filter({ hasText: /\S/ })).toHaveCount(0);
  expect(await ran(page)).toEqual([]);
  expect(errors, "rejections nothing handled").toEqual([]);

  await page.unroute(LOADER);
  const reloaded = page.waitForEvent("load");
  await message(page).getByRole("button", { name: "Reload" }).click();
  await reloaded;
  await expect.poll(() => ran(page)).toEqual([`${ID}/a.js`]);
  await expect(message(page)).toHaveCount(0);
});

test("a change of the list tries again, and says nothing more when that fails too", async ({ page }) => {
  const { errors, loader, listChanges } = await open(page, ["/a.js"]);
  await message(page).getByRole("button", { name: "Dismiss" }).click();
  await expect(message(page)).toHaveCount(0);

  const before = loader.asked.length;
  await listChanges(["/a.js", "/b.js"]);
  await expect.poll(() => loader.asked.length, "the loader is asked for again").toBeGreaterThan(before);
  await idle(page);
  await expect(message(page)).toHaveCount(0);

  await page.unroute(LOADER);
  await listChanges(["/b.js"]);
  await expect.poll(() => ran(page)).toEqual([`${ID}/b.js`]);
  await expect(message(page)).toHaveCount(0);
  expect(errors, "rejections nothing handled").toEqual([]);
});

test("a list without scripts asks for nothing after a loader that was gone", async ({ page }) => {
  const { errors, loader, listChanges } = await open(page, ["/a.js"]);
  await expect(message(page)).toBeVisible();
  const before = loader.asked.length;
  await listChanges([]);
  await idle(page);
  expect(loader.asked).toHaveLength(before);
  expect(errors, "rejections nothing handled").toEqual([]);
});
