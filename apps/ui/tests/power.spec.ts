import AxeBuilder from "@axe-core/playwright";
import { expect, test, type Page } from "@playwright/test";

/**
 * The power-user layer (DESIGN.md §10, PLAN.md Track D6): the command palette, global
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
  const axe = await new AxeBuilder({ page }).include("[role=dialog]").exclude("[role=dialog] kbd").withTags(["wcag2a", "wcag2aa", "wcag21a", "wcag21aa"]).analyze();
  expect(axe.violations.map((v) => `${v.id}: ${v.help}`)).toEqual([]);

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
  await expect(page.getByText("Scan started")).toBeVisible();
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
