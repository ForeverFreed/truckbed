import { expect, type Page } from "@playwright/test";
import { audit, signIn } from "./fixtures";
import { test } from "./test";
import { opened, settled } from "./wait";

/**
 * Server → Activity (DESIGN.md §10): what's playing with Message and Stop in reach at every
 * screen size, and why the library index stopped. The playbacks and the index are made up here.
 */

const TITLE = "Show with a rather long name · S1 · E4 · An episode with a long title too";
const playback = (n: number) => ({
  id: `made-up-${n}`,
  itemId: n,
  itemTitle: "An episode with a long title too",
  seriesTitle: "Show with a rather long name",
  seasonNumber: 1,
  episodeNumber: 4,
  username: `viewer-${n}`,
  state: n === 1 ? "playing" : "paused",
  remote: false,
  device: "Living room TV",
  client: "TruckBed Web",
  address: "192.0.2.7",
  startedAt: Date.now() - 300_000,
  mode: "transcode",
  encoder: "h264_vaapi",
  renditions: [{ id: "a", height: 720, slow: false }],
  rendition: "a",
  speed: 3.2,
  throttled: false,
  positionMs: 60_000,
  runtimeMs: 3_600_000,
});

/** Keeps the live events out: the server's own state arrives with them. */
const noEvents = (page: Page) => page.route("**/api/v1/events*", (route) => route.fulfill({ status: 503, body: "" }));

/** Activity with two playbacks. */
async function openActivity(page: Page) {
  await signIn(page);
  await noEvents(page);
  await page.route("**/api/v1/playback", (route) => route.fulfill({ json: [playback(1), playback(2)] }));
  await page.goto("/admin/activity");
  const table = page.getByRole("table", { name: "Playing now" });
  await expect(table.getByRole("row").filter({ hasText: "viewer-1" })).toBeVisible();
  await settled(page);
  return table;
}

const actions = (page: Page, n: number) => page.getByRole("button", { name: `More actions for viewer-${n}, watching ${TITLE}` });
/** A row's open menu, or the sheet it is on a phone. */
const menu = (page: Page) => page.getByRole("menu").or(page.getByRole("dialog", { name: /^More actions/ }));
/** An action in the open menu, or in the sheet it is on a phone. */
const action = (page: Page, name: string) =>
  page.getByRole("menuitem", { name, exact: true }).or(page.getByRole("dialog", { name: /^More actions/ }).getByRole("button", { name, exact: true }));

test("Message and Stop are in reach without scrolling sideways", async ({ page }, info) => {
  const table = await openActivity(page);
  // The rows fit: nothing to scroll sideways to.
  const [scrollWidth, clientWidth] = await table
    .getByRole("rowgroup")
    .last()
    .evaluate((body) => [body.parentElement!.scrollWidth, body.parentElement!.clientWidth]);
  expect(scrollWidth).toBeLessThanOrEqual(clientWidth!);
  await actions(page, 1).scrollIntoViewIfNeeded();
  await audit(page, "activity with playbacks", { path: `/state/screens/activity/${info.project.name}.png`, fullPage: true });
  await expect(actions(page, 1)).toBeInViewport({ ratio: 1 });

  await actions(page, 1).click();
  await action(page, "Message").click();
  const message = page.getByRole("dialog", { name: "Message viewer-1" });
  await expect(message).toBeVisible();
  await message.getByRole("button", { name: "Cancel" }).click();
  await expect(message).toBeHidden();

  await actions(page, 2).click();
  await action(page, "Stop").click();
  const stop = page.getByRole("dialog", { name: `Stop ${TITLE} for viewer-2?` });
  await expect(stop).toBeVisible();
  const sent = page.waitForRequest((r) => r.method() === "POST" && r.url().endsWith("/playback/made-up-2/stop"));
  await page.route("**/api/v1/playback/made-up-2/stop", (route) => route.fulfill({ status: 204 }));
  await stop.getByRole("button", { name: "Stop", exact: true }).click();
  await sent;
  await expect(stop).toBeHidden();
  // None of it opened the title, which the row itself does.
  await expect(page).toHaveURL(/\/admin\/activity$/);
});

test("the keyboard and a remote reach a row's actions and leave them again", async ({ page }) => {
  const table = await openActivity(page);
  const row = table.getByRole("row").filter({ hasText: "viewer-1" });
  await row.focus();
  await page.keyboard.press("ArrowRight");
  await expect(actions(page, 1)).toBeFocused();
  await page.keyboard.press("ArrowLeft");
  await expect(row).toBeFocused();
  await page.keyboard.press("ArrowRight");
  await page.keyboard.press("Enter");
  await expect(action(page, "Stop")).toBeVisible();
  await opened(menu(page));
  await page.keyboard.press("Escape");
  await expect(action(page, "Stop")).toHaveCount(0);
  await expect(actions(page, 1)).toBeFocused();
  // Up and Down on the row still go from row to row, and Enter opens the title.
  await page.keyboard.press("ArrowLeft");
  await page.keyboard.press("ArrowDown");
  await expect(table.getByRole("row").filter({ hasText: "viewer-2" })).toBeFocused();
  await page.keyboard.press("Enter");
  await expect(page).toHaveURL(/\/item\/2$/);
});

test("the other columns are a choice in the columns menu", async ({ page }, info) => {
  const table = await openActivity(page);
  const header = (name: string) => table.getByRole("columnheader", { name: new RegExp(`^${name}`) });
  const shown = info.project.name === "xs" ? ["Title", "User"] : ["Title", "User", "State", "How"];
  for (const name of shown) await expect(header(name)).toBeVisible();
  for (const name of ["Network", "Device", "Address", "Started", "Quality", "Converter speed", "Progress"]) await expect(header(name)).toHaveCount(0);
  await table.getByRole("button", { name: "Columns" }).click();
  await page.getByRole("menuitemcheckbox", { name: "Device" }).or(page.getByRole("dialog").getByRole("checkbox", { name: "Device" })).click();
  // On a phone the columns are a sheet over the page.
  await page.keyboard.press("Escape");
  await expect(header("Device")).toHaveCount(1);
  await expect(table.getByRole("row").filter({ hasText: "viewer-1" })).toContainText("Living room TV · TruckBed Web");
});

/** Activity with the library index in this state. */
async function openIndex(page: Page, index: Record<string, unknown>) {
  await signIn(page);
  await noEvents(page);
  await page.route("**/api/v1/libraries/activity", (route) =>
    route.fulfill({ json: { running: null, queued: [], index: { state: "running", phase: null, stopped: null, files: 40, analyzed: 12, keyframes: 3, ...index } } }),
  );
  await page.goto("/admin/activity");
  return page.getByRole("region", { name: "Full library index" }).locator("p[role=status]");
}

for (const { stopped, says } of [
  { stopped: "ffprobeMissing", says: "Stopped: the server couldn't start ffprobe, the tool it reads files with. Once it's installed, the next scan carries on." },
  { stopped: "filesUnreadable", says: "Stopped: the files that are left can't be read right now. A disk may be away. The next scan tries them again." },
  { stopped: null, says: "Reading files in the background." },
])
  test(`the index says what it is doing: ${stopped ?? "reading"}`, async ({ page }) => {
    await expect(await openIndex(page, { stopped })).toHaveText(says);
  });

test("a paused index says it is paused", async ({ page }) => {
  await expect(await openIndex(page, { state: "paused" })).toHaveText("Paused. It stays paused until you resume it.");
});
