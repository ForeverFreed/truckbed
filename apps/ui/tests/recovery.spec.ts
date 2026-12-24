import { expect, test, type Page } from "@playwright/test";
import { signIn } from "./fixtures";
import { settled } from "./wait";

/**
 * The app survives what goes wrong around it (DESIGN.md §9): a background refetch that fails
 * leaves the page alone. Everything here is faked in the browser; the server isn't changed.
 */

/**
 * The viewer comes back to the tab after a while away: what the page knows has gone stale, and
 * TanStack Query asks for it again. Only the page's date moves on; its timers run as before.
 */
async function comeBackLater(page: Page) {
  await page.clock.setSystemTime(Date.now() + 10 * 60_000);
  await page.evaluate(() => document.dispatchEvent(new Event("visibilitychange", { bubbles: true })));
}

const isSetup = (url: string) => new URL(url).pathname === "/api/v1/setup";

test("a server that can't answer whether it is set up doesn't take the running app away", async ({ page }) => {
  await signIn(page);
  await page.goto("/search");
  const box = page.getByRole("main").getByRole("searchbox");
  await expect(box).toBeVisible();
  await settled(page);
  // The element itself: a page taken away and put back would have a new one.
  const before = (await box.elementHandle())!;

  await page.route("**/api/v1/setup", (route) => route.abort("connectionrefused"));
  // Who is signed in is asked again at the same moment, so its answer shows the refetch happened.
  const me = page.waitForResponse((r) => new URL(r.url()).pathname === "/api/v1/auth/me");
  await comeBackLater(page);
  expect((await me).status()).toBe(200);
  await settled(page);

  await expect(page.getByRole("alert")).toHaveCount(0);
  expect(await before.evaluate((el) => el.isConnected), "the page is the same one").toBe(true);
});

test("first-run setup keeps what was typed when a refetch fails", async ({ page }) => {
  await page.route("**/api/v1/setup", (route) => route.fulfill({ json: { setupRequired: true } }));
  await page.goto("/");
  const username = page.getByLabel("Username");
  await username.fill("owner");
  await settled(page);

  await page.unroute("**/api/v1/setup");
  await page.route("**/api/v1/setup", (route) => route.abort("connectionrefused"));
  const failed = page.waitForEvent("requestfailed", (r) => isSetup(r.url()));
  await comeBackLater(page);
  await failed;
  await settled(page);

  await expect(page.getByRole("alert")).toHaveCount(0);
  await expect(username).toHaveValue("owner");
});
