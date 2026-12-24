import { expect, test, type Locator, type Page, type TestInfo } from "@playwright/test";
import { audit, signIn } from "./fixtures";

/**
 * Server → Notifications (DESIGN.md §11): adding a destination with its events, Send test,
 * editing it without retyping its secret, turning it off and deleting it; the kinds the
 * server can't send to yet; and the problem a failing destination raises.
 *
 * Nothing leaves the machine: the e2e server can't reach the internet. The webhook points at
 * the e2e server's own `/health`, which turns a POST down (405), so Send test reports a real
 * service error from a real delivery; the one success is answered by `page.route` on the
 * Send test endpoint. Every tier shares the server, so each test names its destinations after
 * its tier and deletes them at the end.
 */

const BASE = process.env.E2E_BASE ?? "http://127.0.0.1:8431";
/** Screenshots for review, with the other screens' (`ui.spec.ts`). */
const SHOTS = "/state/screens/e2e";
const DESTINATIONS = "/api/v1/notifications/destinations";

type Destination = { id: number; name: string; enabled: boolean; secretSet: boolean; events: string[]; kind: string };

/** A name no other tier, repeat or earlier run has used. */
const unique = (info: TestInfo, base: string) => `${base} ${info.project.name}-${info.repeatEachIndex}-${Date.now().toString(36)}`;

async function destinations(page: Page): Promise<Destination[]> {
  const res = await page.request.get(DESTINATIONS);
  expect(res.status(), `GET ${DESTINATIONS}`).toBe(200);
  return (await res.json()) as Destination[];
}

/** Deletes what a test made, whether or not it got that far. */
async function removeAll(page: Page, prefix: string) {
  for (const d of await destinations(page)) {
    if (!d.name.startsWith(prefix)) continue;
    const res = await page.request.delete(`${DESTINATIONS}/${d.id}`);
    expect(res.status(), `delete ${d.name}`).toBe(204);
  }
}

/** `audit`, with the whole page saved for review next to the other screens'. */
async function auditScreen(page: Page, name: string, info: TestInfo) {
  await audit(page, name, { path: `${SHOTS}/pw-${info.project.name}-${name}.png`, fullPage: true });
}

const row = (page: Page, name: string) => page.locator("main li").filter({ has: page.getByRole("heading", { name, exact: true }) });
/** What a row's Send test answered (its button's spinner is a status too). */
const result = (item: Locator) => item.locator("[data-test-result]");

test("a destination is added with its events, tested, edited without its secret, and deleted", async ({ page }, info) => {
  const name = unique(info, "Hook");
  await signIn(page);
  try {
    await page.goto("/admin/notifications");
    await expect(page.getByRole("heading", { name: "Notifications", level: 1 })).toBeVisible();
    // The header's button, or the empty state's while nothing is set up.
    await page.getByRole("button", { name: "Add destination" }).first().click();
    const dialog = page.getByRole("dialog", { name: "Add destination" });
    await expect(dialog).toBeVisible();

    // The e2e server has no email set up: the kind is offered disabled, with the reason and the way.
    const email = dialog.getByRole("radio", { name: "Email" });
    await expect(email).toBeDisabled();
    await expect(dialog.getByText("Email isn't set up on this server.")).toBeVisible();
    await expect(dialog.getByRole("link", { name: "Set up email" })).toHaveAttribute("href", "/admin/users?field=email.smtp_host");

    await dialog.getByLabel("Name", { exact: true }).fill(name);
    await dialog.getByRole("radio", { name: "Webhook" }).click();
    // The events, grouped; a few are ticked to start with.
    for (const group of ["Playback", "Libraries", "Accounts", "Problems"]) await expect(dialog.getByRole("group", { name: group })).toBeVisible();
    const lockout = dialog.getByRole("checkbox", { name: "Signing in is paused after failed attempts" });
    await expect(lockout).not.toBeChecked();
    await lockout.click();
    await dialog.getByRole("checkbox", { name: "Someone starts watching" }).click();
    // A missing URL is said at the field.
    await dialog.getByRole("button", { name: "Add destination" }).click();
    await expect(dialog.getByText("Enter the URL.")).toBeVisible();
    await dialog.getByLabel("URL", { exact: true }).fill(`${BASE}/health`);
    await auditScreen(page, "admin-notifications-add", info);
    await dialog.getByRole("button", { name: "Add destination" }).click();
    await expect(dialog).toBeHidden();

    const item = row(page, name);
    await expect(item).toBeVisible();
    // Started with five ticked; the starting one off and the lockout on.
    await expect(item).toContainText("Webhook · 5 events");
    const saved = (await destinations(page)).find((d) => d.name === name);
    expect(saved?.secretSet, "the URL is saved").toBe(true);
    expect(saved?.events).toContain("sign_in_lockout");
    expect(saved?.events).not.toContain("playback_started");

    // Send test, for real: the server posts to its own /health, which turns a POST down.
    await item.getByRole("button", { name: `Send a test to ${name}` }).click();
    await expect(result(item)).toHaveText(/^The test didn't arrive: HTTP 405/);

    // A test that arrives (the endpoint answered here: nothing outside is reachable).
    await page.route("**/api/v1/notifications/destinations/*/test", (route) => route.fulfill({ json: { ok: true, error: null } }));
    await item.getByRole("button", { name: `Send a test to ${name}` }).click();
    await expect(result(item)).toHaveText(`Test sent to ${name}. Check that it arrived.`);
    await page.unroute("**/api/v1/notifications/destinations/*/test");
    await auditScreen(page, "admin-notifications", info);

    // Edit: the URL isn't shown, and left empty it stays.
    await item.getByRole("button", { name: `Edit ${name}` }).click();
    const edit = page.getByRole("dialog", { name: `Edit ${name}` });
    await expect(edit.getByText("Sends to Webhook. To send somewhere else, add another destination.")).toBeVisible();
    await expect(edit.getByLabel("URL", { exact: true })).toHaveValue("");
    await expect(edit.getByText("A value is saved; it isn't shown. Leave this empty to keep it.")).toBeVisible();
    await edit.getByRole("switch", { name: "Send notifications" }).click();
    await edit.getByRole("button", { name: "Save changes" }).click();
    await expect(edit).toBeHidden();
    await expect(item.getByText("Off", { exact: true })).toBeVisible();
    const edited = (await destinations(page)).find((d) => d.name === name);
    expect(edited?.enabled).toBe(false);
    expect(edited?.secretSet, "the URL was kept").toBe(true);
    // The kept URL still answers the same way.
    await item.getByRole("button", { name: `Send a test to ${name}` }).click();
    await expect(result(item)).toHaveText(/^The test didn't arrive: HTTP 405/);

    // Delete, behind a confirmation.
    await item.getByRole("button", { name: `Delete ${name}` }).click();
    const confirm = page.getByRole("dialog", { name: `Delete \u201c${name}\u201d?` });
    await expect(confirm).toContainText("Notifications stop going there.");
    await confirm.getByRole("button", { name: "Delete" }).click();
    await expect(item).toHaveCount(0);
  } finally {
    await removeAll(page, name);
  }
});

test("each kind asks for what it needs", async ({ page }, info) => {
  const name = unique(info, "Kinds");
  await signIn(page);
  try {
    await page.goto("/admin/notifications");
    await page.getByRole("button", { name: "Add destination" }).first().click();
    const dialog = page.getByRole("dialog", { name: "Add destination" });
    await dialog.getByLabel("Name", { exact: true }).fill(name);
    await expect(dialog.getByRole("radio", { name: "Discord" })).toBeChecked();
    await expect(dialog.getByLabel("Webhook URL")).toHaveAttribute("type", "password");
    await dialog.getByRole("radio", { name: "ntfy" }).click();
    await expect(dialog.getByLabel("Server", { exact: true })).toHaveValue("https://ntfy.sh");
    await expect(dialog.getByLabel(/^Access token/)).toBeVisible();
    await dialog.getByRole("radio", { name: "Telegram" }).click();
    await dialog.getByRole("button", { name: "Add destination" }).click();
    await expect(dialog.getByText("Enter the bot token.")).toBeVisible();
    await expect(dialog.getByText("Enter the chat id.")).toBeVisible();
    // What the server refuses is said in the dialog, with its reason.
    await dialog.getByLabel("Bot token").fill("not a token");
    await dialog.getByLabel("Chat id").fill("-1001234567890");
    await dialog.getByRole("button", { name: "Add destination" }).click();
    await expect(dialog.getByRole("alert")).toContainText("The server didn't accept this: a bot token looks like");
    await auditScreen(page, "admin-notifications-telegram", info);
    await dialog.getByRole("button", { name: "Cancel" }).click();
    await expect(dialog).toBeHidden();
    expect((await destinations(page)).some((d) => d.name === name), "nothing was added").toBe(false);
  } finally {
    await removeAll(page, name);
  }
});

test("an ntfy server's new address asks for the access token again", async ({ page }, info) => {
  const name = unique(info, "Moved");
  await signIn(page);
  try {
    const made = await page.request.post(DESTINATIONS, {
      data: { name, kind: "ntfy", enabled: false, events: [], serverUrl: "http://ntfy.example", topic: "alerts", secret: "tk_saved" },
    });
    expect(made.status(), await made.text()).toBe(201);
    await page.goto("/admin/notifications");
    await page.getByRole("button", { name: `Edit ${name}` }).click();
    const edit = page.getByRole("dialog", { name: `Edit ${name}` });
    await edit.getByLabel("Server", { exact: true }).fill("http://other.example");
    await edit.getByRole("button", { name: "Save changes" }).click();
    const token = edit.getByLabel(/^Access token/);
    await expect(edit.getByText("The saved token was entered for another server. Enter it again, or remove it.")).toBeVisible();
    await expect(token).toHaveAttribute("aria-invalid", "true");
    await token.fill("tk_new");
    await edit.getByRole("button", { name: "Save changes" }).click();
    await expect(edit).toBeHidden();
    expect((await destinations(page)).find((d) => d.name === name)?.secretSet).toBe(true);
  } finally {
    await removeAll(page, name);
  }
});

test("a destination that isn't getting through is a server problem that links to the page", async ({ page }) => {
  await signIn(page);
  await page.route("**/api/v1/system/problems", (route) =>
    route.fulfill({ json: [{ code: "notification_failing", severity: "warning", params: { destination: "Den", destinationId: "1" }, detail: "HTTP 404: Unknown Webhook" }] }),
  );
  await page.goto("/admin/general");
  await page.getByRole("button", { name: "1 server problem" }).click();
  const panel = page.getByRole("dialog", { name: "Server problems" });
  await expect(panel).toContainText("Notifications to Den aren't getting through.");
  await expect(panel.getByRole("link", { name: "Go to notifications" })).toHaveAttribute("href", "/admin/notifications");
});
