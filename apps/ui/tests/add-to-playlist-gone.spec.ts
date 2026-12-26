import { expect, type Page } from "@playwright/test";
import { signIn } from "./fixtures";
import { hold } from "./hold";
import { menuItem, moreActions, sample } from "./match";
import { test } from "./test";
import { settled } from "./wait";

/**
 * Add to playlist when its code is gone after a server update (DESIGN.md §9, part of the shell
 * missing), at each of the three places that open it: a toast says so and offers Reload, the page
 * stays, and what opened the dialog works again.
 */

/** From here on the server doesn't have the dialog's file any more. */
async function dialogGone(page: Page) {
  const code = await hold(page, "**/assets/AddToPlaylist-*.js");
  code.release((route) => route.fulfill({ status: 404, contentType: "text/plain", body: "Not found" }));
  return code;
}

const message = (page: Page) => page.getByRole("region", { name: /^Notifications/ }).getByRole("listitem").filter({ hasText: "TruckBed needs a reload" });

/** `open` asks for the dialog: twice it is said to be gone, with the page as it was, and Reload brings it back. */
async function goneTwiceThenBack(page: Page, open: () => Promise<void>, pageIsThere: () => Promise<void>) {
  const code = await dialogGone(page);
  for (const time of ["first", "second"]) {
    await open();
    await expect(message(page), `the ${time} time`).toBeVisible();
    await pageIsThere();
    await expect(page.getByRole("alert").filter({ hasText: /\S/ })).toHaveCount(0);
    await expect(page.getByRole("dialog")).toHaveCount(0);
    await message(page).getByRole("button", { name: "Dismiss" }).click();
    await expect(message(page)).toHaveCount(0);
  }
  expect(code.asked.length, "the dialog's file was asked for").toBeGreaterThan(0);
  await open();
  await page.unroute("**/assets/AddToPlaylist-*.js");
  const reloaded = page.waitForEvent("load");
  await message(page).getByRole("button", { name: "Reload" }).click();
  await reloaded;
  await pageIsThere();
  await settled(page);
  await open();
  await expect(page.getByRole("dialog", { name: "Add to playlist" })).toBeVisible();
}

test("from a title's page", async ({ page }) => {
  await signIn(page);
  await page.goto(`/item/${await sample(page, "Test Pattern One", "movie")}`);
  const title = page.getByRole("main").getByRole("heading", { level: 1, name: "Test Pattern One" });
  await expect(title).toBeVisible();
  await settled(page);
  await goneTwiceThenBack(
    page,
    async () => {
      await moreActions(page).click();
      await menuItem(page, "Add to playlist…").click();
    },
    () => expect(title).toBeVisible(),
  );
});

test("from a card's menu", async ({ page }) => {
  await signIn(page);
  await page.goto("/library/1");
  const card = page.locator("main a[href^='/item/'][title]").first();
  await expect(card).toBeVisible();
  await settled(page);
  await goneTwiceThenBack(
    page,
    async () => {
      await card.focus();
      await page.keyboard.press("Shift+F10");
      await menuItem(page, "Add to playlist…").click();
    },
    () => expect(card).toBeVisible(),
  );
});

test("from the selection's bar, which keeps the selection", async ({ page }) => {
  await signIn(page);
  await page.goto("/library/1");
  const card = page.locator("main a[href^='/item/'][title]").first();
  await expect(card).toBeVisible();
  await settled(page);
  const bar = page.getByRole("region", { name: "Selection" });
  await goneTwiceThenBack(
    page,
    async () => {
      // Nothing is selected on a page that was just loaded.
      if ((await bar.count()) === 0) {
        await card.focus();
        await page.keyboard.press("x");
      }
      await expect(bar).toContainText("1 selected");
      await bar.getByRole("button", { name: "Add to playlist" }).click();
    },
    () => expect(card).toBeVisible(),
  );
});
