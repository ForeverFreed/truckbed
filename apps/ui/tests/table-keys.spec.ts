import { expect, test, type Page, type TestInfo } from "@playwright/test";
import { audit, signInAs } from "./fixtures";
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
