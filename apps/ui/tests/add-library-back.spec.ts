import { expect, type Page } from "@playwright/test";
import { dialogOf, LIBRARIES, main } from "./add-library";
import { goBack } from "./back";
import { signIn } from "./fixtures";
import { test } from "./test";

/**
 * The Add library dialog and Back (DESIGN.md §5, §11), the browser's or the remote's: it closes the
 * dialog first and leaves the page next, however the dialog was opened. The server's list of
 * libraries is answered here.
 */

/** The server has no libraries, as the page sees it. */
const noLibraries = (page: Page) =>
  page.route(LIBRARIES, (route) => (route.request().method() === "GET" ? route.fulfill({ json: [] }) : route.fallback()));

/** Home's empty state, and its way to the dialog. */
async function openFromHome(page: Page) {
  await main(page).getByRole("link", { name: "Add library" }).click();
  await expect(dialogOf(page)).toBeVisible();
}

async function expectHome(page: Page) {
  await expect(page).toHaveURL(/\/$/);
  await expect(main(page).getByRole("heading", { name: "No libraries yet" })).toBeVisible();
  await expect(dialogOf(page)).toBeHidden();
}

test.describe("Back and the Add library dialog", () => {
  test.beforeEach(async ({ page }) => {
    await signIn(page);
    await noLibraries(page);
    await page.goto("/");
    await expectHome(page);
  });

  test("Cancel, then Back leaves the page", async ({ page }, info) => {
    await openFromHome(page);
    await dialogOf(page).getByRole("button", { name: "Cancel" }).click();
    await expect(dialogOf(page)).toBeHidden();
    await expect(page).toHaveURL(/\/admin\/libraries$/);
    await goBack(page, info);
    await expectHome(page);
  });

  test("Back closes it, and Back again leaves the page", async ({ page }, info) => {
    await openFromHome(page);
    await goBack(page, info);
    await expect(dialogOf(page)).toBeHidden();
    await expect(page).toHaveURL(/\/admin\/libraries$/);
    await goBack(page, info);
    await expectHome(page);
  });

  test("opened by the page's own button, it takes one Back too", async ({ page }, info) => {
    await openFromHome(page);
    await dialogOf(page).getByRole("button", { name: "Cancel" }).click();
    await expect(dialogOf(page)).toBeHidden();
    await main(page).getByRole("button", { name: "Add library" }).click();
    await expect(dialogOf(page)).toBeVisible();
    await goBack(page, info);
    await expect(dialogOf(page)).toBeHidden();
    await goBack(page, info);
    await expectHome(page);
  });

  test("a reload closes it for good", async ({ page }, info) => {
    await openFromHome(page);
    await page.reload();
    await expect(main(page).getByRole("button", { name: "Add library" })).toBeVisible();
    await expect(dialogOf(page)).toBeHidden();
    // The closed dialog's history entry outlives the reload: Back drops it, then leaves.
    await goBack(page, info);
    await expect(page).toHaveURL(/\/admin\/libraries$/);
    await expect(dialogOf(page)).toBeHidden();
    await goBack(page, info);
    await expectHome(page);
  });

  test("first-run setup opens it once", async ({ page }, info) => {
    await page.goto("/admin/libraries?welcome=1");
    await expect(dialogOf(page)).toBeVisible();
    await goBack(page, info);
    await expect(dialogOf(page)).toBeHidden();
    await expect(page).toHaveURL(/\/admin\/libraries$/);
    await page.reload();
    await expect(main(page).getByRole("button", { name: "Add library" })).toBeVisible();
    await expect(dialogOf(page)).toBeHidden();
  });
});
