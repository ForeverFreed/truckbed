import { expect, type Page } from "@playwright/test";
import { NEEDS_FIXING, openServerPage, saveBar as bar } from "./settings";
import { test } from "./test";
import { settled } from "./wait";

/**
 * Save changes with a value that needs fixing (DESIGN.md §6.5, §11): the page leads to it, also
 * inside a closed Advanced section. No setting is saved.
 */

const save = (page: Page) => bar(page).getByRole("button", { name: "Save changes" }).click();
const advanced = (page: Page) => page.getByRole("main").getByRole("button", { name: "Advanced", exact: true });
const qualities = (page: Page) => page.getByLabel("Qualities per playback");

test("an invalid value inside the closed Advanced section is shown and focused", async ({ page }) => {
  const saves = await openServerPage(page, "transcoding");
  await advanced(page).click();
  await qualities(page).fill("0");
  await advanced(page).click();
  await expect(qualities(page)).toHaveCount(0);

  await save(page);
  await expect(qualities(page)).toBeFocused();
  await expect(qualities(page)).toHaveAttribute("aria-invalid", "true");
  await expect(qualities(page)).toBeInViewport();
  await expect(advanced(page)).toHaveAttribute("aria-expanded", "true");
  await expect(bar(page)).toContainText(NEEDS_FIXING);

  // Closed again, Save leads there again.
  await advanced(page).click();
  await expect(qualities(page)).toHaveCount(0);
  await save(page);
  await expect(qualities(page)).toBeFocused();

  // Fixed: the save bar has nothing more to say.
  await qualities(page).fill("5");
  await expect(bar(page)).not.toContainText("fixing");
  await bar(page).getByRole("button", { name: "Discard" }).click();
  await expect(bar(page)).toHaveCount(0);
  expect(saves).toEqual([]);
});

test("the first invalid field on the page gets focus, not the first one edited", async ({ page }) => {
  const saves = await openServerPage(page, "transcoding");
  await advanced(page).click();
  await qualities(page).fill("0");
  const conversions = page.getByLabel("Conversions at once on the processor");
  await conversions.fill("0");
  await save(page);
  await expect(conversions).toBeFocused();
  await expect(bar(page)).toContainText("2 values need fixing before you can save.");
  await bar(page).getByRole("button", { name: "Discard" }).click();
  await expect(bar(page)).toHaveCount(0);
  expect(saves).toEqual([]);
});

test("a valid page says nothing about fixing and leaves Advanced closed", async ({ page }) => {
  const saves = await openServerPage(page, "transcoding");
  await page.getByLabel("Conversions at once on the processor").fill("3");
  await expect(bar(page)).toBeVisible();
  await save(page);
  await expect.poll(() => saves.length).toBe(1);
  await settled(page);
  await expect(bar(page)).not.toContainText("fixing");
  await expect(advanced(page)).toHaveAttribute("aria-expanded", "false");
  await bar(page).getByRole("button", { name: "Discard" }).click();
});
