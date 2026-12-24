import { expect, test, type Page } from "@playwright/test";
import { signIn } from "./fixtures";

/**
 * The Add destination dialog (DESIGN.md §11): a secret belongs to the kind of destination it was
 * typed for. The requests are read
 * and answered here, so nothing is saved and nothing leaves the machine.
 */

const DISCORD = "https://discord.example/api/webhooks/1/only-for-discord";

/** The bodies of the destinations the page tries to add; none is made. */
async function captureAdds(page: Page) {
  const bodies: Record<string, unknown>[] = [];
  await page.route("**/api/v1/notifications/destinations", async (route) => {
    if (route.request().method() !== "POST") return route.continue();
    const body = route.request().postDataJSON() as Record<string, unknown>;
    bodies.push(body);
    await route.fulfill({ status: 201, json: { id: 0, name: body.name, kind: body.kind, enabled: true, events: [], secretSet: "secret" in body } });
  });
  return bodies;
}

async function openDialog(page: Page) {
  await signIn(page);
  const bodies = await captureAdds(page);
  await page.goto("/admin/notifications");
  await page.getByRole("button", { name: "Add destination" }).first().click();
  const dialog = page.getByRole("dialog", { name: "Add destination" });
  await dialog.getByLabel("Name", { exact: true }).fill("Den");
  const pick = (kind: string) => dialog.getByRole("radio", { name: kind }).click();
  const add = () => dialog.getByRole("button", { name: "Add destination" }).click();
  return { dialog, bodies, pick, add };
}

test("a Discord URL typed first isn't sent to an ntfy server as its token", async ({ page }) => {
  const { dialog, bodies, pick, add } = await openDialog(page);
  await dialog.getByLabel("Webhook URL").fill(DISCORD);
  await pick("ntfy");
  await dialog.getByLabel("Topic").fill("alerts");
  await add();
  await expect(dialog).toBeHidden();
  expect(bodies).toHaveLength(1);
  expect(bodies[0]).toMatchObject({ kind: "ntfy", topic: "alerts" });
  expect(bodies[0]).not.toHaveProperty("secret");
});

test("each kind keeps its own secret, and only its own is sent", async ({ page }) => {
  const { dialog, bodies, pick, add } = await openDialog(page);
  await dialog.getByLabel("Webhook URL").fill(DISCORD);
  // Another kind that needs a secret asks for its own; its message goes with it.
  await pick("Telegram");
  await dialog.getByLabel("Chat id").fill("-1001234567890");
  await add();
  await expect(dialog.getByText("Enter the bot token.")).toBeVisible();
  expect(bodies).toHaveLength(0);
  await dialog.getByLabel("Bot token").fill("1:telegram");
  await pick("Webhook");
  await expect(dialog.getByLabel("URL", { exact: true })).toHaveValue("");
  await expect(dialog.getByText("Enter the bot token.")).toHaveCount(0);
  // Back at the first kind, what was typed for it is still there.
  await pick("Discord");
  await expect(dialog.getByLabel("Webhook URL")).toHaveValue(DISCORD);
  await add();
  await expect(dialog).toBeHidden();
  expect(bodies).toHaveLength(1);
  expect(bodies[0]).toMatchObject({ kind: "discord", secret: DISCORD });
  expect(JSON.stringify(bodies)).not.toContain("1:telegram");
});
