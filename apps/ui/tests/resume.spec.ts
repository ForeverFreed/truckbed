import { expect, test, type Page, type Request, type TestInfo } from "@playwright/test";
import { fakeLog, installDirectShell } from "./fakePlayer";
import { setUp } from "./fixtures";
import { settled } from "./wait";

/**
 * Where a title starts when it's opened again (DESIGN.md §8): at the position the server has now,
 * not the one the app remembers from the last visit. Positions belong to an account, and every
 * test, tier and repeat has an account of its own, so none of them moves another's. The fake
 * engine plays directly (no conversion slots) and moves only when told.
 */

const MINUTE = 60_000;
/** The samples last 20 s, and the server keeps no position under two minutes: the title is an hour long here. */
const LENGTH = 60 * MINUTE;

/** Signs in as this run's own viewer, ten minutes into the sample movie, and opens Home. */
async function tenMinutesIn(page: Page, info: TestInfo, base: string) {
  const movie = await setUp(page, `resume-${base}-${info.project.name}-${info.repeatEachIndex}`);
  const seeded = await page.request.post(`/api/v1/items/${movie}/progress`, { data: { positionMs: 10 * MINUTE, durationMs: LENGTH, state: "paused" } });
  expect(seeded.status(), "the position to resume from").toBe(200);
  await installDirectShell(page);
  // The player reports against the length it reads from the title's file.
  await page.route(`**/api/v1/items/${movie}`, async (route) => {
    const response = await route.fetch();
    const item = (await response.json()) as { files: object[] };
    await route.fulfill({ response, json: { ...item, files: item.files.map((f) => ({ ...f, durationMs: LENGTH })) } });
  });
  /** Where each playback was asked to start. */
  const starts: number[] = [];
  page.on("request", (r) => {
    if (r.method() === "POST" && new URL(r.url()).pathname === `/api/v1/items/${movie}/playback`) starts.push((r.postDataJSON() as { startMs: number }).startMs);
  });
  await page.goto("/");
  await settled(page);
  return { movie, starts };
}

/** Opens the title from Home's Continue watching, as a keyboard or remote user does. */
async function openFromHome(page: Page) {
  await page.getByRole("region", { name: "Continue watching" }).getByRole("link").first().focus();
  await page.keyboard.press("Enter");
  await expect(page).toHaveURL(/\/play\/\d+$/);
}

/** The position a progress report says. */
const positionIn = (report: Request) => (report.postDataJSON() as { positionMs: number }).positionMs;

/** The engine jumps to 40:00, which the player reports. */
async function watchToFortyMinutes(page: Page, loads: number) {
  await expect.poll(async () => (await fakeLog(page)).loads.length).toBe(loads);
  const reported = page.waitForRequest((r) => r.method() === "POST" && r.url().endsWith("/progress") && positionIn(r) === 40 * MINUTE);
  await page.evaluate((sec) => (window as unknown as { __fakePlayer: { seek(sec: number): void } }).__fakePlayer.seek(sec), 40 * 60);
  return reported;
}

/** Back to Home, in the app, so the session ends now. */
async function leaveToHome(page: Page) {
  await page.keyboard.press("Escape");
  await expect(page).toHaveURL(/\/$/);
}

test("a title opened again starts where it was left, not where it started last time", async ({ page }, info) => {
  const { starts } = await tenMinutesIn(page, info, "again");
  let rows = 0;
  await openFromHome(page);
  const report = await watchToFortyMinutes(page, 1);
  expect((await report.response())?.status()).toBe(200);
  page.on("request", (r) => {
    if (new URL(r.url()).pathname === "/api/v1/items/resume") rows++;
  });
  await leaveToHome(page);
  await openFromHome(page);
  await expect.poll(() => starts.length).toBe(2);
  expect(starts).toEqual([10 * MINUTE, 40 * MINUTE]);
  expect(rows, "Home's row was asked for again after the visit").toBeGreaterThan(0);
  await leaveToHome(page);
});

test("a title opened again waits for the report still on its way", async ({ page }, info) => {
  const { movie, starts } = await tenMinutesIn(page, info, "held");
  await openFromHome(page);
  let release = () => {};
  const held = new Promise<void>((resolve) => (release = resolve));
  // Only the last position: held together with the one sent as playback starts, the two would
  // reach the server at once, in either order.
  await page.route(`**/api/v1/items/${movie}/progress`, async (route) => {
    if (positionIn(route.request()) === 40 * MINUTE) await held;
    await route.continue();
  });
  await watchToFortyMinutes(page, 1);
  await leaveToHome(page);
  await openFromHome(page);
  release();
  await expect.poll(() => starts.length).toBe(2);
  expect(starts).toEqual([10 * MINUTE, 40 * MINUTE]);
  await leaveToHome(page);
});

test("a title whose position can't be asked for shows the error, and starts from it after Try again", async ({ page }, info) => {
  const { movie, starts } = await tenMinutesIn(page, info, "failed");
  await openFromHome(page);
  await (await watchToFortyMinutes(page, 1)).response();
  await leaveToHome(page);

  // On top of the route above, for as long as it's there.
  const refuse = (route: { abort(code: string): Promise<void> }) => route.abort("connectionrefused");
  await page.route(`**/api/v1/items/${movie}`, refuse);
  await openFromHome(page);
  const retry = page.getByRole("alert").getByRole("button", { name: "Try again" });
  await expect(retry).toBeVisible();
  expect(starts, "nothing started from the remembered position").toEqual([10 * MINUTE]);

  await page.unroute(`**/api/v1/items/${movie}`, refuse);
  await retry.click();
  await expect.poll(() => starts.length).toBe(2);
  expect(starts).toEqual([10 * MINUTE, 40 * MINUTE]);
  await leaveToHome(page);
});
