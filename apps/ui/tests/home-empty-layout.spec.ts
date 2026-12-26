import { expect } from "@playwright/test";
import { audit, signIn } from "./fixtures";
import { empty, LATEST, nothing, RESUME } from "./home-empty";
import { test } from "./test";

/** Home with nothing in its libraries (DESIGN.md §9), as a page at each layout tier. */

test("someone who manages libraries is told a scan may be running, and where to look", async ({ page }, info) => {
  await signIn(page);
  await nothing(page, LATEST);
  await nothing(page, RESUME);
  await page.goto("/");
  await expect(empty(page)).toBeVisible();
  await expect(page.getByText("A scan may still be running. Titles show up here as it finds them.")).toBeVisible();
  await expect(page.getByRole("main").getByRole("heading", { level: 1, name: "Home" })).toBeVisible();
  await audit(page, "an empty home", { path: `/state/screens/home-empty/${info.project.name}.png`, fullPage: true });
  await page.getByRole("main").getByRole("link", { name: "Go to Activity" }).click();
  await expect(page).toHaveURL(/\/admin\/activity$/);
});
