import AxeBuilder from "@axe-core/playwright";
import { expect, test, type Page } from "@playwright/test";
import { WCAG_TAGS } from "./axe";
import { settled } from "./wait";

/**
 * Every main screen at every layout tier (DESIGN.md §3, §19): no accessibility violations
 * (axe, WCAG 2.2 A/AA), no horizontal overflow, no script errors. Screenshots go to
 * /state/screens/e2e for review.
 */

const SHOTS = "/state/screens/e2e";
/** The account screens, also kept apart for review (DESIGN.md §19). */
const ACCOUNT_SHOTS = "/state/screens/account";

async function signIn(page: Page) {
  const res = await page.request.post("/api/v1/auth/login", {
    data: { username: process.env.E2E_USER, password: process.env.E2E_PASSWORD, client: "playwright" },
  });
  expect(res.ok()).toBeTruthy();
}

function trackErrors(page: Page) {
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(e.message));
  page.on("console", (m) => {
    if (m.type() === "error" && !/401/.test(m.text())) errors.push(m.text());
  });
  return errors;
}

async function audit(page: Page, name: string, project: string, account = false) {
  await settled(page);
  const overflow = await page.evaluate(() => document.documentElement.scrollWidth - window.innerWidth);
  expect(overflow, `${name}: page scrolls sideways by ${overflow}px`).toBeLessThanOrEqual(0);
  const axe = await new AxeBuilder({ page }).withTags(WCAG_TAGS).analyze();
  const violations = axe.violations.map((v) => `${v.id} (${v.impact}): ${v.nodes.map((n) => n.target.join(" ")).slice(0, 3).join(", ")}`);
  expect(violations, `${name}: axe`).toEqual([]);
  await page.screenshot({ path: `${SHOTS}/pw-${project}-${name}.png`, fullPage: false });
  if (account) await page.screenshot({ path: `${ACCOUNT_SHOTS}/${name}-${project}.png`, fullPage: true });
}

test("sign-in screen", async ({ page }, info) => {
  const errors = trackErrors(page);
  await page.goto("/");
  await expect(page.getByRole("heading", { name: "Sign in" })).toBeVisible();
  // The other ways in: a passkey (127.0.0.1 is a secure context) and a code (on by default).
  await expect(page.getByRole("button", { name: "Sign in with a passkey" })).toBeVisible();
  await expect(page.getByRole("link", { name: "Sign in with a code" })).toBeVisible();
  await audit(page, "login", info.project.name, true);
  // Wrong password: plain-language error, focus stays usable.
  await page.getByLabel("Username or email").fill("nobody");
  await page.getByLabel("Password").fill("wrong-password");
  await page.getByRole("button", { name: "Sign in", exact: true }).click();
  await expect(page.getByRole("alert")).toContainText("Wrong username or password");
  expect(errors).toEqual([]);
});

// Signed-out pages besides sign-in, in their default server configuration.
const PUBLIC_SCREENS: { name: string; path: string; ready: (page: Page) => Promise<void> }[] = [
  { name: "signup-closed", path: "/signup", ready: (p) => expect(p.getByRole("heading", { name: "This server doesn't take sign-ups" })).toBeVisible() },
  { name: "signup-bad-invite", path: "/signup?invite=nope", ready: (p) => expect(p.getByRole("heading", { name: /invite link doesn't work/ })).toBeVisible() },
  { name: "forgot-password", path: "/forgot-password", ready: (p) => expect(p.getByRole("button", { name: "Send link" })).toBeVisible() },
  { name: "reset-password", path: "/reset-password?token=nope", ready: (p) => expect(p.getByLabel("New password")).toBeVisible() },
  { name: "verify-email-invalid", path: "/verify-email?token=nope", ready: (p) => expect(p.getByRole("heading", { name: "This link doesn't work any more" })).toBeVisible() },
  { name: "quick-connect", path: "/quick-connect", ready: (p) => expect(p.getByText(/^Your code: /)).toBeAttached() },
];

for (const screen of PUBLIC_SCREENS) {
  test(`signed out: ${screen.name}`, async ({ page }, info) => {
    const errors = trackErrors(page);
    await page.goto(screen.path);
    await screen.ready(page);
    await audit(page, screen.name, info.project.name, true);
    expect(errors.filter((e) => !/40[34]/.test(e))).toEqual([]);
  });
}

const SCREENS: { name: string; path: string; ready: (page: Page) => Promise<void>; account?: boolean }[] = [
  { name: "home", path: "/", ready: (p) => expect(p.getByRole("heading", { name: /Recently added/ }).first()).toBeVisible() },
  { name: "library", path: "/library/1", ready: (p) => expect(p.locator("main a[href^='/item/']").first()).toBeVisible() },
  { name: "item", path: "/item/1", ready: (p) => expect(p.getByRole("heading", { level: 1 })).toBeVisible() },
  { name: "search", path: "/search?q=test", ready: (p) => expect(p.locator("main a[href^='/item/']").first()).toBeVisible() },
  // My settings (any user) and the Server area (admins), every page.
  { name: "settings", path: "/settings", ready: (p) => expect(p.getByRole("heading", { level: 1 })).toBeVisible() },
  { name: "settings-profile", path: "/settings/profile", ready: (p) => expect(p.getByRole("button", { name: "Change password" })).toBeVisible(), account: true },
  { name: "settings-playback", path: "/settings/playback", ready: (p) => expect(p.getByText("Play the next episode automatically")).toBeVisible() },
  { name: "settings-subtitles", path: "/settings/subtitles", ready: (p) => expect(p.getByText("Subtitle size")).toBeVisible() },
  { name: "settings-display", path: "/settings/display", ready: (p) => expect(p.getByText("Show 4K and HDR badges")).toBeVisible() },
  { name: "settings-devices", path: "/settings/devices", ready: (p) => expect(p.getByText("This device")).toBeVisible(), account: true },
  { name: "settings-history", path: "/settings/history", ready: (p) => expect(p.getByRole("heading", { name: "Watch history", exact: true })).toBeVisible() },
  { name: "settings-security", path: "/settings/security", ready: (p) => expect(p.getByRole("button", { name: "Set up authenticator app" })).toBeVisible(), account: true },
  { name: "settings-search", path: "/settings?q=subtitle", ready: (p) => expect(p.getByRole("link", { name: /Subtitle size/ })).toBeVisible() },
  { name: "admin", path: "/admin", ready: (p) => expect(p.getByRole("heading", { level: 1 })).toBeVisible() },
  { name: "admin-general", path: "/admin/general", ready: (p) => expect(p.getByLabel("Server name")).toBeVisible() },
  { name: "admin-libraries", path: "/admin/libraries", ready: (p) => expect(p.getByRole("heading", { name: "Movies" })).toBeVisible() },
  { name: "admin-users", path: "/admin/users", ready: (p) => expect(p.getByText(/^@admin/)).toBeVisible(), account: true },
  { name: "admin-roles", path: "/admin/roles", ready: (p) => expect(p.getByText("Default for new users")).toBeVisible(), account: true },
  { name: "admin-transcoding", path: "/admin/transcoding", ready: (p) => expect(p.getByRole("heading", { name: "Transcoding hardware" })).toBeVisible() },
  { name: "admin-networking", path: "/admin/networking", ready: (p) => expect(p.getByLabel("Listen address")).toBeVisible(), account: true },
  { name: "admin-playback", path: "/admin/playback", ready: (p) => expect(p.getByLabel("Watched for at least")).toBeVisible() },
  { name: "admin-notifications", path: "/admin/notifications", ready: (p) => expect(p.getByRole("heading", { name: "Notifications", level: 1 })).toBeVisible() },
  { name: "admin-activity", path: "/admin/activity", ready: (p) => expect(p.getByRole("heading", { name: "Playing now" })).toBeVisible() },
  { name: "admin-statistics", path: "/admin/statistics", ready: (p) => expect(p.getByRole("table", { name: "Users" })).toBeVisible() },
  { name: "admin-metrics", path: "/admin/metrics", ready: (p) => expect(p.getByLabel("Record system metrics")).toBeVisible() },
  { name: "admin-logs", path: "/admin/logs", ready: (p) => expect(p.getByRole("region", { name: "Server log" }).getByRole("button").first()).toBeVisible() },
  { name: "admin-about", path: "/admin/about", ready: (p) => expect(p.getByRole("heading", { name: "Settings history" })).toBeVisible() },
  { name: "admin-search", path: "/admin/general?q=scan", ready: (p) => expect(p.getByRole("link", { name: /Scan every/ })).toBeVisible() },
  { name: "not-found", path: "/no-such-page", ready: (p) => expect(p.getByRole("heading", { name: "There's nothing here" })).toBeVisible() },
];

for (const screen of SCREENS) {
  test(`screen: ${screen.name}`, async ({ page }, info) => {
    const errors = trackErrors(page);
    await signIn(page);
    await page.goto(screen.path);
    await screen.ready(page);
    await audit(page, screen.name, info.project.name, screen.account);
    expect(errors).toEqual([]);
  });
}

test("navigation: layout tier matches the viewport", async ({ page }, info) => {
  await signIn(page);
  await page.goto("/");
  await expect(page.getByRole("heading", { name: /Recently added/ }).first()).toBeVisible();
  const viewport = page.viewportSize()!;
  if (viewport.width < 900) {
    // Phones (xs/sm): bottom tab bar, no sidebar (DESIGN.md §5).
    const box = await page.getByRole("navigation", { name: "Main" }).boundingBox();
    expect(box!.y + box!.height).toBeGreaterThan(viewport.height - 2);
    await expect(page.getByRole("complementary", { name: "Navigation" })).toHaveCount(0);
  } else {
    // Tablet and up: a full-height sidebar at the left edge (icons only at md). In 10-foot
    // mode (the tv tier) the edge is the overscan-safe margin, 5% in (DESIGN.md §12.4).
    const box = await page.getByRole("complementary", { name: "Navigation" }).boundingBox();
    const inset = (await page.evaluate(() => document.documentElement.hasAttribute("data-tv"))) ? 0.05 : 0;
    expect(box!.x).toBeLessThan(viewport.width * inset + 1);
    expect(box!.height).toBeGreaterThan(viewport.height * (1 - 2 * inset) - 2);
  }
  void info;
});

test("URL state: library sort survives reload and Back", async ({ page }) => {
  await signIn(page);
  // Explicit order: a URL that names the view wins over the remembered one (other tiers
  // share this account and remember their own sort).
  await page.goto("/library/1?order=asc");
  await expect(page.locator("main a[href^='/item/']").first()).toBeVisible();
  await page.getByRole("button", { name: /Ascending|Descending/ }).click();
  await expect(page).toHaveURL(/order=desc/);
  await page.reload();
  await expect(page).toHaveURL(/order=desc/);
  await expect(page.getByRole("button", { name: /Descending/ })).toBeVisible();
  // Focus + Enter: a click at the card's centre would hit its Play button.
  await page.locator("main a[href^='/item/'][title]").first().focus();
  await page.keyboard.press("Enter");
  await expect(page).toHaveURL(/\/item\//);
  await page.goBack();
  await expect(page).toHaveURL(/order=desc/);
});