import { expect } from "@playwright/test";
import { setUp, showControls } from "./fixtures";
import { test } from "./test";

/**
 * ABR on top of a remux (docs/architecture.md, "Streaming and adaptive bitrate"): the sample MKV is
 * stream-copied as the top rendition and re-encoded below it, every rendition cut at the source's
 * keyframes, which are ~10.4 s apart (x264's default GOP). Picking a quality replaces the buffer
 * around the playhead; the new rendition's picture must show from there, not only from the next
 * keyframe.
 */

// The engine is the same at every tier: playwright.config.ts runs this file at lg only; the layout
// tiers are covered by the other specs.

test("picking a re-encoded quality under a remux shows it at once, mid-GOP", async ({ page }) => {
  const movie = await setUp(page, "player-abr-switch");
  const fetched: string[] = [];
  page.on("request", (r) => {
    const m = /\/([^/]+)\/(init\.mp4|\d+\.m4s)/.exec(r.url());
    if (m) fetched.push(`${m[1]}/${m[2]}`);
  });
  await page.goto(`/play/${movie}?t=0`);
  const video = () =>
    page.evaluate(() => {
      const v = document.querySelector("video");
      return { time: v?.currentTime ?? 0, height: v?.videoHeight ?? 0 };
    });

  // On the remux (the top rendition, 1080p), playing.
  await page.getByRole("button", { name: "Quality" }).click();
  await page.getByRole("menuitemradio", { name: /^1080p/ }).click();
  await page.keyboard.press("Escape");
  await expect.poll(async () => (await video()).height, { timeout: 30_000 }).toBe(1080);
  await expect.poll(async () => (await video()).time, { timeout: 30_000 }).toBeGreaterThan(0.5);

  // Down to the lowest rendition, early in the first segment (one source GOP, 0–10.4 s).
  const at = (await video()).time;
  expect(at).toBeLessThan(5);
  await showControls(page);
  await page.getByRole("button", { name: "Quality" }).click();
  await page.getByRole("menuitemradio").last().click();
  await page.keyboard.press("Escape");
  await expect.poll(async () => (await video()).height, { timeout: 30_000 }).toBeLessThan(1080);
  // Without a decoder restart the old picture stays frozen until the next keyframe (10.4 s).
  const shown = (await video()).time;
  expect(shown, `new rendition shown at ${shown} s (picked at ${at} s); fetched ${fetched.join(" ")}`).toBeLessThan(at + 3);
  expect(shown).toBeGreaterThanOrEqual(at - 0.5);
});
