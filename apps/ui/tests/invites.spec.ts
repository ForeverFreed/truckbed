import { expect, type Page } from "@playwright/test";
import { signIn } from "./fixtures";
import { hold, refuse } from "./hold";
import { test } from "./test";

/** The invite dialog (Server → Users, DESIGN.md §11) when the server is slow. No invite is made. */

/** Sends the invite form and holds the answer. */
async function send(page: Page) {
  await signIn(page);
  const create = await hold(page, "**/api/v1/invites", "POST");
  await page.goto("/admin/users");
  await page.getByRole("main").getByRole("button", { name: "Invite", exact: true }).click();
  const dialog = page.getByRole("dialog", { name: "Invite" });
  await dialog.getByLabel(/^Note/).fill("for the film club");
  await dialog.getByRole("button", { name: "Create invite" }).click();
  await expect.poll(() => create.asked.length).toBe(1);
  return { dialog, create };
}

const toast = (page: Page, text: string) => page.getByRole("region", { name: /^Notifications/ }).getByRole("listitem").filter({ hasText: text });

test("an invite that fails after its dialog closed is said", async ({ page }) => {
  const { dialog, create } = await send(page);
  await dialog.getByRole("button", { name: "Cancel" }).click();
  await expect(dialog).toBeHidden();
  create.release(refuse(500, "internal", "disk on fire"));
  await expect(toast(page, "The server ran into a problem.")).toBeVisible();
});

test("an invite that fails while its dialog is open is said there only", async ({ page }) => {
  const { dialog, create } = await send(page);
  create.release(refuse(500, "internal", "disk on fire"));
  await expect(dialog.getByRole("alert")).toContainText("The server ran into a problem.");
  await expect(dialog.getByLabel(/^Note/)).toHaveValue("for the film club");
  await expect(toast(page, "The server ran into a problem.")).toHaveCount(0);
});
