import type { ItemSummary } from "@truckbed/api-client";
import { expect, type Page } from "@playwright/test";
import { signIn } from "./fixtures";
import { hold } from "./hold";
import { test } from "./test";
import { idle, settled } from "./wait";

/**
 * Focus is never lost (DESIGN.md §12.4): when the focused control leaves the page, its neighbor gets
 * the focus, also when the layout has moved since the control got it. The titles are the server's;
 * which of them a row has, and when a row arrives, is up to the test.
 */

/** The addresses of a row's cards, in order. */
const cardsOf = (page: Page, row: string) =>
  page.getByRole("region", { name: row }).locator("a[href^='/item/'][title]").evaluateAll((links) => links.map((a) => a.getAttribute("href")!));

/**
 * Home, with the "Continue watching" row, which comes first, held back. `taken` are the titles the
 * server no longer lists in the other rows; `later` asks for the rows again.
 */
async function home(page: Page) {
  await signIn(page);
  const taken = new Set<string>();
  await page.route("**/api/v1/items/latest?*", async (route) => {
    const items = (await (await route.fetch()).json()) as ItemSummary[];
    await route.fulfill({ json: items.filter((item) => !taken.has(`/item/${item.id}`)) });
  });
  const latest = await page.request.get("/api/v1/items/latest?limit=1&libraryId=1");
  expect(latest.status(), "latest").toBe(200);
  const [title] = (await latest.json()) as ItemSummary[];
  const resume = await hold(page, "**/api/v1/items/resume*");
  let minutes = 0;
  await page.goto("/");
  for (const library of ["Movies", "Shows", "Catalog"]) await expect(page.getByRole("region", { name: `Recently added in ${library}` })).toBeVisible();
  return {
    /** A row arrives above all others. */
    rowArrives: async () => {
      // On the page, not on the screen: the browser may scroll along with what is on it.
      const place = () => page.locator("main section[aria-label^='Recently added in']").first().evaluate((el) => el.getBoundingClientRect().top + window.scrollY);
      const before = await place();
      resume.release((route) => route.fulfill({ json: [{ ...title!, userData: { ...title!.userData, positionMs: 5000, played: false } }] }));
      await expect(page.getByRole("region", { name: "Continue watching" })).toBeVisible();
      await expect.poll(place, "the rows below moved down").toBeGreaterThan(before + 50);
      await settled(page);
    },
    /** The server lists the title no more, and the viewer comes back to the tab, which asks again. */
    takeAway: async (href: string) => {
      taken.add(href);
      minutes += 10;
      await page.clock.setSystemTime(Date.now() + minutes * 60_000);
      await page.evaluate(() => document.dispatchEvent(new Event("visibilitychange", { bubbles: true })));
      await expect(page.locator(`main section[aria-label^='Recently added in'] a[href='${href}'][title]`)).toHaveCount(0);
    },
  };
}

const MOVIES = "Recently added in Movies";
const card = (page: Page, row: string, href: string) => page.getByRole("region", { name: row }).locator(`a[href='${href}'][title]`);

for (const { which, index, next } of [
  { which: "a card", index: 1, next: 2 },
  { which: "the first card", index: 0, next: 1 },
  { which: "the last card", index: -1, next: -2 },
])
  test(`${which} that goes after a row arrived above gives the focus to the one beside it`, async ({ page }) => {
    const { rowArrives, takeAway } = await home(page);
    const cards = await cardsOf(page, MOVIES);
    expect(cards.length, "titles in the row").toBeGreaterThan(3);
    const [goes, beside] = [cards.slice(index)[0]!, cards.slice(next)[0]!];
    await card(page, MOVIES, goes).focus();
    await rowArrives();
    await expect(card(page, MOVIES, goes)).toBeFocused();
    await takeAway(goes);
    await expect(card(page, MOVIES, beside)).toBeFocused();
  });

test("a card that goes after its row was scrolled sideways gives the focus to the one beside it", async ({ page }) => {
  const { takeAway } = await home(page);
  const row = "Recently added in Catalog";
  const cards = await cardsOf(page, row);
  expect(cards.length, "titles in the row").toBeGreaterThan(12);
  await card(page, row, cards[0]!).focus();
  const list = page.getByRole("region", { name: row }).locator("ul");
  for (let i = 1; i <= 11; i++) {
    await page.keyboard.press("ArrowRight");
    await expect(card(page, row, cards[i]!)).toBeFocused();
  }
  await list.evaluate((el) => el.scrollBy({ left: 300 }));
  await takeAway(cards[11]!);
  await expect(card(page, row, cards[12]!)).toBeFocused();
});

test("a row that goes with its last card gives the focus to the row in its place", async ({ page }) => {
  const { rowArrives, takeAway } = await home(page);
  const order = await page.locator("main section[aria-label^='Recently added in']").evaluateAll((rows) => rows.map((row) => row.getAttribute("aria-label")!));
  // The first of the rows, down to one title.
  const [row, below] = [order[0]!, order[1]!];
  const [first, ...rest] = await cardsOf(page, row);
  for (const href of rest) await takeAway(href);
  await card(page, row, first!).focus();
  await rowArrives();
  await takeAway(first!);
  await expect(page.getByRole("region", { name: row })).toHaveCount(0);
  await expect(card(page, below, (await cardsOf(page, below))[0]!)).toBeFocused();
});

test("whatever moved a control that goes, the one that takes its place gets the focus", async ({ page }) => {
  await signIn(page);
  await page.goto("/search");
  await expect(page.getByRole("main").getByRole("searchbox")).toBeVisible();
  await settled(page);
  for (const where of ["nowhere", "above the list", "first in the list", "right before it"]) {
    await page.evaluate((at) => {
      document.querySelector("[data-list]")?.remove();
      const list = document.createElement("div");
      list.dataset.list = "";
      for (const name of ["One", "Two", "Three", "Four"]) {
        const row = document.createElement("div");
        const button = document.createElement("button");
        button.textContent = name;
        row.append(button);
        list.append(row, "text between the rows");
      }
      document.getElementById("main")!.append(list);
      const two = list.children[1]!;
      two.querySelector("button")!.focus();
      const block = document.createElement("div");
      block.style.height = "300px";
      if (at === "above the list") list.before(block);
      if (at === "first in the list") list.prepend(block);
      if (at === "right before it") two.before(block);
      two.remove();
    }, where);
    await expect(page.getByRole("button", { name: "Three", exact: true }), `a block arrived ${where}`).toBeFocused();
  }
});

test("scrolling a long library asks for no layout on account of the focus", async ({ page }) => {
  await signIn(page);
  const libraries = (await (await page.request.get("/api/v1/libraries")).json()) as { id: number; name: string }[];
  await page.goto(`/library/${libraries.find((l) => l.name === "Catalog")!.id}`);
  await expect(page.locator("main a[href^='/item/'][title]").first()).toBeVisible();
  await settled(page);
  // On a control that stays while cards come and go: the account button, or a phone's way back.
  const bar = page.getByRole("banner");
  await bar.getByRole("button", { name: /^Account: / }).or(bar.getByRole("link", { name: /^Back to / })).focus();
  const seen = await page.evaluateHandle(() => {
    const counts = { reads: 0, changes: 0 };
    const real = Element.prototype.getBoundingClientRect;
    Element.prototype.getBoundingClientRect = function (this: Element) {
      if (this.contains(document.activeElement)) counts.reads++;
      return real.call(this);
    };
    new MutationObserver(() => counts.changes++).observe(document.getElementById("main")!, { childList: true, subtree: true });
    return counts;
  });
  for (let i = 0; i < 20; i++) {
    await page.evaluate(() => window.scrollBy(0, 400));
    await idle(page);
  }
  const { reads, changes } = await seen.jsonValue();
  expect(changes, "cards came and went").toBeGreaterThan(5);
  expect(reads, "reads of where the focused control, or something it is in, is").toBe(0);
});
