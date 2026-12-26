import { expect, type Page } from "@playwright/test";
import { openPlayer } from "./fixtures";

/**
 * A fake player engine, injected the way a native shell would (`window.truckbedShell`,
 * `src/platform/bridge.ts`), and the steps the player specs share: open the player from a
 * title's page, play directly, and leave so the session ends.
 */

export type FakeLog = {
  loads: { url: string; kind: string; startSec: number; hasVideo: boolean; subtitles: { key: string }[] }[];
  levels: number[];
  caps: number[];
  subtitles: (string | null)[];
  mediaKeys: boolean[];
  hadVideoElement: boolean;
};

/** Installs a shell bridge whose `createPlayer` returns a scripted fake engine. */
export function installFakeShell(version: number) {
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
      fake.ended = false;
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
    /** From the end it starts over, as a media element does. */
    play() {
      const over = fake.ended;
      if (over) {
        fake.currentTime = 0;
        fake.ended = false;
      }
      fake.paused = false;
      if (over) emit("seeking");
      emit("play");
      if (over) emit("seeked");
      emit("state");
    },
    pause() {
      fake.paused = true;
      emit("pause");
      emit("state");
    },
    seek(sec: number) {
      fake.currentTime = sec;
      fake.ended = false;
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
    /** Test hook: the title plays to its end. */
    finish() {
      fake.currentTime = fake.duration;
      fake.bufferedEnd = fake.duration;
      fake.paused = true;
      fake.ended = true;
      emit("ended");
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
    /** With `__fakeDirect` the engine takes the samples (MKV) as they are: the server plays them directly. */
    playbackCapabilities(detected: { containers: string[]; videoCodecs: string[]; audioCodecs: string[] }) {
      if (!w.__fakeDirect) return detected;
      return {
        ...detected,
        containers: [...detected.containers, "mkv"],
        videoCodecs: [...detected.videoCodecs, "h264"],
        audioCodecs: [...detected.audioCodecs, "aac", "ac3", "eac3", "opus", "flac", "mp3"],
        maxAudioChannels: 8,
      };
    },
    mediaKeys: (active: boolean) => log.mediaKeys.push(active),
  };
}

export const fakeLog = (page: Page) => page.evaluate(() => (window as unknown as { __fakeLog: FakeLog }).__fakeLog);

/**
 * Leaves the player, as a viewer does. For a test that checks what leaving does, or goes on after
 * it: a playback that is still open when the test is over is ended then (test.ts, which also says
 * when a playback holds one of the shared server's conversions).
 */
export async function leavePlayer(page: Page) {
  // Escape closes an open menu first, then goes back to the details page, in the app, so the
  // player's cleanup ends the session (a `keepalive` DELETE, sent as it unmounts).
  await expect(async () => {
    await page.keyboard.press("Escape");
    await expect(page).toHaveURL(/\/item\/\d+$/, { timeout: 500 });
  }).toPass();
}

/** A fake engine that plays the samples as they are, so every playback is direct play. */
export async function installDirectShell(page: Page) {
  await page.addInitScript(() => ((window as unknown as { __fakeDirect: boolean }).__fakeDirect = true));
  await page.addInitScript(installFakeShell, 1);
}

/** The session a direct-play URL carries. */
export const sessionOf = (url: string) => new URL(url, "http://truckbed.invalid").searchParams.get("session");

/** Opens the player on direct play, 12 s in (the fake engine only moves when told), and returns its session. */
export async function playDirect(page: Page, movie: number) {
  await openPlayer(page, movie);
  await expect.poll(async () => (await fakeLog(page)).loads.length).toBe(1);
  const first = (await fakeLog(page)).loads[0]!;
  expect(first.kind, "the fake engine's capabilities get direct play").toBe("file");
  const session = sessionOf(first.url);
  expect(session, `a direct-play URL names its session: ${first.url}`).toBeTruthy();
  await page.keyboard.press("2");
  await expect(page.getByText("0:12 / 1:00")).toBeVisible();
  return session!;
}
