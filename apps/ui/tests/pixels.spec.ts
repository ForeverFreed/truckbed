import { expect, test, type Locator, type Page } from "@playwright/test";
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
 * explicit sort orders, animations off, fonts loaded, and dates, clocks and the video picture
 * masked.
 */

async function signInFresh(page: Page, tier: string) {
  const admin = await page.request.post("/api/v1/auth/login", {
    data: { username: process.env.E2E_USER, password: process.env.E2E_PASSWORD, client: "playwright" },
  });
  expect(admin.ok()).toBeTruthy();
  const name = `pixels-${tier}`;
  const created = await page.request.post("/api/v1/users", { data: { username: name, password: process.env.E2E_PASSWORD } });
  expect([201, 409]).toContain(created.status());
  const res = await page.request.post("/api/v1/auth/login", { data: { username: name, password: process.env.E2E_PASSWORD, client: "playwright" } });
  expect(res.ok()).toBeTruthy();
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

async function shot(page: Page, name: string, mask: Locator[] = []) {
  await settle(page);
  await expect(page).toHaveScreenshot(`${name}.png`, { mask, animations: "disabled", caret: "hide" });
}

test("pixels: home", async ({ page }, info) => {
  await signInFresh(page, info.project.name);
  await page.goto("/");
  await expect(page.getByRole("heading", { name: "Recently added in Shows" })).toBeVisible();
  await expect(page.getByRole("heading", { name: "Recently added in Movies" })).toBeVisible();
  await shot(page, "home");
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

test("pixels: details", async ({ page }, info) => {
  await signInFresh(page, info.project.name);
  const { movie } = await ids(page);
  await page.goto(`/item/${movie}`);
  await expect(page.getByRole("heading", { level: 1, name: "Test Pattern One" })).toBeVisible();
  await shot(page, "details", [page.getByText(DATES)]);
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
  const res = await page.request.post("/api/v1/auth/login", {
    data: { username: process.env.E2E_USER, password: process.env.E2E_PASSWORD, client: "playwright" },
  });
  expect(res.ok()).toBeTruthy();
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
  // The picture, the clock and the position (buffering differs run to run) are masked.
  await shot(page, "player-paused", [page.locator("video"), page.getByRole("slider", { name: "Seek" }), page.getByText(/\d:\d\d \//)]);
});
