import { expect, type Page } from "@playwright/test";
import { signIn } from "./fixtures";
import { test } from "./test";
import { settled } from "./wait";

/**
 * A form whose input the server refuses says why, at the field it is about (DESIGN.md §6.5). The
 * refusal's code says which field, whatever its message reads like.
 * Nothing is saved: every answer that would change the shared server is faked in the browser.
 */

const RULE = "Use up to 64 letters, digits or . _ - @, and no spaces.";

type Refusal = { code: string; message: string };

/** Answers `POST path` with a 400 and `refusal()`, and counts the requests; anything else goes through. */
async function refuse(page: Page, path: string, refusal: () => Refusal) {
  const sent = { count: 0 };
  await page.route(`**${path}`, (route) => {
    if (route.request().method() !== "POST") return route.fallback();
    sent.count++;
    return route.fulfill({ status: 400, json: refusal() });
  });
  return sent;
}

test("first-run setup says the username rule, checks it, and shows why the server refused", async ({ page }) => {
  await page.route("**/api/v1/setup", (route) => route.fulfill({ json: { setupRequired: true } }));
  let refusal: Refusal = { code: "invalid_password", message: "at most 1024 bytes for a password" };
  const sent = await refuse(page, "/api/v1/setup", () => refusal);
  await page.goto("/");
  const username = page.getByLabel("Username");
  const password = page.getByLabel("Password", { exact: true });
  await expect(username).toHaveAccessibleDescription(RULE);
  await page.getByLabel("Setup token").fill("a-token");
  await password.fill("a-long-password");
  await page.getByLabel("Confirm").fill("a-long-password");
  const submit = page.getByRole("button", { name: "Create admin account" });

  // A space: stopped in the form.
  await username.fill("Jane Smith");
  await submit.click();
  await expect(username).toHaveAttribute("aria-invalid", "true");
  await expect(username).toHaveAccessibleDescription(RULE);
  expect(sent.count, "nothing sent").toBe(0);

  // The server's reason, at the field it names.
  await username.fill("jane");
  await submit.click();
  await expect(password).toHaveAccessibleDescription("The server didn't accept this: at most 1024 bytes for a password");
  await expect(username).not.toHaveAttribute("aria-invalid", "true");
  expect(sent.count).toBe(1);
  refusal = { code: "invalid_username", message: "1-64 letters, digits or . _ - @ for a username" };
  await submit.click();
  await expect(username).toHaveAccessibleDescription(`The server didn't accept this: ${refusal.message}`);
  // One that names no field is the form's.
  refusal = { code: "bad_request", message: "password managers aside, the display name must be 1-64 characters" };
  await submit.click();
  await expect(page.getByRole("alert")).toHaveText(`The server didn't accept this: ${refusal.message}`);
  await expect(username, "what was typed stays").toHaveValue("jane");
});

test("a library folder the server can't read is refused at the folder, with the reason", async ({ page }) => {
  await signIn(page);
  let refusal: Refusal = {
    code: "invalid_folder",
    message: "`/media/nope` is not a folder the server can read (inside a container, use the container path)",
  };
  await refuse(page, "/api/v1/libraries", () => refusal);
  await page.goto("/admin/libraries?add=1");
  const dialog = page.getByRole("dialog", { name: "Add library" });
  await dialog.getByLabel("Name").fill("Films");
  await dialog.getByRole("textbox", { name: "Folder 1" }).fill("/media/movies");
  await dialog.getByRole("button", { name: "Add another folder" }).click();
  await dialog.getByRole("textbox", { name: "Folder 2" }).fill("/media/nope");
  const add = dialog.getByRole("button", { name: "Add and scan" });
  await add.click();
  await expect(dialog.getByRole("group", { name: "Folders" }).getByRole("alert")).toHaveText(`The server didn't accept this: ${refusal.message}`);
  await expect(dialog.getByRole("textbox", { name: "Folder 2" })).toHaveAttribute("aria-invalid", "true");
  await expect(dialog.getByRole("textbox", { name: "Folder 1" })).not.toHaveAttribute("aria-invalid", "true");

  // Not about a folder: the form's.
  refusal = { code: "bad_request", message: "a library's name can't be `/media/nope`" };
  await add.click();
  await expect(dialog.getByRole("alert")).toHaveText(`The server didn't accept this: ${refusal.message}`);
  await expect(dialog.getByRole("group", { name: "Folders" }).getByRole("alert")).toHaveCount(0);
  await expect(dialog.getByLabel("Name")).toHaveValue("Films");
});

test("adding a user says the username rule, and doesn't blame the email address for another refusal", async ({ page }) => {
  await signIn(page);
  let refusal: Refusal = { code: "invalid_username", message: "1-64 letters, digits or . _ - @ for a username" };
  const sent = await refuse(page, "/api/v1/users", () => refusal);
  await page.goto("/admin/users");
  await settled(page);
  await page.getByRole("button", { name: "Add user" }).click();
  const dialog = page.getByRole("dialog", { name: "Add user" });
  const username = dialog.getByLabel("Username");
  const email = dialog.getByLabel("Email");
  await expect(username).toHaveAccessibleDescription(RULE);
  await dialog.getByLabel("Password", { exact: true }).fill("a-long-password");
  await email.fill("jane@example.test");
  const create = dialog.getByRole("button", { name: "Create user" });

  await username.fill("Jane Smith");
  await create.click();
  await expect(username).toHaveAttribute("aria-invalid", "true");
  await expect(username).toHaveAccessibleDescription(RULE);
  expect(sent.count, "nothing sent").toBe(0);

  await username.fill("jane");
  await create.click();
  await expect(username).toHaveAccessibleDescription(`The server didn't accept this: ${refusal.message}`);
  await expect(email).not.toHaveAttribute("aria-invalid", "true");
  refusal = { code: "bad_request", message: "no role for this email address" };
  await create.click();
  await expect(dialog.getByRole("alert")).toHaveText(`The server didn't accept this: ${refusal.message}`);
  await expect(email).not.toHaveAttribute("aria-invalid", "true");
  // The address itself refused: said at the address.
  refusal = { code: "invalid_email", message: "that isn't one" };
  await create.click();
  await expect(email).toHaveAccessibleDescription("Enter an email address like name@example.com.");
});
