import type { components, ItemDetail } from "@truckbed/api-client";
import { expect, type Locator, type Page, type Route } from "@playwright/test";
import { signIn } from "./fixtures";
import { PNG } from "./plugin-slots";
import { opened, settled } from "./wait";

/**
 * What the Fix match specs share: match.spec.ts and match-layout.spec.ts. The tests' server has the
 * metadata provider turned off, and a real pick would change what other tests' pages show, so the
 * title, its search, its pick and the posters are answered here. Nothing is written on the server.
 */

type Fulfill = NonNullable<Parameters<Route["fulfill"]>[0]>;
type Candidates = components["schemas"]["MatchCandidates"];
export type Candidate = components["schemas"]["MatchCandidate"];

const POSTERS = "https://posters.test";

export const candidate = (id: string, title: string, more: Partial<Candidate> = {}): Candidate => ({
  provider: "tmdb",
  id,
  title,
  originalTitle: null,
  year: null,
  overview: null,
  posterUrl: null,
  current: false,
  ...more,
});

export const MATRIX = candidate("603", "The Matrix", {
  year: 1999,
  overview: "A hacker learns that the world he lives in was made to keep people quiet.",
  posterUrl: `${POSTERS}/603.png`,
});
export const RELOADED = candidate("604", "The Matrix Reloaded", { year: 2003, originalTitle: "Matrix 2", current: true, posterUrl: `${POSTERS}/604.png` });
/** An entry of which nothing but its title is known. */
export const BARE = candidate("605", "Matrix");

export const found = (candidates: Candidate[], more: Partial<Candidates> = {}): Fulfill => ({
  json: { query: "matrix rip", year: 2001, candidates, nfoTitle: null, ...more } satisfies Candidates,
});
/** The API's error answer. */
export const refused = (status: number, code: string, message = `the server's words for ${code}`): Fulfill => ({ status, json: { code, message } });

/** What was asked for of a faked title. `q` and `year` are null where the request had none. */
type Calls = { searches: { q: string | null; year: string | null }[]; picks: unknown[]; takenBack: number };

type Answers = {
  /** The answer to the nth search (from 0). */
  search?: (n: number) => Fulfill | Promise<Fulfill>;
  /** Instead of a pick's own answer, for the nth (from 0); `undefined` for its own. */
  pick?: (n: number) => Fulfill | undefined | Promise<Fulfill | undefined>;
  takeBack?: (n: number) => Fulfill | undefined | Promise<Fulfill | undefined>;
  /** Waited for before the title itself is answered. */
  detail?: () => Promise<unknown>;
  /** A poster's address that fails to load; every other one is a small picture. */
  brokenPoster?: string | null;
};

/** A title whose detail and match are answered here. `now` is what the made-up server has of it. */
export type FakeTitle = { id: number; now: ItemDetail; calls: Calls };

/** A sample title's id (dev/scripts/gen-media.sh). */
export async function sample(page: Page, title: string, kind: string): Promise<number> {
  const res = await page.request.get(`/api/v1/search?q=${encodeURIComponent(title)}&limit=20`);
  expect(res.status(), "search").toBe(200);
  const items = (await res.json()) as { id: number; title: string; kind: string }[];
  const item = items.find((i) => i.title === title && i.kind === kind);
  expect(item, `sample ${kind} ${title} (dev/scripts/gen-media.sh)`).toBeTruthy();
  return item!.id;
}

/** Answers everything about the title `id` and its match in the server's place; `changes` are made to the real title. */
export async function fakeTitle(page: Page, id: number, changes: Partial<ItemDetail>, answers: Answers = {}): Promise<FakeTitle> {
  const res = await page.request.get(`/api/v1/items/${id}`);
  expect(res.status(), "the title").toBe(200);
  const title: FakeTitle = { id, now: { ...((await res.json()) as ItemDetail), ...changes }, calls: { searches: [], picks: [], takenBack: 0 } };
  const { calls } = title;
  await page.route(
    (url) => url.pathname === `/api/v1/items/${id}`,
    async (route) => {
      await answers.detail?.();
      await route.fulfill({ json: title.now });
    },
  );
  await page.route(
    (url) => url.pathname === `/api/v1/items/${id}/match/candidates`,
    async (route) => {
      const asked = new URL(route.request().url()).searchParams;
      calls.searches.push({ q: asked.get("q"), year: asked.get("year") });
      await route.fulfill((await answers.search?.(calls.searches.length - 1)) ?? found([MATRIX, RELOADED, BARE]));
    },
  );
  await page.route(
    (url) => url.pathname === `/api/v1/items/${id}/match`,
    async (route) => {
      if (route.request().method() === "DELETE") {
        calls.takenBack++;
        const instead = await answers.takeBack?.(calls.takenBack - 1);
        if (!instead) title.now = { ...title.now, title: "Found By Itself", matchSource: "search" };
        await route.fulfill(instead ?? { json: title.now });
        return;
      }
      expect(route.request().method()).toBe("PUT");
      const body = route.request().postDataJSON() as { id: string };
      calls.picks.push(body);
      const instead = await answers.pick?.(calls.picks.length - 1);
      // As the server answers: the entry's texts, and its artwork still to come.
      if (!instead) title.now = { ...title.now, title: `Entry ${body.id}`, overview: "The new entry's story.", matchSource: "hand", images: [] };
      await route.fulfill(instead ?? { json: title.now });
    },
  );
  await page.route(`${POSTERS}/**`, (route) => (route.request().url() === answers.brokenPoster ? route.abort() : route.fulfill({ contentType: "image/png", body: PNG })));
  return title;
}

/** The admin's preferences with the technical details open, and nothing about them saved. */
export async function detailsOpen(page: Page) {
  const res = await page.request.get("/api/v1/me/preferences");
  expect(res.status(), "preferences").toBe(200);
  const mine = (await res.json()) as { disclosure: object };
  const preferences = { ...mine, disclosure: { ...mine.disclosure, techDetails: true } };
  await page.route("**/api/v1/me/preferences", (route) => route.fulfill({ json: route.request().method() === "PUT" ? (route.request().postDataJSON() as object) : preferences }));
}

export const dialogOf = (page: Page) => page.getByRole("dialog", { name: "Fix match" });
export const moreActions = (page: Page) => page.getByRole("main").getByRole("button", { name: "More actions", exact: true });
/** An item of an open menu, which is a sheet's button on phones. */
export const menuItem = (page: Page, name: string) => page.getByRole("menuitem", { name }).or(page.getByRole("dialog").getByRole("button", { name }));
/** The row of an entry, by the name it shows. */
export const entryRow = (page: Page, name: string | RegExp) => dialogOf(page).getByRole("list", { name: "Entries to pick from" }).getByRole("button", { name });
/** The color an element is filled with. */
export const fill = (of: Locator) => of.evaluate((el) => getComputedStyle(el).backgroundColor);
/** The title, id and year fields of the search. */
export const fields = (dialog: Locator) => ({ query: dialog.getByRole("textbox", { name: "Title or id" }), year: dialog.getByRole("textbox", { name: "Year" }), search: dialog.getByRole("button", { name: "Search", exact: true }) });

/** The page of a title faked with `fakeTitle`, signed in as the admin. */
export async function openTitle(page: Page, title: FakeTitle) {
  await page.goto(`/item/${title.id}`);
  await expect(page.getByRole("heading", { level: 1, name: title.now.title })).toBeVisible();
  await settled(page);
}

/** Opens the dialog from the page's menu. */
export async function openFromMenu(page: Page) {
  await moreActions(page).click();
  await menuItem(page, "Fix match…").click();
  const dialog = dialogOf(page);
  await opened(dialog);
  return dialog;
}

/** The sample movie, matched by a search, with the dialog open on its page. */
export async function openMovie(page: Page, answers: Answers = {}, changes: Partial<ItemDetail> = {}) {
  await signIn(page);
  const title = await fakeTitle(page, await sample(page, "Test Pattern One", "movie"), { matchSource: "search", ...changes }, answers);
  await openTitle(page, title);
  return { title, dialog: await openFromMenu(page) };
}
