import AxeBuilder from "@axe-core/playwright";
import { expect, test, type Page, type TestInfo } from "@playwright/test";
import { WCAG_TAGS } from "./axe";
import { settled } from "./wait";

/**
 * Watch history and statistics (DESIGN.md §11): a playback becomes an entry in My settings →
 * History, Remove and Clear history say what else they reset, and Server → Statistics is there
 * for `manage_users` only. The tiers share one server, so every test signs in as a viewer of its
 * own (named after its tier and repeat) and deletes it at the end; the e2e server puts every
 * playback in the history, however short (dev/scripts/ui-e2e.sh).
 */

const PASSWORD = process.env.E2E_PASSWORD ?? "";

/** A name no other tier, repeat or earlier run has used. */
const unique = (info: TestInfo, base: string) => `${base}-${info.project.name}-${info.repeatEachIndex}-${Date.now().toString(36)}`;
const isPhone = (page: Page) => page.viewportSize()!.width < 900;

async function signIn(page: Page, username: string) {
  const res = await page.request.post("/api/v1/auth/login", { data: { username, password: PASSWORD, client: "playwright" } });
  expect(res.status(), `sign in as ${username}`).toBe(200);
}

/** Makes a viewer with no permissions (signed in as the admin) and returns its id. */
async function makeViewer(page: Page, username: string): Promise<number> {
  await signIn(page, process.env.E2E_USER ?? "");
  const res = await page.request.post("/api/v1/users", { data: { username, password: PASSWORD } });
  expect(res.status(), `create user ${username}`).toBe(201);
  return ((await res.json()) as { id: number }).id;
}

async function deleteUser(page: Page, id: number) {
  await signIn(page, process.env.E2E_USER ?? "");
  expect([204, 404], `delete user ${id}`).toContain((await page.request.delete(`/api/v1/users/${id}`)).status());
}

async function sampleMovie(page: Page): Promise<number> {
  const res = await page.request.get("/api/v1/search?q=Test%20Pattern%20One&limit=5");
  expect(res.status()).toBe(200);
  const movie = ((await res.json()) as { id: number; title: string }[]).find((i) => i.title === "Test Pattern One");
  expect(movie, "sample movie (dev/scripts/gen-media.sh)").toBeTruthy();
  return movie!.id;
}

/** Plays the movie from its page until the position moves, then leaves, which ends the playback. */
async function watchABit(page: Page, movie: number) {
  await page.goto(`/item/${movie}`);
  await page.getByRole("main").getByRole("link", { name: /^(Play|Resume)/ }).first().click();
  await expect(page).toHaveURL(/\/play\/\d+/);
  await expect.poll(() => page.evaluate(() => document.querySelector("video")?.currentTime ?? 0), { timeout: 15_000 }).toBeGreaterThan(1);
  await expect(async () => {
    await page.keyboard.press("Escape");
    await expect(page).toHaveURL(/\/item\/\d+$/, { timeout: 500 });
  }).toPass();
}

const historyTable = (page: Page) => page.getByRole("table", { name: "Watch history" });
const historyRows = (page: Page) => historyTable(page).getByRole("rowgroup").nth(1).getByRole("row");

async function axe(page: Page, what: string) {
  const results = await new AxeBuilder({ page }).withTags(WCAG_TAGS).analyze();
  expect(results.violations.map((v) => `${v.id}: ${v.help} (${v.nodes.length})`), `axe on ${what}`).toEqual([]);
}

test("a playback shows up in My settings → History; Remove and Clear history say what they reset", async ({ page }, info) => {
  // Real playback through the web player: one tier is enough, the pages are checked on every tier below.
  test.skip(info.project.name !== "lg", "plays the sample: one tier");
  test.setTimeout(90_000);
  const username = unique(info, "history");
  const id = await makeViewer(page, username);
  try {
    await signIn(page, username);
    const movie = await sampleMovie(page);
    await watchABit(page, movie);
    await watchABit(page, movie);

    await page.goto("/settings/history");
    await expect(historyRows(page)).toHaveCount(2);
    await expect(historyRows(page).first()).toContainText("Test Pattern One");
    await expect(page.getByText("Plays", { exact: true })).toBeVisible();
    await settled(page);
    await axe(page, "My settings → History");

    // Remove: the confirmation says the title's watched mark and position go too.
    await historyRows(page).first().getByRole("button", { name: "Remove Test Pattern One from the history" }).click();
    const remove = page.getByRole("dialog", { name: "Remove \u201cTest Pattern One\u201d from the history?" });
    await expect(remove).toContainText("Its watched mark and resume position are reset too");
    await remove.getByRole("button", { name: "Remove", exact: true }).click();
    await expect(remove).toBeHidden();
    await expect(historyRows(page)).toHaveCount(1);

    // Clear history: every watched mark and resume position goes too.
    await page.getByRole("button", { name: "Clear history" }).click();
    const clear = page.getByRole("dialog", { name: "Clear your watch history?" });
    await expect(clear).toContainText("every watched mark and resume position is reset");
    await clear.getByRole("button", { name: "Clear history" }).click();
    await expect(clear).toBeHidden();
    await expect(page.getByRole("heading", { name: "No watch history" })).toBeVisible();
    await expect(page.getByRole("heading", { name: "Nothing watched in this period" })).toBeVisible();
  } finally {
    await deleteUser(page, id);
  }
});

test("Server → Statistics is for managing users: absent without it, most played and a user's page with it", async ({ page }, info) => {
  // The users table is virtualized and sorted by name: a name that sorts first is in its first rows,
  // however many accounts the other specs have made.
  const username = unique(info, "0-stats");
  const id = await makeViewer(page, username);
  try {
    // Without `manage_users`: no Server area at all for this viewer, and their own history page.
    await signIn(page, username);
    await page.goto("/admin/statistics");
    await expect(page.getByRole("heading", { name: "You don't have access to this" })).toBeVisible();
    await page.goto("/settings/history");
    await expect(page.getByRole("heading", { name: "History", level: 1 })).toBeVisible();
    await expect(page.getByRole("heading", { name: "No watch history" })).toBeVisible();
    await settled(page);
    await axe(page, "an empty My settings → History");

    // With it: the page, its period in the URL, and one user's statistics and history.
    await signIn(page, process.env.E2E_USER ?? "");
    await page.goto("/admin/statistics");
    if (!isPhone(page)) await expect(page.getByRole("navigation", { name: "Server pages" }).getByRole("link", { name: "Statistics" })).toBeVisible();
    await expect(page.getByRole("heading", { name: "Most played" })).toBeVisible();
    await expect(page.getByRole("heading", { name: "Movies" })).toBeVisible();
    await page.getByRole("combobox", { name: "Period" }).click();
    await page.getByRole("option", { name: "Last 30 days" }).click();
    await expect(page).toHaveURL(/\/admin\/statistics\?days=30$/);
    const users = page.getByRole("table", { name: "Users" });
    await expect(users).toBeVisible();
    await settled(page);
    await axe(page, "Server → Statistics");

    await users.getByRole("row").filter({ hasText: username }).click();
    await expect(page).toHaveURL(new RegExp(`/admin/statistics/${id}\\?days=30$`));
    await expect(page.getByRole("heading", { name: username, level: 1 })).toBeVisible();
    await expect(page.getByRole("heading", { name: "Nothing watched in this period" })).toBeVisible();
    await settled(page);
    await axe(page, "a user's statistics");
  } finally {
    await deleteUser(page, id);
  }
});
