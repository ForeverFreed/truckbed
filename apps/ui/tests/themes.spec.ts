import { expect, type Page } from "@playwright/test";
import { signIn } from "./fixtures";
import { test } from "./test";
import { Admin, expectNoViolations } from "./themes";
import { settled } from "./wait";

/**
 * Themes (DESIGN.md §4.2, §11): a user's own theme on My settings → Display, a role that
 * fixes the theme or narrows the list, the server's theme on signed-out pages, and contrast in
 * a light and an animated theme. Every spec shares one server and runs beside the others, pixel
 * baselines included, so nothing here changes the server's theme: a test uses a user and a role
 * of its own, or answers `GET /appearance` itself. A custom theme is offered to every user, so
 * the configurator test is in themes.alone.spec.ts.
 */

const DEFAULT = { matchDevice: false, theme: "dark", darkTheme: "dark", lightTheme: "light" };

type Choice = typeof DEFAULT;

const worn = (page: Page) => page.evaluate(() => document.documentElement.dataset.theme);

test("a user picks a theme of their own, and it is worn at once and after a reload", async ({ page }, info) => {
  const admin = await Admin.open();
  try {
    await signIn(page, await admin.viewer(info, { chooseTheme: true }));
    await page.goto("/settings/display");
    await settled(page);
    expect(await worn(page)).toBe("dark");

    const setting = page.locator("#setting-theme");
    await setting.getByRole("radio", { name: "My own" }).click();
    await setting.locator('[data-theme-card="light"]').click();
    await expect.poll(() => worn(page)).toBe("light");
    await expect(page.locator("html")).toHaveAttribute("data-scheme", "light");
    await expect
      .poll(async () => {
        const res = await page.request.get("/api/v1/me/preferences");
        return res.status() === 200 ? ((await res.json()) as { theme?: Choice | null }).theme?.theme : `status ${res.status()}`;
      })
      .toBe("light");

    await page.reload();
    await settled(page);
    expect(await worn(page)).toBe("light");
    await expect(setting.locator('[data-theme-card="light"]')).toHaveAttribute("aria-checked", "true");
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
    const saved = await page.request.patch("/api/v1/me/preferences", { data: { theme: { ...DEFAULT, theme: "aurora" } } });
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
    const refused = await page.request.patch("/api/v1/me/preferences", { data: { theme: { ...DEFAULT, theme: "light" } } });
    expect(refused.status(), "a fixed role can't save a theme").toBe(403);

    const context = await browser.newContext();
    try {
      const narrow = await context.newPage();
      await signIn(narrow, await admin.viewer(info, { chooseTheme: true, allThemes: false, themeIds: ["midnight", "light"] }));
      await narrow.goto("/settings/display");
      await settled(narrow);
      const own = narrow.locator("#setting-theme");
      await own.getByRole("radio", { name: "My own" }).click();
      await expect(own.locator("[data-theme-card]")).toHaveCount(2);
      await expect(own.locator('[data-theme-card="midnight"]')).toBeVisible();
      await expect(own.locator('[data-theme-card="light"]')).toBeVisible();
    } finally {
      await context.close();
    }
  } finally {
    await admin.close();
  }
});

/** Answers `GET /appearance` as a server with this theme would; the real server's theme stays as it is. */
async function serverSays(page: Page, choice: Choice) {
  const midnight = { id: "midnight", name: "Midnight", builtin: true, animated: false, scheme: "dark" };
  const light = { id: "light", name: "Light", builtin: true, animated: false, scheme: "light" };
  await page.route("**/api/v1/appearance", (route) => route.fulfill({ json: { choice, source: "server", themes: [midnight, light] } }));
}

test("signed-out pages wear the server's theme, and a pair follows the device", async ({ browser }) => {
  const context = await browser.newContext({ colorScheme: "dark" });
  try {
    const page = await context.newPage();
    await serverSays(page, { matchDevice: true, theme: "midnight", darkTheme: "midnight", lightTheme: "light" });
    await page.goto("/login");
    await settled(page);
    expect(await worn(page)).toBe("midnight");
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

test("a remembered theme this version doesn't have is not worn while the server hasn't answered", async ({ browser }) => {
  const context = await browser.newContext({ colorScheme: "light" });
  try {
    const page = await context.newPage();
    const gone = { id: "paper", name: "Paper", builtin: true, animated: false, scheme: "light", colors: null };
    const remembered = { choice: { ...DEFAULT, theme: gone.id }, source: "server", themes: [gone] };
    await page.addInitScript((saved) => localStorage.setItem("truckbed.theme", saved), JSON.stringify(remembered));
    let release = () => {};
    const held = new Promise<void>((resolve) => (release = resolve));
    await page.route("**/api/v1/appearance", async (route) => {
      await held;
      await route.continue();
    });
    await page.goto("/login");
    await expect(page.getByLabel("Username")).toBeVisible();
    // The default theme's colors, with what belongs to a dark theme.
    expect(await worn(page)).toBeUndefined();
    await expect(page.locator("html")).toHaveCSS("color-scheme", "dark");
    release();
    await expect.poll(() => worn(page)).toBe("dark");
  } finally {
    await context.close();
  }
});
