import AxeBuilder from "@axe-core/playwright";
import { expect, type Page } from "@playwright/test";
import { WCAG_TAGS } from "./axe";
import { settled } from "./wait";

/**
 * What many specs share: signing in through the API, the users a test makes for itself, the
 * screen checks (`audit`, `trackErrors`), opening the player and reaching its controls.
 */

/** The admin's password; the accounts that tests make for themselves use it too. */
const PASSWORD = process.env.E2E_PASSWORD ?? "";

/**
 * Signs the page in through the API: as the admin, or as `username` (an account that exists),
 * with the admin's password unless `password` says otherwise.
 */
export async function signIn(page: Page, username = process.env.E2E_USER, password = PASSWORD) {
  const res = await page.request.post("/api/v1/auth/login", { data: { username, password, client: "playwright" } });
  expect(res.status(), `sign in as ${username}`).toBe(200);
}

/** As the admin, makes the account `username` with the default role, unless it exists already. */
async function createAccount(page: Page, username: string) {
  await signIn(page);
  const created = await page.request.post("/api/v1/users", { data: { username, password: PASSWORD } });
  expect([201, 409], `create ${username}`).toContain(created.status());
}

/**
 * Signs in as an account of the test's own (so watch state and preferences don't leak between
 * tests), made first through the admin if it doesn't exist yet.
 */
export async function signInAs(page: Page, username: string) {
  await createAccount(page, username);
  await signIn(page, username);
}

/** An account of the test's own, signed in, and the sample movie's id (looked up as the admin). */
export async function setUp(page: Page, username: string) {
  await createAccount(page, username);
  const found = (await (await page.request.get("/api/v1/search?q=Test%20Pattern%20One&limit=5")).json()) as { id: number; title: string }[];
  const movie = found.find((i) => i.title === "Test Pattern One");
  expect(movie, "sample movie (dev/scripts/gen-media.sh)").toBeTruthy();
  await signIn(page, username);
  return movie!.id;
}

/**
 * Collects the page's script errors and console errors as they happen. `expected` passes over
 * the ones a test causes on purpose; by default a 401 (asking before signing in).
 */
export function trackErrors(page: Page, expected: (text: string) => boolean = (text) => /401/.test(text)) {
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(e.message));
  page.on("console", (m) => {
    if (m.type() === "error" && !expected(m.text())) errors.push(m.text());
  });
  return errors;
}

/** A screenshot `audit` saves for review. */
export type Shot = { path: string; fullPage: boolean };

/**
 * The screen as it is now: nothing wider than the viewport and no axe violations (WCAG 2.2 A/AA),
 * then the screenshots for review. `what` names the screen in a failure.
 */
export async function audit(page: Page, what: string, ...shots: Shot[]) {
  await settled(page);
  const overflow = await page.evaluate(() => document.documentElement.scrollWidth - window.innerWidth);
  expect(overflow, `${what}: page scrolls sideways by ${overflow}px`).toBeLessThanOrEqual(0);
  const axe = await new AxeBuilder({ page }).withTags(WCAG_TAGS).analyze();
  const violations = axe.violations.map((v) => `${v.id} (${v.impact}): ${v.nodes.map((n) => n.target.join(" ")).slice(0, 3).join(", ")}`);
  expect(violations, `${what}: axe`).toEqual([]);
  for (const shot of shots) await page.screenshot(shot);
}

/**
 * Opens the player from the item's details page, so leaving it has somewhere in the app to go
 * back to. `orResume` also takes the Resume link, for an item the account has started.
 */
export async function openPlayer(page: Page, item: number, { orResume = false } = {}) {
  await page.goto(`/item/${item}`);
  const play = orResume
    ? page.getByRole("main").getByRole("link", { name: /^(Play|Resume)/ }).first()
    : page.getByRole("link", { name: "Play", exact: true });
  await play.click();
  await expect(page).toHaveURL(/\/play\/\d+/);
}

/**
 * Has the player show its controls, by moving the mouse. For a click on one that comes after a wait
 * while the title plays: they hide 3 s after the last input and then take no clicks, and
 * Playwright's own click doesn't move the mouse while the picture is in the way.
 */
export async function showControls(page: Page) {
  const { width, height } = page.viewportSize()!;
  // Two moves: the mouse may be where the first one goes.
  await page.mouse.move(width / 2, height / 2);
  await page.mouse.move(width / 2 + 20, height / 2 + 20);
  await expect(page.getByRole("slider", { name: "Seek" })).not.toHaveCSS("pointer-events", "none");
}
