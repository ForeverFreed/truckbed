import { expect, type Page } from "@playwright/test";
import { openPlayer, showControls, signInAs } from "./fixtures";
import { test } from "./test";

/**
 * The optional members of shell bridge v1 (docs/decisions.md, "Player and Platform interfaces";
 * `src/platform/bridge.ts` and `src/player/types.ts`): capabilities that extend the browser's,
 * stream tokens, media metadata, a native surface under the page, the picture-in-picture hint,
 * controls visibility, safe-area insets, the shell's events, Switch server, native subtitle
 * formats and the shell's own tab bar. A fake shell is injected the way a real one would be (`window.truckbedShell`).
 */

/** What the fake shell is given (serialized into the page). */
type Options = {
  streamToken?: boolean;
  surface?: "page" | "under-page";
  safeArea?: { top: number; right: number; bottom: number; left: number };
  changeServer?: boolean;
  /** The shell draws the phone tab bar. */
  tabBar?: boolean;
  subtitleFormats?: string[];
  /** The engine has no `setSubtitleOffset`. */
  noOffset?: boolean;
};

type Load = {
  url: string;
  startSec: number;
  subtitles: { key: string; url: string; format?: string; label: string }[];
  metadata?: { title: string; subtitle?: string; artworkUrl?: string };
};

type ShellLog = {
  loads: Load[];
  detected: Record<string, unknown>[];
  subtitles: (string | null)[];
  pip: boolean[];
  controls: boolean[];
  changeServer: number;
  tabs: ({ tabs: { id: string; label: string; icon: string }[]; current: string | null } | null)[];
};

type PlaybackBody = {
  startMs?: number;
  streamToken?: boolean;
  burnSubtitle?: string | null;
  capabilities?: Record<string, unknown> & { maxAudioChannels?: number | null; subtitleFormats?: string[] };
};

function installShell(opts: Options) {
  type Fn = () => void;
  const log: ShellLog = { loads: [], detected: [], subtitles: [], pip: [], controls: [], changeServer: 0, tabs: [] };
  const listeners: Record<string, Set<Fn>> = {};
  const emit = (e: string) => listeners[e]?.forEach((fn) => fn());
  const fake: Record<string, unknown> = {
    engine: "fake",
    surface: opts.surface,
    currentTime: 0,
    duration: 0,
    paused: true,
    ended: false,
    loading: false,
    bufferedEnd: 0,
    muted: false,
    volume: 1,
    levels: [],
    level: -1,
    playingLevel: -1,
    error: null,
    load(source: Load & { startSec: number }) {
      log.loads.push(source);
      fake.error = null;
      fake.ended = false;
      fake.currentTime = source.startSec;
      fake.duration = 60;
      emit("stream");
      emit("ready");
      (fake.play as Fn)();
    },
    play() {
      if (fake.ended) fake.currentTime = 0;
      fake.ended = false;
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
      emit("seeking");
      emit("seeked");
      emit("state");
    },
    setMuted() {},
    setVolume() {},
    setLevel() {},
    setLevelCap() {},
    setSubtitle(key: string | null) {
      log.subtitles.push(key);
    },
    setControlsVisible(visible: boolean) {
      log.controls.push(visible);
    },
    stats: () => ({ dropped: 0, decoded: 0 }),
    on(event: string, fn: Fn) {
      (listeners[event] ??= new Set()).add(fn);
      return () => void listeners[event]!.delete(fn);
    },
    destroy() {},
    finish() {
      fake.currentTime = fake.duration;
      fake.paused = true;
      fake.ended = true;
      emit("ended");
      emit("state");
    },
    fail(kind: string) {
      fake.error = { kind, detail: "fake engine failure" };
      emit("error");
    },
  };
  if (!opts.noOffset) fake.setSubtitleOffset = () => {};

  const shellListeners: Record<string, Set<Fn>> = {};
  const w = window as unknown as Record<string, unknown>;
  w.__fakePlayer = fake;
  w.__shellLog = log;
  w.__insets = opts.safeArea;
  // With a field this UI doesn't know, as a newer shell's answer can have.
  w.__capsExtra = { maxAudioChannels: 8, spatialAudio: true };
  w.__shellEmit = (e: string) => shellListeners[e]?.forEach((fn) => fn());
  w.truckbedShell = {
    version: 1,
    name: "test-shell",
    createPlayer: () => fake,
    playbackCapabilities(detected: Record<string, unknown>) {
      log.detected.push(detected);
      return { ...detected, ...(w.__capsExtra as object), subtitleFormats: opts.subtitleFormats ?? [] };
    },
    streamToken: opts.streamToken,
    safeArea: opts.safeArea ? () => w.__insets : undefined,
    changeServer: opts.changeServer ? () => log.changeServer++ : undefined,
    pipHint: (eligible: boolean) => log.pip.push(eligible),
    tabBar: opts.tabBar
      ? {
          set: (state: ShellLog["tabs"][number]) => log.tabs.push(state),
          onSelect(fn: (id: string) => void) {
            w.__tabSelect = fn;
            return () => (w.__tabSelect = undefined);
          },
        }
      : undefined,
    on(event: string, fn: Fn) {
      (shellListeners[event] ??= new Set()).add(fn);
      return () => void shellListeners[event]!.delete(fn);
    },
  };
}

const last = <T>(list: T[]): T | undefined => list[list.length - 1];
const shellLog = (page: Page) => page.evaluate(() => (window as unknown as { __shellLog: ShellLog }).__shellLog);
const shellEmit = (page: Page, event: string) => page.evaluate((e) => (window as unknown as { __shellEmit(e: string): void }).__shellEmit(e), event);

async function movieId(page: Page, title: string) {
  const found = (await (await page.request.get(`/api/v1/search?q=${encodeURIComponent(title)}&limit=5`)).json()) as { id: number; title: string }[];
  const movie = found.find((i) => i.title === title);
  expect(movie, `sample movie ${title} (dev/scripts/gen-media.sh)`).toBeTruthy();
  return movie!.id;
}

/** Records the bodies of `POST /items/{id}/playback`. */
function recordPlayback(page: Page): PlaybackBody[] {
  const bodies: PlaybackBody[] = [];
  page.on("request", (r) => {
    if (r.method() === "POST" && /\/api\/v1\/items\/\d+\/playback$/.test(r.url())) bodies.push((r.postDataJSON() ?? {}) as PlaybackBody);
  });
  return bodies;
}

/** The player, opened from the details page (Play or Resume), once the shell's engine has the stream. */
async function openShellPlayer(page: Page, id: number) {
  await openPlayer(page, id, { orResume: true });
  await expect.poll(async () => (await shellLog(page)).loads.length).toBe(1);
}

const lgOnly = (name: string) => test.skip(name !== "lg", "engine contract: one tier");

test("capabilities extend the browser's; stream tokens and metadata reach the engine", async ({ page, request }, info) => {
  lgOnly(info.project.name);
  await signInAs(page, "bridge-token");
  const id = await movieId(page, "Test Pattern One");
  const bodies = recordPlayback(page);
  await page.addInitScript(installShell, { streamToken: true } satisfies Options);
  await openShellPlayer(page, id);

  // The shell got the browser's detection and extended it; the server got the result.
  const log = await shellLog(page);
  expect(log.detected[0]).toMatchObject({ maxAudioChannels: 2, subtitleFormats: [] });
  expect(Array.isArray(log.detected[0]!.videoCodecs)).toBe(true);
  expect(bodies).toHaveLength(1);
  expect(bodies[0]!.capabilities?.maxAudioChannels).toBe(8);
  expect(bodies[0]!.streamToken).toBe(true);
  // What the API has no field for stays out: the server refuses a request that names one.
  expect(bodies[0]!.capabilities).not.toHaveProperty("spatialAudio");

  // Every URL the engine gets carries the token, and works without the session cookie.
  const load = log.loads[0]!;
  expect(load.url).toMatch(/[?&]st=[^&]+/);
  expect(load.subtitles.length).toBeGreaterThan(0);
  for (const s of load.subtitles) expect(s.url).toMatch(/[?&]st=[^&]+/);
  expect((await request.get(load.url, { headers: { range: "bytes=0-15" } })).status()).toBeLessThan(300);
  expect((await request.get(load.subtitles[0]!.url)).ok()).toBe(true);
  expect((await request.get(load.url.replace(/[?&]st=[^&]+/, ""), { headers: { range: "bytes=0-15" } })).status()).toBe(401);

  // What's playing, for the lock screen.
  const item = (await (await page.request.get(`/api/v1/items/${id}`)).json()) as { title: string; year?: number | null };
  expect(load.metadata?.title).toBe(item.title);
  if (item.year) expect(load.metadata?.subtitle).toBe(String(item.year));
  if (load.metadata?.artworkUrl) expect(load.metadata.artworkUrl.startsWith(new URL(page.url()).origin + "/api/v1/items/")).toBe(true);
});

test("a browser's playback asks for no stream token", async ({ page }, info) => {
  lgOnly(info.project.name);
  await signInAs(page, "bridge-no-token");
  const id = await movieId(page, "Test Pattern One");
  const bodies = recordPlayback(page);
  await page.addInitScript(installShell, {} satisfies Options);
  await openShellPlayer(page, id);
  expect(bodies[0]!.streamToken).toBeUndefined();
  expect((await shellLog(page)).loads[0]!.url).not.toMatch(/[?&]st=/);
});

test("a native surface under the page: transparent player, hidden video, restored on leaving", async ({ page }, info) => {
  lgOnly(info.project.name);
  await signInAs(page, "bridge-surface");
  const id = await movieId(page, "Test Pattern One");
  await page.addInitScript(installShell, { surface: "under-page" } satisfies Options);
  await openShellPlayer(page, id);
  const html = page.locator("html");
  await expect(html).toHaveAttribute("data-player-surface", "under-page");
  const styles = () =>
    page.evaluate(() => {
      const video = document.querySelector("video");
      return {
        video: video ? getComputedStyle(video).opacity : null,
        player: video?.parentElement ? getComputedStyle(video.parentElement).backgroundColor : null,
        body: getComputedStyle(document.body).backgroundColor,
      };
    });
  expect(await styles()).toEqual({ video: "0", player: "rgba(0, 0, 0, 0)", body: "rgba(0, 0, 0, 0)" });
  // A tap on the (invisible) video still pauses.
  await page.locator("video").click({ position: { x: 400, y: 300 } });
  await expect.poll(() => page.evaluate(() => (window as unknown as { __fakePlayer: { paused: boolean } }).__fakePlayer.paused)).toBe(true);

  await page.keyboard.press("Escape");
  await expect(page).toHaveURL(/\/item\/\d+$/);
  await expect(html).not.toHaveAttribute("data-player-surface", /.*/);
  expect((await styles()).body).not.toBe("rgba(0, 0, 0, 0)");
});

test("the picture-in-picture hint follows playback; controls visibility reaches the engine", async ({ page }, info) => {
  lgOnly(info.project.name);
  await signInAs(page, "bridge-pip");
  const id = await movieId(page, "Test Pattern One");
  await page.addInitScript(installShell, {} satisfies Options);
  await openShellPlayer(page, id);
  await expect.poll(async () => (await shellLog(page)).pip).toEqual([true]);

  // Controls start shown, hide after 3 s idle while playing, come back on mouse move.
  expect((await shellLog(page)).controls[0]).toBe(true);
  await expect.poll(async () => last((await shellLog(page)).controls), { timeout: 8000 }).toBe(false);
  await page.mouse.move(300, 300);
  await page.mouse.move(320, 320);
  await expect.poll(async () => last((await shellLog(page)).controls)).toBe(true);

  // Paused: no PiP; playing again: PiP; a lost connection: none, until the player's own retry
  // has the stream back.
  await page.keyboard.press("k");
  await expect.poll(async () => (await shellLog(page)).pip).toEqual([true, false]);
  await page.keyboard.press("k");
  await expect.poll(async () => (await shellLog(page)).pip).toEqual([true, false, true]);
  await page.evaluate(() => (window as unknown as { __fakePlayer: { fail(k: string): void } }).__fakePlayer.fail("network"));
  await expect.poll(async () => (await shellLog(page)).pip).toEqual([true, false, true, false]);
  await expect(page.getByRole("status").filter({ hasText: "Retrying, 1 of 3" })).toBeVisible();
  await expect.poll(async () => (await shellLog(page)).pip, { timeout: 10_000 }).toEqual([true, false, true, false, true]);
  await expect(page.getByRole("alert")).toHaveCount(0);

  // Leaving the player while playing ends the hint.
  await page.keyboard.press("Escape");
  await expect(page).toHaveURL(/\/item\/\d+$/);
  await expect.poll(async () => (await shellLog(page)).pip).toEqual([true, false, true, false, true, false]);
});

test("a capabilities event restarts playback where it is, with fresh capabilities", async ({ page }, info) => {
  lgOnly(info.project.name);
  await signInAs(page, "bridge-caps");
  const id = await movieId(page, "Test Pattern One");
  const bodies = recordPlayback(page);
  await page.addInitScript(installShell, {} satisfies Options);
  await openShellPlayer(page, id);
  await page.keyboard.press("5"); // 50 % of the fake's 60 s
  await expect(page.getByText("0:30 / 1:00")).toBeVisible();
  // An AV receiver came on: 6 channels now.
  await page.evaluate(() => {
    (window as unknown as { __capsExtra: object }).__capsExtra = { maxAudioChannels: 6 };
  });
  await shellEmit(page, "capabilities");
  await expect.poll(async () => (await shellLog(page)).loads.length).toBe(2);
  expect(bodies).toHaveLength(2);
  expect(bodies[1]!.capabilities?.maxAudioChannels).toBe(6);
  expect(Math.abs((bodies[1]!.startMs ?? 0) - 30_000)).toBeLessThan(1000);
  expect((await shellLog(page)).loads[1]!.startSec).toBeCloseTo(30, 0);
  // Events the UI doesn't know are ignored.
  await shellEmit(page, "something-new");
  expect((await shellLog(page)).loads).toHaveLength(2);
});

test("a capabilities event leaves a finished title alone: its next play asks with the fresh ones", async ({ page }, info) => {
  lgOnly(info.project.name);
  await signInAs(page, "bridge-caps-finished");
  const id = await movieId(page, "Test Pattern One");
  const bodies = recordPlayback(page);
  await page.addInitScript(installShell, {} satisfies Options);
  await openShellPlayer(page, id);
  const ended = page.waitForRequest((r) => r.method() === "DELETE" && r.url().includes("/api/v1/playback/"));
  await page.evaluate(() => (window as unknown as { __fakePlayer: { finish(): void } }).__fakePlayer.finish());
  await ended;
  // The TV was switched off, say.
  await page.evaluate(() => {
    (window as unknown as { __capsExtra: object }).__capsExtra = { maxAudioChannels: 6 };
  });
  await shellEmit(page, "capabilities");
  // A request made after it: once it is answered, a start would have been asked for.
  expect(await page.evaluate(() => fetch("/health").then((r) => r.ok))).toBe(true);
  expect(bodies, "nothing starts on the last frame").toHaveLength(1);

  await page.getByRole("button", { name: "Play", exact: true }).click();
  await expect.poll(() => bodies.length).toBe(2);
  expect(bodies[1]!.capabilities?.maxAudioChannels).toBe(6);
  expect(bodies[1]!.startMs).toBe(0);
  await expect.poll(async () => (await shellLog(page)).loads.length).toBe(2);
  await page.keyboard.press("Escape");
  await expect(page).toHaveURL(/\/item\/\d+$/);
});

test("the shell's safe-area insets reach the layout and follow its event", async ({ page }, info) => {
  test.skip(info.project.name === "tv", "TVs have overscan margins, not safe areas");
  await signInAs(page, "bridge-safe-area");
  await page.addInitScript(installShell, { safeArea: { top: 24, right: 0, bottom: 16, left: 0 } } satisfies Options);
  await page.goto("/");
  const inset = (side: string) => page.evaluate((s) => document.documentElement.style.getPropertyValue(`--shell-safe-${s}`), side);
  await expect.poll(() => inset("top")).toBe("24px");
  expect(await inset("bottom")).toBe("16px");
  const header = page.locator("header").first();
  await expect(header).toHaveCSS("padding-top", "24px");
  await page.evaluate(() => {
    (window as unknown as { __insets: object }).__insets = { top: 40, right: 0, bottom: 0, left: 0 };
  });
  await shellEmit(page, "safeArea");
  await expect.poll(() => inset("top")).toBe("40px");
  await expect(header).toHaveCSS("padding-top", "40px");
  // Phones: the tab bar keeps clear of the gesture bar.
  if (page.viewportSize()!.width < 900) {
    await page.evaluate(() => {
      (window as unknown as { __insets: object }).__insets = { top: 40, right: 0, bottom: 20, left: 0 };
    });
    await shellEmit(page, "safeArea");
    await expect(page.getByRole("navigation", { name: "Main" }).last()).toHaveCSS("padding-bottom", "20px");
  }
});

test("a shell's own tab bar: the UI shows none, tells it the tabs and follows its taps", async ({ page }, info) => {
  test.skip(info.project.name !== "xs", "the tab bar: phones");
  await signInAs(page, "bridge-tabs");
  await page.addInitScript(installShell, { tabBar: true } satisfies Options);
  const tap = (id: string) => page.evaluate((tab) => (window as unknown as { __tabSelect(id: string): void }).__tabSelect(tab), id);
  await page.goto("/");
  await expect.poll(async () => last((await shellLog(page)).tabs)?.current).toBe("home");
  expect(last((await shellLog(page)).tabs)?.tabs).toEqual([
    { id: "home", label: "Home", icon: "home" },
    { id: "search", label: "Search", icon: "search" },
    { id: "libraries", label: "Libraries", icon: "libraries" },
    { id: "profile", label: "Profile", icon: "profile" },
  ]);
  // No bar of the UI's own, and no room left for one.
  await expect(page.getByRole("navigation", { name: "Main" })).toHaveCount(0);
  await expect(page.locator("#main").locator("..")).toHaveCSS("padding-bottom", "0px");

  await tap("libraries");
  await expect(page).toHaveURL(/\/libraries$/);
  await expect.poll(async () => last((await shellLog(page)).tabs)?.current).toBe("libraries");
  // A page under a tab keeps it current; the tab's own tap goes back to its first page.
  await page.locator("main a[href^='/library/']").first().click();
  await expect(page).toHaveURL(/\/library\/\d+$/);
  expect(last((await shellLog(page)).tabs)?.current).toBe("libraries");
  await tap("libraries");
  await expect(page).toHaveURL(/\/libraries$/);

  // Where the UI's shell isn't on screen, the bar goes.
  await openShellPlayer(page, await movieId(page, "Test Pattern One"));
  await expect.poll(async () => last((await shellLog(page)).tabs)).toBeNull();
  // Back on a page with the shell, under none of the tabs.
  await page.goBack();
  await expect.poll(async () => last((await shellLog(page)).tabs)?.tabs.length).toBe(4);
  expect(last((await shellLog(page)).tabs)?.current).toBeNull();
});

test("Switch server appears only in a shell that offers it", async ({ page }) => {
  await signInAs(page, "bridge-switch");
  // Phones: the account menu is the Profile tab's page list (DESIGN.md §5.1).
  const phone = page.viewportSize()!.width < 900;
  const openAccount = async (p: Page) => {
    await p.goto(phone ? "/settings" : "/");
    if (phone) await expect(p.getByRole("link", { name: /^Profile/ }).first()).toBeVisible();
    else {
      await p.getByRole("button", { name: /^Account:/ }).click();
      await expect(p.getByRole("menuitem", { name: "Sign out" })).toBeVisible();
    }
  };
  // A shell without `changeServer`: no entry.
  await page.addInitScript(installShell, {} satisfies Options);
  await openAccount(page);
  await expect(page.getByText("Switch server")).toHaveCount(0);

  const shellPage = await page.context().newPage();
  await shellPage.addInitScript(installShell, { changeServer: true } satisfies Options);
  await openAccount(shellPage);
  const item = shellPage.getByRole(phone ? "button" : "menuitem", { name: "Switch server" });
  await expect(item).toBeVisible();
  await item.click();
  await expect.poll(async () => (await shellLog(shellPage)).changeServer).toBe(1);
});

test("an engine that draws PGS and ASS gets the originals; nothing is burned in", async ({ page }, info) => {
  lgOnly(info.project.name);
  await signInAs(page, "bridge-native-subs");
  const id = await movieId(page, "Subtitle Test");
  const bodies = recordPlayback(page);
  await page.addInitScript(installShell, { subtitleFormats: ["pgs", "ass"] } satisfies Options);
  await openShellPlayer(page, id);
  expect(bodies[0]!.capabilities?.subtitleFormats).toEqual(["pgs", "ass"]);
  const subs = (await shellLog(page)).loads[0]!.subtitles;
  const pgs = subs.find((s) => s.format === "pgs");
  expect(pgs, JSON.stringify(subs)).toBeTruthy();
  expect(pgs!.url).toMatch(/\.sup$/);
  expect(subs.some((s) => s.format === "ass" && /\.ass$/.test(s.url))).toBe(true);

  // Picking the image track shows it through the engine: no restart, no burn-in.
  await showControls(page);
  await page.getByRole("button", { name: "Subtitles" }).click();
  await page.getByRole("menuitemradio", { name: pgs!.label, exact: true }).click();
  await expect.poll(async () => last((await shellLog(page)).subtitles)).toBe(pgs!.key);
  expect((await shellLog(page)).loads).toHaveLength(1);
  expect(bodies.every((b) => !b.burnSubtitle)).toBe(true);
  // Original styling for ASS is still offered (burn-in on request).
  await expect(page.getByRole("menuitemradio", { name: /original styling/ }).first()).toBeVisible();
});

test("an engine without subtitle timing: no timing controls for its subtitles, burn-in still has them", async ({ page }, info) => {
  lgOnly(info.project.name);
  await signInAs(page, "bridge-no-offset");
  const id = await movieId(page, "Subtitle Test");
  const bodies = recordPlayback(page);
  await page.addInitScript(installShell, { noOffset: true } satisfies Options);
  await openShellPlayer(page, id);
  await showControls(page);
  await page.getByRole("button", { name: "Subtitles" }).click();
  const text = page.getByRole("menuitemradio").filter({ hasNotText: /^Off$|image|original styling/ }).first();
  await text.click();
  await expect.poll(async () => last((await shellLog(page)).subtitles)).not.toBeNull();
  await expect(page.getByRole("menuitem", { name: /^Show subtitles later/ })).toHaveCount(0);
  // Burned in, the server re-times it: the controls are back.
  await page.getByRole("menuitemradio", { name: /original styling/ }).first().click();
  await expect(page.getByRole("menuitem", { name: /^Show subtitles later/ })).toBeVisible();
  await expect.poll(() => bodies.some((b) => Boolean(b.burnSubtitle))).toBe(true);
});