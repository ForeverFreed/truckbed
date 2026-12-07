import { expect, test, type Page } from "@playwright/test";

/**
 * The player screen talks to its engine only through the `Player` interface (docs/decisions.md,
 * "Player and Platform interfaces"). Here a fake engine, injected the way a native shell would
 * (`window.truckbedShell`, `src/platform/bridge.ts`), stands in for hls.js: if the screen works
 * against it, a Media3/AVPlayer/AVPlay bridge can be plugged in the same way.
 */

// The engine is the same at every tier; the layout tiers are covered by the other specs.
// eslint-disable-next-line no-empty-pattern
test.beforeEach(({}, info) => test.skip(info.project.name !== "lg", "engine contract: one tier"));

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

type FakeLog = {
  loads: { url: string; kind: string; startSec: number; hasVideo: boolean; subtitles: { key: string }[] }[];
  levels: number[];
  caps: number[];
  subtitles: (string | null)[];
  mediaKeys: boolean[];
  hadVideoElement: boolean;
};

/** Installs a shell bridge whose `createPlayer` returns a scripted fake engine. */
function installFakeShell(version: number) {
  type Fn = () => void;
  const log: FakeLog = { loads: [], levels: [], caps: [], subtitles: [], mediaKeys: [], hadVideoElement: false };
  const listeners: Record<string, Set<Fn>> = {};
  const emit = (e: string) => listeners[e]?.forEach((fn) => fn());
  const levels = [
    { height: 360, bitrate: 800_000 },
    { height: 720, bitrate: 2_500_000 },
    { height: 1080, bitrate: 6_000_000 },
  ];
  const fake = {
    engine: "fake",
    currentTime: 0,
    duration: 0,
    paused: true,
    ended: false,
    loading: false,
    bufferedEnd: 0,
    muted: false,
    volume: 1,
    levels: [] as typeof levels,
    level: -1,
    playingLevel: -1,
    error: null as { kind: string; detail?: string } | null,
    load(source: FakeLog["loads"][number]) {
      log.loads.push(source);
      fake.error = null;
      fake.currentTime = source.startSec;
      fake.duration = 60;
      fake.levels = (window as unknown as { __fakeNoLevels?: boolean }).__fakeNoLevels ? [] : levels;
      fake.level = -1;
      fake.loading = false;
      fake.playingLevel = fake.levels.length ? fake.levels.length - 1 : -1;
      emit("stream");
      emit("ready");
      fake.play();
    },
    play() {
      fake.paused = false;
      emit("play");
      emit("state");
    },
    pause() {
      fake.paused = true;
      emit("pause");
      emit("state");
    },
    seek(sec: number) {
      fake.currentTime = sec;
      fake.bufferedEnd = sec + 12;
      emit("seeking");
      emit("seeked");
      emit("state");
    },
    setMuted(m: boolean) {
      fake.muted = m;
      emit("state");
    },
    setVolume(v: number) {
      fake.volume = v;
      emit("state");
    },
    setLevel(i: number) {
      log.levels.push(i);
      fake.level = i;
      if (i >= 0) fake.playingLevel = i;
      emit("stream");
    },
    setLevelCap(i: number) {
      log.caps.push(i);
    },
    setSubtitle(key: string | null) {
      log.subtitles.push(key);
    },
    setSubtitleOffset() {},
    stats: () => ({ dropped: 1, decoded: 240, videoDecoder: { name: "fake.avc.decoder", hardware: true } }),
    on(event: string, fn: Fn) {
      (listeners[event] ??= new Set()).add(fn);
      return () => void listeners[event]!.delete(fn);
    },
    destroy() {},
    /** Carries on after a network failure; the buffer it has keeps playing. */
    retry() {},
    /** Test hook: the engine runs out of buffer while playing (`true`), or has the picture back. */
    stall(on: boolean) {
      fake.loading = on;
      emit("state");
    },
    /** Test hook: the engine fails the way a native player would report it. */
    fail(kind: string) {
      fake.error = { kind, detail: "fake engine failure" };
      emit("error");
    },
  };
  const w = window as unknown as Record<string, unknown>;
  w.__fakePlayer = fake;
  w.__fakeLog = log;
  w.truckbedShell = {
    version,
    name: "test-shell",
    createPlayer(video: HTMLVideoElement) {
      log.hadVideoElement = video instanceof HTMLVideoElement;
      return fake;
    },
    mediaKeys: (active: boolean) => log.mediaKeys.push(active),
  };
}

const fakeLog = (page: Page) => page.evaluate(() => (window as unknown as { __fakeLog: FakeLog }).__fakeLog);

test("a shell's player drives the player screen", async ({ page }) => {
  const movie = await setUp(page, "player-shell");
  await page.addInitScript(installFakeShell, 1);
  // In through the details page, so leaving the player has somewhere in the app to go back to.
  await page.goto(`/item/${movie}`);
  await page.getByRole("link", { name: "Play", exact: true }).click();
  await expect(page).toHaveURL(/\/play\/\d+/);

  // The screen asked the server for a session and handed the stream to the shell's engine.
  await expect.poll(async () => (await fakeLog(page)).loads.length).toBe(1);
  const first = (await fakeLog(page)).loads[0]!;
  expect(first.url).toContain("/api/v1/");
  expect(["file", "hls"]).toContain(first.kind);
  expect(first.startSec).toBe(0);
  expect(first.hasVideo).toBe(true);
  expect((await fakeLog(page)).hadVideoElement).toBe(true);
  expect((await fakeLog(page)).mediaKeys).toEqual([true]);

  // Controls follow the engine's state, and act through it.
  const pause = page.getByRole("button", { name: "Pause", exact: true });
  await expect(pause).toBeVisible();
  await expect(page.getByText("0:00 / 1:00")).toBeVisible();
  await pause.click();
  await expect(page.getByRole("button", { name: "Play", exact: true })).toBeVisible();
  expect(await page.evaluate(() => (window as unknown as { __fakePlayer: { paused: boolean } }).__fakePlayer.paused)).toBe(true);
  await page.keyboard.press("5"); // 50 %
  await expect(page.getByText("0:30 / 1:00")).toBeVisible();

  // Renditions come from the engine: Auto names the one playing; picking one switches in place.
  await page.getByRole("button", { name: "Quality" }).click();
  await expect(page.getByRole("menuitemradio", { name: "Auto (1080p)" })).toHaveAttribute("aria-checked", "true");
  await page.getByRole("menuitemradio", { name: "720p", exact: true }).click();
  await expect.poll(async () => (await fakeLog(page)).levels).toEqual([1]);
  expect((await fakeLog(page)).loads).toHaveLength(1);
  // (Radio menus stay open, so the pick shows at once.)
  await expect(page.getByRole("menuitemradio", { name: /^720p/ })).toHaveAttribute("aria-checked", "true");
  await expect(page.getByRole("menuitemradio", { name: "Auto (720p)" })).toHaveAttribute("aria-checked", "false");
  await page.keyboard.press("Escape");

  // The info overlay names the engine and the shell, and reads the engine's stats.
  await page.getByRole("button", { name: "Playback information" }).click();
  const overlay = page.getByRole("complementary", { name: "Playback information" });
  await expect(overlay).toContainText("fake · test-shell");
  await expect(overlay).toContainText("fake.avc.decoder (hardware)");
  await expect(overlay).toContainText("1 dropped of 240 decoded");
  await expect(overlay).toContainText("12 seconds");
  await page.getByRole("button", { name: "Playback information" }).click();

  // A lost connection says nothing while the buffer still plays.
  type Fake = { fail(k: string): void; stall(on: boolean): void };
  const fake = (fn: (f: Fake) => void) => page.evaluate(`(${fn.toString()})(window.__fakePlayer)`);
  const alert = page.getByRole("alert");
  const status = page.getByRole("status").filter({ hasText: "Lost connection to the server" });
  await fake((f) => f.fail("network"));
  // (The stall below is the later event that shows nothing appeared meanwhile.)
  await page.route("**/api/v1/items/*/playback", (route) => route.abort("connectionrefused"));
  expect(await alert.count()).toBe(0);
  expect(await status.count()).toBe(0);
  // The buffer runs out: three retries, each one named, then the message in the middle of the screen.
  await fake((f) => f.stall(true));
  await expect(status).toContainText("Retrying, 1 of 3");
  await expect(status).toContainText("Retrying, 2 of 3", { timeout: 10_000 });
  expect(await alert.count()).toBe(0);
  await expect(status).toContainText("Retrying, 3 of 3", { timeout: 10_000 });
  await expect(alert).toContainText("The connection to the server was interrupted", { timeout: 10_000 });
  await expect(status).toHaveCount(0);
  const box = (await alert.boundingBox())!;
  const view = page.viewportSize()!;
  expect(Math.abs(box.x + box.width / 2 - view.width / 2)).toBeLessThan(2);
  expect(Math.abs(box.y + box.height / 2 - view.height / 2)).toBeLessThan(2);
  expect((await fakeLog(page)).loads).toHaveLength(1);
  await alert.getByRole("button", { name: "Details" }).click();
  // (The reason the last retry failed.)
  await expect(alert).toContainText("Failed to fetch");
  // Retry starts a new session where it stopped.
  await page.unroute("**/api/v1/items/*/playback");
  await alert.getByRole("button", { name: "Try again" }).click();
  await expect.poll(async () => (await fakeLog(page)).loads.length).toBe(2);
  expect((await fakeLog(page)).loads[1]!.startSec).toBe(30);
  await expect(page.getByRole("alert")).toHaveCount(0);

  // Lost again, and this time the server is back for the first retry: no message at all.
  await fake((f) => {
    f.fail("network");
    f.stall(true);
  });
  await expect(status).toContainText("Retrying, 1 of 3");
  await expect.poll(async () => (await fakeLog(page)).loads.length, { timeout: 10_000 }).toBe(3);
  await expect(status).toHaveCount(0);
  await expect(page.getByRole("alert")).toHaveCount(0);

  // Leaving the player releases the media keys.
  await page.keyboard.press("Escape");
  await expect(page).toHaveURL(/\/item\/\d+$/);
  expect((await fakeLog(page)).mediaKeys).toEqual([true, false]);
});

test("hovering the scrub bar shows the time a click would seek to", async ({ page }) => {
  const movie = await setUp(page, "player-scrub-hover");
  await page.goto(`/play/${movie}?t=0`);
  const thumb = page.getByRole("slider", { name: "Seek" });
  await expect(thumb).toBeVisible();
  // The sample is 20 s long; the bar needs the duration before it can say a time.
  await expect.poll(async () => Number(await thumb.getAttribute("aria-valuemax"))).toBeGreaterThan(19);
  const bar = thumb.locator("xpath=ancestor::*[@data-orientation][last()]");
  const preview = bar.locator("[data-slider-preview]");
  await expect(preview).toHaveCount(0);
  const box = (await bar.boundingBox())!;
  await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
  await expect(preview).toContainText("0:10");
  await page.mouse.move(box.x + box.width / 4, box.y + box.height / 2);
  await expect(preview).toContainText("0:05");
  await page.mouse.move(box.x + box.width / 2, box.y - 200);
  await expect(preview).toHaveCount(0);
});

test("a click on the scrub bar moves it there once, without flashing back", async ({ page }) => {
  const movie = await setUp(page, "player-scrub-click");
  await page.goto(`/play/${movie}?t=0`);
  const thumb = page.getByRole("slider", { name: "Seek" });
  await expect.poll(async () => Number(await thumb.getAttribute("aria-valuemax"))).toBeGreaterThan(19);
  await expect.poll(() => page.evaluate(() => document.querySelector("video")?.readyState ?? 0)).toBeGreaterThanOrEqual(2);
  // Every position the bar renders from here on.
  await thumb.evaluate((el) => {
    const seen: number[] = [];
    (window as unknown as { __positions: number[] }).__positions = seen;
    new MutationObserver(() => seen.push(Number(el.getAttribute("aria-valuenow")))).observe(el, { attributes: true, attributeFilter: ["aria-valuenow"] });
  });
  const bar = thumb.locator("xpath=ancestor::*[@data-orientation][last()]");
  const box = (await bar.boundingBox())!;
  await page.mouse.click(box.x + box.width * 0.75, box.y + box.height / 2);
  // The seek lands (15 s of 20) and playback or the paused frame settles there.
  await expect.poll(() => page.evaluate(() => { const v = document.querySelector("video")!; return v.seeking ? 0 : v.currentTime; })).toBeGreaterThan(14);
  await expect.poll(async () => Number(await thumb.getAttribute("aria-valuenow"))).toBeGreaterThan(14);
  const positions = await page.evaluate(() => (window as unknown as { __positions: number[] }).__positions);
  const jumped = positions.findIndex((p) => p > 14);
  expect(jumped, `positions: ${positions.join(", ")}`).toBeGreaterThanOrEqual(0);
  expect(positions.slice(jumped).filter((p) => p < 14), `positions: ${positions.join(", ")}`).toEqual([]);
});

test("a bridge older than the UI supports is ignored: the browser's player plays", async ({ page }) => {
  const movie = await setUp(page, "player-old-shell");
  await page.addInitScript(installFakeShell, 0);
  await page.goto(`/play/${movie}?t=0`);
  await expect(page.getByRole("slider", { name: "Seek" })).toBeVisible();
  await page.getByRole("button", { name: "Playback information" }).click();
  const overlay = page.getByRole("complementary", { name: "Playback information" });
  // The web engine: the sample is an MKV, which the server repackages as HLS for hls.js. No shell name.
  await expect(overlay).toContainText("hls.js");
  await expect(overlay).not.toContainText("test-shell");
  expect((await fakeLog(page)).loads).toHaveLength(0);
  // And it really plays through the `Player` interface: the position moves on.
  await expect.poll(() => page.evaluate(() => document.querySelector("video")!.currentTime), { timeout: 15_000 }).toBeGreaterThan(1);
});

test("a picture size that arrives just after the metadata isn't taken for sound only", async ({ page }) => {
  const movie = await setUp(page, "player-late-size");
  // WebKit (WebKitGTK, `spikes/c2-desktop`) sometimes fires `loadedmetadata` with no size and reports it
  // ~7 ms later in `resize`. Replay that: no size until 50 ms after the metadata.
  await page.addInitScript(() => {
    const width = Object.getOwnPropertyDescriptor(HTMLVideoElement.prototype, "videoWidth")!;
    const sized = new WeakSet<HTMLVideoElement>();
    Object.defineProperty(HTMLVideoElement.prototype, "videoWidth", {
      configurable: true,
      get(this: HTMLVideoElement) {
        return sized.has(this) ? (width.get!.call(this) as number) : 0;
      },
    });
    document.addEventListener(
      "loadedmetadata",
      (e) => {
        const video = e.target as HTMLVideoElement;
        if (sized.has(video)) return;
        setTimeout(() => {
          sized.add(video);
          video.dispatchEvent(new Event("resize"));
        }, 50);
      },
      true,
    );
  });
  const requests: { forceTranscode?: boolean }[] = [];
  page.on("request", (r) => {
    if (r.method() === "POST" && /\/api\/v1\/items\/\d+\/playback$/.test(r.url())) requests.push((r.postDataJSON() ?? {}) as { forceTranscode?: boolean });
  });
  await page.goto(`/play/${movie}?t=0`);
  // A failed start can leave the screen without a video element.
  await expect.poll(() => page.evaluate(() => document.querySelector("video")?.currentTime ?? 0), { timeout: 15_000 }).toBeGreaterThan(1);
  // One playback request, as decided: no fallback to a forced transcode.
  expect(requests.map((r) => Boolean(r.forceTranscode))).toEqual([false]);
});

test("the browser's player shows text subtitles as tracks, at the chosen timing", async ({ page }) => {
  await setUp(page, "player-subtitles");
  const found = (await (await page.request.get("/api/v1/search?q=Subtitle%20Test&limit=5")).json()) as { id: number; title: string }[];
  const movie = found.find((i) => i.title === "Subtitle Test");
  expect(movie, "sample movie (dev/scripts/gen-media.sh)").toBeTruthy();
  await page.goto(`/play/${movie!.id}?t=0`);
  await page.getByRole("button", { name: "Subtitles" }).click();
  const text = page.getByRole("menuitemradio").filter({ hasNotText: /^Off$|image|original styling/ }).first();
  await text.click();
  const showing = () =>
    page.evaluate(() => {
      const tracks = Array.from(document.querySelector("video")!.textTracks);
      return { count: tracks.length, showing: tracks.filter((t) => t.mode === "showing").map((t) => t.id) };
    });
  await expect.poll(async () => (await showing()).showing.length).toBe(1);
  expect((await showing()).count).toBeGreaterThan(1);
  // Later by 0.25 s: the loaded cues move with it.
  const firstCue = () => page.evaluate(() => Array.from(document.querySelector("video")!.textTracks).find((t) => t.mode === "showing")?.cues?.[0]?.startTime ?? null);
  await expect.poll(firstCue).not.toBeNull();
  const before = (await firstCue())!;
  await page.getByRole("menuitem", { name: /^Show subtitles later/ }).click();
  await expect.poll(firstCue).toBeCloseTo(before + 0.25, 3);
  // Off hides it again.
  await page.getByRole("menuitemradio", { name: "Off", exact: true }).click();
  await expect.poll(async () => (await showing()).showing.length).toBe(0);
});

test("Back in a player opened from outside goes to the title's page, not out of TruckBed", async ({ page }) => {
  const movie = await setUp(page, "player-outside");
  await page.addInitScript(installFakeShell, 1);
  // A page that isn't the app, then a /play link: the tab has history, the app has none.
  await page.goto("/health");
  await page.goto(`/play/${movie}?t=0`);
  await expect.poll(async () => (await fakeLog(page)).loads.length).toBe(1);
  await page.keyboard.press("Escape");
  await expect(page).toHaveURL(new RegExp(`/item/${movie}$`));
});

/**
 * Leaves the player so its session ends now: the server converts at most `max_transcodes` (4)
 * streams at once, and an abandoned one lingers until its idle timeout.
 */
async function leavePlayer(page: Page) {
  // Escape closes an open menu first, then goes back to the details page, in the app, so the
  // player's cleanup ends the session (a `keepalive` DELETE, sent as it unmounts).
  await expect(async () => {
    await page.keyboard.press("Escape");
    await expect(page).toHaveURL(/\/item\/\d+$/, { timeout: 500 });
  }).toPass();
}

/** Opens the player from the details page, so leaving it has somewhere in the app to go back to. */
async function openPlayer(page: Page, movie: number) {
  await page.goto(`/item/${movie}`);
  await page.getByRole("link", { name: "Play", exact: true }).click();
  await expect(page).toHaveURL(/\/play\/\d+/);
}

test("Auto gives up on a stream it can't switch down from when it keeps stalling", async ({ page }) => {
  const movie = await setUp(page, "player-quality-stalls");
  await page.addInitScript(() => ((window as unknown as { __fakeNoLevels: boolean }).__fakeNoLevels = true));
  await page.addInitScript(installFakeShell, 1);
  const bodies: { adaptive?: boolean }[] = [];
  page.on("request", (r) => {
    if (r.method() === "POST" && /\/api\/v1\/items\/\d+\/playback$/.test(r.url())) bodies.push((r.postDataJSON() ?? {}) as { adaptive?: boolean });
  });
  await openPlayer(page, movie);
  await expect.poll(async () => (await fakeLog(page)).loads.length).toBe(1);
  const stall = (on: boolean) => page.evaluate((v) => (window as unknown as { __fakePlayer: { stall(v: boolean): void } }).__fakePlayer.stall(v), on);

  // One short stall is tolerated (the seek to 0:30 before it isn't one).
  await page.keyboard.press("5");
  await stall(true);
  await stall(false);
  expect((await fakeLog(page)).loads).toHaveLength(1);
  // A second one within a minute: a new session that can switch quality, where playback was.
  await stall(true);
  await expect.poll(async () => (await fakeLog(page)).loads.length).toBe(2);
  expect((await fakeLog(page)).loads[1]!.startSec).toBe(30);
  expect(bodies.map((b) => Boolean(b.adaptive))).toEqual([false, true]);
  // Once per playback: it doesn't keep restarting (a restart would be asked for at once).
  await stall(false);
  await stall(true);
  await stall(false);
  await stall(true);
  // Something later that does happen: the screen follows a seek. A restart asked for by the
  // stalls above would have been sent before it.
  await stall(false);
  await page.keyboard.press("2");
  await expect(page.getByText("0:12 / 1:00")).toBeVisible();
  expect(bodies).toHaveLength(2);
  await leavePlayer(page);
});

/** Records the capabilities each playback request asked for. */
function recordCaps(page: Page) {
  const caps: { maxHeight?: number | null }[] = [];
  page.on("request", (r) => {
    if (r.method() === "POST" && /\/api\/v1\/items\/\d+\/playback$/.test(r.url()))
      caps.push(((r.postDataJSON() ?? {}) as { capabilities?: { maxHeight?: number | null } }).capabilities ?? {});
  });
  return caps;
}

test("without renditions, the quality menu offers resolutions below the source's, and Auto lifts the pick", async ({ page }) => {
  const movie = await setUp(page, "player-quality-single");
  await page.addInitScript(() => ((window as unknown as { __fakeNoLevels: boolean }).__fakeNoLevels = true));
  await page.addInitScript(installFakeShell, 1);
  const caps = recordCaps(page);
  await openPlayer(page, movie);
  await expect.poll(async () => (await fakeLog(page)).loads.length).toBe(1);

  // The sample is 1080p: Auto plays that, so 1080p isn't offered again. Labels are resolutions.
  await page.getByRole("button", { name: "Quality" }).click();
  // Auto names what it plays: the source's own picture (the sample is remuxed), nothing to switch to yet.
  await expect(page.getByRole("menuitemradio")).toHaveText(["Source", "720p", "480p", "360p"]);
  await page.getByRole("menuitemradio", { name: "720p", exact: true }).click();
  await expect.poll(async () => (await fakeLog(page)).loads.length).toBe(2);
  await expect(page.getByRole("menuitemradio", { name: "720p", exact: true })).toHaveAttribute("aria-checked", "true");
  await page.getByRole("menuitemradio", { name: "Auto", exact: true }).click();
  await expect.poll(async () => (await fakeLog(page)).loads.length).toBe(3);
  expect(caps.map((c) => c.maxHeight ?? null)).toEqual([null, 720, null]);
  await leavePlayer(page);
});

test("a lower quality after a failure is a fixed pick among the renditions, and Auto lifts it", async ({ page }) => {
  const movie = await setUp(page, "player-quality-capped");
  await page.addInitScript(installFakeShell, 1);
  const caps = recordCaps(page);
  await openPlayer(page, movie);
  await expect.poll(async () => (await fakeLog(page)).loads.length).toBe(1);

  // The first failure retries with conversion on its own; the second offers a lower quality.
  const fail = () => page.evaluate(() => (window as unknown as { __fakePlayer: { fail(k: string): void } }).__fakePlayer.fail("unsupported"));
  await fail();
  await expect.poll(async () => (await fakeLog(page)).loads.length).toBe(2);
  await fail();
  await page.getByRole("alert").getByRole("button", { name: "Try a lower quality" }).click();
  await expect.poll(async () => (await fakeLog(page)).loads.length).toBe(3);
  // The capped session's best rendition under 480p is held (the fake offers 360/720/1080).
  await expect.poll(async () => (await fakeLog(page)).levels).toEqual([0]);
  await page.getByRole("button", { name: "Quality" }).click();
  await expect(page.getByRole("menuitemradio", { name: "360p", exact: true })).toHaveAttribute("aria-checked", "true");
  // Auto under a capped session starts an uncapped one, rather than adapting under the cap.
  await page.getByRole("menuitemradio", { name: /^Auto/ }).click();
  await expect.poll(async () => (await fakeLog(page)).loads.length).toBe(4);
  expect(caps.map((c) => c.maxHeight ?? null)).toEqual([null, null, 480, null]);
  await leavePlayer(page);
});
