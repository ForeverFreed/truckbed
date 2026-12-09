import { expect, request, type APIRequestContext, type Browser, type Page } from "@playwright/test";

/** What the account specs share: accounts.spec.ts and accounts.alone.spec.ts. */

export const BASE = process.env.E2E_BASE ?? "http://127.0.0.1:8431";
export const PASSWORD = "account-e2e-password";
/** Screenshots of the account screens, for review. */
export const ACCOUNT_SHOTS = "/state/screens/account";

/** An API session as the e2e admin. */
export async function adminApi(): Promise<APIRequestContext> {
  const api = await request.newContext({ baseURL: BASE });
  const res = await api.post("/api/v1/auth/login", { data: { username: process.env.E2E_USER, password: process.env.E2E_PASSWORD } });
  expect(res.ok()).toBeTruthy();
  return api;
}

/** A user of this test's own (409: made by an earlier attempt, fine). */
export async function createUser(api: APIRequestContext, username: string, email?: string) {
  const res = await api.post("/api/v1/users", { data: { username, password: PASSWORD, allLibraries: true, email: email ?? null } });
  expect([201, 409]).toContain(res.status());
}

/** Signed in: the app shell's account menu is there. */
export const expectSignedIn = (page: Page) => expect(page.getByRole("button", { name: /^Account/ })).toBeVisible({ timeout: 15_000 });

/** A browser of its own at the lg size, signed out. */
export async function freshPage(browser: Browser, baseURL = BASE) {
  const context = await browser.newContext({ baseURL, locale: "en-US", colorScheme: "dark", reducedMotion: "reduce", viewport: { width: 1440, height: 900 } });
  return { context, page: await context.newPage() };
}
