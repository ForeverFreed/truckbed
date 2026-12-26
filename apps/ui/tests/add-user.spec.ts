import { expect, type Page } from "@playwright/test";
import { signIn } from "./fixtures";
import { hold, refuse } from "./hold";
import { test } from "./test";

/**
 * The Add user dialog (DESIGN.md §11): every new account starts from an empty form. The specs
 * read what is sent; the server's answer is faked, so no account is made.
 */

/** The bodies of the accounts the page tries to make. */
async function captureCreates(page: Page) {
  const bodies: Record<string, unknown>[] = [];
  await page.route("**/api/v1/users", async (route) => {
    if (route.request().method() !== "POST") return route.continue();
    bodies.push(route.request().postDataJSON() as Record<string, unknown>);
    await route.fulfill({ status: 201, json: {} });
  });
  return bodies;
}

const dialogOf = (page: Page) => page.getByRole("dialog", { name: "Add user" });
const openAdd = (page: Page) => page.getByRole("main").getByRole("button", { name: "Add user" }).click();

/** Fills the whole form for the first person. */
async function fillFirst(page: Page) {
  const dialog = dialogOf(page);
  await dialog.getByLabel("Username").fill("first");
  await dialog.getByLabel(/^Display name/).fill("First Person");
  await dialog.getByLabel(/^Email/).fill("first@example.com");
  await dialog.getByLabel("Password").fill("the first one's password");
}

for (const { how, leave } of [
  {
    how: "a saved one",
    leave: async (page: Page) => {
      await dialogOf(page).getByRole("button", { name: "Create user" }).click();
      await expect(page.getByText("Created First Person", { exact: true })).toBeVisible();
    },
  },
  { how: "Cancel", leave: (page: Page) => dialogOf(page).getByRole("button", { name: "Cancel" }).click() },
])
  test(`a new account takes nothing from the last one after ${how}`, async ({ page }) => {
    await signIn(page);
    const bodies = await captureCreates(page);
    await page.goto("/admin/users");
    await openAdd(page);
    await fillFirst(page);
    await leave(page);
    await expect(dialogOf(page)).toBeHidden();
    bodies.length = 0;

    await openAdd(page);
    const dialog = dialogOf(page);
    await dialog.getByLabel("Username").fill("second");
    await dialog.getByRole("button", { name: "Create user" }).click();
    // Without a password of its own there is nothing to send.
    await expect(dialog.getByText("Use at least 8 characters.")).toBeVisible();
    expect(bodies).toEqual([]);
    await dialog.getByLabel("Password").fill("the second one's password");
    await dialog.getByRole("button", { name: "Create user" }).click();
    await expect(dialog).toBeHidden();
    expect(bodies).toHaveLength(1);
    expect(bodies[0]).toMatchObject({ username: "second", password: "the second one's password", displayName: null, email: null });
  });

/** Sends the first person's form, held, closes it and opens another one. */
async function sendAndStartOver(page: Page) {
  await signIn(page);
  const create = await hold(page, "**/api/v1/users", "POST");
  await page.goto("/admin/users");
  await openAdd(page);
  await fillFirst(page);
  await dialogOf(page).getByRole("button", { name: "Create user" }).click();
  await expect.poll(() => create.asked.length).toBe(1);
  await dialogOf(page).getByRole("button", { name: "Cancel" }).click();
  await expect(dialogOf(page)).toBeHidden();
  await openAdd(page);
  await dialogOf(page).getByLabel("Username").fill("second");
  return create;
}

test("an account made after its dialog closed is said, and the form opened since stays", async ({ page }) => {
  const create = await sendAndStartOver(page);
  create.release((route) => route.fulfill({ status: 201, json: {} }));
  await expect(page.getByText("Created First Person", { exact: true })).toBeVisible();
  await expect(dialogOf(page).getByLabel("Username")).toHaveValue("second");
});

test("an account that couldn't be made is said after its dialog closed, not in the next one", async ({ page }) => {
  const create = await sendAndStartOver(page);
  create.release(refuse(409, "username_taken", "test"));
  await expect(page.getByRole("region", { name: /^Notifications/ }).getByRole("listitem").filter({ hasText: "That username is already taken" })).toBeVisible();
  await expect(dialogOf(page).getByText("That username is already taken")).toHaveCount(0);
  await expect(dialogOf(page).getByLabel("Username")).toHaveValue("second");
});

// The code decides which field it is about; the message names the other one.
test("a username or an address another account has is said at its field", async ({ page }) => {
  await signIn(page);
  let answer = { code: "username_taken", message: "not the email address" };
  await page.route("**/api/v1/users", (route) =>
    route.request().method() === "POST" ? route.fulfill({ status: 409, json: answer }) : route.fallback(),
  );
  await page.goto("/admin/users");
  await openAdd(page);
  const dialog = dialogOf(page);
  const username = dialog.getByLabel("Username");
  const email = dialog.getByRole("textbox", { name: /^Email/ });
  const create = dialog.getByRole("button", { name: "Create user" });
  await username.fill("first");
  await email.fill("first@example.test");
  await dialog.getByLabel("Password").fill("a good password 1");
  await create.click();
  await expect(username).toHaveAccessibleDescription(/That username is already taken\./);
  await expect(email).not.toHaveAttribute("aria-invalid", "true");
  answer = { code: "email_taken", message: "not the username" };
  await create.click();
  await expect(email).toHaveAccessibleDescription(/Another account uses that email address\./);
  await expect(username).not.toHaveAttribute("aria-invalid", "true");
});
