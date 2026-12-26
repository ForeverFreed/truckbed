import { expect, type Page } from "@playwright/test";
import { test } from "./test";

/**
 * Copy buttons on a server opened over plain HTTP by its address on the local network, where
 * browsers leave out the clipboard API. The test server listens on loopback, which counts as
 * secure, so the browser is told that another name leads there: a real origin that isn't.
 */

const PORT = new URL(process.env.E2E_BASE ?? "http://127.0.0.1:8431").port;
const LAN = `http://truckbed.test:${PORT}`;

test.use({ launchOptions: { args: ["--host-resolver-rules=MAP truckbed.test 127.0.0.1"] } });

/** Signs in on that origin: `signIn` asks from outside the browser, which doesn't know the name. */
async function openOverHttp(page: Page, path: string) {
  await page.goto(`${LAN}/health`);
  const status = await page.evaluate(
    async (data) => (await fetch("/api/v1/auth/login", { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify(data) })).status,
    { username: process.env.E2E_USER, password: process.env.E2E_PASSWORD, client: "playwright" },
  );
  expect(status, "sign in over plain HTTP").toBe(200);
  await page.goto(`${LAN}${path}`);
  expect(await page.evaluate(() => [window.isSecureContext, "clipboard" in navigator]), "no clipboard API here").toEqual([false, false]);
}

/** What the clipboard holds: pasted into a text box, as a person checks it. */
async function pasted(page: Page) {
  await page.evaluate(() => {
    const box = document.createElement("textarea");
    box.id = "paste-here";
    document.body.append(box);
    box.focus();
  });
  await page.keyboard.press("Control+v");
  return page.locator("#paste-here").inputValue();
}

const copied = (page: Page) => page.getByRole("region", { name: /^Notifications/ }).getByRole("listitem").filter({ hasText: "Copied" });

test("a path", async ({ page }) => {
  await openOverHttp(page, "/admin/libraries");
  const path = page.getByRole("main").getByRole("button", { name: /^Copy \// }).first();
  const value = await path.getAttribute("title");
  await path.click();
  await expect(copied(page)).toBeVisible();
  // The button keeps focus: a remote or keyboard user carries on from it.
  await expect(path).toBeFocused();
  expect(await pasted(page)).toBe(value);
});

test("a log line", async ({ page }) => {
  await openOverHttp(page, "/admin/logs");
  const line = page.getByRole("region", { name: "Log" }).getByRole("button").first();
  await expect(line).toBeVisible();
  await line.focus();
  await page.keyboard.press("Enter");
  await expect(copied(page)).toBeVisible();
  expect(await pasted(page)).toMatch(/^\S+ +(ERROR|WARN|INFO|DEBUG|TRACE) +\S/);
});

test("an invite link, inside its dialog", async ({ page }) => {
  await openOverHttp(page, "/admin/users");
  const link = `${LAN}/signup?invite=made-up`;
  await page.route("**/api/v1/invites", (route) =>
    route.request().method() === "POST" ? route.fulfill({ status: 201, json: { token: "made-up", link, emailed: false, emailError: null, invite: { id: 0, email: null } } }) : route.fallback(),
  );
  await page.getByRole("main").getByRole("button", { name: "Invite", exact: true }).click();
  const dialog = page.getByRole("dialog");
  await dialog.getByRole("button", { name: "Create invite" }).click();
  await expect(dialog.getByLabel("Invite link")).toHaveValue(link);
  await dialog.getByRole("button", { name: "Copy link" }).click();
  await expect(copied(page)).toBeVisible();
  await dialog.getByRole("button", { name: "Done" }).click();
  await expect(dialog).toBeHidden();
  expect(await pasted(page)).toBe(link);
});

test("recovery codes, one per line", async ({ page }) => {
  await openOverHttp(page, "/health");
  const codes = ["aaaa-1111", "bbbb-2222", "cccc-3333"];
  await page.route("**/api/v1/me/totp", (route) => route.fulfill({ json: { enabled: true, recoveryCodesLeft: 2 } }));
  await page.route("**/api/v1/me/totp/recovery-codes", (route) => route.fulfill({ json: { codes } }));
  await page.goto(`${LAN}/settings/security`);
  await page.getByRole("button", { name: "Get new recovery codes" }).click();
  const confirm = page.getByRole("dialog");
  await confirm.getByLabel("Current password").fill("anything");
  await confirm.getByRole("button", { name: "Get new recovery codes" }).click();
  await page.getByRole("button", { name: "Copy all" }).click();
  await expect(copied(page)).toBeVisible();
  expect(await pasted(page)).toBe(codes.join("\n"));
});
