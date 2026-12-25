import { expect, test, type APIRequestContext, type Page } from "@playwright/test";
import { fakeLog, installDirectShell, installFakeShell, leavePlayer, playDirect, sessionOf } from "./fakePlayer";
import { openPlayer, setUp, showControls } from "./fixtures";
import { hold, refuse } from "./hold";
import { idle } from "./wait";

/**
 * The player screen talks to its engine only through the `Player` interface (docs/decisions.md,
 * "Player and Platform interfaces"). Here a fake engine, injected the way a native shell would
 * (`window.truckbedShell`, `src/platform/bridge.ts`), stands in for hls.js: if the screen works
 * against it, a Media3/AVPlayer/AVPlay bridge can be plugged in the same way.
 */

// The engine is the same at every tier: playwright.config.ts runs this file at lg only; the layout
// tiers are covered by the other specs.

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
  // The title is the screen's heading.
  await expect(page.getByRole("heading", { level: 1, name: "Test Pattern One" })).toBeVisible();

  // Controls follow the engine's state, and act through it.
  const pause = page.getByRole("button", { name: "Pause", exact: true });
  await expect(pause).toBeVisible();
  await expect(page.getByText("0:00 / 1:00")).toBeVisible();
  await showControls(page);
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
  await showControls(page);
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
  // The first segment is a transcode, which a busy machine can take several seconds over.
  await expect.poll(() => page.evaluate(() => document.querySelector("video")?.readyState ?? 0), { timeout: 15_000 }).toBeGreaterThanOrEqual(2);
  // Every position the bar renders from here on.
  await thumb.evaluate((el) => {
    const seen: number[] = [];
    (window as unknown as { __positions: number[] }).__positions = seen;
    new MutationObserver(() => seen.push(Number(el.getAttribute("aria-valuenow")))).observe(el, { attributes: true, attributeFilter: ["aria-valuenow"] });
  });
  const bar = thumb.locator("xpath=ancestor::*[@data-orientation][last()]");
  const box = (await bar.boundingBox())!;
  await showControls(page);
  await page.mouse.click(box.x + box.width * 0.75, box.y + box.height / 2);
  // The seek lands (15 s of 20) and playback or the paused frame settles there.
  await expect.poll(() => page.evaluate(() => { const v = document.querySelector("video")!; return v.seeking ? 0 : v.currentTime; }), { timeout: 15_000 }).toBeGreaterThan(14);
  await expect.poll(async () => Number(await thumb.getAttribute("aria-valuenow"))).toBeGreaterThan(14);
  const positions = await page.evaluate(() => (window as unknown as { __positions: number[] }).__positions);
  const jumped = positions.findIndex((p) => p > 14);
  expect(jumped, `positions: ${positions.join(", ")}`).toBeGreaterThanOrEqual(0);
  expect(positions.slice(jumped).filter((p) => p < 14), `positions: ${positions.join(", ")}`).toEqual([]);
});

test("the controls hide under a resting mouse and stay hidden; a click there brings them back and does nothing else", async ({ page }) => {
  const movie = await setUp(page, "player-resting-mouse");
  await installDirectShell(page);
  await playDirect(page, movie);
  const pause = page.getByRole("button", { name: "Pause", exact: true });
  const opacity = () =>
    pause.evaluate((el) => {
      let o = 1;
      for (let e: Element | null = el; e; e = e.parentElement) o *= Number(getComputedStyle(e).opacity);
      return o;
    });
  const engine = () => page.evaluate(() => {
    const { currentTime, paused } = (window as unknown as { __fakePlayer: { currentTime: number; paused: boolean } }).__fakePlayer;
    return { currentTime, paused };
  });
  // On the Pause button, which a click would press if it were still there.
  await pause.hover();
  await expect.poll(opacity).toBe(1);
  await expect.poll(opacity).toBe(0);
  await idle(page);
  expect(await opacity(), "still hidden").toBe(0);
  await page.mouse.down();
  await page.mouse.up();
  await expect.poll(opacity).toBe(1);
  expect(await engine()).toEqual({ currentTime: 12, paused: false });
  // On the picture a click pauses and plays, and a double click is full screen.
  await page.mouse.click(720, 400);
  await expect.poll(async () => (await engine()).paused).toBe(true);
  await page.mouse.dblclick(720, 400);
  await expect.poll(() => page.evaluate(() => document.fullscreenElement !== null)).toBe(true);
  await page.evaluate(() => document.exitFullscreen());
  await leavePlayer(page);
});

/** Whether the player's controls (or `part` of the screen, which fades with them) show and take clicks. */
const controlsShown = (page: Page, part = page.getByRole("slider", { name: "Seek" })) => part.evaluate((el) => getComputedStyle(el).pointerEvents !== "none");

/**
 * Stops the page's clock (installed before the page opened) a minute on, so the controls of a
 * title that plays have hidden. From then on time passes only when the test says so.
 */
async function stopClock(page: Page) {
  await page.clock.pauseAt(Date.now() + 60_000);
}

/**
 * Lets `ms` pass on the stopped clock, and what that set off be rendered. (Not `idle`: it waits
 * for frames, which a stopped clock doesn't bring. React renders in a message of its own.)
 */
async function pass(page: Page, ms: number) {
  await page.clock.runFor(ms);
  await page.evaluate(async () => {
    for (let i = 0; i < 3; i++)
      await new Promise<void>((resolve) => {
        const { port1, port2 } = new MessageChannel();
        port1.onmessage = () => resolve();
        port2.postMessage(null);
      });
  });
}

/** How long (ms) the controls stay from now on when nobody touches anything; `Infinity` for over ten seconds. */
async function controlsStay(page: Page, part?: Parameters<typeof controlsShown>[1]) {
  for (let ms = 0; ms <= 10_000; ms += 100) {
    if (!(await controlsShown(page, part))) return ms;
    await pass(page, 100);
  }
  return Infinity;
}

test("while playing, the controls hide 3 s after the last move of the mouse or key, not after they appeared", async ({ page }) => {
  const movie = await setUp(page, "player-idle-input");
  await installDirectShell(page);
  await page.clock.install();
  await playDirect(page, movie);
  await stopClock(page);
  let x = 700;
  const inputs = { "the mouse": () => page.mouse.move((x += 10), 400), "a key": () => page.keyboard.press("m") };
  for (const [what, input] of Object.entries(inputs)) {
    await expect.poll(() => controlsShown(page), `hidden before ${what}`).toBe(false);
    await input();
    await expect.poll(() => controlsShown(page), `${what} shows them`).toBe(true);
    await pass(page, 2900);
    await input();
    expect(await controlsStay(page), `since ${what} was last used`).toBe(3000);
  }
  await leavePlayer(page);
});

test("the controls stay while paused and while a menu is open, and hide 3 s after playing goes on or the menu closes", async ({ page }) => {
  const movie = await setUp(page, "player-idle-pause");
  await installDirectShell(page);
  await page.clock.install();
  await playDirect(page, movie);
  await stopClock(page);
  await page.keyboard.press("k");
  await expect(page.getByRole("button", { name: "Play", exact: true })).toBeVisible();
  expect(await controlsStay(page), "paused").toBe(Infinity);
  // Not with a key or a click, which are input: as from the lock screen.
  await page.evaluate(() => (window as unknown as Engine).__fakePlayer.play());
  expect(await controlsStay(page), "since playing went on").toBe(3000);

  await page.mouse.move(700, 400);
  await expect.poll(() => controlsShown(page)).toBe(true);
  const quality = page.getByRole("button", { name: "Quality" });
  await quality.click();
  const menu = page.getByRole("menu", { name: "Quality" });
  await expect(menu).toBeVisible();
  expect(await controlsStay(page), "under an open menu").toBe(Infinity);
  // Closed with the mouse. Esc would leave keyboard focus on the button, which keeps them up.
  await quality.click();
  await expect(menu).toHaveCount(0);
  expect(await controlsStay(page), "since the menu closed").toBe(3000);
  await leavePlayer(page);
});

test("the controls of a title that is slow to start hide 3 s after it plays", async ({ page }) => {
  const movie = await setUp(page, "player-idle-slow");
  await installDirectShell(page);
  await page.clock.install();
  const start = await hold(page, "**/api/v1/items/*/playback", "POST");
  await openPlayer(page, movie);
  await expect.poll(() => start.asked.length).toBe(1);
  await stopClock(page);
  expect(await controlsStay(page), "while it loads").toBe(Infinity);
  start.release((route) => route.continue());
  await expect.poll(async () => (await fakeLog(page)).loads.length).toBe(1);
  expect(await controlsStay(page), "since it plays").toBe(3000);
  await leavePlayer(page);
});

test("the top bar stays over an error, and hides 3 s after Try again plays", async ({ page }) => {
  const movie = await setUp(page, "player-idle-error");
  await installDirectShell(page);
  await page.clock.install();
  await playDirect(page, movie);
  await stopClock(page);
  await page.mouse.move(700, 400);
  await expect.poll(() => controlsShown(page)).toBe(true);
  // An engine that fails while it plays still says it plays. The server refuses the new stream.
  await page.route("**/api/v1/items/*/playback", refuse(503, "busy", "no free conversion"));
  await page.evaluate(() => (window as unknown as Engine).__fakePlayer.fail("unsupported"));
  const alert = page.getByRole("alert");
  await expect(alert).toBeVisible();
  const title = page.getByRole("heading", { level: 1 });
  expect(await controlsStay(page, title), "over the error").toBe(Infinity);
  await page.unroute("**/api/v1/items/*/playback");
  await alert.getByRole("button", { name: "Try again" }).click();
  await expect.poll(async () => (await fakeLog(page)).loads.length).toBe(2);
  await expect(alert).toHaveCount(0);
  expect(await controlsStay(page, title), "since it plays").toBe(3000);
  await leavePlayer(page);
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

test("a viewer's default languages pick the audio and subtitles a title starts with", async ({ page }) => {
  const movie = await setUp(page, "player-languages");
  // German audio and Spanish subtitles: neither is the file's default track.
  const prefs = await page.request.get("/api/v1/me/preferences");
  expect(prefs.status()).toBe(200);
  const saved = await page.request.put("/api/v1/me/preferences", {
    data: { ...((await prefs.json()) as object), audioLanguage: "de", subtitleLanguage: "es", subtitleMode: "always" },
  });
  expect(saved.status(), "save the default languages").toBe(200);
  const detail = await page.request.get(`/api/v1/items/${movie}`);
  expect(detail.status()).toBe(200);
  const streams = ((await detail.json()) as { files: { streams: { index: number; kind: string; language?: string | null; isDefault: boolean }[] }[] }).files[0]!.streams;
  const german = streams.find((x) => x.kind === "audio" && x.language === "ger");
  expect(german, "a German audio track in the sample (dev/scripts/gen-media.sh)").toBeTruthy();
  expect(german!.isDefault).toBe(false);

  await page.addInitScript(installFakeShell, 1);
  const bodies: { audioStreamIndex?: number | null }[] = [];
  page.on("request", (r) => {
    if (r.method() === "POST" && /\/api\/v1\/items\/\d+\/playback$/.test(r.url())) bodies.push((r.postDataJSON() ?? {}) as { audioStreamIndex?: number | null });
  });
  await openPlayer(page, movie);
  await expect.poll(async () => (await fakeLog(page)).loads.length).toBe(1);
  expect(bodies.map((b) => b.audioStreamIndex)).toEqual([german!.index]);

  await showControls(page);
  await page.getByRole("button", { name: "Subtitles" }).click();
  await expect(page.getByRole("menuitemradio", { name: /^Spanish/ })).toHaveAttribute("aria-checked", "true");
  await page.keyboard.press("Escape");
  await page.getByRole("button", { name: "Audio" }).click();
  await expect(page.getByRole("menuitemradio", { name: /^German/ })).toHaveAttribute("aria-checked", "true");
  await leavePlayer(page);
});

test("track choices made in quick succession are saved in order, the last one last", async ({ page }, info) => {
  await setUp(page, `player-track-choices-${info.repeatEachIndex}`);
  const found = (await (await page.request.get("/api/v1/search?q=Test%20Pattern%20Show&limit=5")).json()) as { id: number; kind: string }[];
  const series = found.find((i) => i.kind === "series");
  expect(series, "the sample show (dev/scripts/gen-media.sh)").toBeTruthy();
  const next = await page.request.get(`/api/v1/items/${series!.id}/next-episode`);
  expect(next.status()).toBe(200);
  const episode = ((await next.json()) as { episode: { id: number } }).episode.id;
  await installDirectShell(page);
  // The sample episodes have no subtitles: the server's answer gets two.
  await page.route(`**/api/v1/items/${episode}/playback`, async (route) => {
    const response = await route.fetch();
    const subtitle = (key: string, language: string) => ({ key, language, title: null, codec: "subrip", format: "text", url: null, external: false, styled: false, isCommentary: false, isDefault: false, isForced: false, isHearingImpaired: false });
    await route.fulfill({ response, json: { ...((await response.json()) as object), subtitles: [subtitle("s8", "eng"), subtitle("s9", "spa")] } });
  });
  /** The subtitle language of every save, as it was sent; the first one is held. */
  const saves: (string | null)[] = [];
  let release = () => {};
  const held = new Promise<void>((resolve) => (release = resolve));
  await page.route(`**/api/v1/items/${series!.id}/track-preferences`, async (route) => {
    if (route.request().method() !== "PUT") return route.continue();
    saves.push((route.request().postDataJSON() as { subtitle: { language: string } | null }).subtitle?.language ?? null);
    if (saves.length === 1) await held;
    await route.continue();
  });
  await openPlayer(page, episode, { orResume: true });
  await expect.poll(async () => (await fakeLog(page)).loads.length).toBe(1);
  await page.keyboard.press("c");
  await page.keyboard.press("c");
  await expect.poll(async () => (await fakeLog(page)).subtitles.slice(-1)).toEqual(["s9"]);
  await expect.poll(() => saves.length).toBeGreaterThan(0);
  await idle(page);
  expect(saves, "the second save waits for the first").toEqual(["eng"]);
  release();
  await expect.poll(() => saves).toEqual(["eng", "spa"]);
  await leavePlayer(page);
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

test("leaving the player stops the browser loading the file it played directly", async ({ page }) => {
  const movie = await setUp(page, "player-direct-release");
  // The samples are MKV, which the browser never plays directly: the server's answer is changed
  // to direct play of a file whose download never finishes (the session itself is real).
  await page.route("**/api/v1/items/*/playback", async (route) => {
    const res = await route.fetch();
    expect(res.status()).toBe(200);
    const info = (await res.json()) as { subtitles: { format: string; url?: string | null }[] };
    expect(info.subtitles.some((x) => x.format === "text" && x.url), "a text subtitle in the sample (dev/scripts/gen-media.sh)").toBe(true);
    await route.fulfill({ status: 200, json: { ...info, mode: "direct", url: "/direct-release/movie.mp4" } });
  });
  await page.route("**/direct-release/**", () => {});
  await openPlayer(page, movie);
  const video = () =>
    page.evaluate(() => {
      const v = (window as unknown as { __video?: HTMLVideoElement }).__video;
      return v ? { src: v.getAttribute("src"), tracks: v.querySelectorAll("track").length, network: v.networkState } : null;
    });
  // The element loads the file and has the subtitles as tracks.
  await expect.poll(() => page.evaluate(() => document.querySelector("video")?.getAttribute("src") ?? "")).toContain("/direct-release/movie.mp4");
  await page.evaluate(() => ((window as unknown as { __video?: HTMLVideoElement }).__video = document.querySelector("video")!));
  expect((await video())!.tracks).toBeGreaterThan(0);
  await leavePlayer(page);
  // The element left behind loads nothing: no source, no tracks.
  await expect.poll(video).toEqual({ src: null, tracks: 0, network: 0 });
});

test("a file whose download breaks off starts again, though some of it is still buffered", async ({ page }) => {
  const movie = await setUp(page, "player-direct-network");
  // Direct play of a file the browser never gets; the element's side of the failure is made up below.
  let starts = 0;
  await page.route("**/api/v1/items/*/playback", async (route) => {
    starts++;
    const res = await route.fetch();
    expect(res.status()).toBe(200);
    await route.fulfill({ status: 200, json: { ...((await res.json()) as object), mode: "direct", url: `/direct-network/movie-${starts}.mp4` } });
  });
  await page.route("**/direct-network/**", () => {});
  await openPlayer(page, movie);
  const src = () => page.evaluate(() => document.querySelector("video")?.getAttribute("src") ?? "");
  await expect.poll(src).toContain("/direct-network/movie-1.mp4");
  // As a browser leaves it: 12 s in with 8 s of buffer, the network error set, and no more loading.
  await page.evaluate(() => {
    const video = document.querySelector("video")!;
    const now = (values: Record<string, unknown>) => {
      for (const [name, value] of Object.entries(values)) Object.defineProperty(video, name, { configurable: true, get: () => value });
    };
    now({ error: { code: 2, message: "" }, currentTime: 12, duration: 60, paused: false, readyState: 4, buffered: { length: 1, start: () => 0, end: () => 20 } });
    video.dispatchEvent(new Event("error"));
  });
  await expect(page.getByRole("status").filter({ hasText: "Lost connection to the server" })).toContainText("Retrying, 1 of 3");
  await expect.poll(src).toContain("/direct-network/movie-2.mp4");
  await leavePlayer(page);
});

test("an engine that stopped at a lost connection isn't waited for because it has buffer left", async ({ page }) => {
  const movie = await setUp(page, "player-quiet-limit");
  await installDirectShell(page);
  await playDirect(page, movie);
  const status = page.getByRole("status").filter({ hasText: "Lost connection to the server" });
  type Engine = { __fakePlayer: { fail(kind: string): void; retry(): void }; __retries: number };
  // Its retry does nothing, and its position stays where it is, playing or not.
  await page.evaluate(() => {
    const w = window as unknown as Engine;
    w.__retries = 0;
    w.__fakePlayer.retry = () => void w.__retries++;
  });
  // Paused, a position that stays says nothing: the engine is asked to carry on, quietly.
  await page.getByRole("button", { name: "Pause", exact: true }).click();
  await page.evaluate(() => (window as unknown as Engine).__fakePlayer.fail("network"));
  await expect.poll(() => page.evaluate(() => (window as unknown as Engine).__retries), { timeout: 15_000 }).toBeGreaterThan(2);
  await expect(status).toHaveCount(0);
  // Playing, it should have moved by the next time it is asked.
  await page.getByRole("button", { name: "Play", exact: true }).click();
  await expect(status).toContainText("Retrying, 1 of 3", { timeout: 10_000 });
  await expect.poll(async () => (await fakeLog(page)).loads.length).toBe(2);
  await expect(status).toHaveCount(0);
  await leavePlayer(page);
});

/** Makes `SourceBuffer.appendBuffer` throw: on the first Media Source's buffers (`first`), or on all of them. */
function failAppends(which: string) {
  const failing = new WeakSet<SourceBuffer>();
  const first = new WeakSet<MediaSource>();
  let seen = false;
  const add = MediaSource.prototype.addSourceBuffer;
  MediaSource.prototype.addSourceBuffer = function (this: MediaSource, type: string) {
    const buffer = add.call(this, type);
    if (!seen) first.add(this);
    seen = true;
    if (which === "all" || first.has(this)) failing.add(buffer);
    return buffer;
  };
  const append = SourceBuffer.prototype.appendBuffer;
  SourceBuffer.prototype.appendBuffer = function (this: SourceBuffer, data: BufferSource) {
    if (failing.has(this)) throw new Error("injected append failure");
    append.call(this, data);
  };
}

/**
 * Leaves one rendition in each master playlist: the repackaged original where there is one, else
 * the smallest. hls.js then has no other rendition to switch to on an error (the error is fatal at
 * once), and the shared server converts no more than it has to.
 */
async function oneRendition(page: Page) {
  await page.route("**/api/v1/playback/*/master.m3u8", async (route) => {
    const res = await route.fetch();
    // A session that has ended meanwhile (the test left the player): its answer as it is.
    if (res.status() !== 200) return route.fulfill({ response: res });
    const lines = (await res.text()).split("\n");
    const first = lines.findIndex((l) => l.startsWith("#EXT-X-STREAM-INF"));
    expect(first, "a master playlist").toBeGreaterThan(0);
    const variants = [];
    for (let i = first; i + 1 < lines.length; i += 2) {
      const bandwidth = Number(/BANDWIDTH=(\d+)/.exec(lines[i]!)?.[1]);
      variants.push({ info: lines[i]!, uri: lines[i + 1]!, bandwidth });
    }
    const kept = variants.find((v) => v.uri.startsWith("copy")) ?? variants.reduce((a, b) => (b.bandwidth < a.bandwidth ? b : a));
    await route.fulfill({ response: res, body: [...lines.slice(0, first), kept.info, kept.uri, ""].join("\n") });
  });
}

/** Records whether each playback request asked for a forced transcode. */
function recordForced(page: Page) {
  const forced: boolean[] = [];
  page.on("request", (r) => {
    if (r.method() === "POST" && /\/api\/v1\/items\/\d+\/playback$/.test(r.url())) forced.push(Boolean(((r.postDataJSON() ?? {}) as { forceTranscode?: boolean }).forceTranscode));
  });
  return forced;
}

test("hls.js recovers from a media error once, in the same session", async ({ page }) => {
  const movie = await setUp(page, "player-media-recover");
  await page.addInitScript(failAppends, "first");
  await oneRendition(page);
  const forced = recordForced(page);
  await openPlayer(page, movie);
  // The first Media Source never takes a segment: anything played came after the recovery.
  await expect.poll(() => page.evaluate(() => document.querySelector("video")?.currentTime ?? 0), { timeout: 15_000 }).toBeGreaterThan(0.5);
  // In the same session: no second request with a forced transcode.
  expect(forced).toEqual([false]);
  await expect(page.getByRole("alert")).toHaveCount(0);
  await leavePlayer(page);
  // A playlist the player asked for as it left may still be on its way.
  await page.unrouteAll({ behavior: "ignoreErrors" });
});

test("a media error hls.js can't recover from still falls back to conversion", async ({ page }) => {
  const movie = await setUp(page, "player-media-fail");
  await page.addInitScript(failAppends, "all");
  await oneRendition(page);
  const forced = recordForced(page);
  await openPlayer(page, movie);
  // Reported once the recovery fails too: the player screen asks for a conversion. (A failure after
  // that shows the message, as the fake engine's failures show: "a lower quality after a failure".)
  await expect.poll(() => forced, { timeout: 15_000 }).toEqual([false, true]);
  await leavePlayer(page);
  // The converted stream's playlist may still be on its way.
  await page.unrouteAll({ behavior: "ignoreErrors" });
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
  await showControls(page);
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
  // The container and codecs that didn't play are technical detail: behind Details, with the engine's reason.
  const alert = page.getByRole("alert");
  await expect(alert).toContainText("This video can't play on this device.");
  await expect(alert.getByText(/^MKV · H\.264/)).toBeHidden();
  await alert.getByRole("button", { name: "Details" }).click();
  await expect(alert.getByText(/^MKV · H\.264/)).toBeVisible();
  await expect(alert).toContainText("fake engine failure");
  await alert.getByRole("button", { name: "Try a lower quality" }).click();
  await expect.poll(async () => (await fakeLog(page)).loads.length).toBe(3);
  // The capped session's best rendition under 480p is held (the fake offers 360/720/1080).
  await expect.poll(async () => (await fakeLog(page)).levels).toEqual([0]);
  await showControls(page);
  await page.getByRole("button", { name: "Quality" }).click();
  await expect(page.getByRole("menuitemradio", { name: "360p", exact: true })).toHaveAttribute("aria-checked", "true");
  // Auto under a capped session starts an uncapped one, rather than adapting under the cap.
  await page.getByRole("menuitemradio", { name: /^Auto/ }).click();
  await expect.poll(async () => (await fakeLog(page)).loads.length).toBe(4);
  expect(caps.map((c) => c.maxHeight ?? null)).toEqual([null, null, 480, null]);
  await leavePlayer(page);
});

/** The admin's API, beside the viewer's page. */
async function asAdmin(request: APIRequestContext) {
  const res = await request.post("/api/v1/auth/login", { data: { username: process.env.E2E_USER, password: process.env.E2E_PASSWORD, client: "playwright" } });
  expect(res.status()).toBe(200);
  return request;
}

type Listed = {
  id: string;
  mode: string;
  state: string;
  username: string | null;
  itemId: number;
  device: string;
  client: string;
  address: string | null;
  remote: boolean;
  startedAt: number;
  positionMs: number | null;
};

/** What the admin sees playing (`GET /api/v1/playback`). */
async function playing(admin: APIRequestContext): Promise<Listed[]> {
  const res = await admin.get("/api/v1/playback");
  expect(res.status()).toBe(200);
  return (await res.json()) as Listed[];
}

type Report = { positionMs: number; sessionId?: string | null; state?: string | null };

/** Records the body of every progress report the page sends. */
function recordReports(page: Page) {
  const reports: Report[] = [];
  page.on("request", (r) => {
    if (r.method() === "POST" && /\/api\/v1\/items\/\d+\/progress$/.test(r.url())) reports.push((r.postDataJSON() ?? {}) as Report);
  });
  return reports;
}

test("the admin sees a direct play while it plays, and its state follows a pause and a resume", async ({ page, request }) => {
  const movie = await setUp(page, "player-direct-listed");
  const admin = await asAdmin(request);
  await installDirectShell(page);
  const session = await playDirect(page, movie);
  const listed = async () => (await playing(admin)).find((x) => x.id === session);
  const state = async () => (await listed())?.state ?? "not listed";

  await expect.poll(state).toBe("playing");
  const row = (await listed())!;
  expect(row).toMatchObject({ mode: "direct", username: "player-direct-listed", itemId: movie, client: "playwright", positionMs: 12_000 });
  expect(Math.abs(Date.now() - row.startedAt)).toBeLessThan(120_000);

  await showControls(page);
  await page.getByRole("button", { name: "Pause", exact: true }).click();
  await expect.poll(state).toBe("paused");
  await page.getByRole("button", { name: "Play", exact: true }).click();
  await expect.poll(state).toBe("playing");

  // Leaving the player ends a direct-play session too.
  await leavePlayer(page);
  await expect.poll(state).toBe("not listed");
});

test("progress reports name the session and say what the player is doing, also while paused", async ({ page }) => {
  const movie = await setUp(page, "player-reports");
  await installDirectShell(page);
  const reports = recordReports(page);
  const session = await playDirect(page, movie);
  const sent = (state: string) => reports.filter((r) => r.state === state && r.sessionId === session && r.positionMs === 12_000).length;

  await expect.poll(() => sent("playing"), { message: `a report while playing: ${JSON.stringify(reports)}` }).toBeGreaterThan(0);
  // A pause is said at once, at the position already reported.
  await showControls(page);
  await page.getByRole("button", { name: "Pause", exact: true }).click();
  await expect.poll(() => sent("paused"), { message: `a report of the pause: ${JSON.stringify(reports)}` }).toBeGreaterThan(0);
  // And again by the 10 s timer, while still paused.
  const before = sent("paused");
  await expect.poll(() => sent("paused"), { timeout: 15_000, message: `a timed report while paused: ${JSON.stringify(reports)}` }).toBeGreaterThan(before);
  expect(await page.evaluate(() => (window as unknown as { __fakePlayer: { paused: boolean } }).__fakePlayer.paused)).toBe(true);
  // Every report names the session and a state.
  expect(reports.filter((r) => !r.sessionId || !r.state)).toEqual([]);
  await leavePlayer(page);
});

test("a session ended from outside carries on in a new session where it was", async ({ page, request }) => {
  const movie = await setUp(page, "player-session-ended");
  const admin = await asAdmin(request);
  await installDirectShell(page);
  const reports = recordReports(page);
  const session = await playDirect(page, movie);
  await expect.poll(async () => (await playing(admin)).some((x) => x.id === session)).toBe(true);

  // It ends without the player's doing and without anyone stopping it (as when it went
  // quiet or the server restarted): here through the viewer's own sign-in.
  const stopped = await page.request.delete(`/api/v1/playback/${session}`);
  expect(stopped.status()).toBe(204);
  // The next timed report is told so, and the player starts again at the same position.
  await expect.poll(async () => (await fakeLog(page)).loads.length, { timeout: 15_000, message: "a new stream after the session ended" }).toBe(2);
  const second = (await fakeLog(page)).loads[1]!;
  expect(second.startSec).toBe(12);
  const carried = sessionOf(second.url);
  expect(carried).toBeTruthy();
  expect(carried).not.toBe(session);
  await expect.poll(async () => (await playing(admin)).find((x) => x.id === carried)?.state ?? "not listed").toBe("playing");
  // Once: the new session's own timed report doesn't start another.
  await expect.poll(() => reports.filter((r) => r.sessionId === carried).length, { timeout: 15_000 }).toBeGreaterThan(1);
  expect((await fakeLog(page)).loads).toHaveLength(2);
  await leavePlayer(page);
});

test("a session ended while paused starts again at the next play, not under the viewer", async ({ page, request }) => {
  const movie = await setUp(page, "player-session-ended-paused");
  const admin = await asAdmin(request);
  await installDirectShell(page);
  const session = await playDirect(page, movie);
  await page.getByRole("button", { name: "Pause", exact: true }).click();
  await expect.poll(async () => (await playing(admin)).find((x) => x.id === session)?.state ?? "not listed").toBe("paused");

  // Which reports were told their session had ended.
  let told = 0;
  page.on("response", (r) => {
    if (r.request().method() !== "POST" || !/\/api\/v1\/items\/\d+\/progress$/.test(r.url()) || r.status() !== 200) return;
    void r.json().then(
      (body: { sessionEnded?: boolean }) => {
        if (body.sessionEnded) told++;
      },
      () => {},
    );
  });
  const stopped = await page.request.delete(`/api/v1/playback/${session}`);
  expect(stopped.status()).toBe(204);
  await expect.poll(() => told, { timeout: 15_000, message: "a timed report while paused is told the session ended" }).toBeGreaterThan(0);
  // A request made after that answer: once it is answered, a restart would have been asked for.
  expect(await page.evaluate(() => fetch("/health").then((r) => r.ok))).toBe(true);
  expect((await fakeLog(page)).loads, "nothing reloads under a paused viewer").toHaveLength(1);
  await expect(page.getByRole("alert")).toHaveCount(0);

  await page.getByRole("button", { name: "Play", exact: true }).click();
  await expect.poll(async () => (await fakeLog(page)).loads.length, { message: "a new stream at the next play" }).toBe(2);
  const second = (await fakeLog(page)).loads[1]!;
  expect(second.startSec).toBe(12);
  const carried = sessionOf(second.url);
  expect(carried).not.toBe(session);
  await expect.poll(async () => (await playing(admin)).find((x) => x.id === carried)?.state ?? "not listed").toBe("playing");
  await leavePlayer(page);
});

/** What the page tells the server of its playbacks, in the order sent: starts, reports and ends. */
function recordPlaybacks(page: Page) {
  const starts: { startMs: number }[] = [];
  const reports: Report[] = [];
  /** The sessions the page ended. */
  const ends: string[] = [];
  const order: ("start" | "report" | "end")[] = [];
  page.on("request", (r) => {
    const path = new URL(r.url()).pathname;
    if (r.method() === "POST" && /^\/api\/v1\/items\/\d+\/playback$/.test(path)) {
      starts.push(r.postDataJSON() as { startMs: number });
      order.push("start");
    } else if (r.method() === "POST" && /^\/api\/v1\/items\/\d+\/progress$/.test(path)) {
      reports.push(r.postDataJSON() as Report);
      order.push("report");
    } else if (r.method() === "DELETE" && path.startsWith("/api/v1/playback/")) {
      ends.push(path.slice("/api/v1/playback/".length));
      order.push("end");
    }
  });
  return { starts, reports, ends, order };
}

type Engine = { __fakePlayer: { play(): void; finish(): void; fail(kind: string): void; retry?: () => void } };
/** The fake engine plays the title to its end. */
const finish = (page: Page) => page.evaluate(() => (window as unknown as Engine).__fakePlayer.finish());
/** A request made now is answered: one the page sent before it would have been seen. */
const requestsSeen = async (page: Page) => expect(await page.evaluate(() => fetch("/health").then((r) => r.ok))).toBe(true);

/**
 * Plays the sample movie to its end in the browser's own engine, from 0:08: not from the start, so
 * starting over is told apart from starting where it did the first time. The stream is the
 * repackaged original alone, which takes none of the shared server's conversion slots.
 */
async function playToEnd(page: Page, admin: APIRequestContext, username: string) {
  const movie = await setUp(page, username);
  const sent = recordPlaybacks(page);
  const mine = async () => (await playing(admin)).filter((x) => x.username === username);
  const video = () => page.evaluate(() => ({ at: document.querySelector("video")?.currentTime ?? 0, ended: document.querySelector("video")?.ended ?? false }));
  await oneRendition(page);
  await page.goto(`/item/${movie}`);
  await page.goto(`/play/${movie}?t=8`);
  await expect.poll(async () => (await video()).at, { timeout: 15_000 }).toBeGreaterThan(8.2);
  const session = (await mine())[0]!.id;
  await page.keyboard.press("9"); // 18 s of 20
  await expect.poll(async () => (await video()).ended, { timeout: 15_000 }).toBe(true);
  await expect.poll(() => sent.ends, "the finished title's playback is ended").toEqual([session]);
  await expect.poll(mine, "Activity lists it no more").toEqual([]);
  /** Leaves the player: the playback that runs then ends too. */
  const leave = async () => {
    await page.keyboard.press("Escape");
    await expect(page).toHaveURL(new RegExp(`/item/${movie}$`));
    await expect.poll(mine).toEqual([]);
    // A playlist the player asked for as it left may still be on its way.
    await page.unrouteAll({ behavior: "ignoreErrors" });
  };
  return { movie, session, sent, mine, video, leave };
}

test("a title played to its end ends its playback, stays watched, and Play starts it over in a new one", async ({ page, request }, info) => {
  const { movie, session, sent, mine, video, leave } = await playToEnd(page, await asAdmin(request), `player-end-${info.repeatEachIndex}`);
  // Its last report, at the title's full length, came first and marks it watched.
  expect(sent.order.slice(-2)).toEqual(["report", "end"]);
  const last = sent.reports.slice(-1)[0]!;
  expect(last).toMatchObject({ sessionId: session, state: "paused" });
  expect(last.positionMs).toBeGreaterThan(19_900);
  const item = await page.request.get(`/api/v1/items/${movie}`);
  expect(item.status()).toBe(200);
  expect(((await item.json()) as { userData: object }).userData).toEqual({ played: true, positionMs: 0 });
  // Nothing happens under a viewer who looks at the last frame.
  await requestsSeen(page);
  expect(sent.starts).toHaveLength(1);
  expect((await video()).ended).toBe(true);
  await expect(page.getByRole("alert")).toHaveCount(0);

  await page.getByRole("button", { name: "Play", exact: true }).click();
  await expect.poll(() => sent.starts.map((x) => x.startMs)).toEqual([8000, 0]);
  await expect.poll(async () => (await mine()).map((x) => x.state), { timeout: 15_000 }).toEqual(["playing"]);
  expect((await mine())[0]!.id).not.toBe(session);
  await expect.poll(async () => (await video()).at, { timeout: 15_000 }).toBeGreaterThan(0.5);
  expect((await video()).at).toBeLessThan(8);
  await leave();
});

test("going back from the end plays on from there in a new playback, in the browser's own player", async ({ page, request }, info) => {
  const { session, sent, mine, video, leave } = await playToEnd(page, await asAdmin(request), `player-end-middle-${info.repeatEachIndex}`);
  await page.keyboard.press("5");
  await expect.poll(() => sent.starts.length).toBe(2);
  expect(Math.abs(sent.starts[1]!.startMs - 10_000)).toBeLessThan(200);
  await expect.poll(async () => (await video()).at, { timeout: 15_000 }).toBeGreaterThan(10.5);
  await expect.poll(async () => (await mine()).map((x) => x.state)).toEqual(["playing"]);
  expect((await mine())[0]!.id).not.toBe(session);
  await leave();
});

test("a finished title is left alone, and steps back from its end start one new playback, after the last of them", async ({ page, request }) => {
  const movie = await setUp(page, "player-end-back");
  const admin = await asAdmin(request);
  await installDirectShell(page);
  await page.clock.install();
  const session = await playDirect(page, movie);
  const sent = recordPlaybacks(page);
  await finish(page);
  await expect.poll(() => sent.ends).toEqual([session]);
  await expect.poll(async () => (await playing(admin)).some((x) => x.id === session)).toBe(false);

  // Left open for ten minutes, the page asks and tells the server nothing about it.
  const about: string[] = [];
  page.on("request", (r) => {
    if (r.url().includes(session) || r.url().endsWith("/progress")) about.push(`${r.method()} ${r.url()}`);
  });
  await page.clock.runFor(600_000);
  await requestsSeen(page);
  expect(about).toEqual([]);

  // The old stream has nothing more to give. The last frame stays, and nothing is said. (The
  // engine can't carry on by itself after an error, like the browser's own player of a file.)
  await page.evaluate(() => ((window as unknown as Engine).__fakePlayer.retry = undefined));
  const fail = () => page.evaluate(() => (window as unknown as Engine).__fakePlayer.fail("network"));
  const lost = page.getByRole("status").filter({ hasText: "Lost connection to the server" });
  await fail();
  await idle(page);
  expect(await lost.count()).toBe(0);

  // Three steps back while the new playback is being started: it starts once, after the last.
  const start = await hold(page, "**/api/v1/items/*/playback", "POST");
  for (let i = 0; i < 3; i++) await page.keyboard.press("ArrowLeft");
  await expect.poll(() => start.asked.length).toBe(1);
  await fail();
  await idle(page);
  expect(await lost.count()).toBe(0);
  start.release((route) => route.continue());
  await expect.poll(async () => (await fakeLog(page)).loads.length).toBe(2);
  const second = (await fakeLog(page)).loads[1]!;
  expect(second.startSec).toBe(30);
  const again = sessionOf(second.url);
  expect(again).not.toBe(session);
  await expect.poll(async () => (await playing(admin)).find((x) => x.id === again)?.state ?? "not listed").toBe("playing");
  expect(sent.starts).toHaveLength(1);
  // Nothing more was said of the playback that ended.
  expect(sent.reports.filter((r) => r.sessionId === session)).toHaveLength(1);
  await leavePlayer(page);
  await expect.poll(() => sent.ends).toEqual([session, again]);
});

test("a finished title's playback ends once the server has its last report, not before", async ({ page }) => {
  const movie = await setUp(page, "player-end-lost");
  await installDirectShell(page);
  const session = await playDirect(page, movie);
  const sent = recordPlaybacks(page);
  let lose = true;
  await page.route("**/api/v1/items/*/progress", (route) => (lose ? route.abort("connectionrefused") : route.fallback()));
  await finish(page);
  await expect.poll(() => sent.order).toEqual(["report"]);
  await requestsSeen(page);
  expect(sent.ends, "nobody has the position yet").toEqual([]);
  lose = false;
  // The timed report brings it.
  await expect.poll(() => sent.order, { timeout: 15_000 }).toEqual(["report", "report", "end"]);
  expect(sent.ends).toEqual([session]);
  expect(sent.reports.map((r) => r.positionMs)).toEqual([sent.reports[0]!.positionMs, sent.reports[0]!.positionMs]);
  await leavePlayer(page);
  await requestsSeen(page);
  expect(sent.ends, "it is ended once").toEqual([session]);
});

test("a title played again before its end has reached the server goes on in the same playback", async ({ page, request }) => {
  const movie = await setUp(page, "player-end-again");
  const admin = await asAdmin(request);
  await installDirectShell(page);
  const session = await playDirect(page, movie);
  const sent = recordPlaybacks(page);
  const last = await hold(page, "**/api/v1/items/*/progress", "POST");
  await finish(page);
  await expect.poll(() => last.asked.length).toBe(1);
  await page.getByRole("button", { name: "Play", exact: true }).click();
  await page.keyboard.press("2");
  last.release((route) => route.continue());
  // The report of playing on comes after the answer that would have ended it.
  await expect.poll(async () => (await playing(admin)).find((x) => x.id === session)?.state ?? "not listed").toBe("playing");
  await requestsSeen(page);
  expect(sent.ends).toEqual([]);
  expect(sent.starts).toEqual([]);
  await leavePlayer(page);
  await expect.poll(() => sent.ends).toEqual([session]);
});

test("a finished episode's playback ends under the prompt for the next one, which starts its own", async ({ page, request }, info) => {
  const username = `player-end-episode-${info.repeatEachIndex}`;
  await setUp(page, username);
  const admin = await asAdmin(request);
  const found = (await (await page.request.get("/api/v1/search?q=Test%20Pattern%20Show&limit=5")).json()) as { id: number; kind: string }[];
  const series = found.find((i) => i.kind === "series");
  expect(series, "the sample show (dev/scripts/gen-media.sh)").toBeTruthy();
  const first = await page.request.get(`/api/v1/items/${series!.id}/next-episode`);
  expect(first.status()).toBe(200);
  const episode = ((await first.json()) as { episode: { id: number } }).episode.id;
  await installDirectShell(page);
  const sent = recordPlaybacks(page);
  const mine = async () => (await playing(admin)).filter((x) => x.username === username).map((x) => x.itemId);
  const session = await playDirect(page, episode);
  await expect.poll(mine).toEqual([episode]);

  await finish(page);
  const prompt = page.getByRole("complementary", { name: "Up next" });
  await expect(prompt).toBeVisible();
  await expect.poll(() => sent.ends).toEqual([session]);
  await expect.poll(mine).toEqual([]);
  // Canceled, the viewer stays on the finished episode, with no playback.
  await prompt.getByRole("button", { name: "Cancel" }).click();
  await expect(prompt).toHaveCount(0);
  await requestsSeen(page);
  expect(sent.starts).toHaveLength(1);
  expect(await mine()).toEqual([]);

  await page.getByRole("button", { name: "Next episode" }).click();
  await expect(page).not.toHaveURL(new RegExp(`/play/${episode}\\b`));
  await expect.poll(async () => (await fakeLog(page)).loads.length).toBe(2);
  await expect.poll(async () => (await mine()).length).toBe(1);
  expect(await mine()).not.toContain(episode);
  expect(sent.ends, "the finished one isn't ended again").toEqual([session]);
  await leavePlayer(page);
  await expect.poll(mine).toEqual([]);
});

test("a title paused at its very start is reported like any other, and kept out of what was watched", async ({ page, request }) => {
  const movie = await setUp(page, "player-paused-start");
  const admin = await asAdmin(request);
  await installDirectShell(page);
  const sent = recordPlaybacks(page);
  await openPlayer(page, movie);
  await expect.poll(async () => (await fakeLog(page)).loads.length).toBe(1);
  const session = sessionOf((await fakeLog(page)).loads[0]!.url);
  const state = async () => (await playing(admin)).find((x) => x.id === session)?.state ?? "not listed";
  const at = (reported: string) => sent.reports.filter((r) => r.state === reported && r.positionMs === 0 && r.sessionId === session).length;

  await showControls(page);
  await page.getByRole("button", { name: "Pause", exact: true }).click();
  await expect.poll(() => at("paused"), "the pause is said at once").toBe(1);
  await expect.poll(state).toBe("paused");
  await expect.poll(() => at("paused"), { timeout: 15_000, message: "and again by the timer" }).toBeGreaterThan(1);
  // Playing on is said at once too, though the position is still the start.
  await page.getByRole("button", { name: "Play", exact: true }).click();
  await expect.poll(() => at("playing")).toBe(1);
  await expect.poll(state).toBe("playing");
  await showControls(page);
  await page.getByRole("button", { name: "Pause", exact: true }).click();
  await expect.poll(state).toBe("paused");
  await leavePlayer(page);
  await expect.poll(state).toBe("not listed");
  const item = await page.request.get(`/api/v1/items/${movie}`);
  expect(item.status()).toBe(200);
  expect(((await item.json()) as { userData: object }).userData).toEqual({ played: false, positionMs: 0 });
});

test("a title paused for too long at 0:00 says so, and Try again starts it there", async ({ page }) => {
  const movie = await setUp(page, "player-paused-start-long");
  await installDirectShell(page);
  // The server's answer once the paused timeout has ended the session. The setting is
  // everyone's, so it isn't saved here: the API tests cover the server's side.
  let timedOut = false;
  await page.route("**/api/v1/items/*/progress", async (route) => {
    const response = await route.fetch();
    const body = (await response.json()) as object;
    await route.fulfill({ response, json: timedOut ? { ...body, sessionEnded: true, stopReason: "paused_timeout" } : body });
  });
  // In at 0:08 and taken back to the start, so "there" isn't where it first started.
  await page.goto(`/item/${movie}`);
  await page.goto(`/play/${movie}?t=8`);
  await expect.poll(async () => (await fakeLog(page)).loads.length).toBe(1);
  await showControls(page);
  await page.getByRole("button", { name: "Pause", exact: true }).click();
  await page.keyboard.press("0");
  await expect(page.getByText("0:00 / 1:00")).toBeVisible();
  timedOut = true;
  const alert = page.getByRole("alert").filter({ hasText: "Playback stopped because it was paused for a long time." });
  await expect(alert).toBeVisible({ timeout: 15_000 });
  timedOut = false;
  await alert.getByRole("button", { name: "Try again" }).click();
  await expect.poll(async () => (await fakeLog(page)).loads.length).toBe(2);
  expect((await fakeLog(page)).loads[1]!.startSec).toBe(0);
  await leavePlayer(page);
});

test("a session an admin stops stays stopped and says so, and Try again starts it again", async ({ page, request }) => {
  const movie = await setUp(page, "player-session-stopped");
  const admin = await asAdmin(request);
  await installDirectShell(page);
  const session = await playDirect(page, movie);
  await expect.poll(async () => (await playing(admin)).some((x) => x.id === session)).toBe(true);

  // Activity's Stop.
  const stopped = await admin.post(`/api/v1/playback/${session}/stop`, { data: {} });
  expect(stopped.status()).toBe(204);
  const alert = page.getByRole("alert").filter({ hasText: "Playback was stopped by someone who manages this server." });
  await expect(alert).toBeVisible({ timeout: 15_000 });
  // A request made after the message: once it is answered, a restart would have been asked for.
  expect(await page.evaluate(() => fetch("/health").then((r) => r.ok))).toBe(true);
  expect((await fakeLog(page)).loads, "it doesn't start again by itself").toHaveLength(1);
  expect((await playing(admin)).filter((x) => x.itemId === movie && x.username === "player-session-stopped")).toHaveLength(0);

  await alert.getByRole("button", { name: "Try again" }).click();
  await expect.poll(async () => (await fakeLog(page)).loads.length, { message: "a new stream after Try again" }).toBe(2);
  const second = (await fakeLog(page)).loads[1]!;
  expect(second.startSec).toBe(12);
  await expect(page.getByRole("alert")).toHaveCount(0);
  await leavePlayer(page);
});

test("a start the remote stream limit refuses says why, and Try again asks again", async ({ page }) => {
  const movie = await setUp(page, "player-remote-limit");
  await installDirectShell(page);
  // The e2e server is reached from this machine (a local network), so its answer stands in.
  let refuse = true;
  await page.route("**/api/v1/items/*/playback", (route) =>
    refuse
      ? route.fulfill({
          status: 429,
          json: { code: "remote_stream_limit", message: "your account already runs 2 of the 2 streams its role allows from outside the local network; stop one and try again" },
        })
      : route.fallback(),
  );
  await openPlayer(page, movie);
  const alert = page.getByRole("alert");
  await expect(alert).toContainText("You're already watching as many videos from outside the local network as your account allows.");
  await expect(alert).toContainText("Stop one of them, then try again.");
  await expect(alert).not.toContainText("Couldn't start playback.");
  expect((await fakeLog(page)).loads).toHaveLength(0);
  await alert.getByRole("button", { name: "Details" }).click();
  await expect(alert).toContainText("stop one and try again");

  refuse = false;
  await alert.getByRole("button", { name: "Try again" }).click();
  await expect.poll(async () => (await fakeLog(page)).loads.length, { message: "a stream after Try again" }).toBe(1);
  await expect(page.getByRole("alert")).toHaveCount(0);
  await leavePlayer(page);
});

test("the Activity table shows a direct play's state and device, and its address and start on request", async ({ page, browser }, info) => {
  // A viewer per repeat: the row is found by its user.
  const username = `player-activity-${info.repeatEachIndex}`;
  const movie = await setUp(page, username);
  // The device as the viewer's sign-in named it.
  const signedIn = await page.request.post("/api/v1/auth/login", {
    data: { username, password: process.env.E2E_PASSWORD, client: "playwright", deviceName: "Living room TV" },
  });
  expect(signedIn.status()).toBe(200);
  await installDirectShell(page);
  const session = await playDirect(page, movie);

  const context = await browser.newContext();
  try {
    const adminPage = await context.newPage();
    const admin = await asAdmin(adminPage.request);
    await adminPage.goto("/admin/activity");
    const table = adminPage.getByRole("table", { name: "Playing now" });
    const row = table.getByRole("row").filter({ hasText: username });
    await expect(table.getByRole("columnheader", { name: "State" })).toBeVisible();
    await expect(table.getByRole("columnheader", { name: "How" })).toBeVisible();
    // The newest playback is the last row, and with other tests' streams listed the table
    // only renders the rows near the viewport.
    await expect(async () => {
      await adminPage.evaluate(() => window.scrollTo(0, document.documentElement.scrollHeight));
      await expect(row).toBeVisible({ timeout: 1000 });
    }).toPass({ timeout: 10_000 });
    await expect(row).toContainText("Playing");
    await expect(row).toContainText("Direct");
    // The viewer's controls have hidden themselves while the admin looked, or are about to.
    const pause = page.getByRole("button", { name: "Pause", exact: true });
    await expect(pause).toHaveCSS("pointer-events", "none");
    await showControls(page);
    await pause.click();
    await expect(row).toContainText("Paused");

    // The rest is in the column chooser.
    for (const name of ["Network", "Device", "Address", "Started", "Quality", "Converter speed"]) {
      await expect(table.getByRole("columnheader", { name })).toHaveCount(0);
      await expect(async () => {
        const item = adminPage.getByRole("menuitemcheckbox", { name, exact: true });
        if (!(await item.isVisible())) await table.getByRole("button", { name: "Columns" }).click();
        await item.click({ timeout: 1000 });
      }).toPass();
      await expect(table.getByRole("columnheader", { name })).toBeVisible();
    }
    await expect(row).toContainText("Living room TV · playwright");
    // Direct play has no rendition and no converter: the cells say so.
    await expect(row).toContainText("Original");
    await expect(row).toContainText("Not converting");
    // From this machine: a local stream, which no remote stream limit counts.
    await expect(row).toContainText("Local");
    const listed = (await playing(admin)).find((x) => x.id === session);
    expect(listed?.address, "the server knows the viewer's address").toBeTruthy();
    expect(listed?.remote, "an address in the local networks").toBe(false);
    await expect(row).toContainText(listed!.address!);
    await expect(row).toContainText(/now|minutes? ago/);
  } finally {
    await context.close();
  }
  await leavePlayer(page);
});
