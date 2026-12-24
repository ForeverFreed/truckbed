import { expect, test, type Page } from "@playwright/test";
import { goBack } from "./back";
import { signIn } from "./fixtures";

/**
 * Server → Libraries (DESIGN.md §11): the Add library dialog and Back. Every change is answered
 * here, so the shared server keeps its libraries.
 */

const dialogOf = (page: Page) => page.getByRole("dialog", { name: "Add library" });
const main = (page: Page) => page.getByRole("main");
const LIBRARIES = /\/api\/v1\/libraries$/;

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

test("a library being added starts from an empty form each time", async ({ page }) => {
  await signIn(page);
  const bodies: Record<string, unknown>[] = [];
  await page.route(LIBRARIES, async (route) => {
    if (route.request().method() !== "POST") return route.fallback();
    bodies.push(route.request().postDataJSON() as Record<string, unknown>);
    await route.fulfill({ status: 201, json: {} });
  });
  await page.goto("/admin/libraries");
  const add = main(page).getByRole("button", { name: "Add library" });
  const dialog = dialogOf(page);
  await add.click();
  await dialog.getByLabel("Name", { exact: true }).fill("Anime");
  await dialog.getByRole("radio", { name: "Shows" }).click();
  await dialog.getByLabel("Folder 1").fill("/media/anime");
  await dialog.getByRole("button", { name: "Cancel" }).click();
  await expect(dialog).toBeHidden();

  await add.click();
  await dialog.getByRole("button", { name: "Add and scan" }).click();
  await expect(dialog.getByText("Give the library a name.")).toBeVisible();
  await expect(dialog.getByText("Add at least one folder.")).toBeVisible();
  expect(bodies).toEqual([]);
  await dialog.getByLabel("Name", { exact: true }).fill("Films");
  await dialog.getByLabel("Folder 1").fill("/media/films");
  await dialog.getByRole("button", { name: "Add and scan" }).click();
  await expect(dialog).toBeHidden();
  expect(bodies).toEqual([{ name: "Films", kind: "movies", paths: ["/media/films"] }]);
});
