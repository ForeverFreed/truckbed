import { expect, type Locator, type Page } from "@playwright/test";
import { signIn, signInAs } from "./fixtures";
import { test } from "./test";
import { settled } from "./wait";

/**
 * Pixel baselines (DESIGN.md §18, §19) for the main screens at every tier (xs, md, lg, and tv:
 * 10-foot mode). Baselines live in tests/__screenshots__ (playwright.config.ts); a missing one
 * is written on the first run, a changed screen fails until its baseline is updated on purpose
 * (`playwright test --update-snapshots`, then review the PNGs).
 *
 * Deterministic: a fresh account per tier (no history, default preferences, not an admin, so
 * nothing from other tests' activity shows), no plugin extensions (an installed plugin's pages
 * would add sidebar entries; tests/plugins.alone.spec.ts installs the probe after the tiers),
 * explicit sort orders, animations off, fonts loaded, dates, clocks and the playback position
 * masked, and the video picture hidden.
 */

/** This tier's own account, signed in, with no plugin extensions. */
async function signInFresh(page: Page, tier: string) {
  await signInAs(page, `pixels-${tier}`);
  await page.route("**/api/v1/ui/extensions", (route) => route.fulfill({ json: { plugins: [] } }));
}

/** Library and item ids by name (scan order isn't guaranteed across runs). */
async function ids(page: Page) {
  const libs = (await (await page.request.get("/api/v1/libraries")).json()) as { id: number; name: string }[];
  const found = (await (await page.request.get("/api/v1/search?q=Test%20Pattern%20One&limit=5")).json()) as { id: number; title: string }[];
  const movie = found.find((i) => i.title === "Test Pattern One");
  expect(movie, "sample movie (dev/scripts/gen-media.sh)").toBeTruthy();
  return { catalog: libs.find((l) => l.name === "Catalog")!.id, movie: movie!.id };
}

/** Dates relative to today, and clocks. */
const DATES = /\b(Jan|Feb|Mar|Apr|May|Jun|Jul|Aug|Sep|Oct|Nov|Dec)\b|\bago\b|\bnow\b|Today|Yesterday/;

async function settle(page: Page) {
  await settled(page);
  await page.mouse.move(0, 0);
}

/** Nothing on the screen moves while it is compared. */
const STILL = { animations: "disabled", caret: "hide" } as const;

async function shot(page: Page, name: string, mask: Locator[] = []) {
  await settle(page);
  await expect(page).toHaveScreenshot(`${name}.png`, { mask, ...STILL });
}

/** Opens Home as this tier's account and compares it. */
async function homeShot(page: Page, tier: string) {
  await signInFresh(page, tier);
  await page.goto("/");
  await expect(page.getByRole("heading", { name: "Recently added in Shows" })).toBeVisible();
  await expect(page.getByRole("heading", { name: "Recently added in Movies" })).toBeVisible();
  await shot(page, "home");
}

test("pixels: home", async ({ page }, info) => {
  await homeShot(page, info.project.name);
});

test("pixels: library grid and list", async ({ page }, info) => {
  await signInFresh(page, info.project.name);
  // The Catalog: 260 copies of one clip, so its filter chips don't depend on how far probing
  // of the other samples got.
  const { catalog } = await ids(page);
  await page.goto(`/library/${catalog}?view=grid&sort=title&order=asc`);
  await expect(page.locator("main a[aria-keyshortcuts]").first()).toBeVisible();
  await shot(page, "library-grid");
  await page.goto(`/library/${catalog}?view=list&sort=title&order=asc`);
  await expect(page.getByRole("row").nth(1)).toBeVisible();
  await shot(page, "library-list", [page.getByRole("gridcell").filter({ hasText: DATES })]);
});

/** Opens the sample movie's page as this tier's account: its heading, and what its comparison masks. */
async function openDetails(page: Page, tier: string) {
  await signInFresh(page, tier);
  const { movie } = await ids(page);
  await page.goto(`/item/${movie}`);
  return { heading: page.getByRole("heading", { level: 1, name: "Test Pattern One" }), mask: [page.getByText(DATES)] };
}

test("pixels: details", async ({ page }, info) => {
  const { heading, mask } = await openDetails(page, info.project.name);
  await expect(heading).toBeVisible();
  await shot(page, "details", mask);
});

// The comparison itself: a color a little off fails it (`threshold` in playwright.config.ts). Each
// of these changes is close to the smallest it catches, and too small to notice by eye. The page
// matches its baseline first, so the changed token is all that can make the difference.
for (const { what, token, color } of [
  { what: "page background", token: "--bg", color: "#131416" },
  { what: "accent", token: "--accent", color: "#cc0000" },
  { what: "primary text", token: "--text-1", color: "#e7e8e9" },
]) {
  test(`pixels: the ${what} color slightly off fails the comparison`, async ({ page }, info) => {
    const { heading, mask } = await openDetails(page, info.project.name);
    await expect(heading).toBeVisible();
    await shot(page, "details", mask);
    const before = await page.evaluate((name) => getComputedStyle(document.documentElement).getPropertyValue(name).trim(), token);
    expect(before, `${token} (src/styles/tokens.css)`).toMatch(/^#[0-9a-f]{6}$/);
    expect(before, `${token} differs from the color it is changed to`).not.toBe(color);
    await page.evaluate(([name, value]) => document.documentElement.style.setProperty(name!, value!), [token, color]);
    await expect(page).not.toHaveScreenshot("details.png", { mask, ...STILL });
  });
}

// A wrong color on a small area fails it too (`maxDiffPixels` in playwright.config.ts).
test("pixels: one icon in another color fails the comparison", async ({ page }, info) => {
  await homeShot(page, info.project.name);
  const icon = page.getByRole("navigation").getByRole("link", { name: "Search", exact: true }).locator("svg");
  await icon.evaluate((svg) => (svg.style.color = "var(--danger)"));
  await expect(page).not.toHaveScreenshot("home.png", STILL);
});

test("pixels: another accent on Home fails the comparison", async ({ page }, info) => {
  test.skip(info.project.name !== "xs", "Home draws in the accent on a phone only: the bar over the current tab");
  await homeShot(page, info.project.name);
  await page.evaluate(() => document.documentElement.style.setProperty("--accent", "#0057d4"));
  await expect(page).not.toHaveScreenshot("home.png", STILL);
});

test("pixels: search", async ({ page }, info) => {
  await signInFresh(page, info.project.name);
  await page.goto("/search?q=pattern");
  await expect(page.locator("main a[aria-keyshortcuts]").first()).toBeVisible();
  await shot(page, "search");
});

test("pixels: settings page", async ({ page }, info) => {
  await signInFresh(page, info.project.name);
  await page.goto("/settings/display");
  await expect(page.getByText("TV layout")).toBeVisible();
  await shot(page, "settings-display");
});

test("pixels: player chrome, paused", async ({ page }) => {
  // The player has no shell (no admin indicators), so the e2e admin is fine here.
  await signIn(page);
  const { movie } = await ids(page);
  await page.goto(`/play/${movie}?t=0`);
  await expect(page.getByRole("slider", { name: "Seek" })).toBeVisible();
  // Paused at the start, autoplay off (so it isn't "starting"); a volume event refreshes the
  // controls' state.
  await page.evaluate(() => {
    const v = document.querySelector("video")!;
    v.autoplay = false;
    v.pause();
    v.muted = !v.muted;
    v.muted = !v.muted;
  });
  await expect(page.getByRole("button", { name: "Play", exact: true })).toBeVisible();
  // The top bar and the controls, each on its own. The picture behind them and the seek bar's
  // buffered part are hidden (what has loaded by then differs run to run), and the clock and the
  // position are masked.
  const seek = page.getByRole("slider", { name: "Seek" });
  const top = page.locator("div").filter({ has: page.getByRole("heading", { level: 1 }) }).filter({ has: page.getByRole("button", { name: "Back", exact: true }) });
  const controls = page.locator("div").filter({ has: seek }).filter({ has: page.getByRole("button", { name: "Play", exact: true }) });
  // Hidden for good, not only while a picture is taken (`style`): a frame that arrives between
  // two of them would be in the second.
  await page.addStyleTag({ content: "video, [style*='--buffered'] { visibility: hidden; }" });
  await settle(page);
  // The innermost of the nested matches is the last in document order.
  await expect(top.last()).toHaveScreenshot("player-top.png", STILL);
  await expect(controls.last()).toHaveScreenshot("player-controls.png", { ...STILL, mask: [seek, page.getByText(/\d:\d\d \//)] });
});
