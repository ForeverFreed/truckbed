import AxeBuilder from "@axe-core/playwright";
import { expect, type Page, type TestInfo } from "@playwright/test";
import { WCAG_TAGS } from "./axe";
import { goBack } from "./back";
import { fakeLog, installDirectShell, leavePlayer } from "./fakePlayer";
import { audit, setUp } from "./fixtures";
import { hold, refuse } from "./hold";
import { test } from "./test";
import { settled } from "./wait";

/**
 * The player's screen before it can play (DESIGN.md §8, §9): while the title or the series'
 * remembered tracks load, when the title can't be asked for, and when it is gone. Each has the
 * top bar with Back. A fake engine plays directly, so nothing is converted.
 */

const LOADING = "Loading…";
const GONE = "This item no longer exists";

const itemUrl = (id: number) => `**/api/v1/items/${id}`;
const backButton = (page: Page) => page.getByRole("button", { name: "Back", exact: true });
const loads = async (page: Page) => (await fakeLog(page)).loads.length;

/** Home, then the title's page, where Play is. */
async function openTitle(page: Page, item: number) {
  await page.goto("/");
  await page.evaluate((id) => {
    history.pushState({ ...(history.state as object), idx: 1, key: "title" }, "", `/item/${id}`);
    dispatchEvent(new PopStateEvent("popstate", { state: history.state }));
  }, item);
  await expect(page.getByRole("main").getByRole("heading", { level: 1 })).toBeVisible();
  await settled(page);
}

const play = async (page: Page) => {
  await page.getByRole("main").getByRole("link", { name: /^(Play|Resume)/ }).first().click();
  await expect(page).toHaveURL(/\/play\/\d+/);
};

/** This run's own viewer with the sample movie's page open. */
async function atMovie(page: Page, info: TestInfo, what: string) {
  const movie = await setUp(page, `player-loading-${what}-${info.project.name}-${info.repeatEachIndex}`);
  await installDirectShell(page);
  await openTitle(page, movie);
  return movie;
}

test("while the title loads there is Back and a sign of life", async ({ page }, info) => {
  const movie = await atMovie(page, info, "title");
  const item = await hold(page, itemUrl(movie));
  await play(page);
  await expect(backButton(page)).toBeInViewport({ ratio: 1 });
  await expect(page.getByRole("status").filter({ hasText: LOADING })).toBeVisible();
  await expect(page.getByRole("alert")).toHaveCount(0);
  await expect(page.getByText(GONE)).toHaveCount(0);
  // Not `audit`, which waits for a page that has loaded.
  const { violations } = await new AxeBuilder({ page }).withTags(WCAG_TAGS).analyze();
  expect(violations.map((v) => `${v.id}: ${v.help}`)).toEqual([]);
  await page.screenshot({ path: `/state/screens/player-loading/${info.project.name}-loading.png` });
  // The answer comes: it plays, and nothing of the waiting stays.
  item.release((route) => route.continue());
  await expect.poll(() => loads(page)).toBe(1);
  await expect(page.getByRole("heading", { level: 1, name: "Test Pattern One" })).toBeVisible();
  await expect(page.getByRole("status").filter({ hasText: LOADING })).toHaveCount(0);
  await leavePlayer(page);
});

for (const way of ["the button", "the keyboard or remote"])
  test(`${way} leaves a player that is still loading`, async ({ page }, info) => {
    const movie = await atMovie(page, info, "leave");
    const item = await hold(page, itemUrl(movie));
    await play(page);
    await expect(backButton(page)).toBeVisible();
    if (way === "the button") await backButton(page).click();
    else if (info.project.name === "tv") await goBack(page, info);
    else await page.keyboard.press("Escape");
    await expect(page).toHaveURL(/\/item\/\d+$/);
    await expect(page.getByRole("main").getByRole("heading", { level: 1, name: "Test Pattern One" })).toBeVisible();
    // The answer comes too late to start anything.
    item.release((route) => route.continue());
    await settled(page);
    expect(await loads(page)).toBe(0);
    await goBack(page, info);
    await expect(page).toHaveURL(/\/$/);
  });

test("after a reload, or opened by a link, Back leads from a player that is still loading to its title", async ({ page }, info) => {
  const movie = await atMovie(page, info, "link");
  // The title's own page asks for the same thing, and gets it.
  await page.route(itemUrl(movie), (route) => (page.url().includes("/play/") ? new Promise(() => {}) : route.fallback()));
  await page.goto(`/play/${movie}`);
  await expect(backButton(page)).toBeVisible();
  await page.reload();
  await expect(backButton(page)).toBeVisible();
  if (info.project.name === "tv") await goBack(page, info);
  else await backButton(page).click();
  await expect(page).toHaveURL(/\/item\/\d+$/);
  await expect(page.getByRole("main").getByRole("heading", { level: 1, name: "Test Pattern One" })).toBeVisible();
  expect(await loads(page)).toBe(0);
});

test("while a series' remembered tracks load there is its name, Back and a sign of life", async ({ page }, info) => {
  await setUp(page, `player-loading-tracks-${info.project.name}-${info.repeatEachIndex}`);
  const found = (await (await page.request.get("/api/v1/search?q=Test%20Pattern%20Show&limit=5")).json()) as { id: number; kind: string }[];
  const series = found.find((i) => i.kind === "series");
  expect(series, "the sample show (dev/scripts/gen-media.sh)").toBeTruthy();
  const next = await page.request.get(`/api/v1/items/${series!.id}/next-episode`);
  expect(next.status()).toBe(200);
  const episode = ((await next.json()) as { episode: { id: number } }).episode.id;
  await installDirectShell(page);
  await openTitle(page, episode);
  const tracks = await hold(page, `**/api/v1/items/${series!.id}/track-preferences`);
  await play(page);
  await expect.poll(() => tracks.asked.length).toBe(1);
  await expect(page.getByRole("heading", { level: 1, name: "Test Pattern Show" })).toBeVisible();
  await expect(backButton(page)).toBeVisible();
  await expect(page.getByRole("status").filter({ hasText: LOADING })).toBeVisible();
  expect(await loads(page)).toBe(0);
  tracks.release((route) => route.continue());
  await expect.poll(() => loads(page)).toBe(1);
  await leavePlayer(page);
});

test("a title that can't be asked for has Try again and Back", async ({ page }, info) => {
  const movie = await atMovie(page, info, "error");
  await page.route(itemUrl(movie), refuse(403, "forbidden", "not today"));
  await play(page);
  const alert = page.getByRole("alert");
  await expect(alert).toBeVisible();
  await expect(page.getByText(GONE)).toHaveCount(0);
  await expect(backButton(page)).toBeInViewport({ ratio: 1 });
  await audit(page, "a player whose title failed", { path: `/state/screens/player-loading/${info.project.name}-error.png`, fullPage: false });
  await page.unroute(itemUrl(movie));
  await alert.getByRole("button", { name: "Try again" }).click();
  await expect.poll(() => loads(page)).toBe(1);
  await expect(alert).toHaveCount(0);
  await leavePlayer(page);
});

test("a title that is gone says so, with Back and no Try again", async ({ page }, info) => {
  const movie = await atMovie(page, info, "gone");
  await page.route(itemUrl(movie), refuse(404, "not_found", "no such item"));
  await play(page);
  await expect(page.getByRole("heading", { name: GONE })).toBeVisible();
  await expect(page.getByRole("button", { name: "Try again" })).toHaveCount(0);
  await expect(page.getByRole("link", { name: "Go home" })).toBeVisible();
  await audit(page, "a player whose title is gone", { path: `/state/screens/player-loading/${info.project.name}-gone.png`, fullPage: false });
  await page.unroute(itemUrl(movie));
  await backButton(page).click();
  await expect(page).toHaveURL(/\/item\/\d+$/);
  await goBack(page, info);
  await expect(page).toHaveURL(/\/$/);
});

test("a player opened while the server can't be reached says so, and plays when it's back", async ({ page }, info) => {
  const movie = await atMovie(page, info, "offline");
  await page.route("**/health", (route) => route.abort("connectionrefused"));
  await page.evaluate(() => window.dispatchEvent(new Event("offline")));
  await expect(page.getByText("Can't reach the server. Retrying…")).toBeVisible();
  // Play is off while the server is away: the player is reached by its address, as Forward does.
  await page.evaluate((id) => {
    history.pushState({ ...(history.state as object), idx: 2, key: "player" }, "", `/play/${id}`);
    dispatchEvent(new PopStateEvent("popstate", { state: history.state }));
  }, movie);
  await expect(page).toHaveURL(/\/play\/\d+/);
  await expect(page.getByRole("status").filter({ hasText: "Can't reach the server. Retrying…" })).toBeVisible();
  await expect(page.getByText(GONE)).toHaveCount(0);
  await expect(backButton(page)).toBeVisible();
  await page.unroute("**/health");
  await page.evaluate(() => window.dispatchEvent(new Event("online")));
  await expect.poll(() => loads(page)).toBe(1);
  await leavePlayer(page);
});
