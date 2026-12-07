import AxeBuilder from "@axe-core/playwright";
import { expect, request, test, type APIRequestContext, type Page, type TestInfo } from "@playwright/test";
import { WCAG_TAGS } from "./axe";
import { settled } from "./wait";

/**
 * Themes (DESIGN.md §4.2, §11): a user's own theme on My settings → Display, a role that
 * fixes the theme or narrows the list, the server's theme on signed-out pages, the theme
 * configurator, and contrast in a light and an animated theme. Every spec shares one server
 * and runs beside the others, pixel baselines included, so nothing here changes the server's
 * theme: a test uses a user and a role of its own, or answers `GET /appearance` itself. The
 * test that works through the admin pages runs on one tier.
 */

const BASE = process.env.E2E_BASE ?? "http://127.0.0.1:8431";
const PASSWORD = process.env.E2E_PASSWORD ?? "";
const DEFAULT = { matchDevice: false, theme: "dark", darkTheme: "dark", lightTheme: "light" };

type Choice = typeof DEFAULT;
type Theme = { id: string; name: string; builtin: boolean; scheme: string };

const lgOnly = (info: TestInfo) => test.skip(info.project.name !== "lg", "the tiers share one server: one tier works through the admin forms");
const unique = (info: TestInfo, base: string) => `${base}-${info.project.name}-${info.repeatEachIndex}-${Date.now().toString(36)}`;
const worn = (page: Page) => page.evaluate(() => document.documentElement.dataset.theme);

/** The admin's side of a test: an API session, and what was made through it, removed at the end. */
class Admin {
  private users: number[] = [];
  private roles: number[] = [];
  private themes: string[] = [];
  private constructor(readonly api: APIRequestContext) {}

  static async open(): Promise<Admin> {
    const api = await request.newContext({ baseURL: BASE });
    const res = await api.post("/api/v1/auth/login", { data: { username: process.env.E2E_USER, password: PASSWORD, client: "playwright" } });
    expect(res.status(), "admin sign-in").toBe(200);
    return new Admin(api);
  }

  /** A user in a role of its own with the given theme rule. */
  async viewer(info: TestInfo, rule: { chooseTheme: boolean; allThemes?: boolean; themeIds?: string[] }): Promise<string> {
    const name = unique(info, "theme");
    const role = await this.api.post("/api/v1/roles", { data: { name, ...rule } });
    expect(role.status(), `create role ${name}`).toBe(201);
    const roleId = ((await role.json()) as { id: number }).id;
    this.roles.push(roleId);
    const user = await this.api.post("/api/v1/users", { data: { username: name, password: PASSWORD, roleId } });
    expect(user.status(), `create user ${name}`).toBe(201);
    this.users.push(((await user.json()) as { id: number }).id);
    return name;
  }

  async themes_(): Promise<Theme[]> {
    const res = await this.api.get("/api/v1/themes");
    expect(res.status(), "themes").toBe(200);
    return ((await res.json()) as { themes: Theme[] }).themes;
  }

  /** Remember a theme made through the UI, to remove it with the rest. */
  track(id: string) {
    this.themes.push(id);
  }

  async close() {
    for (const id of this.users) expect([204, 404], `delete user ${id}`).toContain((await this.api.delete(`/api/v1/users/${id}`)).status());
    for (const id of this.roles) expect([204, 404], `delete role ${id}`).toContain((await this.api.delete(`/api/v1/roles/${id}`)).status());
    for (const id of this.themes) expect([204, 404], `delete theme ${id}`).toContain((await this.api.delete(`/api/v1/themes/${id}`)).status());
    await this.api.dispose();
  }
}

async function signIn(page: Page, username = process.env.E2E_USER) {
  const res = await page.request.post("/api/v1/auth/login", { data: { username, password: PASSWORD, client: "playwright" } });
  expect(res.status(), `sign in as ${username}`).toBe(200);
}

async function expectNoViolations(page: Page, what: string) {
  const results = await new AxeBuilder({ page }).withTags(WCAG_TAGS).analyze();
  expect(
    results.violations.map((v) => `${v.id}: ${v.nodes.map((n) => n.target.join(" ")).join(", ")}`),
    what,
  ).toEqual([]);
}

test("a user picks a theme of their own, and it is worn at once and after a reload", async ({ page }, info) => {
  const admin = await Admin.open();
  try {
    await signIn(page, await admin.viewer(info, { chooseTheme: true }));
    await page.goto("/settings/display");
    await settled(page);
    expect(await worn(page)).toBe("dark");

    const setting = page.locator("#setting-theme");
    await setting.getByRole("radio", { name: "My own" }).click();
    await setting.locator('[data-theme-card="paper"]').click();
    await expect.poll(() => worn(page)).toBe("paper");
    await expect(page.locator("html")).toHaveAttribute("data-scheme", "light");
    await expect
      .poll(async () => {
        const res = await page.request.get("/api/v1/me/preferences");
        return res.status() === 200 ? ((await res.json()) as { theme?: Choice | null }).theme?.theme : `status ${res.status()}`;
      })
      .toBe("paper");

    await page.reload();
    await settled(page);
    expect(await worn(page)).toBe("paper");
    await expect(setting.locator('[data-theme-card="paper"]')).toHaveAttribute("aria-checked", "true");
    await expectNoViolations(page, "Display settings in a light theme");

    // Back to the server's theme.
    await setting.getByRole("radio", { name: /^The server's theme/ }).click();
    await expect.poll(() => worn(page)).toBe("dark");
  } finally {
    await admin.close();
  }
});

test("an animated theme passes the accessibility rules and stays still with reduced motion", async ({ page }, info) => {
  const admin = await Admin.open();
  try {
    const name = await admin.viewer(info, { chooseTheme: true });
    await signIn(page, name);
    const saved = await page.request.put("/api/v1/me/preferences", { data: { theme: { ...DEFAULT, theme: "aurora" } } });
    expect(saved.status(), "save the theme").toBe(200);
    await page.goto("/");
    await settled(page);
    expect(await worn(page)).toBe("aurora");
    // The config asks for reduced motion: the backdrop is drawn, and doesn't move.
    const backdrop = await page.evaluate(() => {
      const style = getComputedStyle(document.body, "::before");
      return { image: style.backgroundImage, animation: style.animationName };
    });
    expect(backdrop.image).not.toBe("none");
    expect(backdrop.animation).toBe("none");
    await expectNoViolations(page, "Home in an animated theme");
  } finally {
    await admin.close();
  }
});

test("a role that fixes the theme offers no choice, and one that narrows it offers only its themes", async ({ page, browser }, info) => {
  const admin = await Admin.open();
  try {
    await signIn(page, await admin.viewer(info, { chooseTheme: false }));
    await page.goto("/settings/display");
    await settled(page);
    const setting = page.locator("#setting-theme");
    await expect(setting).toContainText("TruckBed Dark");
    await expect(setting.getByRole("radio")).toHaveCount(0);
    // The server refuses a theme from this role, whatever a client offers.
    const refused = await page.request.put("/api/v1/me/preferences", { data: { theme: { ...DEFAULT, theme: "paper" } } });
    expect(refused.status(), "a fixed role can't save a theme").toBe(403);

    const context = await browser.newContext();
    try {
      const narrow = await context.newPage();
      await signIn(narrow, await admin.viewer(info, { chooseTheme: true, allThemes: false, themeIds: ["midnight", "paper"] }));
      await narrow.goto("/settings/display");
      await settled(narrow);
      const own = narrow.locator("#setting-theme");
      await own.getByRole("radio", { name: "My own" }).click();
      await expect(own.locator("[data-theme-card]")).toHaveCount(2);
      await expect(own.locator('[data-theme-card="midnight"]')).toBeVisible();
      await expect(own.locator('[data-theme-card="paper"]')).toBeVisible();
    } finally {
      await context.close();
    }
  } finally {
    await admin.close();
  }
});

/** Answers `GET /appearance` as a server with this theme would; the real server's theme stays as it is. */
async function serverSays(page: Page, choice: Choice) {
  const fjord = { id: "fjord", name: "Fjord", builtin: true, animated: false, scheme: "dark" };
  const light = { id: "light", name: "Light", builtin: true, animated: false, scheme: "light" };
  await page.route("**/api/v1/appearance", (route) => route.fulfill({ json: { choice, source: "server", themes: [fjord, light] } }));
}

test("signed-out pages wear the server's theme, and a pair follows the device", async ({ browser }) => {
  const context = await browser.newContext({ colorScheme: "dark" });
  try {
    const page = await context.newPage();
    await serverSays(page, { matchDevice: true, theme: "fjord", darkTheme: "fjord", lightTheme: "light" });
    await page.goto("/login");
    await settled(page);
    expect(await worn(page)).toBe("fjord");
    await expectNoViolations(page, "Sign-in in a dark theme other than the default");

    await page.emulateMedia({ colorScheme: "light" });
    await expect.poll(() => worn(page)).toBe("light");
    await expect(page.locator("html")).toHaveAttribute("data-scheme", "light");
    await expectNoViolations(page, "Sign-in in the light theme");

    // The next visit starts in the remembered theme, before the server has answered.
    await page.unroute("**/api/v1/appearance");
    let release = () => {};
    const held = new Promise<void>((resolve) => (release = resolve));
    await page.route("**/api/v1/appearance", async (route) => {
      await held;
      await route.continue();
    });
    await page.goto("/login");
    await expect.poll(() => worn(page)).toBe("light");
    release();
  } finally {
    await context.close();
  }
});

test.describe("custom themes", () => {
  test("a custom theme is made in the configurator, previewed, offered and deleted", async ({ page }, info) => {
    lgOnly(info);
    const admin = await Admin.open();
    await signIn(page);
    const name = unique(info, "Sand");
    try {
      await page.goto("/admin/appearance");
      await settled(page);
      await page.getByRole("link", { name: "New theme" }).click();
      await expect(page).toHaveURL(/\/admin\/appearance\/new$/);
      await settled(page);

      const preview = page.locator("[data-theme-preview]");
      const issues = page.locator("[data-contrast-issues]");
      await expect(issues).toHaveAttribute("data-contrast-issues", "0");

      // A light background under the light text of the theme it started from: unreadable.
      await page.getByLabel("Name", { exact: true }).fill(name);
      await page.locator('[data-color="bg"]').fill("#f0e6d2");
      await expect(preview).toHaveCSS("background-color", "rgb(240, 230, 210)");
      await expect(issues).not.toHaveAttribute("data-contrast-issues", "0");
      await page.getByRole("button", { name: "Create theme" }).click();
      await expect(page.getByRole("alert").filter({ hasText: "The main text can't be read" })).toBeVisible();
      await expect(page).toHaveURL(/\/admin\/appearance\/new$/);

      for (const [color, value] of [
        ["surface1", "#faf3e4"],
        ["surface2", "#e6dbc4"],
        ["surface3", "#d9ccb0"],
        ["text1", "#2a2418"],
      ] as const)
        await page.locator(`[data-color="${color}"]`).fill(value);
      await page.getByRole("button", { name: "Create theme" }).click();
      await expect(page).toHaveURL(/\/admin\/appearance$/);
      const row = page.locator(`[data-custom-theme="${name}"]`);
      await expect(row).toBeVisible();
      await expect(row).toContainText("Light");

      const made = (await admin.themes_()).find((theme) => theme.name === name);
      expect(made, "the theme the configurator made").toBeTruthy();
      admin.track(made!.id);
      expect(made!.scheme).toBe("light");
      // It is offered like a built-in one.
      await expect(page.getByRole("region", { name: "Server theme" }).locator(`[data-theme-card="${made!.id}"]`)).toBeVisible();
      await expectNoViolations(page, "Appearance with a custom theme");

      await row.getByRole("button", { name: `Delete ${name}` }).click();
      await page.getByRole("dialog").getByRole("button", { name: "Delete", exact: true }).click();
      await expect(row).toHaveCount(0);
      expect((await admin.themes_()).some((theme) => theme.name === name)).toBe(false);
    } finally {
      await admin.close();
    }
  });
});
