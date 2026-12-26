import { expect, type Locator, type Page } from "@playwright/test";
import { NEEDS_FIXING, openServerPage, saveBar, withoutDescription } from "./settings";
import { test } from "./test";
import { idle } from "./wait";

/**
 * The sticky save bar never covers the control that has the focus, nor its error (DESIGN.md §13,
 * WCAG 2.4.11): not when it appears, when it grows, or when the focus moves to what it covers.
 * No setting is saved.
 */

const processor = (page: Page) => page.getByLabel("Conversions at once on the processor");
const card = (page: Page) => page.getByLabel("Conversions at once on the graphics card");
const height = (page: Page) => page.getByLabel("Highest quality");
const error = (page: Page) => page.getByText("Enter 1 or more.");

/** Low enough for the page to scroll, however many rows it has. */
test.beforeEach(({ page }) => page.setViewportSize({ width: page.viewportSize()!.width, height: 640 }));

async function boxOf(what: Locator) {
  const box = await what.boundingBox();
  expect(box, "on the page").not.toBeNull();
  return box!;
}

/** Px between what is above the save bar and the bar; negative where the bar covers it. */
async function gap(page: Page, what: Locator) {
  const box = await boxOf(what);
  return Math.round((await boxOf(saveBar(page))).y - box.y - box.height);
}

/** The control scrolled so that it ends `below` px under `line`; the focus stays where it is. */
async function endAt(what: Locator, line: number, below: number) {
  await what.evaluate((el, to) => window.scrollBy({ top: el.getBoundingClientRect().bottom - to, behavior: "instant" }), line + below);
  await idle(what.page());
  const box = await boxOf(what);
  expect(Math.abs(box.y + box.height - line - below), "px off where the control has to be").toBeLessThan(2);
}

const scrolled = (page: Page) => page.evaluate(() => Math.round(window.scrollY));

/** The nearest scroll leaves the control right above the bar: `--space-3` away, in 10-foot mode ×1.5. */
const NEAR = 20;

test("the field being edited stays above the save bar when it appears, when it grows, and on the way to the next field", async ({ page }, info) => {
  await openServerPage(page, "transcoding");
  // Where the bar is going to be.
  await processor(page).fill("3");
  const bar = await boxOf(saveBar(page));
  await processor(page).fill("4");
  await expect(saveBar(page)).toHaveCount(0);

  await card(page).focus();
  await endAt(card(page), bar.y + bar.height, -2);
  await page.keyboard.press("ControlOrMeta+a");
  await page.keyboard.press("0");
  await expect(saveBar(page)).toBeVisible();
  await expect.poll(() => gap(page, card(page)), { message: "after the bar appeared" }).toBeGreaterThanOrEqual(0);
  await idle(page);
  expect(await gap(page, card(page)), "no further than needed").toBeLessThanOrEqual(NEAR);

  const { height: before } = await boxOf(saveBar(page));
  await page.keyboard.press("Enter");
  await expect(error(page)).toBeVisible();
  expect((await boxOf(saveBar(page))).height - before, "px the bar grew").toBeGreaterThan(10);
  await expect(card(page)).toBeFocused();
  await expect.poll(() => gap(page, error(page)), { message: "the field's error, after the bar grew" }).toBeGreaterThanOrEqual(0);
  expect(await gap(page, card(page)), "the field, after the bar grew").toBeGreaterThan(0);

  // A remote goes on with its arrows.
  const key = info.project.name === "tv" ? "ArrowDown" : "Tab";
  const focused = page.locator("main form :focus");
  for (let stops = 0; stops < 6 && !(await height(page).evaluate((el) => el === document.activeElement)); stops++) {
    await page.keyboard.press(key);
    await idle(page);
    expect(await gap(page, focused), `after ${key} ${stops + 1}`).toBeGreaterThanOrEqual(0);
  }
  await expect(height(page)).toBeFocused();
});

for (const motion of ["reduce", "no-preference"] as const)
  test(`Tab to a field the bar hides scrolls it right above the bar (reduced motion: ${motion})`, async ({ page }, info) => {
    test.skip(info.project.name === "tv", "a remote has no Tab key");
    await page.emulateMedia({ reducedMotion: motion });
    await openServerPage(page, "transcoding");
    await processor(page).fill("3");
    // The last stop before the next field: the bar covers all of that field.
    await page.getByRole("button", { name: "Reset to default: Conversions at once on the processor" }).evaluate((el) => el.focus({ preventScroll: true }));
    const bar = await boxOf(saveBar(page));
    await endAt(card(page), bar.y, (await boxOf(card(page))).height + 4);
    const before = await scrolled(page);
    await page.keyboard.press("Tab");
    await expect(card(page)).toBeFocused();
    await expect.poll(() => gap(page, card(page))).toBeGreaterThanOrEqual(0);
    await idle(page);
    expect(await gap(page, card(page)), "no further than needed").toBeLessThanOrEqual(NEAR);
    expect(await scrolled(page), "the page went down").toBeGreaterThan(before);
  });

test("Tab to a list the bar half covers brings all of it above the bar", async ({ page }) => {
  await openServerPage(page, "networking");
  await page.getByLabel("Public address").fill("https://tv.example.com");
  await page.getByRole("main").getByRole("button", { name: "Advanced", exact: true }).click();
  const list = page.getByLabel("Local networks");
  await expect(list).toBeVisible();
  // The control right before it.
  await list.evaluate((el: HTMLElement) => {
    const stops = Array.from(document.querySelectorAll<HTMLElement>("main form :is(a[href], button, input, textarea):not(:disabled)"));
    stops[stops.indexOf(el) - 1]!.focus({ preventScroll: true });
  });
  // Its text is in view, which is all the browser scrolls for by itself.
  await endAt(list, (await boxOf(saveBar(page))).y, 24);
  await page.keyboard.press("Tab");
  await expect(list).toBeFocused();
  await expect.poll(() => gap(page, list)).toBeGreaterThanOrEqual(0);
});

test("a press on a field the bar half covers brings it above the bar, once it is released", async ({ page }) => {
  await openServerPage(page, "transcoding");
  await processor(page).fill("3");
  await endAt(card(page), (await boxOf(saveBar(page))).y, 20);
  const before = await scrolled(page);
  const box = await boxOf(card(page));
  await page.mouse.move(box.x + 12, box.y + 8);
  await page.mouse.down();
  await expect(card(page)).toBeFocused();
  await idle(page);
  expect(await scrolled(page), "nothing moves while the button is held").toBe(before);
  await page.mouse.up();
  await expect.poll(() => gap(page, card(page))).toBeGreaterThanOrEqual(0);
});

test("a refused save leads to the field and its error, both above the bar", async ({ page }) => {
  await openServerPage(page, "transcoding");
  await card(page).fill("0");
  // Below the window's bottom edge.
  await endAt(card(page), page.viewportSize()!.height, 200);
  await saveBar(page).getByRole("button", { name: "Save changes" }).click();
  await expect(card(page)).toBeFocused();
  await expect(error(page)).toBeVisible();
  await expect.poll(() => gap(page, error(page)), { message: "the error" }).toBeGreaterThanOrEqual(0);
  expect(await gap(page, card(page)), "the field").toBeGreaterThan(0);
  await expect(card(page)).toBeInViewport({ ratio: 1 });
});

test("a field's error shows above a bar that doesn't grow for it", async ({ page }) => {
  await withoutDescription(page, "transcoding", "max_cpu_transcodes");
  await openServerPage(page, "transcoding");
  // The bar has its line already, for the next field.
  await card(page).fill("0");
  await processor(page).fill("0");
  await expect(saveBar(page)).toContainText(NEEDS_FIXING);
  const bar = await boxOf(saveBar(page));
  await endAt(processor(page), bar.y, -4);
  await page.keyboard.press("Enter");
  await expect(saveBar(page)).toContainText("2 values need fixing before you can save.");
  expect((await boxOf(saveBar(page))).height, "the bar's height").toBe(bar.height);
  await expect(processor(page)).toBeFocused();
  await expect.poll(() => gap(page, error(page).first())).toBeGreaterThanOrEqual(0);
});

test("focus that moves into the bar leaves the page where it is", async ({ page }) => {
  await openServerPage(page, "transcoding");
  await processor(page).fill("3");
  await page.getByRole("main").getByRole("button", { name: "Advanced", exact: true }).evaluate((el) => el.focus({ preventScroll: true }));
  await endAt(card(page), (await boxOf(saveBar(page))).y, -40);
  const before = await scrolled(page);
  await page.keyboard.press("Tab");
  await expect(saveBar(page).getByRole("button", { name: "Discard" })).toBeFocused();
  await idle(page);
  expect(await scrolled(page)).toBe(before);
});
