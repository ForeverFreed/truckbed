import { expect, test, type Page } from "@playwright/test";
import { installDirectShell, leavePlayer, playDirect } from "./fakePlayer";
import { setUp } from "./fixtures";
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
