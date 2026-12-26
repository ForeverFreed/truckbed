import { expect, type Page, type Request, type TestInfo } from "@playwright/test";
import { fakeLog, installDirectShell } from "./fakePlayer";
import { setUp } from "./fixtures";
import { test } from "./test";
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
  // Only the last position: the one sent as playback starts is answered.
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

/** Moves the fake engine, as a seek does. */
const seekTo = (page: Page, minutes: number) => page.evaluate((sec) => (window as unknown as { __fakePlayer: { seek(sec: number): void } }).__fakePlayer.seek(sec), minutes * 60);

/** Holds the first report after this call until released; every report's position, in the order sent. */
async function holdNextReport(page: Page, movie: number) {
  const sent: number[] = [];
  let release = () => {};
  const held = new Promise<void>((resolve) => (release = resolve));
  await page.route(`**/api/v1/items/${movie}/progress`, async (route) => {
    sent.push(positionIn(route.request()) / MINUTE);
    if (sent.length === 1) await held;
    // A held one may have been given up by the page meanwhile.
    await route.continue().catch(() => {});
  });
  return { sent, release };
}

/** Where the server says the title is, in minutes. */
const savedPosition = async (page: Page, movie: number) => ((await (await page.request.get(`/api/v1/items/${movie}`)).json()) as { userData: { positionMs: number } }).userData.positionMs / MINUTE;

test("progress reports go out one at a time, and only the newest of those waiting", async ({ page }, info) => {
  const { movie } = await tenMinutesIn(page, info, "order");
  await openFromHome(page);
  await expect.poll(async () => (await fakeLog(page)).loads.length).toBe(1);
  await settled(page);
  const { sent, release } = await holdNextReport(page, movie);
  await seekTo(page, 20);
  await expect.poll(() => sent).toEqual([20]);
  await seekTo(page, 30);
  await seekTo(page, 35);
  await seekTo(page, 40);
  // A request made after them: once it is answered, theirs would have been seen.
  expect(await page.evaluate(() => fetch("/health").then((r) => r.ok))).toBe(true);
  expect(sent, "the others wait for the first").toEqual([20]);
  release();
  await expect.poll(() => sent).toEqual([20, 40]);
  await expect.poll(() => savedPosition(page, movie)).toBe(40);

  // The last one, as the player closes, waits its turn too and is sent.
  await page.unroute(`**/api/v1/items/${movie}/progress`);
  const last = await holdNextReport(page, movie);
  await seekTo(page, 45);
  await expect.poll(() => last.sent).toEqual([45]);
  await page.evaluate(() => ((window as unknown as { __fakePlayer: { currentTime: number } }).__fakePlayer.currentTime = 50 * 60));
  await leaveToHome(page);
  expect(last.sent).toEqual([45]);
  last.release();
  await expect.poll(() => last.sent).toEqual([45, 50]);
  await expect.poll(() => savedPosition(page, movie)).toBe(50);
});

test("a page that closes sends its last position without waiting for the report on its way", async ({ page }, info) => {
  // The next report after `hold` never gets an answer. Held in the page: a request Playwright
  // intercepts as its page goes away may be dropped with it.
  type Held = { __reports: { hold: boolean; held: number } };
  await page.addInitScript(() => {
    const reports = ((window as unknown as Held).__reports = { hold: false, held: 0 });
    const real = window.fetch;
    window.fetch = (input, init) => {
      if (!reports.hold || typeof input === "string" || !("signal" in input) || !input.url.endsWith("/progress")) return real(input, init);
      reports.hold = false;
      reports.held++;
      return new Promise<Response>((_, reject) => input.signal.addEventListener("abort", () => reject(new DOMException("aborted", "AbortError"))));
    };
  });
  const { movie } = await tenMinutesIn(page, info, "closing");
  await openFromHome(page);
  await expect.poll(async () => (await fakeLog(page)).loads.length).toBe(1);
  await settled(page);
  await page.unrouteAll();
  await page.evaluate(() => ((window as unknown as Held).__reports.hold = true));
  await seekTo(page, 20);
  expect(await page.evaluate(() => (window as unknown as Held).__reports.held)).toBe(1);
  await seekTo(page, 40);
  // The page goes away altogether; the session ends with it.
  await page.goto("/");
  await expect.poll(() => savedPosition(page, movie)).toBe(40);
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
