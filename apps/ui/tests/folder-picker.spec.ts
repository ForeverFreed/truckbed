import { expect, type Page } from "@playwright/test";
import { signIn } from "./fixtures";
import { hold } from "./hold";
import { test } from "./test";

/**
 * The folder picker of the library form (DESIGN.md §11): "Use this folder" takes the folder in
 * the path box, never another one. The server's folders are made up here.
 */

const FOLDERS: Record<string, { parent: string | null; names: string[] }> = {
  "": { parent: null, names: ["media", "mnt"] },
  "/media": { parent: null, names: ["films"] },
  "/media/films": { parent: "/media", names: [] },
  "/mnt": { parent: null, names: ["films"] },
  "/mnt/films": { parent: "/mnt", names: [] },
};
const listing = (path: string) => {
  const { parent, names } = FOLDERS[path]!;
  return { path, parent, directories: names.map((name) => ({ name, path: `${path}/${name}` })) };
};
const pathIn = (url: string) => new URL(url).searchParams.get("path") ?? "";

/** Add library with the picker open at /media. */
async function openPicker(page: Page) {
  await signIn(page);
  await page.route("**/api/v1/system/directories*", (route) => {
    const path = pathIn(route.request().url());
    return FOLDERS[path] ? route.fulfill({ json: listing(path) }) : route.fulfill({ status: 400, json: { code: "invalid_folder", message: `\`${path}\` doesn't exist` } });
  });
  await page.goto("/admin/libraries");
  await page.getByRole("main").getByRole("button", { name: "Add library" }).click();
  await page.getByRole("dialog", { name: "Add library" }).getByRole("button", { name: "Browse" }).click();
  const picker = page.getByRole("dialog", { name: "Choose a folder" });
  await picker.getByRole("button", { name: "media", exact: true }).click();
  await expect(picker.getByRole("button", { name: "films", exact: true })).toBeVisible();
  return { picker, use: picker.getByRole("button", { name: "Use this folder" }), box: picker.getByLabel("Folder path") };
}

const picked = (page: Page) => page.getByRole("dialog", { name: "Add library" }).getByLabel("Folder 1");

test("a folder that is still opening can't be used yet", async ({ page }) => {
  const { picker, use, box } = await openPicker(page);
  await expect(use).toBeEnabled();
  const slow = await hold(page, /\/system\/directories\?path=%2Fmedia%2Ffilms$/);
  await picker.getByRole("button", { name: "films", exact: true }).click();
  await expect(box).toHaveValue("/media/films");
  await expect.poll(() => slow.asked.length).toBe(1);
  await expect(use).toBeDisabled();
  slow.release((route) => route.fulfill({ json: listing("/media/films") }));
  await expect(use).toBeEnabled();
  await use.click();
  await expect(picked(page)).toHaveValue("/media/films");
});

test("a typed path has to be opened before it can be used", async ({ page }) => {
  const { picker, use, box } = await openPicker(page);
  await box.fill("/mnt/films");
  await expect(use).toBeDisabled();
  await expect(use).toHaveAccessibleDescription("Open the folder you typed before using it.");
  await picker.getByRole("button", { name: "Open", exact: true }).click();
  await expect(use).toBeEnabled();
  await use.click();
  await expect(picked(page)).toHaveValue("/mnt/films");
});

test("typing the listed path back makes it usable again", async ({ page }) => {
  const { use, box } = await openPicker(page);
  await box.fill("/med");
  await expect(use).toBeDisabled();
  await box.fill("/media");
  await expect(use).toBeEnabled();
  await use.click();
  await expect(picked(page)).toHaveValue("/media");
});

test("a typed path that doesn't exist can't be used", async ({ page }) => {
  const { picker, use, box } = await openPicker(page);
  await box.fill("/nowhere");
  await box.press("Enter");
  await expect(picker.getByRole("alert")).toBeVisible();
  await expect(use).toBeDisabled();
});
