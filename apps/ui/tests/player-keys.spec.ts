import { expect, test, type Page } from "@playwright/test";
import { fakeLog, installDirectShell, leavePlayer, playDirect } from "./fakePlayer";
import { openPlayer, setUp } from "./fixtures";
import { idle } from "./wait";

/**
 * The player's keys where a control or a preference changes what they do (DESIGN.md §8.1, §10,
 * §12.4), against the fake engine, which only moves when told: 12 s into a title of 60 s.
 */

const at = (page: Page) => page.evaluate(() => (window as unknown as { __fakePlayer: { currentTime: number } }).__fakePlayer.currentTime);
const volume = (page: Page) => page.evaluate(() => (window as unknown as { __fakePlayer: { volume: number } }).__fakePlayer.volume);

/** The server's answer to a playback start, with chapters at 0, 25 and 40 s. */
async function withChapters(page: Page, movie: number) {
  await page.route(`**/api/v1/items/${movie}/playback`, async (route) => {
    const answer = await route.fetch();
    expect(answer.ok(), "playback start").toBe(true);
    const chapters = [0, 25_000, 40_000].map((startMs, i) => ({ startMs, endMs: startMs + 15_000, title: `Part ${i + 1}` }));
    await route.fulfill({ response: answer, json: { ...((await answer.json()) as object), chapters } });
  });
}

test("on the seek bar the arrow keys do what they do everywhere in the player", async ({ page }, info) => {
  const movie = await setUp(page, `keys-seek-${info.project.name}`);
  await installDirectShell(page);
  await withChapters(page, movie);
  await playDirect(page, movie);
  const bar = page.getByRole("slider", { name: "Seek" });
  await bar.focus();

  await page.keyboard.press("ArrowRight");
  await expect.poll(() => at(page)).toBe(22);
  await expect(bar).toHaveAttribute("aria-valuetext", /^0:22/);
  await page.keyboard.press("ArrowLeft");
  await expect.poll(() => at(page)).toBe(12);
  await page.keyboard.press("Shift+ArrowRight");
  await expect.poll(() => at(page), "the next chapter").toBe(25);
  await page.keyboard.press("Shift+ArrowRight");
  await expect.poll(() => at(page), "the next chapter").toBe(40);
  await page.keyboard.press("Shift+ArrowLeft");
  await expect.poll(() => at(page), "the chapter before").toBe(25);
  // The slider's own keys stay.
  await page.keyboard.press("Home");
  await expect.poll(() => at(page)).toBe(0);
  await expect(bar).toBeFocused();

  // Down is the volume, or on a TV the way off the bar; the position stays.
  await page.keyboard.press("ArrowDown");
  if (info.project.name === "tv") await expect(bar).not.toBeFocused();
  else await expect.poll(() => volume(page)).toBe(0.9);
  expect(await at(page)).toBe(0);

  // The pointer keeps its fine step.
  const track = (await bar.locator("xpath=ancestor::*[@data-orientation][last()]").boundingBox())!;
  await page.mouse.click(track.x + track.width * 0.52, track.y + track.height / 2);
  await expect.poll(() => at(page)).toBeGreaterThan(30);
  const clicked = await at(page);
  expect(clicked).toBeLessThan(33);
  // The click left focus on the bar, where the arrows do the same.
  await expect(bar).toBeFocused();
  await page.keyboard.press("ArrowLeft");
  await expect.poll(() => at(page)).toBe(clicked - 10);
  await idle(page);
  await leavePlayer(page);
});

test("with single-key shortcuts off, letters and digits do nothing in the player", async ({ page }, info) => {
  const movie = await setUp(page, `keys-off-${info.project.name}`);
  await installDirectShell(page);
  const prefs = (await (await page.request.get("/api/v1/me/preferences")).json()) as object;
  expect((await page.request.put("/api/v1/me/preferences", { data: { ...prefs, keyboardShortcuts: false } })).ok()).toBe(true);
  await openPlayer(page, movie);
  await expect.poll(async () => (await fakeLog(page)).loads.length).toBe(1);
  const button = page.getByRole("button", { name: "Playback information" });
  await expect(button).toBeVisible();
  const engine = () => page.evaluate(() => {
    const { currentTime, paused, muted } = (window as unknown as { __fakePlayer: { currentTime: number; paused: boolean; muted: boolean } }).__fakePlayer;
    return { currentTime, paused, muted };
  });
  const before = await engine();
  for (const key of ["k", "m", "5", "f", "c", "a", "n", "i", "M"]) await page.keyboard.press(key);
  // Space comes after them and still works, so they had their chance.
  await page.keyboard.press("Space");
  await expect.poll(async () => (await engine()).paused).toBe(!before.paused);
  expect(await engine()).toEqual({ ...before, paused: !before.paused });
  await expect(page.getByRole("complementary", { name: "Playback information" })).toHaveCount(0);
  expect(await page.evaluate(() => document.fullscreenElement)).toBeNull();
  await page.keyboard.press("ArrowRight");
  await expect.poll(async () => (await engine()).currentTime).toBe(before.currentTime + 10);
  // Nor is a key announced that does nothing.
  await expect(button).not.toHaveAttribute("aria-keyshortcuts");
  await leavePlayer(page);
});

test("the playback info panel keeps clear of the edges a TV cuts off, and of the top bar", async ({ page }, info) => {
  const movie = await setUp(page, `keys-panel-${info.project.name}`);
  await installDirectShell(page);
  await playDirect(page, movie);
  const button = page.getByRole("button", { name: "Playback information" });
  await button.click();
  const panel = (await page.getByRole("complementary", { name: "Playback information" }).boundingBox())!;
  const { width, height } = page.viewportSize()!;
  // 5% of the picture on each side in 10-foot mode (DESIGN.md §4.9.1); none elsewhere.
  const cut = info.project.name === "tv" ? 0.05 : 0;
  expect(panel.x).toBeGreaterThanOrEqual(width * cut);
  expect(panel.x + panel.width).toBeLessThanOrEqual(width * (1 - cut));
  expect(panel.y + panel.height).toBeLessThanOrEqual(height * (1 - cut));
  const bar = (await button.boundingBox())!;
  expect(panel.y, "below the top bar's buttons").toBeGreaterThanOrEqual(bar.y + bar.height);
  await leavePlayer(page);
});
