import { expect, type Page } from "@playwright/test";
import { dialogOf, LIBRARIES, main } from "./add-library";
import { signIn } from "./fixtures";
import { hold, refuse } from "./hold";
import { test } from "./test";

/**
 * Server → Libraries (DESIGN.md §11): the Add library dialog's form, and what became of a scan
 * or a new library after the page was left. Every change is answered here, so the shared server
 * keeps its libraries. The dialog and Back are in add-library-back.spec.ts.
 */
/** Leaves for Home by the app's own navigation. */
async function goHome(page: Page) {
  await page.getByRole("navigation", { name: "Main" }).getByRole("link", { name: "Home", exact: true }).click();
  await expect(main(page).getByRole("heading", { level: 1, name: "Home" })).toBeVisible();
}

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

/** A toast that says so, wherever the viewer is. */
const toast = (page: Page, text: string | RegExp) => page.getByRole("region", { name: /^Notifications/ }).getByRole("listitem").filter({ hasText: text });
const SERVER_FAILED = /^The server ran into a problem/;

for (const { what, url, start } of [
  { what: "Scan", url: "**/api/v1/libraries/*/scan?*", start: (page: Page) => main(page).getByRole("button", { name: "Scan", exact: true }).first().click() },
  { what: "Scan all", url: "**/api/v1/libraries/scan", start: (page: Page) => main(page).getByRole("button", { name: "Scan all" }).click() },
  {
    what: "Refresh metadata",
    url: "**/api/v1/libraries/*/scan?*",
    start: async (page: Page) => {
      await main(page).getByRole("button", { name: "More actions for Movies" }).click();
      // A menu, or a sheet of buttons on a phone.
      const refresh = { name: /^Refresh/ };
      await page.getByRole("menuitem", refresh).or(page.getByRole("dialog").getByRole("button", refresh)).click();
    },
  },
])
  test(`${what} that fails is said on the page the admin went to`, async ({ page }) => {
    await signIn(page);
    const scan = await hold(page, url, "POST");
    await page.goto("/admin/libraries");
    await start(page);
    await expect.poll(() => scan.asked.length).toBe(1);
    await goHome(page);
    scan.release(refuse(500, "internal", "disk on fire"));
    await expect(toast(page, SERVER_FAILED)).toBeVisible();
  });

/** Fills the form and sends it, held, then leaves the page. */
async function addAndLeave(page: Page) {
  const add = await hold(page, LIBRARIES, "POST");
  await page.goto("/admin/libraries");
  await main(page).getByRole("button", { name: "Add library" }).click();
  const dialog = dialogOf(page);
  await dialog.getByLabel("Name", { exact: true }).fill("Films");
  await dialog.getByLabel("Folder 1").fill("/media/films");
  await dialog.getByRole("button", { name: "Add and scan" }).click();
  await expect.poll(() => add.asked.length).toBe(1);
  await dialog.getByRole("button", { name: "Cancel" }).click();
  await expect(dialog).toBeHidden();
  return add;
}

test("a library that couldn't be added is said after its dialog closed", async ({ page }) => {
  await signIn(page);
  const add = await addAndLeave(page);
  await goHome(page);
  add.release(refuse(400, "invalid_folder", "`/media/films` doesn't exist"));
  await expect(toast(page, "`/media/films` doesn't exist")).toBeVisible();
});

test("a library added after its dialog closed is said, and a form opened since stays", async ({ page }) => {
  await signIn(page);
  const add = await addAndLeave(page);
  await main(page).getByRole("button", { name: "Add library" }).click();
  const name = dialogOf(page).getByLabel("Name", { exact: true });
  await name.fill("Concerts");
  add.release((route) => route.fulfill({ status: 201, json: {} }));
  await expect(page.getByText("Added \u201cFilms\u201d. Scanning now.", { exact: true })).toBeVisible();
  await expect(name).toHaveValue("Concerts");
});

test("a library the server refuses is said in its dialog, which keeps what was typed", async ({ page }) => {
  await signIn(page);
  await page.route(LIBRARIES, (route) => (route.request().method() === "POST" ? refuse(400, "invalid_folder", "`/media/films` doesn't exist")(route) : route.fallback()));
  await page.goto("/admin/libraries");
  await main(page).getByRole("button", { name: "Add library" }).click();
  const dialog = dialogOf(page);
  await dialog.getByLabel("Name", { exact: true }).fill("Films");
  await dialog.getByLabel("Folder 1").fill("/media/films");
  await dialog.getByRole("button", { name: "Add and scan" }).click();
  // The form's own error region is there too, empty: the refusal is at the folders.
  await expect(dialog.getByRole("alert").filter({ hasText: /\S/ })).toContainText("`/media/films` doesn't exist");
  await expect(dialog.getByLabel("Folder 1")).toHaveValue("/media/films");
  await expect(toast(page, /doesn't exist/)).toHaveCount(0);
});
