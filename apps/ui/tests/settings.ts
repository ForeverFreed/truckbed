import { expect, type Page } from "@playwright/test";

/** What the settings specs share: settings.spec.ts and settings.alone.spec.ts. */

/** Signs `page` in, as the e2e admin unless `username` says otherwise. */
export async function signIn(page: Page, username = process.env.E2E_USER) {
  const res = await page.request.post("/api/v1/auth/login", {
    data: { username, password: process.env.E2E_PASSWORD, client: "playwright" },
  });
  expect(res.ok()).toBeTruthy();
}

/** The sticky bar of a settings page with unsaved edits. */
export const saveBar = (page: Page) => page.getByRole("region", { name: "Unsaved changes" });
