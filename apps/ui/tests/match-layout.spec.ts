import { expect, type Locator, type Page, type TestInfo } from "@playwright/test";
import { goBack } from "./back";
import { audit, signIn } from "./fixtures";
import { candidate, detailsOpen, dialogOf, entryRow, fakeTitle, fields, fill, found, MATRIX, menuItem, moreActions, openMovie, openTitle, refused, RELOADED, sample } from "./match";
import { smallTargets } from "./targets";
import { test } from "./test";
import { idle, opened, settled } from "./wait";

/**
 * The Fix match dialog at each layout tier (DESIGN.md §6.7, §7.4, §12): it fits, passes the
 * accessibility rules in every state, and works by keyboard, touch and remote alone. What it sends
 * and says is in match.spec.ts.
 */

const WORD = "Supercalifragilisticexpialidocious".repeat(4);
const LONG = [
  { ...MATRIX, overview: "A hacker learns that the world he lives in was made to keep people quiet. ".repeat(12) },
  { ...RELOADED, title: `${WORD} ${"A very long title ".repeat(8)}`, originalTitle: `${WORD} original`, overview: WORD.repeat(3) },
  ...Array.from({ length: 18 }, (_, i) => candidate(String(700 + i), `Entry number ${i + 1}`, { year: 1950 + i, overview: "One line." })),
];

/** The dialog is inside the screen, and nothing in it is wider than it is. */
async function fits(dialog: Locator) {
  const page = dialog.page();
  const { width, height } = page.viewportSize()!;
  const box = (await dialog.boundingBox())!;
  expect(box.x).toBeGreaterThanOrEqual(0);
  expect(box.y).toBeGreaterThanOrEqual(0);
  expect(box.x + box.width).toBeLessThanOrEqual(width + 0.5);
  expect(box.y + box.height).toBeLessThanOrEqual(height + 0.5);
  expect(await dialog.evaluate((el) => el.scrollWidth - el.clientWidth), "the dialog scrolls sideways").toBeLessThanOrEqual(0);
}

/** `fits` and `audit`, and on a touch screen that every control is a fingertip's size. */
async function check(page: Page, what: string, info: TestInfo) {
  await fits(dialogOf(page));
  await audit(page, what, { path: `/state/screens/e2e/pw-${info.project.name}-${what.replace(/ /g, "-")}.png`, fullPage: false });
  if (await page.evaluate(() => matchMedia("(pointer: coarse)").matches)) expect(await smallTargets(page), `${what}: touch targets`).toEqual([]);
}

test("the entries, long ones too, fit and pass the accessibility rules", async ({ page }, info) => {
  const { dialog } = await openMovie(page, { search: () => found(LONG, { nfoTitle: WORD }) }, { matchSource: "hand", title: `${WORD} with a long name` });
  await expect(entryRow(page, /./)).toHaveCount(20);
  await settled(page);
  await check(page, "fix match with entries", info);
  // Every row is as wide as the list, and an overview takes three lines at most.
  const list = (await dialog.getByRole("list", { name: "Entries to pick from" }).boundingBox())!;
  for (const row of await entryRow(page, /./).all()) {
    const box = (await row.boundingBox())!;
    expect(box.width).toBeCloseTo(list.width, 0);
  }
  const overview = entryRow(page, "The Matrix (1999)").getByText(/^A hacker learns/);
  const lines = await overview.evaluate((el) => el.getBoundingClientRect().height / parseFloat(getComputedStyle(el).lineHeight));
  expect(lines).toBeCloseTo(3, 1);
  // Scrolled to its end, the last one is on screen.
  await entryRow(page, "Entry number 18 (1967)").scrollIntoViewIfNeeded();
  await expect(entryRow(page, "Entry number 18 (1967)")).toBeInViewport();
});

test("without results, with a failed search and with a failed pick it fits and passes the accessibility rules", async ({ page }, info) => {
  const { dialog } = await openMovie(
    page,
    { search: (n) => (n === 0 ? found([]) : n === 1 ? refused(409, "metadata_off") : found([MATRIX, RELOADED])), pick: () => refused(502, "provider_key_refused") },
    { matchSource: null },
  );
  await expect(dialog.getByText("Nothing found for “matrix rip”")).toBeVisible();
  await check(page, "fix match without results", info);
  const { query, search } = fields(dialog);
  await query.fill("The Matrix");
  await search.click();
  await expect(dialog.getByRole("alert").filter({ hasText: "Fetching details from TMDB is turned off" })).toBeVisible();
  await check(page, "fix match with a failed search", info);
  await query.fill("");
  await search.click();
  await expect(query).toHaveAttribute("aria-invalid", "true");
  await check(page, "fix match with a wrong field", info);
  await query.fill("Matrix");
  await search.click();
  await entryRow(page, "The Matrix (1999)").click();
  await expect(dialog.getByText("TMDB refuses this server's API key")).toBeVisible();
  await check(page, "fix match with a failed pick", info);
});

test("while the first search runs, rows in the shape of the entries stand in for them", async ({ page }) => {
  let release = () => {};
  const until = new Promise<void>((resolve) => (release = resolve));
  const { dialog } = await openMovie(page, { search: () => until.then(() => found([MATRIX])) });
  const skeleton = dialog.locator("[data-skeleton]");
  await expect(skeleton.first()).toBeVisible();
  expect(await fill(skeleton.first()), "the stand-in for a poster shows on its row").not.toBe(await fill(dialog.locator("li").first()));
  const stand = (await skeleton.first().boundingBox())!;
  await fits(dialog);
  release();
  const poster = entryRow(page, "The Matrix (1999)").locator("div").first();
  await expect(poster).toBeVisible();
  await expect(skeleton).toHaveCount(0);
  const box = (await poster.boundingBox())!;
  expect(box.width).toBeCloseTo(stand.width, 0);
  expect(box.height).toBeCloseTo(stand.height, 0);
});

/** Presses `key` until `target` has the focus. */
async function reach(page: Page, target: Locator, key: string, most = 40) {
  for (let i = 0; i < most && !(await target.evaluate((el) => el === document.activeElement)); i++) await page.keyboard.press(key);
  await expect(target, `reached with ${key}`).toBeFocused();
}

test("search and pick by keys alone, and focus goes back to the menu", async ({ page }, info) => {
  // A remote has arrows; a keyboard goes on with Tab.
  const next = info.project.name === "tv" ? "ArrowDown" : "Tab";
  const { title, dialog } = await openMovie(page, { search: (n) => (n === 0 ? found([RELOADED]) : found([RELOADED, MATRIX])) });
  await page.keyboard.press("Escape");
  await expect(dialog).toHaveCount(0);
  await expect(moreActions(page)).toBeFocused();
  await idle(page);

  await page.keyboard.press("Enter");
  const item = menuItem(page, "Fix match…");
  await expect(item).toBeVisible();
  // A menu goes by arrows; on a phone it is a sheet of buttons.
  await reach(page, item, info.project.name === "xs" ? "Tab" : "ArrowDown", 10);
  await page.keyboard.press("Enter");
  await opened(dialog);
  const { query, year, search } = fields(dialog);
  await expect(query).toHaveValue("matrix rip");
  if (info.project.name === "tv") {
    // Down from the × in the corner is the field under it; the title's is beside that one.
    await reach(page, year, "ArrowDown", 4);
    await reach(page, query, "ArrowLeft", 6);
  } else await reach(page, query, "Tab");
  await page.keyboard.press("Control+a");
  await page.keyboard.type("The Matrix");
  if (info.project.name !== "tv") {
    await page.keyboard.press("Tab");
    await expect(year).toBeFocused();
  }
  await reach(page, search, next);
  await page.keyboard.press("Enter");
  const matrix = entryRow(page, "The Matrix (1999)");
  await expect(matrix).toBeEnabled();
  expect(title.calls.searches[2]).toEqual({ q: "The Matrix", year: "2001" });
  await reach(page, matrix, next);
  // The focused row is on screen, and its focus shows.
  await expect(matrix).toBeInViewport({ ratio: 0.9 });
  await expect(matrix).toHaveCSS("outline-style", "solid");
  await page.keyboard.press("Enter");
  await expect(dialog).toHaveCount(0);
  expect(title.calls.picks).toEqual([{ provider: "tmdb", id: "603" }]);
  await expect(moreActions(page)).toBeFocused();
});

test("a remote and the arrow keys go from entry to entry, and up again to the search", async ({ page }, info) => {
  const { dialog } = await openMovie(page, { search: () => found(LONG) });
  const last = entryRow(page, "Entry number 18 (1967)");
  await expect(last).toBeEnabled();
  await entryRow(page, "The Matrix (1999)").focus();
  await reach(page, last, "ArrowDown", 19);
  await expect(last).toBeInViewport();
  if (info.project.name === "tv") {
    const search = fields(dialog).search;
    await reach(page, search, "ArrowUp", 25);
  }
  await goBack(page, info);
  await expect(dialog).toHaveCount(0);
  await expect(page).toHaveURL(/\/item\/\d+$/);
});

test("the technical details' line and buttons fit and pass the accessibility rules", async ({ page }, info) => {
  await signIn(page);
  await detailsOpen(page);
  const title = await fakeTitle(page, await sample(page, "Test Pattern One", "movie"), { matchSource: "name" });
  await openTitle(page, title);
  const main = page.getByRole("main");
  const line = main.getByText("Matched by the id in its folder or file name", { exact: true });
  await line.scrollIntoViewIfNeeded();
  const [says, refresh, fix] = [(await line.boundingBox())!, (await main.getByRole("button", { name: "Refresh metadata" }).boundingBox())!, (await main.getByRole("button", { name: "Fix match…" }).boundingBox())!];
  // The line on its own, then the two buttons side by side.
  expect(says.y + says.height).toBeLessThanOrEqual(refresh.y);
  expect(fix.y).toBeCloseTo(refresh.y, 0);
  expect(fix.x).toBeGreaterThan(refresh.x + refresh.width);
  expect(fix.x + fix.width).toBeLessThanOrEqual(page.viewportSize()!.width);
  await audit(page, "a title's match in its technical details", { path: `/state/screens/e2e/pw-${info.project.name}-match-source.png`, fullPage: false });
});
