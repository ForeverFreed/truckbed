import { readFile } from "node:fs/promises";
import { expect, type Page } from "@playwright/test";
import { audit, signIn } from "./fixtures";
import { Admin, forbidden, unique } from "./roles";
import { test } from "./test";
import { settled } from "./wait";

/**
 * Settings export and import for a role that manages part of the settings (DESIGN.md §11): the
 * export says what it covers, on the page and in the file, and a refused import says why. The
 * import's answers are faked: these tests share one server and save none of its settings.
 */

const PART = "Your role manages part of the settings: the file holds only that part, and says so at the top.";
const HEADER = "# Only the settings your role lets you manage are included.";

async function exported(page: Page): Promise<string> {
  const download = page.waitForEvent("download");
  await page.getByRole("link", { name: "Export settings" }).click();
  const file = await download;
  expect(file.suggestedFilename()).toBe("truckbed-settings.toml");
  return readFile(await file.path(), "utf8");
}

test("an export says when it holds only the settings the role manages", async ({ page }, info) => {
  const admin = await Admin.open();
  try {
    const every = (await admin.listRoles()).find((r) => r.builtin === "admin")!.settingsAreas;
    const cases = [
      { name: "Mailers", settingsAreas: ["email"], permissions: [], part: true },
      // Every area, but not the plugins' own settings.
      { name: "Deputies", settingsAreas: every, permissions: [], part: true },
      { name: "Owners", settingsAreas: every, permissions: ["manage_plugins"], part: false },
    ];
    const refused = forbidden(page);
    for (const { name, settingsAreas, permissions, part } of cases) {
      const role = await admin.role({ name: unique(info, name), settingsAreas, permissions });
      const user = await admin.user(unique(info, name.toLowerCase()), role.id);
      await signIn(page, user.username);
      await page.goto("/admin/about");
      await expect(page.getByRole("button", { name: "Import settings" })).toBeVisible();
      await settled(page);
      await expect(page.getByText(PART), name).toHaveCount(part ? 1 : 0);
      const file = await exported(page);
      expect(file, name).toMatch(/^# TruckBed settings, exported from /);
      expect(file.includes(HEADER), `${name}: the file says it's a part`).toBe(part);
    }
    expect(refused, "requests the server refused").toEqual([]);
  } finally {
    await admin.close();
  }
});

const REFUSALS = [
  {
    what: "a section outside the role's areas",
    status: 403,
    code: "forbidden",
    message: "[server]: your role can't do this",
    says: "Nothing was changed. The file has settings your role can't change: [server]: your role can't do this",
  },
  {
    what: "a section the server doesn't know",
    status: 400,
    code: "bad_request",
    message: "unknown field `kitchen`: this request doesn't take it",
    says: "Nothing was changed. The file has something the server can't use: unknown field `kitchen`: this request doesn't take it",
  },
  {
    what: "settings of a plugin the server doesn't have",
    status: 404,
    code: "not_found",
    message: "plugin `x` not found",
    says: "Nothing was changed. The file has settings of a plugin that isn't installed: plugin `x` not found",
  },
  {
    what: "a server whose own config file is broken",
    status: 500,
    code: "config_unreadable",
    message: "the server's config file is broken: it isn't valid TOML at line 4, column 17",
    says: "Nothing was changed. The trouble isn't in this file: the server's config file is broken: it isn't valid TOML at line 4, column 17",
  },
  {
    what: "a plugin's settings while plugins are off",
    status: 503,
    code: "plugins_disabled",
    message: "plugins are turned off on this server (plugins.enabled)",
    says: "Nothing was changed. The file has a plugin's settings, and plugins are turned off: plugins are turned off on this server (plugins.enabled)",
  },
  {
    what: "a value that isn't valid",
    status: 400,
    code: "invalid_settings",
    message: "invalid settings in [email]: smtp_port: must be at least 1",
    says: "Nothing was changed. The file has something the server can't use: invalid settings in [email]: smtp_port: must be at least 1",
  },
  {
    what: "another mail server without its password",
    status: 400,
    code: "secret_required",
    message: "[email] smtp_host changed, and the saved smtp_password was entered for the old value: enter smtp_password again, or remove it",
    says: "Nothing was changed. The file sends a saved password somewhere else, so add that password to the file or make the change on its settings page: [email] smtp_host changed, and the saved smtp_password was entered for the old value: enter smtp_password again, or remove it",
  },
  // Not about the file: the usual words, not a reason that isn't one.
  { what: "a busy server", status: 503, code: "settings_unavailable", message: "settings are unavailable", says: "The server is busy. Try again in a moment." },
];

test("a refused import says why, in words for each reason and with the server's own", async ({ page }) => {
  await signIn(page);
  let answer = REFUSALS[0]!;
  const sent: unknown[] = [];
  await page.route("**/api/v1/settings/import", (route) => {
    sent.push(route.request().postDataJSON());
    return route.fulfill({ status: answer.status, json: { code: answer.code, message: answer.message } });
  });
  await page.goto("/admin/about");
  await expect(page.getByRole("button", { name: "Import settings" })).toBeVisible();
  for (const refusal of REFUSALS) {
    answer = refusal;
    const toml = `# ${refusal.code}\n[email]\nsmtp_port = 465\n`;
    await page.locator("#setting-import input[type=file]").setInputFiles({ name: "mine.toml", mimeType: "application/toml", buffer: Buffer.from(toml) });
    const dialog = page.getByRole("alertdialog").or(page.getByRole("dialog")).filter({ hasText: "Apply the settings in mine.toml?" });
    await dialog.getByRole("button", { name: "Apply settings" }).click();
    await expect(dialog.getByRole("alert"), refusal.what).toHaveText(refusal.says);
    expect(sent[sent.length - 1], refusal.what).toEqual({ toml });
    if (refusal.code === "secret_required") await audit(page, "a refused import");
    await dialog.getByRole("button", { name: "Cancel" }).click();
    await expect(dialog).toHaveCount(0);
  }
  expect(sent).toHaveLength(REFUSALS.length);
});
