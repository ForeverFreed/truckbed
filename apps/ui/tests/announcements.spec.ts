import { expect, type ElementHandle, type Locator, type Page } from "@playwright/test";
import { signIn, signInAs } from "./fixtures";
import { test } from "./test";
import { idle, settled } from "./wait";

/**
 * What a screen reader is told without going to look (DESIGN.md §6.1, §6.5, §9, §13): a form that
 * can't be sent puts focus on the first field that is wrong, and what changes by itself is said
 * by a live region that was there before its text.
 * Nothing is saved: answers that would change the server are faked in the browser.
 */

/** The page's one region for announcements that have no place of their own (`lib/announce.ts`). */
const announcer = (page: Page) => page.locator("body > [data-announcer]");

/** The region is a polite live region, empty, and still the same element when it says `text`. */
async function says(region: ElementHandle<HTMLElement | SVGElement>, now: Locator, text: string | RegExp) {
  await expect(now).toHaveText(text);
  expect(await now.evaluate((el, before) => el === before, region), "the same element as before").toBe(true);
}

test("a form that can't be sent moves focus to the first field that is wrong", async ({ page }) => {
  await signIn(page);
  await page.goto("/settings/profile");
  await page.getByRole("button", { name: "Change password" }).click();
  const dialog = page.getByRole("dialog", { name: "Change password" });
  const current = dialog.getByLabel("Current password");
  const next = dialog.getByLabel("New password", { exact: true });
  const confirm = dialog.getByLabel("Confirm");
  const submit = dialog.getByRole("button", { name: "Change password" });
  await expect(current).toBeFocused();

  // The first of two, from the button; it is described by what is wrong with it.
  await current.fill("not-my-password");
  await next.fill("short");
  await confirm.fill("other");
  await submit.click();
  await expect(next).toBeFocused();
  await expect(next).toHaveAccessibleDescription("Use at least 8 characters.");
  await next.fill("a-long-password");
  await submit.click();
  await expect(confirm).toBeFocused();

  // The server's refusal comes later, and does the same.
  await page.route("**/api/v1/auth/password", (route) => route.fulfill({ status: 403, json: { code: "forbidden", message: "wrong password" } }));
  await confirm.fill("a-long-password");
  await submit.click();
  await expect(current).toBeFocused();
  await expect(current).toHaveAttribute("aria-invalid", "true");
});

test("a refusal that comes after you moved on leaves focus where you are", async ({ page }) => {
  await signIn(page);
  await page.goto("/settings/profile");
  await page.getByRole("button", { name: "Change password" }).click();
  const dialog = page.getByRole("dialog", { name: "Change password" });
  let answer = () => {};
  const held = new Promise<void>((resolve) => (answer = resolve));
  await page.route("**/api/v1/auth/password", async (route) => {
    await held;
    await route.fulfill({ status: 403, json: { code: "forbidden", message: "wrong password" } });
  });
  await dialog.getByLabel("Current password").fill("not-my-password");
  await dialog.getByLabel("New password", { exact: true }).fill("a-long-password");
  await dialog.getByLabel("Confirm").fill("a-long-password");
  const sent = page.waitForRequest("**/api/v1/auth/password");
  await dialog.getByRole("button", { name: "Change password" }).click();
  await sent;
  await dialog.getByLabel("New password", { exact: true }).focus();
  answer();
  await expect(dialog.getByLabel("Current password")).toHaveAttribute("aria-invalid", "true");
  await idle(page);
  await expect(dialog.getByLabel("New password", { exact: true })).toBeFocused();
});

test("an error at the field you are in is read out, from a region that was there before", async ({ page }, info) => {
  await signInAs(page, `announce-field-${info.project.name}`);
  const made = await page.request.post("/api/v1/playlists", { data: { name: `Field ${info.repeatEachIndex}` } });
  expect(made.status(), "create playlist").toBe(201);
  const { id } = (await made.json()) as { id: number };
  await page.goto(`/playlist/${id}`);
  await settled(page);
  const region = await announcer(page).elementHandle({ timeout: 5_000 });
  await expect(announcer(page)).toHaveAttribute("aria-live", "polite");
  await expect(announcer(page)).toBeEmpty();
  await page.getByRole("button", { name: /^Actions for playlist/ }).click();
  await page.getByRole("menuitem", { name: "Rename…" }).or(page.getByRole("dialog").getByRole("button", { name: "Rename…" })).click();
  const dialog = page.getByRole("dialog", { name: "Rename playlist" });
  const name = dialog.getByRole("textbox", { name: "Name" });
  await name.fill("");
  await name.press("Enter");
  await expect(name).toBeFocused();
  await expect(name).toHaveAccessibleDescription("Enter a name.");
  await says(region!, announcer(page), "Enter a name.");
  // Not hidden from assistive tech with the rest of the page behind the dialog.
  await expect(announcer(page)).not.toHaveAttribute("aria-hidden", "true");
  // From the button, focus goes to the field; being read there, the error isn't said a second time.
  await dialog.getByRole("button", { name: "Rename", exact: true }).click();
  await expect(name).toBeFocused();
  await idle(page);
  await expect(announcer(page)).toBeEmpty();
  expect((await page.request.delete(`/api/v1/playlists/${id}`)).ok()).toBe(true);
});

test("losing the server is said by a region that was there before, and it empties when the server is back", async ({ page }) => {
  await signIn(page);
  await page.goto("/");
  await expect(page.getByRole("heading", { name: /Recently added/ }).first()).toBeVisible();
  const banner = page.locator("header ~ [role=status]");
  await expect(banner).toHaveAttribute("aria-live", "polite");
  await expect(banner).toBeEmpty();
  const region = await banner.elementHandle();
  // The health probe would otherwise bring the page back online.
  await page.route("**/health", (route) => route.abort("connectionrefused"));
  await page.evaluate(() => window.dispatchEvent(new Event("offline")));
  await says(region!, banner, "Can't reach the server. Retrying…");
  await expect(banner).toBeVisible();
  await page.unroute("**/health");
  await page.evaluate(() => window.dispatchEvent(new Event("online")));
  await says(region!, banner, "");
});

test("the selection's count is said by a region that was there before", async ({ page }, info) => {
  await signInAs(page, `announce-count-${info.project.name}`);
  const libs = (await (await page.request.get("/api/v1/libraries")).json()) as { id: number; name: string }[];
  await page.goto(`/library/${libs.find((l) => l.name === "Catalog")!.id}`);
  const cards = page.locator("main a[href^='/item/'][aria-keyshortcuts]");
  await expect(cards.first()).toBeVisible();
  await settled(page);
  await expect(announcer(page)).toBeEmpty();
  const region = await announcer(page).elementHandle();
  await cards.first().focus();
  await page.keyboard.press("x");
  await says(region!, announcer(page), "1 selected");
  await cards.nth(1).focus();
  await page.keyboard.press("x");
  await says(region!, announcer(page), "2 selected");
  // Said once: the bar shows the count without a region of its own around it.
  const bar = page.getByRole("region", { name: "Selection" });
  await expect(bar).toContainText("2 selected");
  await expect(bar.locator("[aria-live], [role=status]").filter({ hasText: "selected" })).toHaveCount(0);
  await page.keyboard.press("Escape");
  await expect(bar).toHaveCount(0);
  await expect(announcer(page)).toBeEmpty();
});

test("a form's error is said by a region that was there before", async ({ page }) => {
  await page.goto("/");
  await expect(page.getByRole("heading", { name: "Sign in" })).toBeVisible();
  const error = page.locator("form [role=alert]");
  await expect(error).toBeEmpty();
  const region = await error.elementHandle();
  await page.getByLabel("Username or email").fill("nobody");
  await page.getByLabel("Password").fill("wrong-password");
  await page.route("**/api/v1/auth/login", (route) => route.fulfill({ status: 401, json: { code: "unauthorized", message: "no" } }));
  await page.getByRole("button", { name: "Sign in", exact: true }).click();
  await says(region!, error, "Wrong username or password.");
});

test("a button at work keeps its name, and that it works is said outside it", async ({ page }) => {
  await signIn(page);
  await page.goto("/settings/profile");
  await settled(page);
  const region = await announcer(page).elementHandle();
  await page.getByRole("button", { name: "Change password" }).click();
  const dialog = page.getByRole("dialog", { name: "Change password" });
  let answer = () => {};
  const held = new Promise<void>((resolve) => (answer = resolve));
  await page.route("**/api/v1/auth/password", async (route) => {
    await held;
    await route.fulfill({ status: 500, json: { code: "internal", message: "no" } });
  });
  await dialog.getByLabel("Current password").fill("not-my-password");
  await dialog.getByLabel("New password", { exact: true }).fill("a-long-password");
  await dialog.getByLabel("Confirm").fill("a-long-password");
  const submit = dialog.locator("button[type=submit]");
  const width = (await submit.boundingBox())!.width;
  await submit.click();
  await says(region!, announcer(page), "Working…");
  await expect(submit).toHaveAttribute("aria-busy", "true");
  await expect(submit).toHaveAccessibleName("Change password");
  await expect(submit.locator("[role=status], [aria-live]")).toHaveCount(0);
  expect((await submit.boundingBox())!.width, "as wide as before").toBe(width);
  answer();
  await expect(submit).not.toHaveAttribute("aria-busy", "true");
  await expect(announcer(page)).toBeEmpty();
});

test("the announcer takes no room on the page", async ({ page }) => {
  await page.goto("/");
  await expect(page.getByRole("heading", { name: "Sign in" })).toBeVisible();
  // As tall as the window and no taller, whatever else is on it.
  await page.addStyleTag({ content: "#root { display: block; height: 100vh; overflow: hidden }" });
  await expect(announcer(page)).toBeAttached();
  expect(await page.evaluate(() => document.documentElement.scrollHeight - window.innerHeight)).toBe(0);
});
