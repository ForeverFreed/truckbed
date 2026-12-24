import { expect, test, type Page, type TestInfo } from "@playwright/test";
import { audit, signIn, signInAs } from "./fixtures";
import { hold, refuse } from "./hold";
import { settled } from "./wait";

/**
 * Home when the libraries hold nothing yet (DESIGN.md §9): what it says depends on who looks,
 * and it says it only once every row has answered. The rows' answers are made up here.
 */

const LATEST = /\/api\/v1\/items\/latest\?/;
const RESUME = "**/api/v1/items/resume";

const nothing = (page: Page, url: string | RegExp) => page.route(url, (route) => route.fulfill({ json: [] }));
const empty = (page: Page) => page.getByRole("main").getByRole("heading", { name: "Nothing here yet" });
const viewer = (page: Page, info: TestInfo) => signInAs(page, `home-empty-${info.project.name}-${info.repeatEachIndex}`);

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

test("everyone else is told that nothing has been added yet", async ({ page }, info) => {
  await viewer(page, info);
  await nothing(page, LATEST);
  await nothing(page, RESUME);
  await page.goto("/");
  await expect(empty(page)).toBeVisible();
  await expect(page.getByText("Nothing has been added to your libraries yet.")).toBeVisible();
  await expect(page.getByRole("main").getByRole("link")).toHaveCount(0);
});

test("it waits for every row: one still loading may hold something", async ({ page }) => {
  await signIn(page);
  await nothing(page, RESUME);
  // One library's row is held, the others are empty.
  let slow = "";
  const row = await hold(page, LATEST);
  await page.route(LATEST, (route) => {
    slow ||= route.request().url();
    return route.request().url() === slow ? route.fallback() : route.fulfill({ json: [] });
  });
  await page.goto("/");
  await expect.poll(() => row.asked.length).toBe(1);
  await expect(page.locator("main [data-skeleton]").first()).toBeVisible();
  await expect(empty(page)).toHaveCount(0);
  row.release((route) => route.fulfill({ json: [] }));
  await expect(empty(page)).toBeVisible();
});

test("a row still loading behind empty ones shows that it is", async ({ page }) => {
  await signIn(page);
  await nothing(page, LATEST);
  const resume = await hold(page, RESUME);
  await page.goto("/");
  await expect.poll(() => resume.asked.length).toBe(1);
  await expect(page.locator("main [data-skeleton]").first()).toBeVisible();
  await expect(empty(page)).toHaveCount(0);
  resume.release((route) => route.fulfill({ json: [] }));
  await expect(empty(page)).toBeVisible();
});

for (const { what, url } of [
  { what: "a library's row", url: LATEST },
  { what: "Continue watching", url: RESUME },
])
  test(`${what} that failed is an error, not an empty home`, async ({ page }) => {
    await signIn(page);
    await nothing(page, LATEST);
    await nothing(page, RESUME);
    await page.route(url, refuse(403, "forbidden", "not today"));
    await page.goto("/");
    await expect(page.getByRole("main").getByRole("alert").first()).toBeVisible();
    await settled(page);
    await expect(empty(page)).toHaveCount(0);
  });

test("a home with titles doesn't say it's empty", async ({ page }) => {
  await signIn(page);
  await page.goto("/");
  await expect(page.getByRole("heading", { name: /^Recently added/ }).first()).toBeVisible();
  await settled(page);
  await expect(empty(page)).toHaveCount(0);
});
