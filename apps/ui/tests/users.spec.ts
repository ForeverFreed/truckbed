import { expect, request, type APIRequestContext, type Page } from "@playwright/test";
import { signIn } from "./fixtures";
import { test } from "./test";
import { unique } from "./unique";

/**
 * Server → Users administration (DESIGN.md §11): when each account was last active, the filter
 * for inactive accounts (kept in the URL), and Send reset email in the user dialog. The tiers
 * share one server and other specs add users, so each test makes accounts of its own, named to
 * sort first (`0-...`) and unique per tier and run, and removes them. Email isn't set up on the
 * e2e server and these tests don't change its settings: whether links can be sent comes from a
 * faked `/auth/options`, and the send itself is faked too (crates/api/tests/api/accounts.rs sends
 * the real email).
 */

const BASE = process.env.E2E_BASE ?? "http://127.0.0.1:8431";
const PASSWORD = process.env.E2E_PASSWORD ?? "";

/** The admin's API session, and the accounts made through it (removed at the end). */
class Admin {
  private made: number[] = [];
  private constructor(readonly api: APIRequestContext) {}

  static async open(): Promise<Admin> {
    const api = await request.newContext({ baseURL: BASE });
    const res = await api.post("/api/v1/auth/login", { data: { username: process.env.E2E_USER, password: PASSWORD, client: "playwright" } });
    expect(res.status(), "admin sign-in").toBe(200);
    return new Admin(api);
  }

  async user(username: string, email?: string): Promise<number> {
    const res = await this.api.post("/api/v1/users", { data: { username, password: PASSWORD, email: email ?? null } });
    expect(res.status(), `create user ${username}`).toBe(201);
    const { id } = (await res.json()) as { id: number };
    this.made.push(id);
    return id;
  }

  async close() {
    for (const id of this.made) expect([204, 404], `delete user ${id}`).toContain((await this.api.delete(`/api/v1/users/${id}`)).status());
    await this.api.dispose();
  }
}

/** A user's row on the Users page, by username (the meta line starts "@name · "). */
const row = (page: Page, username: string) => page.locator("li").filter({ hasText: `@${username} · ` });

/** `/auth/options` as the server answers it, with `emailLinks` set to `links`. */
async function fakeEmailLinks(page: Page, links: boolean) {
  await page.route("**/api/v1/auth/options", async (route) => {
    const response = await route.fetch();
    expect(response.status(), "auth options").toBe(200);
    const body = (await response.json()) as Record<string, unknown>;
    await route.fulfill({ response, json: { ...body, emailLinks: links } });
  });
}

const emptyFilter = (page: Page) => page.getByRole("heading", { name: "No account has been inactive for 3 months or more" });

test("last active, and the inactive filter kept in the URL", async ({ page }, info) => {
  const admin = await Admin.open();
  try {
    const idle = unique(info, "0-idle");
    await admin.user(idle);
    await signIn(page);
    await page.goto("/admin/users");
    await expect(row(page, idle)).toContainText("Never active");
    await expect(row(page, "admin")).toContainText(/Last active /);

    const show = page.getByRole("combobox", { name: "Show" });
    await expect(show).toHaveText("All accounts");
    const filtered = page.waitForRequest((r) => r.url().includes("/api/v1/users?inactiveMonths=3"));
    await show.click();
    await page.getByRole("option", { name: "Inactive for 3 months or more", exact: true }).click();
    await filtered;
    await expect(page).toHaveURL(/[?&]inactive=3(&|$)/);
    // Every account on the e2e server was made minutes ago.
    await expect(emptyFilter(page)).toBeVisible();
    await expect(row(page, idle)).toHaveCount(0);

    // The filter is in the URL: a reload keeps it.
    await page.reload();
    await expect(page.getByRole("combobox", { name: "Show" })).toHaveText("Inactive for 3 months or more");
    await expect(emptyFilter(page)).toBeVisible();

    await page.getByRole("combobox", { name: "Show" }).click();
    await page.getByRole("option", { name: "All accounts", exact: true }).click();
    await expect(page).not.toHaveURL(/inactive=/);
    await expect(row(page, idle)).toContainText("Never active");
  } finally {
    await admin.close();
  }
});

test("your own email address and password are left to your profile", async ({ page }, info) => {
  const admin = await Admin.open();
  try {
    const other = unique(info, "0-other");
    await admin.user(other);
    await signIn(page);
    await page.goto("/admin/users");
    const dialog = page.getByRole("dialog");
    const email = dialog.getByRole("textbox", { name: /^Email/ });
    const password = dialog.getByLabel(/^New password/);
    const profile = dialog.getByRole("link", { name: "Open your profile" });

    await row(page, other).getByRole("button", { name: "Edit", exact: true }).click();
    await expect(email).toBeVisible();
    await expect(password).toBeVisible();
    await expect(profile).toHaveCount(0);
    await dialog.getByRole("button", { name: "Cancel" }).click();
    await expect(dialog).toBeHidden();

    await row(page, process.env.E2E_USER ?? "admin").getByRole("button", { name: "Edit", exact: true }).click();
    await expect(dialog.getByRole("textbox", { name: /^Display name/ })).toBeVisible();
    await expect(email).toHaveCount(0);
    await expect(password).toHaveCount(0);
    await profile.click();
    await expect(page).toHaveURL(/\/settings\/profile$/);
    await expect(page.getByRole("main").getByLabel(/^Email/)).toBeVisible();
    await expect(page.getByRole("button", { name: "Change password" })).toBeVisible();
  } finally {
    await admin.close();
  }
});

test("send reset email: offered where it can go, disabled with the reason elsewhere", async ({ page }, info) => {
  const admin = await Admin.open();
  try {
    const withMail = unique(info, "0-mail");
    const withoutMail = unique(info, "0-nomail");
    const mailId = await admin.user(withMail, `${withMail}@example.com`);
    await admin.user(withoutMail);
    await fakeEmailLinks(page, true);
    const sent: string[] = [];
    await page.route("**/api/v1/users/*/password-reset", async (route) => {
      expect(route.request().method()).toBe("POST");
      sent.push(new URL(route.request().url()).pathname);
      await route.fulfill({ status: 202, body: "" });
    });
    await signIn(page);
    await page.goto("/admin/users");

    await row(page, withMail).getByRole("button", { name: "Edit", exact: true }).click();
    let dialog = page.getByRole("dialog");
    const button = dialog.getByRole("button", { name: "Send reset email" });
    await expect(button).toBeEnabled();
    await expect(button).toHaveAccessibleDescription(`Emails ${withMail}@example.com a link for choosing a new password.`);
    await button.click();
    await expect(page.getByText(`Sent ${withMail} a password reset email`, { exact: true })).toBeVisible();
    expect(sent).toEqual([`/api/v1/users/${mailId}/password-reset`]);
    await dialog.getByRole("button", { name: "Cancel" }).click();
    await expect(dialog).toBeHidden();

    await row(page, withoutMail).getByRole("button", { name: "Edit", exact: true }).click();
    dialog = page.getByRole("dialog");
    await expect(dialog.getByRole("button", { name: "Send reset email" })).toBeDisabled();
    await expect(dialog.getByRole("button", { name: "Send reset email" })).toHaveAccessibleDescription("This account has no email address.");
    await dialog.getByRole("button", { name: "Cancel" }).click();
    await expect(dialog).toBeHidden();

    // Without email set up, nobody gets one.
    await page.unroute("**/api/v1/auth/options");
    await fakeEmailLinks(page, false);
    await page.reload();
    await row(page, withMail).getByRole("button", { name: "Edit", exact: true }).click();
    dialog = page.getByRole("dialog");
    await expect(dialog.getByRole("button", { name: "Send reset email" })).toBeDisabled();
    await expect(dialog.getByRole("button", { name: "Send reset email" })).toHaveAccessibleDescription("Reset emails need email set up on this server: a mail server and the server's public address.");
    expect(sent).toHaveLength(1);
  } finally {
    await admin.close();
  }
});
