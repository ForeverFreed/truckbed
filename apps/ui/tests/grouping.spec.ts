import AxeBuilder from "@axe-core/playwright";
import { expect, test, type Page, type TestInfo } from "@playwright/test";
import { WCAG_TAGS } from "./axe";
import { settled } from "./wait";

/**
 * Sorting and grouping a library (DESIGN.md §10, docs/decisions.md "Library sorting, grouping
 * and Continue watching"). The Catalog's titles carry genres and release dates from .nfo
 * files (dev/scripts/gen-media.sh): genres go by the second word, the "Voyage" titles spell
 * Sci-Fi in small letters, and the "Garden" titles have no genre and only a year. Each test
 * signs in as its own user on each tier, because they change remembered views.
 */

/** Signs in as this test's own user on this tier (the tests run in parallel). */
async function signIn(page: Page, info: TestInfo, who: string) {
  const name = `group-${who}-${info.project.name}`;
  const admin = await page.request.post("/api/v1/auth/login", {
    data: { username: process.env.E2E_USER, password: process.env.E2E_PASSWORD, client: "playwright" },
  });
  expect(admin.ok()).toBeTruthy();
  const created = await page.request.post("/api/v1/users", { data: { username: name, password: process.env.E2E_PASSWORD } });
  expect([201, 409]).toContain(created.status());
  const res = await page.request.post("/api/v1/auth/login", { data: { username: name, password: process.env.E2E_PASSWORD, client: "playwright" } });
  expect(res.ok()).toBeTruthy();
  // Start from no remembered views.
  const prefs = await page.request.get("/api/v1/me/preferences");
  expect(prefs.ok()).toBeTruthy();
  const saved = await page.request.put("/api/v1/me/preferences", { data: { ...((await prefs.json()) as object), libraries: {} } });
  expect(saved.ok()).toBeTruthy();
}

async function catalog(page: Page) {
  const res = await page.request.get("/api/v1/libraries");
  expect(res.ok()).toBeTruthy();
  const lib = ((await res.json()) as { id: number; name: string }[]).find((l) => l.name === "Catalog");
  expect(lib, "Catalog library (dev/scripts/ui-e2e.sh)").toBeTruthy();
  return `/library/${lib!.id}`;
}

/** Review screenshots (DESIGN.md §19), not baselines. */
const SHOTS = "/state/screens/e2e";

/** Each card's main link, in page order. */
const cards = (page: Page) => page.locator("main a[href^='/item/'][title]");
const headings = (page: Page) => page.locator("main h2");

/** The ten "Amber" titles, a heading per genre with its count, "No genre" last. */
const AMBER_SECTIONS = [
  "Adventure 2 items",
  "Documentary 1 item",
  "Drama 4 items",
  "Romance 2 items",
  "Sci-Fi 3 items",
  "Thriller 2 items",
  "Western 1 item",
  "No genre 1 item",
];

test("grouped by genre: a heading per genre with its count, the sort inside each, No genre last", async ({ page }, info) => {
  await signIn(page, info, "sections");
  const path = await catalog(page);
  // The list layout, on a screen tall enough that every row of the ten titles is drawn (the
  // table renders only the rows near the screen).
  await page.setViewportSize({ width: page.viewportSize()!.width, height: 2400 });
  await page.goto(`${path}?group=genre&view=list&q=amber&sort=title&order=desc`);
  const table = page.getByRole("table", { name: "Titles" });
  await expect(table.locator("h2")).toHaveText(AMBER_SECTIONS);
  await expect(page.getByText("10 items", { exact: true })).toBeVisible();
  // A title is under each of its genres, in the chosen order (title, descending) there.
  const rows = table.locator("[role=row][tabindex='0']");
  await expect(rows).toHaveCount(16);
  const titles = await rows.evaluateAll((all) => all.map((r) => /Amber [A-Z][a-z]+/.exec(r.textContent ?? "")?.[0]));
  expect(titles).toEqual([
    "Amber River",
    "Amber Atlas",
    "Amber Archive",
    "Amber River",
    "Amber Orchard",
    "Amber Harbor",
    "Amber Atlas",
    "Amber Orchard",
    "Amber Harbor",
    "Amber Voyage",
    "Amber Signal",
    "Amber Meridian",
    "Amber Signal",
    "Amber Meridian",
    "Amber Canyon",
    "Amber Garden",
  ]);
  // Up and Down step over the headings: the last of Adventure, then Documentary's one title.
  await rows.nth(1).focus();
  await page.keyboard.press("ArrowDown");
  await expect(rows.nth(2)).toBeFocused();
  await page.keyboard.press("ArrowUp");
  await expect(rows.nth(1)).toBeFocused();
  await settled(page);
  await page.screenshot({ path: `${SHOTS}/pw-${info.project.name}-library-grouped-list.png` });
  const axe = await new AxeBuilder({ page }).withTags(WCAG_TAGS).analyze();
  expect(axe.violations, JSON.stringify(axe.violations, null, 2)).toEqual([]);
});

test("grouping is a view option: chosen in the toolbar, in the URL and remembered for the library", async ({ page }, info) => {
  await signIn(page, info, "option");
  const path = await catalog(page);
  await page.goto(path);
  await expect(cards(page).first()).toBeVisible();
  await expect(headings(page)).toHaveCount(0);
  await page.getByRole("combobox", { name: "Group by" }).click();
  await page.getByRole("option", { name: "Group by genre" }).click();
  await expect(page).toHaveURL(/group=genre/);
  await expect(headings(page).first()).toHaveText("Adventure 52 items");
  await expect(cards(page).first()).toHaveAttribute("title", "Amber Atlas");
  await expect(page.getByText("260 items", { exact: true })).toBeVisible();
  await settled(page);
  await page.screenshot({ path: `${SHOTS}/pw-${info.project.name}-library-grouped-grid.png` });
  const axe = await new AxeBuilder({ page }).withTags(WCAG_TAGS).analyze();
  expect(axe.violations, JSON.stringify(axe.violations, null, 2)).toEqual([]);
  // Leaving and coming back without URL state restores it.
  await page.goto("/");
  await page.goto(path);
  await expect(page).toHaveURL(/group=genre/);
  await expect(page.getByRole("combobox", { name: "Group by" })).toHaveText("Group by genre");
  await expect(headings(page).first()).toHaveText("Adventure 52 items");
  // Each group's titles load as the group scrolls into view: the end of the page is the
  // titles without a genre, under their heading.
  await expect(async () => {
    await page.evaluate(() => window.scrollTo(0, document.documentElement.scrollHeight));
    await expect(cards(page).last()).toHaveAttribute("title", /Garden$/, { timeout: 1000 });
  }).toPass();
  const noGenre = headings(page).filter({ hasText: "No genre" });
  await expect(async () => {
    if (!(await noGenre.isVisible())) await page.evaluate(() => window.scrollBy(0, -window.innerHeight / 2));
    await expect(noGenre).toHaveText("No genre 26 items", { timeout: 500 });
  }).toPass({ intervals: [100], timeout: 30_000 });
});

test("arrow keys move from one group's cards to the next group's, never onto a heading", async ({ page }, info) => {
  test.skip(page.viewportSize()!.width < 900 || info.project.name === "md", "arrow keys in a grid: lg and tv tiers");
  await signIn(page, info, "keys");
  const path = await catalog(page);
  await page.goto(`${path}?group=genre&q=amber&sort=title`);
  await expect(headings(page).first()).toHaveText(AMBER_SECTIONS[0]!);
  // Adventure's two titles share a row; Down goes to Documentary's one title.
  const first = page.locator("main a[title='Amber Atlas']").first();
  await first.focus();
  await page.keyboard.press("ArrowDown");
  await expect(page.locator(":focus")).toHaveAttribute("title", "Amber Archive");
  await page.keyboard.press("ArrowDown");
  await expect(page.locator(":focus")).toHaveAttribute("title", "Amber Atlas");
  await page.keyboard.press("ArrowUp");
  await expect(page.locator(":focus")).toHaveAttribute("title", "Amber Archive");
  await page.keyboard.press("ArrowUp");
  await expect(page.locator(":focus")).toHaveAttribute("title", "Amber Atlas");
});

test("sort by release date: a bare year counts as its 1 January, and an old ?sort=year link still works", async ({ page }, info) => {
  await signIn(page, info, "release");
  const path = await catalog(page);
  // The Amber titles came out from 1980 (Archive) to 1989 (Garden, a year only) in order.
  await page.goto(`${path}?q=amber&sort=year`);
  await expect(page.getByRole("combobox", { name: "Sort by" })).toHaveText("Release date");
  await expect(cards(page).first()).toHaveAttribute("title", "Amber Garden");
  await expect(cards(page).nth(1)).toHaveAttribute("title", "Amber Voyage");
  await page.goto(`${path}?q=amber&sort=release_date&order=asc`);
  await expect(cards(page).first()).toHaveAttribute("title", "Amber Archive");
  await expect(cards(page).last()).toHaveAttribute("title", "Amber Garden");
});

test("a smart view keeps its grouping", async ({ page }, info) => {
  test.skip(page.viewportSize()!.width < 900 || info.project.name === "md", "the sidebar: lg and tv tiers");
  await signIn(page, info, "view");
  const path = await catalog(page);
  await page.goto(`${path}?group=genre&q=amber`);
  await expect(headings(page).first()).toHaveText(AMBER_SECTIONS[0]!);
  await page.getByRole("button", { name: "Save view" }).click();
  const dialog = page.getByRole("dialog", { name: "Save this view" });
  await dialog.getByRole("textbox", { name: "Name" }).fill("Amber by genre");
  await dialog.getByRole("button", { name: "Save view" }).click();
  await expect(page.getByRole("heading", { level: 1, name: "Amber by genre" })).toBeVisible();
  const res = await page.request.get("/api/v1/me/views");
  expect(res.ok()).toBeTruthy();
  const views = (await res.json()) as { id: number; name: string; query: { group: string } }[];
  expect(views.find((v) => v.name === "Amber by genre")?.query.group).toBe("genre");
  // Opened from the sidebar, it's grouped again.
  await page.goto(path);
  await expect(headings(page)).toHaveCount(0);
  await page.getByRole("navigation", { name: "Main" }).getByRole("link", { name: "Amber by genre" }).click();
  await expect(headings(page).first()).toHaveText(AMBER_SECTIONS[0]!);
  await expect(page).toHaveURL(/group=genre/);
  for (const v of views) expect((await page.request.delete(`/api/v1/me/views/${v.id}`)).ok()).toBeTruthy();
});
