import { expect, test, type Page } from "@playwright/test";
import { signIn } from "./fixtures";

/**
 * Server → Libraries (DESIGN.md §11): the Add library dialog. Every change is answered here, so
 * the shared server keeps its libraries.
 */

const dialogOf = (page: Page) => page.getByRole("dialog", { name: "Add library" });
const main = (page: Page) => page.getByRole("main");
const LIBRARIES = /\/api\/v1\/libraries$/;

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
