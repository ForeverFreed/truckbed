import { expect, test, type Page, type TestInfo } from "@playwright/test";
import { goBack } from "./back";
import { signInAs } from "./fixtures";
import { settled } from "./wait";

/**
 * A library's remembered view (DESIGN.md §5.2) when the library is chosen again. Views are
 * remembered per account: each test, tier and repeat has an account of its own.
 */

async function libraryPath(page: Page, name: string) {
  const res = await page.request.get("/api/v1/libraries");
  expect(res.status()).toBe(200);
  const library = ((await res.json()) as { id: number; name: string }[]).find((l) => l.name === name);
  expect(library, `${name} library`).toBeTruthy();
  return `/library/${library!.id}`;
}

const mine = (page: Page, info: TestInfo, what: string) => signInAs(page, `${what}-${info.project.name}-${info.repeatEachIndex}`);

/** Chooses a library the app's own way: the sidebar, or the command palette on a phone. */
async function choose(page: Page, info: TestInfo, name: string) {
  if (info.project.name !== "xs") {
    await page.getByRole("navigation", { name: "Main" }).getByRole("link", { name, exact: true }).click();
    return;
  }
  await settled(page);
  await page.keyboard.press("Control+k");
  await page.getByRole("dialog").getByRole("combobox").fill(name);
  await page.getByRole("option", { name: `${name} Libraries`, exact: true }).click();
}

const list = (page: Page) => page.getByRole("grid", { name: "Titles" });

type Remembered = { view: string; sort: string } | undefined;
/** What the server remembers of a library's view. */
async function remembered(page: Page, path: string): Promise<Remembered> {
  const res = await page.request.get("/api/v1/me/preferences");
  expect(res.status()).toBe(200);
  return ((await res.json()) as { libraries: Record<string, Remembered> }).libraries[path.split("/").pop()!];
}

test("choosing the library you're in keeps its remembered view", async ({ page }, info) => {
  await mine(page, info, "view-again");
  const path = await libraryPath(page, "Catalog");
  await page.goto("/");
  await choose(page, info, "Catalog");
  await page.getByRole("main").getByRole("button", { name: "List" }).click();
  await expect(list(page)).toBeVisible();
  await expect.poll(() => remembered(page, path)).toMatchObject({ view: "list", sort: "title" });

  await choose(page, info, "Catalog");
  await expect(page).toHaveURL(new RegExp(`${path}\\?view=list$`));
  await expect(list(page)).toBeVisible();
  // The next change saves the whole view: the list has to be in it.
  await list(page).getByRole("button", { name: "Year" }).click();
  await expect(page).toHaveURL(/sort=release_date/);
  await expect.poll(async () => (await remembered(page, path))?.sort).toBe("release_date");
  expect(await remembered(page, path)).toMatchObject({ view: "list", sort: "release_date" });
  await page.reload();
  await expect(page).toHaveURL(/view=list/);
  await expect(list(page)).toBeVisible();

  // Back: the same library as it was before it was chosen again, then the page before it.
  await goBack(page, info);
  await expect(page).toHaveURL(new RegExp(`${path}\\?view=list$`));
  await expect(list(page)).toBeVisible();
  await goBack(page, info);
  await expect(page).toHaveURL(/\/$/);
  await expect(page.getByRole("main").getByRole("heading", { level: 1, name: "Home" })).toBeVisible();
});

test("a view put back to the default stays that way when the library is chosen again", async ({ page }, info) => {
  await mine(page, info, "view-default");
  const path = await libraryPath(page, "Catalog");
  await page.goto(path);
  const main = page.getByRole("main");
  await main.getByRole("button", { name: "List" }).click();
  await expect.poll(() => remembered(page, path)).toMatchObject({ view: "list" });
  await main.getByRole("button", { name: "Grid" }).click();
  await expect(page).toHaveURL(new RegExp(`${path}$`));
  await expect.poll(() => remembered(page, path)).toMatchObject({ view: "grid" });
  await choose(page, info, "Catalog");
  await settled(page);
  await expect(page).toHaveURL(new RegExp(`${path}$`));
  await expect(list(page)).toHaveCount(0);
});
