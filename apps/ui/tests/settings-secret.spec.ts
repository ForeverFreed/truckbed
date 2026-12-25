import type { SettingsView } from "@truckbed/api-client";
import { expect, test, type Page } from "@playwright/test";
import { audit, signIn } from "./fixtures";
import { saveBar } from "./settings";
import { settled } from "./wait";

/**
 * A saved secret goes only where it was entered for (DESIGN.md §6.5): changing the mail server
 * asks for its password again before anything is saved. Which settings do that comes from the
 * schema's `x-secret-for`. The server's answers are faked: these tests share one server and save
 * none of its settings.
 */

const MASK = "********";
const REQUIRED = "Enter this again, or remove it: the saved one only goes where it was entered for.";
const FROM_ENV = {
  moved: "You changed where this is sent (Mail server). An environment variable sets it: enter it as it is set there to confirm.",
  required: "Enter this as the environment variable sets it: it only goes where it was set for.",
  wrong: "That isn't what the environment variable sets.",
};
const EMAIL = { smtp_host: "mail.example.com", smtp_port: 587, smtp_security: "starttls", smtp_username: "truckbed", smtp_password: MASK, from_address: "tv@example.com" };

type Values = Record<string, Record<string, unknown>>;
type SectionSchema = { properties: Record<string, Record<string, unknown>> };
type Answer = { status: number; json: unknown } | "save";

/** The real settings with `change` applied, and saves that are recorded and answered here. */
async function fakeSettings(page: Page, change: (view: SettingsView, values: Values, schema: Record<string, SectionSchema>) => void, answer: (n: number) => Answer = () => "save") {
  let view: SettingsView | null = null;
  const saves: { section: string; body: Record<string, unknown> }[] = [];
  await page.route("**/api/v1/settings", async (route) => {
    if (!view) {
      const response = await route.fetch();
      expect(response.status(), "GET /settings").toBe(200);
      view = (await response.json()) as SettingsView;
      view.envOverrides = [];
      change(view, view.values as Values, (view.schema as { properties?: Record<string, SectionSchema> }).properties!);
    }
    await route.fulfill({ json: view });
  });
  await page.route(/\/api\/v1\/settings\/(email|metadata)$/, (route) => {
    const section = new URL(route.request().url()).pathname.split("/").pop()!;
    const body = route.request().postDataJSON() as Record<string, unknown>;
    saves.push({ section, body });
    const said = answer(saves.length);
    if (said !== "save") return route.fulfill(said);
    const values = (view!.values as Values)[section]!;
    const secrets = ["smtp_password", "tmdb_api_key"];
    for (const [key, value] of Object.entries(body)) values[key] = secrets.includes(key) && value !== null ? MASK : value;
    return route.fulfill({ json: view });
  });
  return saves;
}

/** Server → Users, with a mail server and its password saved. */
async function openEmail(page: Page, email: Record<string, unknown> = EMAIL, answer?: (n: number) => Answer) {
  await signIn(page);
  const saves = await fakeSettings(page, (_, values) => void (values.email = { ...values.email, ...email }), answer);
  await page.goto("/admin/users");
  await expect(host(page)).toHaveValue("mail.example.com");
  return saves;
}
const host = (page: Page) => page.getByLabel("Mail server", { exact: true });
const password = (page: Page) => page.locator('[id="setting-email.smtp_password"]').getByLabel("Password", { exact: true });
const remove = (page: Page) => page.getByRole("button", { name: "Remove: Password" });
const save = (page: Page) => saveBar(page).getByRole("button", { name: "Save changes" }).click();

test("changing the mail server asks for its password before anything is saved", async ({ page }, info) => {
  const saves = await openEmail(page);
  await expect(password(page)).toHaveAccessibleDescription(/A value is saved; it isn't shown\.$/);
  await expect(remove(page)).toHaveCount(0);

  await host(page).fill("mail.example.org");
  await expect(password(page)).toHaveAccessibleDescription("You changed where this is sent (Mail server). Enter it again, or remove it.");
  await expect(remove(page)).toBeVisible();
  await save(page);
  await expect(password(page)).toBeFocused();
  await expect(password(page)).toHaveAttribute("aria-invalid", "true");
  await expect(password(page)).toHaveAccessibleDescription(REQUIRED);
  await expect(password(page)).toBeInViewport();
  await expect(saveBar(page)).toContainText("1 value needs fixing before you can save.");
  await settled(page);
  expect(saves, "nothing was sent").toEqual([]);
  await audit(page, "the mail server's password asked for again", { path: `/state/screens/settings-areas/email-password-${info.project.name}.png`, fullPage: false });

  await password(page).fill("n3w-pass");
  await expect(saveBar(page)).not.toContainText("needs fixing");
  await save(page);
  await expect(saveBar(page)).toHaveCount(0);
  expect(saves).toEqual([{ section: "email", body: { smtp_host: "mail.example.org", smtp_password: "n3w-pass" } }]);
  await expect(password(page)).toHaveValue("");
});

test("the port and the security ask too; the other settings, and a change taken back, don't", async ({ page }) => {
  const saves = await openEmail(page);
  await page.getByLabel("Port", { exact: true }).fill("465");
  await page.getByRole("combobox", { name: "Connection security" }).click();
  await page.getByRole("option", { name: /^TLS/ }).click();
  await expect(password(page)).toHaveAccessibleDescription("You changed where this is sent (Port, Connection security). Enter it again, or remove it.");
  await save(page);
  await expect(password(page)).toHaveAccessibleDescription(REQUIRED);

  // Taken back: nothing to ask, and no error left behind.
  await page.getByLabel("Port", { exact: true }).fill("587");
  await page.getByRole("combobox", { name: "Connection security" }).click();
  await page.getByRole("option", { name: /^STARTTLS/ }).click();
  await expect(saveBar(page)).toHaveCount(0);
  await expect(password(page)).toHaveAccessibleDescription(/A value is saved; it isn't shown\.$/);
  await expect(password(page)).not.toHaveAttribute("aria-invalid", "true");

  await page.getByLabel("Sender", { exact: true }).fill("films@example.com");
  await expect(remove(page)).toHaveCount(0);
  await save(page);
  await expect(saveBar(page)).toHaveCount(0);
  expect(saves).toEqual([{ section: "email", body: { from_address: "films@example.com" } }]);
});

test("removing the password instead sends null", async ({ page }) => {
  const saves = await openEmail(page);
  await host(page).fill("mail.example.org");
  await remove(page).click();
  await expect(remove(page)).toHaveCount(0);
  await save(page);
  await expect(saveBar(page)).toHaveCount(0);
  expect(saves).toEqual([{ section: "email", body: { smtp_host: "mail.example.org", smtp_password: null } }]);
});

test("a password the page didn't know of: the server's refusal lands on the field", async ({ page }) => {
  // Someone else saved one since the page loaded.
  const refusal = { status: 400, json: { code: "secret_required", message: "[email] smtp_host changed, and the saved smtp_password was entered for the old value" } };
  const saves = await openEmail(page, { ...EMAIL, smtp_password: null }, (n) => (n === 1 ? refusal : "save"));
  await host(page).fill("mail.example.org");
  await expect(remove(page)).toHaveCount(0);
  await save(page);
  await expect(password(page)).toBeFocused();
  await expect(password(page)).toHaveAccessibleDescription(REQUIRED);
  await expect(saveBar(page)).not.toContainText("smtp_password");
  await remove(page).click();
  await save(page);
  await expect(saveBar(page)).toHaveCount(0);
  expect(saves.map((s) => s.body)).toEqual([{ smtp_host: "mail.example.org" }, { smtp_host: "mail.example.org", smtp_password: null }]);
});

/** Server → Users, with a mail server saved and its password set by an environment variable. */
async function openEmailFromEnv(page: Page, answer?: (n: number) => Answer) {
  await signIn(page);
  const saves = await fakeSettings(
    page,
    (view, values) => {
      values.email = { ...values.email, ...EMAIL };
      view.envOverrides = ["email.smtp_password"];
    },
    answer,
  );
  await page.goto("/admin/users");
  await expect(host(page)).toHaveValue("mail.example.com");
  return saves;
}

test("a password an environment variable sets is typed to confirm a changed mail server, and can't be removed", async ({ page }) => {
  const refusal = { status: 400, json: { code: "secret_required", message: "[email] smtp_host changed, and smtp_password is set by an environment variable for the old value" } };
  const saves = await openEmailFromEnv(page, (n) => (n === 1 ? refusal : "save"));
  await expect(password(page)).toBeDisabled();

  await host(page).fill("mail.example.org");
  await expect(password(page)).toBeEnabled();
  await expect(password(page)).toHaveAccessibleDescription(FROM_ENV.moved);
  await expect(remove(page)).toHaveCount(0);
  await save(page);
  await expect(password(page)).toBeFocused();
  await expect(password(page)).toHaveAttribute("aria-invalid", "true");
  await expect(password(page)).toHaveAccessibleDescription(FROM_ENV.required);
  await settled(page);
  expect(saves, "nothing was sent").toEqual([]);

  // Not what the variable sets: the server's refusal lands on the field.
  await password(page).fill("guess");
  await save(page);
  await expect(password(page)).toHaveAccessibleDescription(FROM_ENV.wrong);
  await expect(password(page)).toBeFocused();
  await expect(saveBar(page)).not.toContainText("smtp_password");
  await expect(remove(page)).toHaveCount(0);

  await password(page).fill("from-env");
  await save(page);
  await expect(saveBar(page)).toHaveCount(0);
  expect(saves.map((s) => s.body)).toEqual([
    { smtp_host: "mail.example.org", smtp_password: "guess" },
    { smtp_host: "mail.example.org", smtp_password: "from-env" },
  ]);
  await expect(password(page)).toBeDisabled();
  await expect(password(page)).toHaveValue("");
});

test("a change taken back takes the typed confirmation with it", async ({ page }) => {
  const saves = await openEmailFromEnv(page);
  await host(page).fill("mail.example.org");
  await password(page).fill("from-env");
  await expect(saveBar(page)).toBeVisible();
  await host(page).fill("mail.example.com");
  await expect(password(page)).toBeDisabled();
  await expect(password(page)).toHaveValue("");
  await expect(saveBar(page)).toHaveCount(0);
  // The other settings save without it.
  await page.getByLabel("Sender", { exact: true }).fill("films@example.com");
  await expect(password(page)).toBeDisabled();
  await save(page);
  await expect(saveBar(page)).toHaveCount(0);
  expect(saves.map((s) => s.body)).toEqual([{ from_address: "films@example.com" }]);
});

test("the schema says which settings ask for a secret, also inside a closed Advanced section", async ({ page }) => {
  await signIn(page);
  await page.route("**/api/v1/me/preferences", async (route) => {
    if (route.request().method() === "PUT") return route.fulfill({ json: route.request().postDataJSON() as object });
    const response = await route.fetch();
    return route.fulfill({ response, json: { ...((await response.json()) as object), disclosure: {} } });
  });
  const saves = await fakeSettings(page, (_, values, schema) => {
    values.metadata = { ...values.metadata, tmdb_api_key: MASK, language: "en-US" };
    schema.metadata!.properties.tmdb_api_key!["x-secret-for"] = ["language"];
    values.email = { ...values.email, ...EMAIL };
    delete schema.email!.properties.smtp_password!["x-secret-for"];
  });
  await page.goto("/admin/libraries");
  const key = page.getByLabel("Your TMDB API key", { exact: true });
  await page.getByLabel("Metadata language", { exact: true }).fill("de-DE");
  await expect(key).toHaveCount(0);
  await save(page);
  await expect(key).toBeFocused();
  await expect(key).toHaveAccessibleDescription(REQUIRED);
  await key.fill("abc123");
  await save(page);
  await expect(saveBar(page)).toHaveCount(0);

  await page.goto("/admin/users");
  await host(page).fill("mail.example.org");
  await save(page);
  await expect(saveBar(page)).toHaveCount(0);
  expect(saves).toEqual([
    { section: "metadata", body: { language: "de-DE", tmdb_api_key: "abc123" } },
    { section: "email", body: { smtp_host: "mail.example.org" } },
  ]);
});
