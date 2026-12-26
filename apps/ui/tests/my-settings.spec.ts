import { expect, type Page } from "@playwright/test";
import { signIn } from "./fixtures";
import { hold, refuse } from "./hold";
import { test } from "./test";

/**
 * My settings (DESIGN.md §11): something saved with a button that fails after its page was left
 * is still said, in a toast. Every request is refused here, so the account stays as it is.
 */

/** A 1×1 PNG: enough for the browser to shrink. */
const PNG_1PX = Buffer.from("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8DwHwAFBQIAX8jx0gAAAABJRU5ErkJggg==", "base64");

const toast = (page: Page) => page.getByRole("region", { name: /^Notifications/ }).getByRole("listitem").filter({ hasText: "The server ran into a problem." });

const SAVES = [
  {
    what: "a display name",
    path: "/settings/profile",
    url: "**/api/v1/me",
    method: "PATCH",
    save: async (page: Page) => {
      await page.getByLabel("Display name", { exact: true }).fill("Someone Else");
      await page.getByRole("button", { name: "Save name" }).click();
    },
  },
  {
    what: "an email address",
    path: "/settings/profile",
    url: "**/api/v1/me",
    method: "PATCH",
    save: async (page: Page) => {
      await page.getByLabel(/^Email/).fill("someone.else@example.com");
      await page.getByLabel("Current password").fill("anything at all");
      await page.getByRole("button", { name: "Save email" }).click();
    },
  },
  {
    what: "a profile picture",
    path: "/settings/profile",
    url: "**/api/v1/me/avatar",
    method: "PUT",
    save: (page: Page) => page.getByLabel("Choose a profile picture").setInputFiles({ name: "me.png", mimeType: "image/png", buffer: PNG_1PX }),
  },
  {
    what: "a device's code",
    path: "/settings/devices",
    url: "**/api/v1/me/quick-connect",
    method: "POST",
    save: async (page: Page) => {
      await page.getByRole("main").getByRole("textbox", { name: "Code" }).fill("ABC-DEF");
      await page.getByRole("button", { name: "Approve" }).click();
    },
  },
];

for (const { what, path, url, method, save } of SAVES) {
  test(`${what} that couldn't be saved is said on the page the viewer went to`, async ({ page }) => {
    await signIn(page);
    const request = await hold(page, url, method);
    await page.goto(path);
    await save(page);
    await expect.poll(() => request.asked.length).toBe(1);
    await page.getByRole("navigation", { name: "Main" }).getByRole("link", { name: "Home", exact: true }).click();
    await expect(page.getByRole("main").getByRole("heading", { level: 1, name: "Home" })).toBeVisible();
    request.release(refuse(500, "internal", "disk on fire"));
    await expect(toast(page)).toBeVisible();
  });

  test(`${what} that couldn't be saved is said in its form while that is open`, async ({ page }) => {
    await signIn(page);
    await page.route(url, (route) => (route.request().method() === method ? refuse(500, "internal", "disk on fire")(route) : route.fallback()));
    await page.goto(path);
    await save(page);
    await expect(page.getByRole("main").getByText("The server ran into a problem.").first()).toBeVisible();
    await expect(toast(page)).toHaveCount(0);
  });
}
