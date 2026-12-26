import { expect } from "@playwright/test";
import { signIn } from "./fixtures";
import { test } from "./test";

/**
 * What the app's pages say and keep in the history and the URL, the same at every layout tier
 * (DESIGN.md §5): Back closes overlays first, search lives in the URL, and a page that isn't there
 * or has nothing to show says so. The shell around them is in shell.spec.ts.
 */

test("a missing library or page names itself in the browser tab", async ({ page }) => {
  await signIn(page);
  await page.goto("/library/999999");
  await expect(page.getByRole("heading", { name: "This library no longer exists" })).toBeVisible();
  await expect(page).toHaveTitle(/^This library no longer exists/);
  await page.goto("/no-such-page");
  await expect(page.getByRole("heading", { name: "There's nothing here" })).toBeVisible();
  await expect(page).toHaveTitle(/^There's nothing here/);
});

test("with no libraries, the Libraries page offers to add one to someone who can", async ({ page }) => {
  await signIn(page);
  await page.route("**/api/v1/libraries", (route) => (route.request().method() === "GET" ? route.fulfill({ json: [] }) : route.fallback()));
  await page.goto("/libraries");
  const main = page.getByRole("main");
  await expect(main.getByRole("heading", { name: "No libraries yet" })).toBeVisible();
  await expect(main.getByText("Add a folder of movies or shows to get started.")).toBeVisible();
  await expect(main.getByRole("link", { name: "Add library" })).toHaveAttribute("href", "/admin/libraries?add=1");
});

test("Back closes a dialog before leaving the page", async ({ page }) => {
  await signIn(page);
  await page.goto("/");
  await page.goto("/settings/profile");
  await page.getByRole("button", { name: "Change password" }).click();
  const dialog = page.getByRole("dialog", { name: "Change password" });
  await expect(dialog).toBeVisible();
  await page.goBack();
  await expect(dialog).toBeHidden();
  await expect(page).toHaveURL(/\/settings\/profile$/);
  // Closing with Esc leaves no stray history entry: one Back now leaves the page.
  await page.getByRole("button", { name: "Change password" }).click();
  await expect(dialog).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(dialog).toBeHidden();
  await page.goBack();
  await expect(page).not.toHaveURL(/\/settings\/profile$/);
});

test("Back closes a dialog on a page reloaded while one was open", async ({ page }) => {
  await signIn(page);
  await page.goto("/");
  await page.goto("/settings/profile");
  const open = page.getByRole("button", { name: "Change password" });
  const dialog = page.getByRole("dialog", { name: "Change password" });
  await open.click();
  await expect(dialog).toBeVisible();
  // The history entry of the open dialog outlives the reload; the dialog doesn't.
  await page.reload();
  await expect(open).toBeVisible();
  await expect(dialog).toBeHidden();
  await open.click();
  await expect(dialog).toBeVisible();
  await page.goBack();
  await expect(dialog).toBeHidden();

  // The same for a dialog's entry the viewer comes back to with Forward, after a reload below it.
  await page.goBack();
  await expect(page).toHaveURL(/\/settings\/profile$/);
  await page.reload();
  await page.goForward();
  await open.click();
  await expect(dialog).toBeVisible();
  await page.goBack();
  await expect(dialog).toBeHidden();
  await expect(page).toHaveURL(/\/settings\/profile$/);
});

test("search query lives in the URL", async ({ page }) => {
  await signIn(page);
  await page.goto("/search");
  const box = page.getByRole("searchbox", { name: "Search titles" });
  // The results count is a live region that is there before the first query, so it's announced.
  const count = page.locator("main p[aria-live=polite]");
  await expect(count).toHaveCount(1);
  await expect(count).toBeEmpty();
  await box.fill("winter");
  await expect(page).toHaveURL(/q=winter/);
  await expect(page.getByRole("link", { name: /Winter Atlas/ })).toBeVisible();
  await expect(count).toHaveText(/^\d+ results?$/);
  await page.reload();
  await expect(box).toHaveValue("winter");
  await expect(page.getByRole("link", { name: /Winter Atlas/ })).toBeVisible();
  await box.fill("zzzz-nothing");
  await expect(page.getByText(/No results for/)).toBeVisible();
});
