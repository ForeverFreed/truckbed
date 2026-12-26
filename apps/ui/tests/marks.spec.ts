import { expect, type Locator, type Page, type Route } from "@playwright/test";
import { signIn, signInAs } from "./fixtures";
import { test } from "./test";
import { idle, settled } from "./wait";

/**
 * Several optimistic changes at once (DESIGN.md §1, principle 2): they are saved one after the
 * other, and what shows meanwhile is all of them. Answers to an earlier one, a refetch in between
 * and an earlier one failing leave the later ones alone. Requests are held and refused in the
 * browser; every test has an account of its own.
 */

/** Requests the test lets through (or answers itself) one at a time, in the order they came. */
class Gate {
  readonly waiting: Route[] = [];
  /** How many have come so far. */
  came = 0;
  readonly hold = (route: Route) => {
    this.came++;
    this.waiting.push(route);
  };
  async next(answer: (route: Route) => Promise<void> = (route) => route.continue()) {
    const route = this.waiting.shift();
    expect(route, "a request is waiting").toBeTruthy();
    await answer(route!);
  }
}

const refuse = (route: Route) => route.fulfill({ status: 500, json: { code: "internal", message: "test" } });

/** Watches `card`'s watched mark in the page: how often it went away again. */
async function flipsOf(card: Locator) {
  const href = (await card.getAttribute("href"))!;
  const seen = await card.page().evaluateHandle((path) => {
    const watched = () => Array.from(document.querySelectorAll(`main a[href="${path}"] *`)).some((el) => el.textContent === "Watched");
    const flips = { times: 0, was: watched() };
    new MutationObserver(() => {
      const now = watched();
      if (flips.was && !now) flips.times++;
      flips.was = now;
    }).observe(document.querySelector("main")!, { subtree: true, childList: true, characterData: true });
    return flips;
  }, href);
  return () => seen.evaluate((f) => f.times);
}

/** The Movies library, nothing watched, with every mark held. */
async function openMovies(page: Page, username: string) {
  await signInAs(page, username);
  const libraries = (await (await page.request.get("/api/v1/libraries")).json()) as { id: number; name: string }[];
  const id = libraries.find((l) => l.name === "Movies")!.id;
  const marks = new Gate();
  await page.route(/\/api\/v1\/items\/\d+\/played$/, marks.hold);
  await page.goto(`/library/${id}?view=grid`);
  const cards = page.locator("main a[href^='/item/'][title]");
  await expect(cards.nth(2)).toBeVisible();
  await settled(page);
  const mark = async (i: number) => {
    await cards.nth(i).focus();
    await page.keyboard.press("w");
  };
  const watched = (i: number) => cards.nth(i).getByText("Watched", { exact: true });
  return { id, cards, marks, mark, watched };
}

test("titles marked in a row all stay marked while they are saved one by one", async ({ page }, info) => {
  const { cards, marks, mark, watched } = await openMovies(page, `marks-row-${info.project.name}-${info.repeatEachIndex}`);
  await mark(0);
  await mark(1);
  await mark(2);
  for (const i of [0, 1, 2]) await expect(watched(i)).toHaveCount(1);
  const flips = await Promise.all([1, 2].map((i) => flipsOf(cards.nth(i))));
  for (const n of [1, 2, 3]) {
    await expect.poll(() => marks.came, { message: `mark ${n} is sent` }).toBe(n);
    await marks.next();
  }
  await expect(page.getByText(/^Marked .* watched$/)).toHaveCount(3);
  await settled(page);
  for (const i of [0, 1, 2]) await expect(watched(i)).toHaveCount(1);
  expect(await Promise.all(flips.map((f) => f())), "times a mark went away again").toEqual([0, 0]);
});

test("a live event while a mark waits doesn't take the mark away", async ({ page }, info) => {
  // One event, once the test asks for it: the libraries changed, which refetches them and every title.
  let announce = () => {};
  const announced = new Promise<void>((resolve) => (announce = resolve));
  await page.route("**/api/v1/events", async (route) => {
    await announced;
    await route.fulfill({ status: 200, contentType: "text/event-stream", body: 'retry: 60000\nevent: ready\ndata: {}\n\nevent: server\ndata: {"type":"library_updated","libraryId":1}\n\n' }).catch(() => {});
  });
  const { id, cards, marks, mark, watched } = await openMovies(page, `marks-live-${info.project.name}-${info.repeatEachIndex}`);
  await mark(0);
  await expect(watched(0)).toHaveCount(1);
  await expect.poll(() => marks.came).toBe(1);
  const flips = await flipsOf(cards.nth(0));
  let refetches = 0;
  page.on("request", (r) => {
    if (new URL(r.url()).pathname === `/api/v1/libraries/${id}/items`) refetches++;
  });
  const libraries = page.waitForResponse((r) => new URL(r.url()).pathname === "/api/v1/libraries");
  announce();
  await libraries;
  await idle(page);
  await expect(watched(0)).toHaveCount(1);
  expect(refetches, "the titles wait for the mark").toBe(0);
  await marks.next();
  await expect.poll(() => refetches, { message: "and are asked for once it is saved" }).toBeGreaterThan(0);
  await settled(page);
  await expect(watched(0)).toHaveCount(1);
  expect(await flips(), "times the mark went away again").toBe(0);
});

test("a mark that fails takes back only itself", async ({ page }, info) => {
  const { cards, marks, mark, watched } = await openMovies(page, `marks-fail-${info.project.name}-${info.repeatEachIndex}`);
  await mark(0);
  await mark(1);
  await expect(watched(0)).toHaveCount(1);
  await expect(watched(1)).toHaveCount(1);
  const flips = await flipsOf(cards.nth(1));
  await expect.poll(() => marks.came).toBe(1);
  await marks.next(refuse);
  // The first one is over when the second one's request goes out.
  await expect.poll(() => marks.came).toBe(2);
  await expect(watched(0)).toHaveCount(0);
  await expect(watched(1)).toHaveCount(1);
  await marks.next();
  await settled(page);
  await expect(watched(0)).toHaveCount(0);
  await expect(watched(1)).toHaveCount(1);
  expect(await flips(), "times the second mark went away again").toBe(0);
});

test("a title marked and unmarked keeps the last choice when the first one fails", async ({ page }, info) => {
  const { marks, mark, watched } = await openMovies(page, `marks-twice-${info.project.name}-${info.repeatEachIndex}`);
  await mark(0);
  await expect(watched(0)).toHaveCount(1);
  await mark(0);
  await expect(watched(0)).toHaveCount(0);
  await mark(0);
  await expect(watched(0)).toHaveCount(1);
  await expect.poll(() => marks.came).toBe(1);
  await marks.next(refuse);
  await expect.poll(() => marks.came).toBe(2);
  await expect(watched(0)).toHaveCount(1);
  await marks.next();
  await expect.poll(() => marks.came).toBe(3);
  await expect(watched(0)).toHaveCount(1);
  await marks.next();
  await settled(page);
  await expect(watched(0)).toHaveCount(1);
});

test("a playlist entry that can't be removed comes back to its place, and later changes stay", async ({ page }, info) => {
  await signInAs(page, `marks-playlist-${info.project.name}-${info.repeatEachIndex}`);
  const titles = ["Test Pattern One", "HDR Test Pattern", "Legacy Codec Test", "Subtitle Test"];
  const ids = await Promise.all(
    titles.map(async (title) => {
      const found = (await (await page.request.get(`/api/v1/search?q=${encodeURIComponent(title)}&limit=5`)).json()) as { id: number; title: string }[];
      return found.find((i) => i.title === title)!.id;
    }),
  );
  const made = await page.request.post("/api/v1/playlists", { data: { name: `Marks ${Date.now().toString(36)}` } });
  expect(made.status()).toBe(201);
  const { id } = (await made.json()) as { id: number };
  expect((await page.request.post(`/api/v1/playlists/${id}/items`, { data: { itemIds: ids } })).ok()).toBe(true);

  const removals = new Gate();
  await page.route(/\/api\/v1\/playlists\/\d+\/items\/\d+$/, removals.hold);
  await page.goto(`/playlist/${id}`);
  const rows = page.getByRole("main").getByRole("button", { name: /^Actions for (?!playlist)/ });
  await expect(rows).toHaveCount(4);
  const shown = async () => (await rows.evaluateAll((els) => els.map((el) => el.getAttribute("aria-label")!.replace(/^Actions for /, "")))).map((n) => titles.indexOf(n));
  expect(await shown()).toEqual([0, 1, 2, 3]);
  const remove = async (title: string) => {
    await page.getByRole("button", { name: `Actions for ${title}`, exact: true }).click();
    // On a phone the menu is a sheet of buttons.
    await page.getByRole("menuitem", { name: "Remove from playlist" }).or(page.getByRole("button", { name: "Remove from playlist" })).click();
    await expect(page.getByRole("button", { name: `Actions for ${title}`, exact: true })).toHaveCount(0);
  };
  await remove(titles[1]!);
  await remove(titles[2]!);
  await expect.poll(shown).toEqual([0, 3]);
  await expect.poll(() => removals.came).toBe(1);
  await removals.next(refuse);
  await expect.poll(() => removals.came).toBe(2);
  expect(await shown(), "the first one is back, the second one still gone").toEqual([0, 1, 3]);
  await removals.next();
  await settled(page);
  expect(await shown()).toEqual([0, 1, 3]);
});

test("the server's theme picked last stays picked while an earlier pick is saved", async ({ page }) => {
  await signIn(page);
  // The tiers share the server: its theme is made up here, and never changes there.
  const catalog = (await (await page.request.get("/api/v1/themes")).json()) as { server: object };
  let server = catalog.server;
  await page.route("**/api/v1/themes", (route) => route.fulfill({ json: { ...catalog, server } }));
  const picks = new Gate();
  await page.route("**/api/v1/appearance", (route) => (route.request().method() === "PUT" ? picks.hold(route) : route.continue()));
  const save = async (route: Route) => {
    server = route.request().postDataJSON() as object;
    await route.fulfill({ json: server });
  };
  await page.goto("/admin/appearance");
  const card = (theme: string) => page.getByRole("region", { name: "Server theme" }).locator(`[data-theme-card="${theme}"]`);
  await card("light").click();
  await card("midnight").click();
  await expect(card("midnight")).toHaveAttribute("aria-checked", "true");
  await expect.poll(() => picks.came).toBe(1);
  await picks.next(save);
  // The first one is over when the second one's request goes out.
  await expect.poll(() => picks.came).toBe(2);
  await idle(page);
  await expect(card("midnight")).toHaveAttribute("aria-checked", "true");
  await picks.next(save);
  await settled(page);
  await expect(card("midnight")).toHaveAttribute("aria-checked", "true");
});
