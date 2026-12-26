import AxeBuilder from "@axe-core/playwright";
import { expect, type Locator, type Page } from "@playwright/test";
import { WCAG_TAGS } from "./axe";
import { signInAs } from "./fixtures";
import { test } from "./test";
import { idle, settled } from "./wait";

/** While the server can't be reached, nothing that starts playback works, and it says why (DESIGN.md §9). */

const REASON = "Can't play while the server can't be reached.";

async function itemId(page: Page, title: string, kind: string): Promise<number> {
  const found = (await (await page.request.get(`/api/v1/search?q=${encodeURIComponent(title)}&limit=20`)).json()) as { id: number; title: string; kind: string }[];
  const item = found.find((i) => i.title === title && i.kind === kind);
  expect(item, `sample title ${title}`).toBeTruthy();
  return item!.id;
}

/** The browser goes offline: the health probe gets no answer either, or it would bring the page back. */
async function disconnect(page: Page) {
  await page.route("**/health", (route) => route.abort("connectionrefused"));
  await page.evaluate(() => window.dispatchEvent(new Event("offline")));
  await expect(page.getByText("Can't reach the server. Retrying…")).toBeVisible();
}

async function reconnect(page: Page) {
  await page.unroute("**/health");
  await page.evaluate(() => window.dispatchEvent(new Event("online")));
  await expect(page.getByText("Can't reach the server. Retrying…")).toHaveCount(0);
}

/** `link` is off with the reason, keeps focus, and Enter or a click on it goes nowhere. */
async function isOff(page: Page, link: Locator) {
  const url = page.url();
  await expect(link).toBeDisabled();
  await expect(link).toHaveAccessibleDescription(REASON);
  await link.focus();
  await page.keyboard.press("Enter");
  // Clear of the phone's tab bar, which would take the click.
  await link.evaluate((el) => el.scrollIntoView({ block: "center" }));
  const box = (await link.boundingBox())!;
  await page.mouse.click(box.x + box.width / 2, box.y + box.height / 2);
  await idle(page);
  await expect(link).toBeFocused();
  expect(page.url(), "nothing opened").toBe(url);
}

test("Play on a details page is off with the reason while the server is away, and back with it", async ({ page }, info) => {
  await signInAs(page, `offline-item-${info.project.name}`);
  await page.goto(`/item/${await itemId(page, "Test Pattern One", "movie")}`);
  const play = page.getByRole("link", { name: "Play", exact: true });
  await play.focus();
  await settled(page);
  const node = await play.elementHandle();
  await disconnect(page);
  await expect(play, "focus stays").toBeFocused();
  await isOff(page, play);
  const axe = await new AxeBuilder({ page }).withTags(WCAG_TAGS).analyze();
  expect(axe.violations.map((v) => `${v.id}: ${v.nodes.map((n) => n.target.join(" ")).join(", ")}`)).toEqual([]);
  await reconnect(page);
  await expect(play).toBeEnabled();
  expect(await play.evaluate((el, before) => el === before, node), "the same link").toBe(true);
  await expect(play).toBeFocused();
});

test("a series' and a season's play links are off while the server is away", async ({ page }, info) => {
  await signInAs(page, `offline-series-${info.project.name}`);
  const show = await itemId(page, "Test Pattern Show", "series");
  await page.goto(`/item/${show}`);
  const episodes = page.getByRole("main").getByRole("link", { name: /^(Play|Resume) / });
  await expect(episodes.nth(2), "the next episode, the season's and an episode's own").toBeVisible();
  await settled(page);
  await disconnect(page);
  for (const link of await episodes.all()) await isOff(page, link);
});

test("a playlist's play links and menu are off while the server is away", async ({ page }, info) => {
  await signInAs(page, `offline-playlist-${info.project.name}-${info.repeatEachIndex}`);
  const movie = await itemId(page, "Test Pattern One", "movie");
  const made = await page.request.post("/api/v1/playlists", { data: { name: "Offline" } });
  expect(made.status()).toBe(201);
  const { id } = (await made.json()) as { id: number };
  expect((await page.request.post(`/api/v1/playlists/${id}/items`, { data: { itemIds: [movie] } })).status()).toBe(200);
  await page.goto(`/playlist/${id}`);
  const main = page.getByRole("main");
  await expect(main.getByRole("link", { name: "Play the playlist from Test Pattern One" })).toBeVisible();
  await settled(page);
  await disconnect(page);
  await isOff(page, main.getByRole("link", { name: "Play", exact: true }));
  await isOff(page, main.getByRole("link", { name: "Play the playlist from Test Pattern One" }));
  await main.getByRole("button", { name: /^Actions for Test Pattern One/ }).click();
  const item = page.getByRole("menuitem", { name: "Play from here" }).or(page.getByRole("dialog").getByRole("button", { name: "Play from here" }));
  await expect(item).toBeDisabled();
  await expect(page.getByText(REASON, { exact: true })).toBeVisible();
  await page.keyboard.press("Escape");
  expect((await page.request.delete(`/api/v1/playlists/${id}`)).ok()).toBe(true);
});

test("cards don't start playback while the server is away, and still open their page", async ({ page }, info) => {
  await signInAs(page, `offline-cards-${info.project.name}`);
  const movie = await itemId(page, "Test Pattern One", "movie");
  // Ten minutes into an hour, so it is on Continue watching (the server keeps no position under two minutes).
  expect((await page.request.post(`/api/v1/items/${movie}/progress`, { data: { positionMs: 600_000, durationMs: 3_600_000, state: "paused" } })).status()).toBe(200);
  await page.goto("/");
  const resume = page.getByRole("region", { name: "Continue watching" }).getByRole("link", { name: /^Test Pattern One/ });
  await expect(resume).toBeVisible();
  await settled(page);
  await disconnect(page);
  await isOff(page, resume);
  // Its menu: Resume is off with the reason, Details isn't.
  await page.keyboard.press("Shift+F10");
  const choice = (name: string) => page.getByRole("menuitem", { name, exact: true }).or(page.getByRole("dialog").getByRole("button", { name, exact: true }));
  await expect(choice("Resume")).toBeDisabled();
  await expect(choice("Play from start")).toBeDisabled();
  await expect(page.getByText(REASON, { exact: true })).toBeVisible();
  await choice("Go to details").click();
  await expect(page).toHaveURL(new RegExp(`/item/${movie}$`));
});
