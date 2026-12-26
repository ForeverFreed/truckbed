import { expect, type Locator, type Page } from "@playwright/test";
import { signIn } from "./fixtures";
import { hold, refuse } from "./hold";
import { test } from "./test";
import { idle, settled } from "./wait";

/**
 * The app asks who is signed in when it opens, and again whenever the viewer comes back to the tab
 * or a request is refused. Asking again keeps what is on the screen (DESIGN.md §11.1): the page goes
 * only when the answer says that somebody else is signed in, or nobody.
 */

const ME = "**/api/v1/auth/me";
const nobody = refuse(401, "unauthorized", "not signed in");
const username = (page: Page) => page.getByLabel("Username or email");
const signInButton = (page: Page) => page.getByRole("button", { name: "Sign in", exact: true });

/** The viewer comes back to the tab, which asks again who is signed in; `minutes` later where a fresh answer counts for a while. */
async function comeBack(page: Page, minutes = 0) {
  if (minutes) await page.clock.setSystemTime(Date.now() + minutes * 60_000);
  await page.evaluate(() => document.dispatchEvent(new Event("visibilitychange", { bubbles: true })));
}

/** Marks the element: a page taken away and put back would have a new one, without the mark. */
const mark = (el: Locator) => el.evaluate((node) => node.setAttribute("data-marked", ""));

/** The sign-in page with a name typed and the focus in its field. The next ask is held back. */
async function typing(page: Page) {
  await page.goto("/");
  await username(page).fill("riley");
  await settled(page);
  await mark(username(page));
  const ask = await hold(page, ME);
  const kept = async (when: string) => {
    await expect(username(page), when).toHaveValue("riley");
    await expect(username(page), when).toBeFocused();
    await expect(username(page), when).toHaveAttribute("data-marked");
  };
  return { ask, kept };
}

test("coming back to the tab leaves the sign-in page as it is, with the name typed and the focus", async ({ page }) => {
  const { ask, kept } = await typing(page);
  await comeBack(page);
  await expect.poll(() => ask.asked.length).toBe(1);
  await idle(page);
  await kept("while it is being asked");
  await page.keyboard.type("-2");
  await expect(username(page)).toHaveValue("riley-2");
  await username(page).fill("riley");
  const answered = page.waitForResponse(ME);
  ask.release(nobody);
  expect((await answered).status()).toBe(401);
  await idle(page);
  await kept("once it is answered");
});

test("an ask that gets no answer leaves the sign-in page too", async ({ page }) => {
  const { ask, kept } = await typing(page);
  await comeBack(page);
  await expect.poll(() => ask.asked.length).toBe(1);
  const failed = page.waitForEvent("requestfailed", (r) => r.url().endsWith("/auth/me"));
  ask.release((route) => route.abort("connectionrefused"));
  await failed;
  await idle(page);
  await kept("after the ask failed");
});

test("signing in while it is being asked again stays signed in", async ({ page }) => {
  const { ask } = await typing(page);
  await comeBack(page);
  await expect.poll(() => ask.asked.length).toBe(1);
  await username(page).fill(process.env.E2E_USER!);
  await page.getByLabel("Password", { exact: true }).fill(process.env.E2E_PASSWORD!);
  await signInButton(page).click();
  const main = page.getByRole("navigation", { name: "Main" });
  await expect(main).toBeVisible();
  await mark(main);
  // The answer is about the time before.
  const answered = page.waitForResponse(ME);
  ask.release(nobody);
  expect((await answered).status()).toBe(401);
  await idle(page);
  await expect(main).toHaveAttribute("data-marked");
  await expect(signInButton(page)).toHaveCount(0);
});

test("somebody who signed in in another tab gets the app on coming back", async ({ page }) => {
  await page.goto("/");
  await expect(signInButton(page)).toBeVisible();
  await settled(page);
  await signIn(page);
  await comeBack(page);
  await expect(page.getByRole("navigation", { name: "Main" })).toBeVisible();
  await expect(signInButton(page)).toHaveCount(0);
});

test("signing out leads to the sign-in page", async ({ page }) => {
  await signIn(page);
  await page.goto("/libraries");
  await page.getByRole("button", { name: /^Account: / }).click();
  await page.getByRole("menuitem", { name: "Sign out" }).click();
  await expect(signInButton(page)).toBeVisible();
  await expect(page.getByRole("navigation", { name: "Main" })).toHaveCount(0);
  expect((await page.request.get("/api/v1/auth/me")).status(), "the session is over").toBe(401);
});

test.describe("a session that ended elsewhere leads to the sign-in page", () => {
  /** On a page of the app, with the session gone on the server. */
  async function ended(page: Page) {
    await signIn(page);
    await page.goto("/libraries");
    await expect(page.getByRole("main").getByRole("heading", { level: 1, name: "Libraries" })).toBeVisible();
    await settled(page);
    expect((await page.request.post("/api/v1/auth/logout")).ok()).toBe(true);
  }

  test("on the next request", async ({ page }) => {
    await ended(page);
    await page.locator("main a[href^='/library/']").first().click();
    await expect(signInButton(page)).toBeVisible();
    await expect(page.getByRole("navigation", { name: "Main" })).toHaveCount(0);
  });

  test("on coming back to the tab, with nothing else refused", async ({ page }) => {
    await ended(page);
    // Every other request waits: only the answer to who is signed in can say it.
    await page.route("**/api/v1/**", (route) => (/\/(auth\/|appearance$|setup$)/.test(route.request().url()) ? route.fallback() : undefined));
    await comeBack(page, 10);
    await expect(signInButton(page)).toBeVisible();
    await expect(page.getByRole("navigation", { name: "Main" })).toHaveCount(0);
  });
});

test("one refused request leaves the app alone while the session is good", async ({ page }) => {
  await signIn(page);
  await page.goto("/search");
  const box = page.getByRole("main").getByRole("searchbox");
  await expect(box).toBeVisible();
  await settled(page);
  await mark(box);
  await page.route("**/api/v1/search?*", nobody);
  const ask = await hold(page, ME);
  await box.fill("pattern");
  await expect.poll(() => ask.asked.length).toBeGreaterThan(0);
  await idle(page);
  await expect(box, "while it is being asked").toHaveAttribute("data-marked");
  const answered = page.waitForResponse(ME);
  ask.release((route) => route.continue());
  expect((await answered).status()).toBe(200);
  await idle(page);
  await expect(box).toHaveAttribute("data-marked");
  await expect(box).toHaveValue("pattern");
});
