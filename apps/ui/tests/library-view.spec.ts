import { expect, type Page, type TestInfo } from "@playwright/test";
import { goBack } from "./back";
import { signIn, signInAs } from "./fixtures";
import { refuse } from "./hold";
import { test } from "./test";
import { idle, settled } from "./wait";

/**
 * A library's remembered view (DESIGN.md §5.2) when the library is chosen again, and a page of
 * titles that fails to load halfway down (§9). Views are remembered per account: each test,
 * tier and repeat has an account of its own.
 */

async function libraryPath(page: Page, name: string) {
  const res = await page.request.get("/api/v1/libraries");
  expect(res.status()).toBe(200);
  const library = ((await res.json()) as { id: number; name: string }[]).find((l) => l.name === name);
  expect(library, `${name} library`).toBeTruthy();
  return `/library/${library!.id}`;
}

const mine = (page: Page, info: TestInfo, what: string) => signInAs(page, `${what}-${info.project.name}-${info.repeatEachIndex}`);

/** Chooses a library the app's own way: the sidebar, or the command palette on a phone. */
async function choose(page: Page, info: TestInfo, name: string) {
  if (info.project.name !== "xs") {
    await page.getByRole("navigation", { name: "Main" }).getByRole("link", { name, exact: true }).click();
    return;
  }
  await settled(page);
  await page.keyboard.press("Control+k");
  await page.getByRole("dialog").getByRole("combobox").fill(name);
  await page.getByRole("option", { name: `${name} Libraries`, exact: true }).click();
}

const list = (page: Page) => page.getByRole("grid", { name: "Titles" });

type Remembered = { view: string; sort: string } | undefined;
/** What the server remembers of a library's view. */
async function remembered(page: Page, path: string): Promise<Remembered> {
  const res = await page.request.get("/api/v1/me/preferences");
  expect(res.status()).toBe(200);
  return ((await res.json()) as { libraries: Record<string, Remembered> }).libraries[path.split("/").pop()!];
}

test("choosing the library you're in keeps its remembered view", async ({ page }, info) => {
  await mine(page, info, "view-again");
  const path = await libraryPath(page, "Catalog");
  await page.goto("/");
  await choose(page, info, "Catalog");
  await page.getByRole("main").getByRole("button", { name: "List" }).click();
  await expect(list(page)).toBeVisible();
  await expect.poll(() => remembered(page, path)).toMatchObject({ view: "list", sort: "title" });

  await choose(page, info, "Catalog");
  await expect(page).toHaveURL(new RegExp(`${path}\\?view=list$`));
  await expect(list(page)).toBeVisible();
  // The next change saves the whole view: the list has to be in it.
  await list(page).getByRole("button", { name: "Year" }).click();
  await expect(page).toHaveURL(/sort=release_date/);
  await expect.poll(async () => (await remembered(page, path))?.sort).toBe("release_date");
  expect(await remembered(page, path)).toMatchObject({ view: "list", sort: "release_date" });
  await page.reload();
  await expect(page).toHaveURL(/view=list/);
  await expect(list(page)).toBeVisible();

  // Back: the same library as it was before it was chosen again, then the page before it.
  await goBack(page, info);
  await expect(page).toHaveURL(new RegExp(`${path}\\?view=list$`));
  await expect(list(page)).toBeVisible();
  await goBack(page, info);
  await expect(page).toHaveURL(/\/$/);
  await expect(page.getByRole("main").getByRole("heading", { level: 1, name: "Home" })).toBeVisible();
});

test("a view put back to the default stays that way when the library is chosen again", async ({ page }, info) => {
  await mine(page, info, "view-default");
  const path = await libraryPath(page, "Catalog");
  await page.goto(path);
  const main = page.getByRole("main");
  await main.getByRole("button", { name: "List" }).click();
  await expect.poll(() => remembered(page, path)).toMatchObject({ view: "list" });
  await main.getByRole("button", { name: "Grid" }).click();
  await expect(page).toHaveURL(new RegExp(`${path}$`));
  await expect.poll(() => remembered(page, path)).toMatchObject({ view: "grid" });
  await choose(page, info, "Catalog");
  await settled(page);
  await expect(page).toHaveURL(new RegExp(`${path}$`));
  await expect(list(page)).toHaveCount(0);
});

test("a sort there isn't shows the library in its default order, from an address, a remembered view and a saved view", async ({ page }, info) => {
  await mine(page, info, "view-unknown-sort");
  const path = await libraryPath(page, "Catalog");
  const id = path.split("/").pop()!;
  const filters = { played: null, resolutions: [], codecs: [], hdr: null, addedWithinDays: null, missingMetadata: null };
  const unknown = { sort: "year", order: "desc", group: "none", filters };
  const asked: string[] = [];
  const refused: string[] = [];
  page.on("request", (r) => {
    const url = new URL(r.url());
    if (/\/libraries\/\d+\/items$/.test(url.pathname)) asked.push(`${url.searchParams.get("sort")} ${url.searchParams.get("order")}`);
  });
  page.on("response", (r) => r.status() >= 400 && refused.push(`${r.status()} ${r.url()}`));
  /** The titles from A, however often the page asked for them; the address stays as it is. */
  const inDefaultOrder = async (what: string) => {
    await expect(page.getByRole("combobox", { name: "Sort by" }), what).toHaveText("Title");
    await expect(page.getByRole("button", { name: "Ascending. Switch to descending" }), what).toBeVisible();
    await expect(page.getByText("260 items", { exact: true }), what).toBeVisible();
    await settled(page);
    const [address, requests] = [page.url(), asked.length];
    await idle(page);
    expect(page.url(), what).toBe(address);
    expect(asked, `${what}: no request once the page has settled`).toHaveLength(requests);
    expect([...new Set(asked)], what).toEqual(["title asc"]);
    expect(refused, what).toEqual([]);
    asked.length = 0;
  };

  await page.goto(`${path}?sort=year`);
  await inDefaultOrder("an address");
  await page.goto(`${path}?sort=year&order=desc`);
  await inDefaultOrder("an address with an order");

  await page.route("**/api/v1/me/preferences", async (route) => {
    const res = await route.fetch();
    const saved = (await res.json()) as object;
    await route.fulfill({ response: res, json: { ...saved, libraries: { [id]: { ...unknown, view: "list", columns: ["title"] } } } });
  });
  await page.goto(path);
  await expect(list(page), "the rest of the remembered view applies").toBeVisible();
  await inDefaultOrder("a remembered view");

  await page.route("**/api/v1/me/views", (route) => route.fulfill({ json: [{ id: 1, libraryId: Number(id), name: "By year", query: { ...unknown, search: null, filter: null } }] }));
  await page.goto("/libraries");
  await page.getByRole("main").getByRole("link", { name: /^By year/ }).click();
  await expect(page.getByRole("heading", { level: 1, name: "By year" })).toBeVisible();
  await inDefaultOrder("a saved view");
});

// ---- a later page that fails ---------------------------------------------------------------

/** The server refuses the library's second hundred titles until told otherwise. */
async function failSecondPage(page: Page) {
  const state = { failing: true, asked: 0 };
  await page.route(/\/api\/v1\/libraries\/\d+\/items\?/, (route) => {
    if (new URL(route.request().url()).searchParams.get("offset") !== "100") return route.fallback();
    state.asked++;
    return state.failing ? refuse(400, "bad_request", "no such page")(route) : route.fallback();
  });
  return state;
}

const failure = (page: Page) => page.getByRole("alert").filter({ hasText: "Some of these titles couldn't be loaded." });
const scrollTo = (page: Page, part: number) => page.evaluate((p) => window.scrollTo(0, document.documentElement.scrollHeight * p), part);

for (const view of ["grid", "list"])
  test(`titles that fail to load halfway down a ${view} say so where the viewer is`, async ({ page }, info) => {
    await signIn(page);
    const path = `${await libraryPath(page, "Catalog")}?view=${view}&sort=title&order=asc`;
    const second = await failSecondPage(page);
    await page.goto(path);
    await expect(page.getByText("260 items", { exact: true })).toBeVisible();
    await settled(page);
    await expect(failure(page)).toHaveCount(0);

    // A bit past a third down: titles 100 to 199 are on screen.
    await scrollTo(page, 0.5);
    await expect(failure(page)).toBeInViewport({ ratio: 1 });
    const retry = failure(page).getByRole("button", { name: "Try again" });
    await expect(retry).toBeInViewport({ ratio: 1 });
    // Clear of what else is pinned to the bottom edge.
    const box = (await failure(page).boundingBox())!;
    const tabs = info.project.name === "xs" ? (await page.getByRole("navigation", { name: "Main" }).boundingBox())!.y : page.viewportSize()!.height;
    expect(box.y + box.height).toBeLessThanOrEqual(tabs);
    await page.screenshot({ path: `/state/screens/library-failed/${info.project.name}-${view}.png` });

    // At the top, where everything loaded, there's nothing to say; back down there is.
    await scrollTo(page, 0);
    await expect(failure(page)).toHaveCount(0);
    await scrollTo(page, 0.5);
    await expect(failure(page)).toBeInViewport({ ratio: 1 });

    // A retry that fails keeps the message; one that works brings the titles, in place.
    const asked = second.asked;
    await retry.click();
    await expect.poll(() => second.asked).toBeGreaterThan(asked);
    await idle(page);
    await expect(failure(page)).toBeInViewport({ ratio: 1 });
    const at = await page.evaluate(() => window.scrollY);
    second.failing = false;
    await retry.click();
    await expect(failure(page)).toHaveCount(0);
    await settled(page);
    expect(Math.abs((await page.evaluate(() => window.scrollY)) - at)).toBeLessThanOrEqual(1);
  });

test("the message about titles that failed stays clear of the selection's bar", async ({ page }) => {
  await signIn(page);
  await failSecondPage(page);
  await page.goto(`${await libraryPath(page, "Catalog")}?view=grid&sort=title&order=asc`);
  await page.locator("main a[href^='/item/'][title]").first().focus();
  await page.keyboard.press("x");
  const bar = page.getByRole("region", { name: "Selection" });
  await expect(bar).toBeVisible();
  await scrollTo(page, 0.5);
  await expect(failure(page)).toBeInViewport({ ratio: 1 });
  const message = (await failure(page).boundingBox())!;
  const below = (await bar.boundingBox())!;
  expect(message.y + message.height).toBeLessThanOrEqual(below.y);
});

for (const { view, titles } of [
  { view: "grid", titles: "main a[href^='/item/'][title]" },
  { view: "list", titles: "main [role='row'][tabindex]" },
])
  test(`a remote reaches Try again from the last title of a ${view} that loaded`, async ({ page }, info) => {
    test.skip(info.project.name !== "tv", "a remote's arrow keys: the tv tier");
    await signIn(page);
    const second = await failSecondPage(page);
    await page.goto(`${await libraryPath(page, "Catalog")}?view=${view}&sort=title&order=asc`);
    const first = page.locator(titles).first();
    await expect(first).toBeVisible();
    await first.focus();
    const retry = failure(page).getByRole("button", { name: "Try again" });
    const focused = () => retry.evaluateAll((buttons) => buttons.some((b) => b === document.activeElement));
    const down = async (most: number) => {
      for (let i = 0; i < most && !(await focused()); i++) {
        await page.keyboard.press("ArrowDown");
        await idle(page);
      }
      await expect(retry).toBeFocused();
    };
    // There are 100 titles before the ones that fail.
    await down(110);
    await page.keyboard.press("ArrowUp");
    await expect.poll(() => page.evaluate((what) => document.activeElement?.matches(what), titles)).toBe(true);
    await down(10);
    second.failing = false;
    await page.keyboard.press("Enter");
    await expect(failure(page)).toHaveCount(0);
    // Focus goes on to a title when the button leaves.
    await expect.poll(() => page.evaluate((what) => document.activeElement?.matches(what), titles)).toBe(true);
  });
