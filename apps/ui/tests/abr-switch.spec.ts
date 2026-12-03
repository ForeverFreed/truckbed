import { expect, test, type Page } from "@playwright/test";

/**
 * ABR on top of a remux (docs/architecture.md, "Streaming and adaptive bitrate"): the sample MKV is
 * stream-copied as the top rendition and re-encoded below it, every rendition cut at the source's
 * keyframes, which are ~10.4 s apart (x264's default GOP). Picking a quality replaces the buffer
 * around the playhead; the new rendition's picture must show from there, not only from the next
 * keyframe.
 */

// The engine is the same at every tier; the layout tiers are covered by the other specs.
// eslint-disable-next-line no-empty-pattern
test.beforeEach(({}, info) => test.skip(info.project.name !== "lg", "engine behaviour: one tier"));

/** A viewer of its own (so watch state doesn't leak between tests), and the sample movie's id. */
async function setUp(page: Page, username: string) {
  const admin = await page.request.post("/api/v1/auth/login", {
    data: { username: process.env.E2E_USER, password: process.env.E2E_PASSWORD, client: "playwright" },
  });
  expect(admin.ok()).toBeTruthy();
  const created = await page.request.post("/api/v1/users", { data: { username, password: process.env.E2E_PASSWORD } });
  expect([201, 409]).toContain(created.status());
  const found = (await (await page.request.get("/api/v1/search?q=Test%20Pattern%20One&limit=5")).json()) as { id: number; title: string }[];
  const movie = found.find((i) => i.title === "Test Pattern One");
  expect(movie, "sample movie (dev/scripts/gen-media.sh)").toBeTruthy();
  const res = await page.request.post("/api/v1/auth/login", { data: { username, password: process.env.E2E_PASSWORD, client: "playwright" } });
  expect(res.ok()).toBeTruthy();
  return movie!.id;
}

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
  await page.getByRole("button", { name: "Quality" }).click();
  await page.getByRole("menuitemradio").last().click();
  await page.keyboard.press("Escape");
  await expect.poll(async () => (await video()).height, { timeout: 30_000 }).toBeLessThan(1080);
  // Without a decoder restart the old picture stays frozen until the next keyframe (10.4 s).
  const shown = (await video()).time;
  expect(shown, `new rendition shown at ${shown} s (picked at ${at} s); fetched ${fetched.join(" ")}`).toBeLessThan(at + 3);
  expect(shown).toBeGreaterThanOrEqual(at - 0.5);
});
