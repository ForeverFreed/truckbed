import { expect, test, type Page } from "@playwright/test";
import { signIn } from "./fixtures";
import { settled } from "./wait";

/**
 * Save changes with a value that needs fixing (DESIGN.md §6.5, §11): the page leads to it, also
 * inside a closed Advanced section. No setting is saved, and the admin's preferences (which
 * remember whether Advanced is open) are answered here.
 */

const bar = (page: Page) => page.getByRole("region", { name: "Unsaved changes" });
const save = (page: Page) => bar(page).getByRole("button", { name: "Save changes" }).click();
const advanced = (page: Page) => page.getByRole("main").getByRole("button", { name: "Advanced", exact: true });
const qualities = (page: Page) => page.getByLabel("Qualities per playback");
const NEEDS_FIXING = "1 value needs fixing before you can save.";

/** Server → Transcoding with Advanced closed; every save the page sends. */
async function openTranscoding(page: Page) {
  await signIn(page);
  await page.route("**/api/v1/me/preferences", async (route) => {
    if (route.request().method() === "PUT") return route.fulfill({ json: route.request().postDataJSON() as object });
    const response = await route.fetch();
    return route.fulfill({ response, json: { ...((await response.json()) as object), disclosure: {} } });
  });
  const saves: unknown[] = [];
  await page.route(/\/api\/v1\/settings\/\w+$/, (route) => {
    if (route.request().method() === "GET") return route.fallback();
    saves.push(route.request().postDataJSON());
    return route.fulfill({ status: 500, json: { code: "internal", message: "not in this test" } });
  });
  await page.goto("/admin/transcoding");
  await expect(advanced(page)).toHaveAttribute("aria-expanded", "false");
  return saves;
}

test("an invalid value inside the closed Advanced section is shown and focused", async ({ page }) => {
  const saves = await openTranscoding(page);
  await advanced(page).click();
  await qualities(page).fill("0");
  // Leaving the field makes the save bar a line taller. During a click on a button right above
  // the bar, that would cover the button before the mouse is released.
  await qualities(page).blur();
  await expect(bar(page)).toContainText(NEEDS_FIXING);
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
  const saves = await openTranscoding(page);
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
  const saves = await openTranscoding(page);
  await page.getByLabel("Conversions at once on the processor").fill("3");
  await expect(bar(page)).toBeVisible();
  await save(page);
  await expect.poll(() => saves.length).toBe(1);
  await settled(page);
  await expect(bar(page)).not.toContainText("fixing");
  await expect(advanced(page)).toHaveAttribute("aria-expanded", "false");
  await bar(page).getByRole("button", { name: "Discard" }).click();
});
