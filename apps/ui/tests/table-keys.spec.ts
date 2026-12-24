import { expect, test, type Page, type TestInfo } from "@playwright/test";
import { audit, signIn, signInAs } from "./fixtures";
import { settled } from "./wait";

/**
 * Tables by keyboard, remote, touch and screen reader (DESIGN.md §6.4, §10): the list view's
 * checkboxes, what a row that opens a page is to assistive tech, a column's width without a
 * drag, and a header that stays over its columns.
 */

/** The Catalog library (260 titles) in the list view, as a viewer of the test's own. */
async function openList(page: Page, info: TestInfo, user: string) {
  await signInAs(page, `${user}-${info.project.name}-${info.repeatEachIndex}`);
  const libs = (await (await page.request.get("/api/v1/libraries")).json()) as { id: number; name: string }[];
  await page.goto(`/library/${libs.find((l) => l.name === "Catalog")!.id}?view=list&sort=title&order=asc`);
  const table = page.getByRole("grid", { name: "Titles" });
  const rows = table.locator("[role=row][aria-rowindex]");
  await expect(rows.first()).toContainText("Amber");
  await settled(page);
  return { table, rows, bar: page.getByRole("region", { name: "Selection" }) };
}

const coarse = (page: Page) => page.evaluate(() => matchMedia("(pointer: coarse)").matches);

test("a first row is selected with Space, or with arrows and Enter alone", async ({ page }, info) => {
  const { rows, bar } = await openList(page, info, "table-select");
  // Without the letter keys: they can be off, and a remote has none.
  const prefs = (await (await page.request.get("/api/v1/me/preferences")).json()) as object;
  expect((await page.request.put("/api/v1/me/preferences", { data: { ...prefs, keyboardShortcuts: false } })).ok()).toBe(true);
  await page.reload();
  await expect(rows.first()).toBeVisible();
  await settled(page);
  const url = page.url();

  await rows.first().focus();
  await page.keyboard.press("Space");
  await expect(rows.first()).toHaveAttribute("aria-selected", "true");
  await expect(bar).toContainText("1 selected");
  await page.keyboard.press("Escape");
  await expect(rows.first()).toHaveAttribute("aria-selected", "false");

  // Left from the row is its checkbox, named after the title; Enter checks it and opens nothing.
  await rows.first().focus();
  await page.keyboard.press("ArrowLeft");
  const first = rows.first().getByRole("checkbox", { name: /^Select Amber/ });
  await expect(first).toBeFocused();
  await expect(first).not.toBeChecked();
  await page.keyboard.press("Enter");
  await expect(first).toBeChecked();
  await expect(rows.first()).toHaveAttribute("aria-selected", "true");
  // Down goes on to the next row's checkbox, Right back to the row, where Enter selects too.
  await page.keyboard.press("ArrowDown");
  const second = rows.nth(1).getByRole("checkbox");
  await expect(second).toBeFocused();
  await page.keyboard.press("Space");
  await expect(second).toBeChecked();
  await expect(bar).toContainText("2 selected");
  await page.keyboard.press("ArrowRight");
  await expect(rows.nth(1)).toBeFocused();
  await page.keyboard.press("Enter");
  await expect(second).not.toBeChecked();
  expect(page.url(), "nothing opened").toBe(url);
  await audit(page, "list view with a selection");

  // With nothing selected, Enter on a row opens it.
  await page.keyboard.press("Escape");
  await expect(bar).toHaveCount(0);
  await rows.first().focus();
  await page.keyboard.press("Enter");
  await expect(page).toHaveURL(/\/item\/\d+$/);
});

test("the whole leading cell of a row is its checkbox", async ({ page }, info) => {
  const { table, rows, bar } = await openList(page, info, "table-cell");
  const url = page.url();
  const box = (await rows.first().getByRole("checkbox").boundingBox())!;
  const row = (await rows.first().boundingBox())!;
  const cell = (await table.getByRole("columnheader").first().boundingBox())!;
  expect(box.x).toBeCloseTo(row.x, 0);
  expect(box.width).toBeGreaterThanOrEqual(cell.width - 0.5);
  expect(box.height, "the row's height, but for its divider").toBeGreaterThanOrEqual(row.height - 1.5);
  if (await coarse(page)) {
    expect(box.width).toBeGreaterThanOrEqual(43.5);
    expect(box.height).toBeGreaterThanOrEqual(43.5);
  }
  // The cell's corner, well clear of the 20px box drawn in it.
  if (info.project.use.hasTouch) await page.touchscreen.tap(box.x + 3, box.y + 3);
  else await page.mouse.click(box.x + 3, box.y + 3);
  await expect(bar).toContainText("1 selected");
  await expect(rows.first().getByRole("checkbox")).toBeChecked();
  expect(page.url(), "nothing opened").toBe(url);
  // A range, with Shift.
  await rows.nth(3).getByRole("checkbox").click({ modifiers: ["Shift"] });
  await expect(bar).toContainText("4 selected");
});

test("a row that opens a page holds a link saying so; the row stays the tab stop", async ({ page }) => {
  await signIn(page);
  // One account of the many the other tests make: the table only draws the rows near the window.
  await page.route("**/api/v1/statistics/users*", async (route) => {
    const answer = await route.fetch();
    expect(answer.ok(), "statistics").toBe(true);
    const totals = (await answer.json()) as { users: { displayName: string }[] };
    await route.fulfill({ response: answer, json: { ...totals, users: totals.users.filter((u) => u.displayName === "E2E Admin") } });
  });
  await page.goto("/admin/statistics");
  const table = page.getByRole("table", { name: "Users" });
  const row = table.getByRole("row").filter({ hasText: "E2E Admin" });
  const link = row.getByRole("link", { name: "E2E Admin", exact: true });
  await expect(link).toHaveAttribute("href", /^\/admin\/statistics\/\d+/);
  await audit(page, "a table whose rows open a page");
  if (await coarse(page)) expect((await link.boundingBox())!.height).toBeGreaterThanOrEqual(43.5);
  await row.focus();
  await page.keyboard.press("Tab");
  expect(await row.evaluate((el) => el.contains(document.activeElement)), "Tab goes on past the row").toBe(false);
  await row.focus();
  await page.keyboard.press("Enter");
  await expect(page).toHaveURL(/\/admin\/statistics\/\d+/);
  await page.goBack();
  // What a screen reader's activation comes down to: a click on the link.
  await link.click();
  await expect(page).toHaveURL(/\/admin\/statistics\/\d+/);
  await page.goBack();
  await expect(link, "one step back").toBeVisible();
});

test("a title's link in the list view selects while something is selected, and arrows go on from it", async ({ page }, info) => {
  const { rows, bar } = await openList(page, info, "table-link");
  const url = page.url();
  await rows.first().focus();
  await page.keyboard.press("Space");
  await rows.nth(1).getByRole("link", { name: /^Amber/ }).click();
  await expect(bar).toContainText("2 selected");
  await page.keyboard.press("ArrowDown");
  await expect(rows.nth(2)).toBeFocused();
  expect(page.url(), "nothing opened").toBe(url);
  // Ctrl+click is the browser's: the title in a tab of its own, and nothing here.
  const opened = page.context().waitForEvent("page");
  await rows.nth(3).getByRole("link").click({ modifiers: ["Control"] });
  await expect(await opened).toHaveURL(/\/item\/\d+$/);
  await expect(bar).toContainText("2 selected");
  expect(page.url()).toBe(url);
});

test("rows that do nothing are no tab stops and don't look like they open", async ({ page }) => {
  await signIn(page);
  const entry = (id: number) => ({ id, at: Date.now(), action: "save", username: "sam", changes: [{ section: "scan", key: "interval", from: null, to: id }] });
  await page.route("**/api/v1/settings/audit*", (route) => route.fulfill({ json: [entry(2), entry(1)] }));
  await page.goto("/admin/about");
  const rows = page.getByRole("table", { name: "Settings history" }).locator("[role=row][aria-rowindex]");
  await expect(rows).toHaveCount(2);
  await settled(page);
  for (const row of await rows.all()) {
    expect(await row.evaluate((el) => (el as HTMLElement).tabIndex)).toBe(-1);
    await expect(row.getByRole("link")).toHaveCount(0);
    await row.hover();
    expect(await row.evaluate((el) => { const s = getComputedStyle(el); return [s.cursor, s.backgroundColor]; })).toEqual(["auto", "rgba(0, 0, 0, 0)"]);
  }
});

test("a header control scrolled into view takes the columns under it along", async ({ page }, info) => {
  // Narrow enough at every tier for the columns not to fit.
  await page.setViewportSize({ width: Math.min(900, page.viewportSize()!.width), height: 800 });
  const { table, rows } = await openList(page, info, "table-sideways");
  // Where the headings are, against the cells under them, and how far the table is scrolled.
  const columns = async () => {
    const heads = await table.getByRole("columnheader").evaluateAll((els) => els.map((el) => Math.round(el.getBoundingClientRect().left)));
    const cells = await rows.first().getByRole("gridcell").evaluateAll((els) => els.map((el) => Math.round(el.getBoundingClientRect().left)));
    return { apart: heads.map((x, i) => x - cells[i]!), first: heads[0]! };
  };
  const start = await columns();
  expect(start.apart.every((d) => d === 0), JSON.stringify(start)).toBe(true);
  // The columns menu is the last control: focusing it scrolls the header as Tab would.
  const last = table.getByRole("button", { name: "Columns" });
  await last.focus();
  // All of it but the edge of a fingertip-sized button, which is wider than its cell.
  await expect(last).toBeInViewport({ ratio: 0.95 });
  await expect.poll(async () => (await columns()).first).toBeLessThan(start.first);
  await expect.poll(async () => (await columns()).apart.filter((d) => d !== 0), "headings away from their columns").toEqual([]);
  // And the other way: scrolling the rows takes the header along.
  await rows.first().evaluate((el) => (el.parentElement!.parentElement!.scrollLeft = 0));
  await expect.poll(columns).toEqual(start);
});

test("a column's width is set by clicks alone, from the columns menu", async ({ page }, info) => {
  const { table } = await openList(page, info, "table-widths");
  // Behind the open dialog the table is hidden from assistive tech, but still drawn.
  const heading = page.locator("[role=columnheader]").filter({ hasText: "Year" });
  const width = async () => Math.round((await heading.boundingBox())!.width);
  const before = await width();
  await table.getByRole("button", { name: "Columns" }).click();
  // On a phone the menu is a sheet of buttons.
  await page.getByRole("menuitem", { name: "Column widths…" }).or(page.getByRole("dialog").getByRole("button", { name: "Column widths…" })).click();
  const dialog = page.getByRole("dialog", { name: "Column widths" });
  const wider = dialog.getByRole("button", { name: "Make Year wider" });
  const narrower = dialog.getByRole("button", { name: "Make Year narrower" });
  await expect(wider).toHaveAccessibleDescription(`${before} px`);
  await wider.click();
  await wider.click();
  await expect(wider).toHaveAccessibleDescription(`${before + 80} px`);
  await audit(page, "column widths dialog");
  expect(await width()).toBe(before + 80);
  // By a remote's keys, down to the narrowest; the button stays there to go back from.
  await narrower.focus();
  for (let i = 0; i < 4; i++) await page.keyboard.press("Enter");
  await expect(narrower).toHaveAttribute("aria-disabled", "true");
  await expect(narrower).toBeFocused();
  const least = await width();
  expect(least).toBeLessThan(before);
  await page.keyboard.press("Escape");
  await expect(dialog).toHaveCount(0);
  await expect(table.getByRole("button", { name: "Columns" })).toBeFocused();
  // Remembered on this device.
  await page.reload();
  await expect.poll(width).toBe(least);
});
