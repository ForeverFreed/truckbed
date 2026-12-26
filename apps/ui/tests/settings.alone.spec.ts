import { expect, type Page } from "@playwright/test";
import { signIn } from "./fixtures";
import { saveBar } from "./settings";
import { test } from "./test";

/**
 * Settings tests that change the shared server for everyone (DESIGN.md §11): a save round trip
 * on a server setting, a save that conflicts with another admin's, and pausing the full library
 * index. While a saved setting waits for a restart every Server page says so, and a paused index
 * shows on Activity, so they run alone, after the tiers (`*.alone.spec.ts`,
 * playwright.config.ts), and put the server back even when they fail.
 */

async function scanInterval(page: Page): Promise<number> {
  const view = (await (await page.request.get("/api/v1/settings")).json()) as { values: { library: { scan_interval_minutes: number } } };
  return view.values.library.scan_interval_minutes;
}

/** Saves a settings section as another admin would, without looking first (`null` is the default). */
const putSettings = (page: Page, section: string, values: Record<string, unknown>) =>
  page.request.put(`/api/v1/settings/${section}`, { data: values, headers: { "If-Match": "*" } });

test("save round trip on a harmless setting, then back to the default", async ({ page }) => {
  await signIn(page);
  try {
    await page.goto("/admin/libraries");
    const field = page.getByLabel("Scan every");
    await expect(field).toHaveValue(String(await scanInterval(page)));
    await field.fill("361");
    await saveBar(page).getByRole("button", { name: "Save changes" }).click();
    await expect(saveBar(page)).toHaveCount(0);
    await expect.poll(() => scanInterval(page)).toBe(361);
    // Restart needed: the notice offers it (not clicked here).
    await expect(page.getByRole("button", { name: "Restart now" })).toBeVisible();
    await page.locator("#setting-library\\.scan_interval_minutes").getByRole("button", { name: /Reset to default/ }).click();
    await expect(field).toHaveValue("360");
    await saveBar(page).getByRole("button", { name: "Save changes" }).click();
    await expect(saveBar(page)).toHaveCount(0);
    await expect.poll(() => scanInterval(page)).toBe(360);
    // The change is in the settings history.
    await page.goto("/admin/about");
    await expect(page.getByRole("table", { name: "Settings history" }).getByText("Libraries · Scan every").first()).toBeVisible();
  } finally {
    // Back to the default even when the test fails: every Server page would offer a restart.
    expect((await putSettings(page, "library", { scan_interval_minutes: null })).ok()).toBeTruthy();
  }
});

test("a save that conflicts with someone else's offers their changes or mine", async ({ page }) => {
  await signIn(page);
  const qualities = async () =>
    ((await (await page.request.get("/api/v1/settings")).json()) as { values: { transcoding: { abr_renditions: number } } }).values.transcoding
      .abr_renditions;
  // Another admin saving the same section, without looking first.
  const elsewhere = async (value: number | null) => {
    expect((await putSettings(page, "transcoding", { abr_renditions: value })).ok()).toBeTruthy();
  };
  const conflict = page.getByRole("dialog", { name: "Someone else changed these settings" });
  const save = () => saveBar(page).getByRole("button", { name: "Save changes" }).click();

  try {
    await page.goto("/admin/transcoding?field=transcoding.abr_renditions");
    const field = page.getByLabel("Qualities per playback");
    await expect(field).toBeFocused();

    // Load theirs: the edit is dropped and the form shows what they saved.
    await field.fill("5");
    await elsewhere(2);
    await save();
    await expect(conflict).toBeVisible();
    await expect(conflict).toContainText("Transcoding changed since you opened this page.");
    await conflict.getByRole("button", { name: "Load their changes" }).click();
    await expect(conflict).toBeHidden();
    await expect(saveBar(page)).toHaveCount(0);
    await expect(field).toHaveValue("2");
    expect(await qualities()).toBe(2);

    // Save mine: the edit goes over theirs.
    await field.fill("5");
    await elsewhere(3);
    await save();
    await expect(conflict).toBeVisible();
    await conflict.getByRole("button", { name: "Save mine anyway" }).click();
    await expect(conflict).toBeHidden();
    await expect(saveBar(page)).toHaveCount(0);
    await expect.poll(qualities).toBe(5);
    await expect(field).toHaveValue("5");

    // Back to the default for the other tests.
    await elsewhere(null);
    await expect.poll(qualities).toBe(4);
  } finally {
    expect((await putSettings(page, "transcoding", { abr_renditions: null })).ok()).toBeTruthy();
  }
});

test("the full library index shows its progress and can be paused and resumed", async ({ page }) => {
  await signIn(page);
  try {
    await page.goto("/admin/activity");
    const index = page.getByRole("region", { name: "Full library index" });
    // The button's spinner is a status too while a request is out.
    const state = index.locator("p[role=status]");
    // The harness waited for the index, so every sample file is counted on both bars.
    await expect(state).toHaveText("Every file is indexed.");
    for (const name of ["Files analyzed", "Indexed for fast seeking"]) {
      await expect(index.getByRole("progressbar", { name })).toHaveAttribute("aria-valuenow", "100");
    }
    await index.getByRole("button", { name: "Pause" }).click();
    await expect(state).toHaveText("Paused. It stays paused until you resume it.");
    // The server holds the pause, not the page.
    await page.reload();
    await expect(state).toHaveText("Paused. It stays paused until you resume it.");
    await index.getByRole("button", { name: "Resume" }).click();
    await expect(state).toHaveText("Every file is indexed.");
    await expect(index.getByRole("button", { name: "Pause" })).toBeVisible();
  } finally {
    // The pause outlives the page and a restart: resume it even when the test fails.
    expect((await page.request.post("/api/v1/libraries/index/resume")).ok()).toBeTruthy();
  }
});
