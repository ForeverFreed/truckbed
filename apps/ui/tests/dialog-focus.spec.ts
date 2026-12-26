import { expect, type Locator, type Page, type TestInfo } from "@playwright/test";
import { signIn, signInAs } from "./fixtures";
import { saveBar } from "./settings";
import { test } from "./test";
import { idle, opened, settled } from "./wait";

/**
 * Where focus goes when a dialog closes (DESIGN.md §6.7, §12.4): back to what opened it, however
 * it is closed (Esc, its button, Back, a click outside), also when a field of the dialog takes
 * focus as it opens. A dialog opened from a menu item gives it to the menu's trigger, and one
 * that nothing on the page opened to the page. The TV's Back is its remote's key.
 */

/** The page's Back: the browser's, or on a TV the remote's key (webOS, with its key code). */
async function goBack(page: Page, info: TestInfo) {
  if (info.project.name !== "tv") return void (await page.goBack());
  const cdp = await page.context().newCDPSession(page);
  const key = { key: "GoBack", windowsVirtualKeyCode: 461, nativeVirtualKeyCode: 461 };
  await cdp.send("Input.dispatchKeyEvent", { type: "rawKeyDown", ...key });
  await cdp.send("Input.dispatchKeyEvent", { type: "keyUp", ...key });
  await cdp.detach();
}

/** The history entry an open overlay adds is gone again, and what that set off has been rendered. */
async function closed(page: Page, dialog: Locator) {
  await expect(dialog).toHaveCount(0);
  await expect.poll(() => page.evaluate(() => (history.state as { usr?: { overlay?: number } } | null)?.usr?.overlay ?? null)).toBeNull();
  await idle(page);
}

type Close = (page: Page, dialog: Locator, info: TestInfo) => Promise<void>;
const WAYS: [string, Close][] = [
  ["Esc", (page) => page.keyboard.press("Escape")],
  [
    "its button",
    async (page, dialog) => {
      await dialog.getByRole("button", { name: "Close", exact: true }).focus();
      await page.keyboard.press("Enter");
    },
  ],
  ["Back", (page, _, info) => goBack(page, info)],
  ["a click outside", (page) => page.mouse.click(page.viewportSize()!.width / 2, 3)],
];

/** Opens the dialog with `open` and closes it in every way; each time `opener` has focus in the end. */
async function everyWay(page: Page, info: TestInfo, dialog: Locator, open: () => Promise<void>, opener: Locator) {
  for (const [way, close] of WAYS) {
    await open();
    // The field takes focus as the dialog opens, and keeps it.
    await expect(dialog.getByRole("textbox").or(dialog.locator("input")).first(), `opened, to close by ${way}`).toBeFocused();
    await idle(page);
    await close(page, dialog, info);
    await closed(page, dialog);
    await expect(opener, `closed by ${way}`).toBeFocused();
  }
}

test("a dialog whose field takes focus gives it back to the button that opened it", async ({ page }, info) => {
  await signIn(page);
  await page.goto("/settings/profile");
  const opener = page.getByRole("button", { name: "Change password" });
  await expect(opener).toBeVisible();
  await settled(page);
  await everyWay(
    page,
    info,
    page.getByRole("dialog", { name: "Change password" }),
    async () => {
      await opener.focus();
      await page.keyboard.press("Enter");
    },
    opener,
  );
});

test("a dialog opened from a menu item gives focus to the menu's trigger", async ({ page }, info) => {
  await signInAs(page, `dialog-focus-${info.project.name}`);
  const name = `Focus ${info.repeatEachIndex} ${Date.now().toString(36)}`;
  const made = await page.request.post("/api/v1/playlists", { data: { name } });
  expect(made.status(), "create playlist").toBe(201);
  const { id } = (await made.json()) as { id: number };
  await page.goto(`/playlist/${id}`);
  const trigger = page.getByRole("button", { name: `Actions for playlist ${name}` });
  await expect(trigger).toBeVisible();
  await settled(page);
  const item = page.getByRole("menuitem", { name: "Rename…" }).or(page.getByRole("dialog").getByRole("button", { name: "Rename…" }));
  const dialog = page.getByRole("dialog", { name: "Rename playlist" });
  await everyWay(
    page,
    info,
    dialog,
    async () => {
      await trigger.focus();
      await page.keyboard.press("Enter");
      await expect(item).toBeVisible();
      await item.focus();
      await page.keyboard.press("Enter");
    },
    trigger,
  );
  // Opened with the pointer, which doesn't focus a menu's trigger.
  await page.locator("main#main").focus();
  await trigger.click();
  await item.click();
  await expect(dialog.getByRole("textbox")).toBeFocused();
  await page.keyboard.press("Escape");
  await closed(page, dialog);
  await expect(trigger).toBeFocused();
  expect((await page.request.delete(`/api/v1/playlists/${id}`)).ok()).toBe(true);
});

test("a dialog the address opened gives focus to the page", async ({ page }, info) => {
  await signIn(page);
  const dialog = page.getByRole("dialog", { name: "Add library" });
  await everyWay(page, info, dialog, async () => void (await page.goto("/admin/libraries?add=1")), page.locator("main#main"));
  await expect(page).toHaveURL(/\/admin\/libraries$/);
});

test("a dialog over a dialog gives focus back one step at a time", async ({ page }) => {
  await signIn(page);
  await page.goto("/admin/libraries");
  const trigger = page.getByRole("button", { name: "More actions for Movies" });
  await expect(trigger).toBeVisible();
  await settled(page);
  await trigger.focus();
  await page.keyboard.press("Enter");
  await page.getByRole("menuitem", { name: "Edit" }).or(page.getByRole("dialog").getByRole("button", { name: "Edit" })).press("Enter");
  const outer = page.getByRole("dialog", { name: "Edit Movies" });
  await expect(outer.getByLabel("Name")).toBeFocused();
  // Marked: while the second dialog is open the first is aria-hidden.
  await outer.getByRole("button", { name: "Browse" }).first().evaluate((el) => el.setAttribute("data-browse", ""));
  const browse = page.locator("[data-browse]");
  await browse.focus();
  await page.keyboard.press("Enter");
  const inner = page.getByRole("dialog", { name: "Choose a folder" });
  await opened(inner);
  await page.keyboard.press("Escape");
  await expect(inner).toHaveCount(0);
  await expect(browse).toBeFocused();
  await page.keyboard.press("Escape");
  await closed(page, outer);
  await expect(trigger).toBeFocused();
});

test("the command palette gives focus back to the card it was opened on, or to the page", async ({ page }, info) => {
  await signIn(page);
  await page.goto("/");
  // The last card of a row, far from the palette's field.
  const row = page.getByRole("region", { name: "Recently added in Movies" });
  await expect(row).toBeVisible();
  await settled(page);
  const palette = page.getByRole("dialog", { name: "Command palette" });
  const open = async () => {
    await page.keyboard.press("Control+k");
    await expect(palette.getByRole("combobox")).toBeFocused();
    await opened(palette);
  };
  // Nothing has focus yet.
  await open();
  await page.keyboard.press("Escape");
  await closed(page, palette);
  await expect(page.locator("main#main")).toBeFocused();

  const card = row.locator("a[href^='/item/'][title]").last();
  for (const close of [() => page.keyboard.press("Escape"), () => goBack(page, info), () => page.mouse.click(page.viewportSize()!.width / 2, 3)]) {
    await card.focus();
    await open();
    await close();
    await closed(page, palette);
    await expect(card).toBeFocused();
  }
});

test("closing a dialog leaves the page where it is and focus on the button, not on a link used before", async ({ page }, info) => {
  await signInAs(page, `dialog-focus-back-${info.project.name}`);
  const libs = (await (await page.request.get("/api/v1/libraries")).json()) as { id: number; name: string }[];
  await page.goto(`/library/${libs.find((l) => l.name === "Catalog")!.id}`);
  const card = page.locator("main a[href^='/item/'][title]").first();
  await expect(card).toBeVisible();
  await settled(page);
  const save = page.getByRole("button", { name: "Save view" });
  const dialog = page.getByRole("dialog", { name: "Save this view" });
  for (const [way, close] of WAYS) {
    await card.focus();
    await save.focus();
    await page.keyboard.press("Enter");
    await expect(dialog.getByRole("textbox")).toBeFocused();
    await close(page, dialog, info);
    await closed(page, dialog);
    await expect(save, `closed by ${way}`).toBeFocused();
  }
  // Leaving for another page and coming back still finds the link that led there.
  await card.focus();
  await page.keyboard.press("Enter");
  await expect(page).toHaveURL(/\/item\/\d+$/);
  await expect(page.getByRole("heading", { level: 1 })).toBeVisible();
  await page.goBack();
  await expect(page).toHaveURL(/\/library\/\d+$/);
  await expect(card).toBeFocused();
});

test("discarding a settings page's changes leaves the page scrolled where it is", async ({ page }) => {
  await signIn(page);
  await page.goto("/admin/transcoding");
  const field = page.getByRole("main").getByRole("spinbutton").last();
  await expect(field).toBeVisible();
  await settled(page);
  await field.scrollIntoViewIfNeeded();
  await field.focus();
  await field.fill("7");
  await field.press("Tab");
  const discard = saveBar(page).getByRole("button", { name: "Discard" });
  await expect(discard).toBeVisible();
  await page.evaluate(() => window.scrollTo(0, 300));
  await expect.poll(() => page.evaluate(() => window.scrollY)).toBeGreaterThan(100);
  const before = await page.evaluate(() => window.scrollY);
  await discard.click();
  await closed(page, saveBar(page));
  expect(await page.evaluate(() => window.scrollY)).toBe(before);
});
