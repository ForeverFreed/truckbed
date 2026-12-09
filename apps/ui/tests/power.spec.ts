import AxeBuilder from "@axe-core/playwright";
import { expect, test, type Page } from "@playwright/test";
import { WCAG_TAGS } from "./axe";

/**
 * The power-user layer (DESIGN.md §10): the command palette, global
 * shortcuts and the cheat sheet. Keyboard features, so they run on the desktop tiers.
 */

async function signIn(page: Page) {
  const res = await page.request.post("/api/v1/auth/login", {
    data: { username: process.env.E2E_USER, password: process.env.E2E_PASSWORD, client: "playwright" },
  });
  expect(res.ok()).toBeTruthy();
}

async function libraryPath(page: Page, name: string) {
  const libs = (await (await page.request.get("/api/v1/libraries")).json()) as { id: number; name: string }[];
  const lib = libs.find((l) => l.name === name);
  expect(lib, `${name} library (dev/scripts/ui-e2e.sh)`).toBeTruthy();
  return `/library/${lib!.id}`;
}

/** Wait for the shell (and its keyboard handler) before pressing keys. */
async function ready(page: Page) {
  await expect(page.locator("main#main")).toBeVisible();
  await page.locator("main#main").focus();
}

test.beforeEach(({ page }, info) => {
  test.skip(page.viewportSize()!.width < 900 || info.project.name === "md", "keyboard features: lg and tv tiers");
});

test("the palette finds a title, opens it, and Back returns to where it was opened", async ({ page }) => {
  await signIn(page);
  await page.goto("/libraries");
  await ready(page);
  await page.keyboard.press("Control+k");
  const palette = page.getByRole("dialog", { name: "Command palette" });
  await expect(palette).toBeVisible();
  const input = palette.getByRole("combobox");
  await expect(input).toBeFocused();
  await input.pressSequentially("subtitle test", { delay: 30 });
  const option = palette.getByRole("option", { name: /Subtitle Test/ });
  await expect(option).toBeVisible();
  await expect(palette.getByRole("option").first()).toHaveAttribute("aria-selected", "true");
  await page.keyboard.press("Enter");
  await expect(page).toHaveURL(/\/item\/\d+$/);
  await expect(palette).toBeHidden();
  await page.goBack();
  await expect(page).toHaveURL(/\/libraries$/);
  await expect(palette).toBeHidden();

  // Recent choices come first next time.
  await ready(page);
  await page.keyboard.press("Control+k");
  await expect(palette.getByText("Recent", { exact: true })).toBeVisible();
  await expect(palette.getByRole("option").first()).toContainText("Subtitle Test");
  await page.keyboard.press("Escape");
  await expect(palette).toBeHidden();
  // Esc leaves no stray history entry: one Back leaves the page.
  await page.goBack();
  await expect(page).not.toHaveURL(/\/libraries$/);
});

test("the palette reaches settings and actions, with their shortcuts shown", async ({ page }) => {
  await signIn(page);
  await page.goto("/");
  await ready(page);
  await page.keyboard.press("Control+k");
  const palette = page.getByRole("dialog", { name: "Command palette" });
  // Shortcut hints beside results.
  await expect(palette.getByRole("option", { name: /Home/ }).first()).toContainText("G H");
  // Shortcut hints are `--text-3` by design (DESIGN.md §6.6: the one allowed use, since the
  // action is reachable without them), so they're left out of the contrast check.
  const axe = await new AxeBuilder({ page }).include("[role=dialog]").exclude("[role=dialog] kbd").withTags(WCAG_TAGS).analyze();
  expect(axe.violations.map((v) => `${v.id}: ${v.help}`)).toEqual([]);

  // "Nothing matches" is said in a status region that is there before it has anything to say.
  const status = palette.locator("p[role=status]");
  await expect(status).toHaveCount(1);
  await expect(status).toBeEmpty();
  await palette.getByRole("combobox").pressSequentially("zzqxw", { delay: 30 });
  await expect(status).toHaveText("Nothing matches \u201czzqxw\u201d");
  await palette.getByRole("combobox").fill("");

  await palette.getByRole("combobox").pressSequentially("letter edges", { delay: 30 });
  await palette.getByRole("option", { name: /Letter edges/ }).click();
  await expect(page).toHaveURL(/\/settings\/subtitles\?field=subtitle-edge$/);
  await expect(page.locator("#setting-subtitle-edge")).toBeInViewport();

  // Admin actions: arrows move, Enter runs.
  await ready(page);
  await page.keyboard.press("Control+k");
  await palette.getByRole("combobox").pressSequentially("scan all", { delay: 30 });
  await expect(palette.getByRole("option", { name: "Scan all libraries" })).toHaveAttribute("aria-selected", "true");
  await page.keyboard.press("Enter");
  await expect(palette).toBeHidden();
  await expect(page.getByText("Scan started", { exact: true })).toBeVisible();
});

test("global shortcuts: ?, G then L, / and none while typing", async ({ page }) => {
  await signIn(page);
  await page.goto("/");
  await ready(page);
  await page.keyboard.press("Shift+?");
  const sheet = page.getByRole("dialog", { name: "Keyboard shortcuts" });
  await expect(sheet).toBeVisible();
  await expect(sheet.getByText("Go to libraries")).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(sheet).toBeHidden();

  await page.keyboard.press("g");
  await page.keyboard.press("l");
  await expect(page).toHaveURL(/\/libraries$/);

  // `/` focuses the page's own search field when it has one.
  await page.goto(await libraryPath(page, "Movies"));
  const filter = page.getByRole("searchbox", { name: "Filter Movies" });
  await expect(filter).toBeVisible();
  await ready(page);
  await page.keyboard.press("/");
  await expect(filter).toBeFocused();
  // Typing letters there types; it doesn't navigate.
  await page.keyboard.type("gl");
  await expect(filter).toHaveValue("gl");
  await expect(page).toHaveURL(/\/library\/\d+/);

  // Elsewhere `/` goes to Search.
  await page.goto("/libraries");
  await ready(page);
  await page.keyboard.press("/");
  await expect(page).toHaveURL(/\/search$/);
});

/** A user of its own per tier: these tests change watch state and smart views. */
async function signInAs(page: Page, name: string) {
  const admin = await page.request.post("/api/v1/auth/login", {
    data: { username: process.env.E2E_USER, password: process.env.E2E_PASSWORD, client: "playwright" },
  });
  expect(admin.ok()).toBeTruthy();
  const created = await page.request.post("/api/v1/users", { data: { username: name, password: process.env.E2E_PASSWORD } });
  expect([201, 409]).toContain(created.status());
  const res = await page.request.post("/api/v1/auth/login", { data: { username: name, password: process.env.E2E_PASSWORD, client: "playwright" } });
  expect(res.ok()).toBeTruthy();
}

test("multi-select: X, Shift+click, bulk mark watched, Esc", async ({ page }, info) => {
  await signInAs(page, `select-${info.project.name}`);
  await page.goto(await libraryPath(page, "Catalog"));
  const cards = page.locator("main a[href^='/item/'][aria-keyshortcuts]");
  await expect(cards.first()).toBeVisible();
  await cards.first().focus();
  await page.keyboard.press("x");
  const bar = page.getByRole("region", { name: "Selection" });
  await expect(bar).toContainText("1 selected");
  // While selecting, a click selects instead of opening; Shift extends a range.
  await cards.nth(3).click({ modifiers: ["Shift"] });
  await expect(bar).toContainText("4 selected");
  await expect(page).toHaveURL(/\/library\/\d+$/);
  await bar.getByRole("button", { name: "Mark watched" }).click();
  await expect(page.getByText("Marked 4 titles as watched", { exact: true })).toBeVisible();
  await expect(bar).toBeHidden();
  const lib = (await libraryPath(page, "Catalog")).split("/").pop();
  const watched = (await (await page.request.get(`/api/v1/libraries/${lib}/items/ids?played=true`)).json()) as { ids: number[] };
  expect(watched.ids).toHaveLength(4);

  // Ctrl+A selects the whole view; Esc leaves selection mode.
  await cards.first().focus();
  await page.keyboard.press("x");
  await page.keyboard.press("Control+a");
  await expect(bar).toContainText("260 selected");
  await bar.getByRole("button", { name: "Mark unwatched" }).click();
  await expect(page.getByText("Marked 260 titles as unwatched", { exact: true })).toBeVisible();
  await cards.first().focus();
  await page.keyboard.press("x");
  await expect(bar).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(bar).toBeHidden();
});

test("a bulk action that partly fails says so in the selection bar's status region", async ({ page }, info) => {
  await signInAs(page, `partial-${info.project.name}`);
  await page.goto(await libraryPath(page, "Catalog"));
  const cards = page.locator("main a[href^='/item/'][aria-keyshortcuts]");
  await expect(cards.first()).toBeVisible();
  const ids = await Promise.all([0, 1].map(async (i) => Number((await cards.nth(i).getAttribute("href"))!.split("/").pop())));
  // The server's answer is made up here: one title done, one failed.
  await page.route("**/api/v1/items/bulk/played", (route) =>
    route.fulfill({ json: { succeeded: [ids[0]], failed: [{ id: ids[1], code: "not_found", message: "gone" }] } }),
  );
  await cards.first().focus();
  await page.keyboard.press("x");
  const bar = page.getByRole("region", { name: "Selection" });
  await cards.nth(1).click({ modifiers: ["Shift"] });
  await expect(bar).toContainText("2 selected");
  const status = bar.locator("p[role=status]");
  await expect(status).toHaveCount(1);
  await expect(status).toBeEmpty();
  await bar.getByRole("button", { name: "Mark watched" }).click();
  await expect(status).toContainText("Done for 1 of 2. 1 failed and stay selected.");
  await expect(bar).toContainText("1 selected");
  await page.keyboard.press("Escape");
  await expect(bar).toBeHidden();
});

test("more filters narrow the library and save as a smart view in the sidebar", async ({ page }, info) => {
  await signInAs(page, `views-${info.project.name}`);
  const movies = await libraryPath(page, "Movies");
  await page.goto(movies);
  await page.getByRole("button", { name: "More filters" }).click();
  const panel = page.getByRole("region", { name: "More filters" });
  await panel.getByRole("button", { name: "Add rule" }).click();
  await panel.getByRole("textbox", { name: "Value" }).pressSequentially("pattern", { delay: 30 });
  await expect(page.getByText("2 items", { exact: true })).toBeVisible();
  await expect(page).toHaveURL(/where=/);
  // The rules live in the URL: a reload keeps them.
  await page.reload();
  await expect(page.getByText("2 items", { exact: true })).toBeVisible();

  await page.getByRole("button", { name: "Save view" }).click();
  const dialog = page.getByRole("dialog", { name: "Save this view" });
  // Enter pressed again while the save is under way doesn't save a second view.
  let creates = 0;
  let release = () => {};
  const held = new Promise<void>((resolve) => (release = resolve));
  await page.route("**/api/v1/me/views", async (route) => {
    if (route.request().method() !== "POST") return route.fallback();
    creates += 1;
    await held;
    await route.fallback();
  });
  const name = dialog.getByRole("textbox", { name: "Name" });
  await name.fill("Patterns");
  await name.press("Enter");
  await expect.poll(() => creates).toBe(1);
  await name.press("Enter");
  release();
  await expect(page.getByRole("heading", { level: 1, name: "Patterns" })).toBeVisible();
  expect(creates).toBe(1);
  await page.unroute("**/api/v1/me/views");
  const link = page.getByRole("navigation", { name: "Main" }).getByRole("link", { name: "Patterns" });
  await expect(link).toHaveAttribute("aria-current", "page");

  // From the library, the sidebar entry opens the view again.
  await page.goto(movies);
  await expect(page.getByText("4 items", { exact: true })).toBeVisible();
  await link.click();
  await expect(page.getByText("2 items", { exact: true })).toBeVisible();

  // Delete, with Undo.
  await page.getByRole("button", { name: "Actions for view Patterns" }).click();
  await page.getByRole("menuitem", { name: "Delete view" }).click();
  await expect(link).toBeHidden();
  await page.getByRole("button", { name: "Undo" }).click();
  await expect(link).toBeVisible();
  const views = (await (await page.request.get("/api/v1/me/views")).json()) as { id: number }[];
  for (const v of views) await page.request.delete(`/api/v1/me/views/${v.id}`);
});

test("the shortcut sheet lists the selection keys, and only keys that work while single-key shortcuts are off", async ({ page }, info) => {
  await signInAs(page, `sheet-${info.project.name}`);
  const setSingleKeys = async (on: boolean) => {
    const prefs = await page.request.get("/api/v1/me/preferences");
    expect(prefs.ok()).toBeTruthy();
    const saved = await page.request.put("/api/v1/me/preferences", { data: { ...((await prefs.json()) as object), keyboardShortcuts: on } });
    expect(saved.ok()).toBeTruthy();
  };
  const sheet = page.getByRole("dialog", { name: "Keyboard shortcuts" });
  const selection = sheet.getByRole("region", { name: "Selection" });
  const menuKeys = sheet.locator("dl > div").filter({ has: page.getByText("More actions", { exact: true }) }).locator("kbd");

  await setSingleKeys(true);
  await page.goto("/");
  await ready(page);
  await page.keyboard.press("Shift+?");
  // A dialog without a description isn't described by its title a second time.
  await expect(sheet).toHaveAccessibleDescription("");
  await expect(selection.locator("kbd")).toHaveText(["X", "Ctrl+A", "Esc"]);
  await expect(menuKeys).toHaveText([".", "Shift", "F10"]);
  await page.keyboard.press("Escape");
  await expect(sheet).toBeHidden();

  // Off: the sheet opens from My settings, and the keys that need the preference are gone.
  await setSingleKeys(false);
  await page.goto("/settings/display");
  await page.getByRole("button", { name: "Show keyboard shortcuts" }).click();
  await expect(sheet.getByText("Single-key shortcuts are off.")).toBeVisible();
  await expect(selection.locator("kbd")).toHaveText(["Ctrl+A", "Esc"]);
  await expect(menuKeys).toHaveText(["Shift", "F10"]);
  await expect(sheet.getByText("Mark watched or unwatched")).toHaveCount(0);
});
