import { expect } from "@playwright/test";
import { BRIDGE_VERSION, MIN_BRIDGE_VERSION, resolveBridge } from "../src/platform/bridge";
import type { Player } from "../src/player/types";
import { chapterAt, chapterTickPositions, neighborChapterStartSec } from "../src/lib/playerMedia";
import { MAX_SHOWN, queueMessages } from "../src/lib/playerMessages";
import { shouldRetry } from "../src/lib/retry";
import { clampOffset, formatOffset, MAX_OFFSET_MS, shiftSubtitleCues } from "../src/lib/subtitleOffset";
import { bestLevelAtMost, canKeepPlaying, levelCap, offersCap, playbackState, reportIsNews, reportsAtStart } from "../src/player/decisions";
import { STALL_LONG_MS, STALL_WINDOW_MS, StallWatch } from "../src/player/stalls";
import { test } from "./test";

// Pure player logic: no page needed, so it runs once, in the `logic` project (playwright.config.ts).

const CHAPTERS = [
  { startMs: 0, endMs: 10_000, title: "Opening" },
  { startMs: 10_000, endMs: 25_000, title: "Act I" },
  { startMs: 25_000, endMs: 40_000, title: null },
];

test("chapter ticks, current chapter and chapter jumps", () => {
  expect(chapterTickPositions(CHAPTERS, 40)).toEqual([
    { percent: 25, startMs: 10_000, title: "Act I" },
    { percent: 62.5, startMs: 25_000, title: null },
  ]);
  expect(chapterTickPositions(CHAPTERS, 0)).toEqual([]);
  expect(chapterAt(CHAPTERS, 12)?.title).toBe("Act I");
  expect(chapterAt(CHAPTERS, 50)).toBeNull();
  expect(neighborChapterStartSec(CHAPTERS, 12, 1)).toBe(25);
  // Within 3 s of a chapter start, back goes to the previous chapter; later, to this one's start.
  expect(neighborChapterStartSec(CHAPTERS, 12, -1)).toBe(0);
  expect(neighborChapterStartSec(CHAPTERS, 16, -1)).toBe(10);
  expect(neighborChapterStartSec(CHAPTERS, 26, 1)).toBeNull();
  expect(neighborChapterStartSec([], 26, 1)).toBeNull();
});

test("subtitle offsets are absolute, reversible, and clamp cues before zero", () => {
  const early = { startTime: 0.5, endTime: 1.5 } as TextTrackCue;
  const later = { startTime: 2, endTime: 4 } as TextTrackCue;
  const track = { cues: [early, later] } as unknown as TextTrack;
  shiftSubtitleCues(track, 1000);
  expect([early.startTime, early.endTime, later.startTime, later.endTime]).toEqual([1.5, 2.5, 3, 5]);
  shiftSubtitleCues(track, -1000);
  expect([early.startTime, early.endTime, later.startTime, later.endTime]).toEqual([0, 0.5, 1, 3]);
  shiftSubtitleCues(track, 0);
  expect([early.startTime, early.endTime, later.startTime, later.endTime]).toEqual([0.5, 1.5, 2, 4]);
});

test("stalls: one long one or two close together, never startup, seeks or pauses", () => {
  const playing = { loading: false, paused: false };
  const stalled = { loading: true, paused: false };
  const w = new StallWatch();
  // Waiting for the first picture doesn't count, however long.
  expect(w.update(stalled, 0)).toBe(false);
  expect(w.tick(10_000)).toBe(false);
  expect(w.update(playing, 10_000)).toBe(false);
  // A seek's wait doesn't either, until the picture is back.
  w.seek();
  expect(w.update(stalled, 11_000)).toBe(false);
  expect(w.tick(20_000)).toBe(false);
  expect(w.update(playing, 20_000)).toBe(false);
  // Paused while short of data: not a stall.
  expect(w.update({ loading: true, paused: true }, 21_000)).toBe(false);
  expect(w.update(playing, 22_000)).toBe(false);
  // A short stall is fine; a second one within the window isn't.
  expect(w.update(stalled, 30_000)).toBe(false);
  expect(w.update(playing, 30_500)).toBe(false);
  expect(w.update(stalled, 30_000 + STALL_WINDOW_MS + 1)).toBe(false);
  expect(w.update(playing, 30_000 + STALL_WINDOW_MS + 500)).toBe(false);
  expect(w.update(stalled, 30_000 + STALL_WINDOW_MS + 5_000)).toBe(true);

  // One stall that goes on: too much once it lasts STALL_LONG_MS.
  const long = new StallWatch();
  long.update(playing, 0);
  expect(long.update(stalled, 1_000)).toBe(false);
  expect(long.tick(1_000 + STALL_LONG_MS - 1)).toBe(false);
  expect(long.tick(1_000 + STALL_LONG_MS)).toBe(true);
});

test("renditions: Auto is capped below the ones the server can't encode in time, and a picked size holds the best under it", () => {
  const levels = [
    { height: 360, bitrate: 800_000 },
    { height: 720, bitrate: 2_500_000 },
    { height: 1080, bitrate: 6_000_000 },
  ];
  const rendition = (height: number, slow: boolean) => ({ height, slow });
  // Nothing slow, or only something the levels don't have: no cap.
  expect(levelCap(levels, [rendition(360, false), rendition(1080, false)])).toBe(-1);
  expect(levelCap(levels, [rendition(2160, true)])).toBe(-1);
  // 1080p can't keep up: up to 720p. Everything slow: the lowest still plays.
  expect(levelCap(levels, [rendition(1080, true)])).toBe(1);
  expect(levelCap(levels, [rendition(360, true), rendition(720, true), rendition(1080, true)])).toBe(0);
  // A picked size (or "Try a lower quality"): the best rendition at or under it.
  expect(bestLevelAtMost(levels, 720)).toBe(1);
  expect(bestLevelAtMost(levels, 480)).toBe(0);
  expect(bestLevelAtMost(levels, 240)).toBe(-1);
  // Fixed steps are offered only clearly below the source, and all of them for an unknown height.
  expect(offersCap(1080, 1080)).toBe(false);
  expect(offersCap(720, 1080)).toBe(true);
  expect(offersCap(1080, null)).toBe(true);
});

test("engine state: what reports say, and when the buffer can carry on without the server", () => {
  const engine = { paused: false, ended: false, loading: false, bufferedEnd: 20, currentTime: 10, duration: 60 };
  expect(playbackState(engine)).toBe("playing");
  expect(playbackState({ ...engine, loading: true })).toBe("buffering");
  expect(playbackState({ ...engine, paused: true, loading: true })).toBe("paused");
  expect(playbackState({ ...engine, ended: true })).toBe("paused");
  expect(canKeepPlaying(engine)).toBe(true);
  expect(canKeepPlaying({ ...engine, bufferedEnd: 10.5 })).toBe(false);
  expect(canKeepPlaying({ ...engine, loading: true })).toBe(false);
  // Buffered to the end, or finished: nothing more to load.
  expect(canKeepPlaying({ ...engine, currentTime: 59.8, bufferedEnd: 59.8 })).toBe(true);
  expect(canKeepPlaying({ ...engine, ended: true, loading: true })).toBe(true);
});

test("progress reports: only a new state or a position a second away is news", () => {
  // Before the first report the position is where the stream started: a move away from it is news.
  const start = { positionMs: 12_000, state: null };
  expect(reportIsNews(start, 12_400, "playing")).toBe(false);
  expect(reportIsNews(start, 13_000, "playing")).toBe(true);
  const sent = { positionMs: 12_000, state: "playing" as const };
  expect(reportIsNews(sent, 12_999, "playing")).toBe(false);
  expect(reportIsNews(sent, 12_000, "paused")).toBe(true);
  expect(reportIsNews(sent, 11_000, "playing")).toBe(true);
});

test("progress reports at 0:00: a pause and what follows it, not a stream that is starting up", () => {
  const paused = { paused: true, ended: false, loading: false };
  const playing = { ...paused, paused: false };
  expect(reportsAtStart(paused, false)).toBe(true);
  // An engine says `paused` until its first frame plays.
  expect(reportsAtStart({ ...paused, loading: true }, false)).toBe(false);
  expect(reportsAtStart(playing, false)).toBe(false);
  expect(reportsAtStart({ ...playing, loading: true }, false)).toBe(false);
  // The server holds it as paused until it is told otherwise.
  expect(reportsAtStart(playing, true)).toBe(true);
  expect(reportsAtStart({ ...playing, loading: true }, true)).toBe(true);
});

test("subtitle offset text and limits", () => {
  expect(formatOffset(0)).toBe("0 s");
  expect(formatOffset(250)).toBe("+0.25 s");
  expect(formatOffset(-1500)).toBe("\u22121.5 s");
  expect(formatOffset(-250, false)).toBe("0.25 s");
  expect(clampOffset(MAX_OFFSET_MS + 1)).toBe(MAX_OFFSET_MS);
  expect(clampOffset(-MAX_OFFSET_MS - 1)).toBe(-MAX_OFFSET_MS);
});

test("player shortcuts: cycles, next, digits and Shift+arrows", async () => {
  // PlayerControls touches `document` and `window` at import (full-screen helpers, `@/platform`).
  Object.assign(globalThis, { document: { documentElement: {} }, window: {} });
  const { handlePlayerKey } = await import("../src/components/PlayerControls");
  const calls: string[] = [];
  const actions = {
    cycleSubtitles: () => calls.push("subs"),
    cycleAudio: () => calls.push("audio"),
    next: () => calls.push("next"),
    chapters: CHAPTERS,
  };
  // Only what these shortcuts use.
  const fake = {
    currentTime: 12,
    duration: 40,
    seek(sec: number) {
      fake.currentTime = sec;
    },
  };
  const player = fake as unknown as Player;
  const key = (k: string, shiftKey = false) => ({ key: k, shiftKey, target: null }) as unknown as KeyboardEvent;

  expect(handlePlayerKey(key("c"), player, null, actions)).toBe(true);
  expect(handlePlayerKey(key("A"), player, null, actions)).toBe(true);
  expect(handlePlayerKey(key("n"), player, null, actions)).toBe(true);
  expect(calls).toEqual(["subs", "audio", "next"]);

  expect(handlePlayerKey(key("5"), player, null, actions)).toBe(true);
  expect(player.currentTime).toBe(20);
  expect(handlePlayerKey(key("0"), player, null, actions)).toBe(true);
  expect(player.currentTime).toBe(0);

  fake.currentTime = 12;
  expect(handlePlayerKey(key("ArrowRight", true), player, null, actions)).toBe(true);
  expect(player.currentTime).toBe(25); // next chapter
  // Without chapters, Shift+arrows move 60 s, clamped to the duration.
  const plain = { ...actions, chapters: [] };
  fake.currentTime = 30;
  handlePlayerKey(key("ArrowLeft", true), player, null, plain);
  expect(player.currentTime).toBe(0);
  handlePlayerKey(key("ArrowRight", true), player, null, plain);
  expect(player.currentTime).toBe(40);
});

test("player shortcuts: M and the volume keys go through the same mute and volume rules as the controls", async () => {
  Object.assign(globalThis, { document: { documentElement: {} }, window: {} });
  const { handlePlayerKey } = await import("../src/components/PlayerControls");
  const actions = { cycleSubtitles: () => {}, cycleAudio: () => {}, next: () => {}, chapters: [] };
  // Only what these shortcuts use.
  const fake = {
    muted: true,
    volume: 0,
    setMuted(m: boolean) {
      fake.muted = m;
    },
    setVolume(v: number) {
      fake.volume = v;
    },
  };
  const player = fake as unknown as Player;
  const key = (k: string) => ({ key: k, shiftKey: false, target: null }) as unknown as KeyboardEvent;

  // Turned all the way down: M brings the sound back, as the mute button does.
  expect(handlePlayerKey(key("m"), player, null, actions)).toBe(true);
  expect(fake).toMatchObject({ muted: false, volume: 1 });
  expect(handlePlayerKey(key("M"), player, null, actions)).toBe(true);
  expect(fake).toMatchObject({ muted: true, volume: 1 });
  handlePlayerKey(key("m"), player, null, actions);
  // Down to nothing in steps: at 0 it is muted, like the slider at 0.
  for (let i = 0; i < 10; i++) expect(handlePlayerKey(key("ArrowDown"), player, null, actions)).toBe(true);
  expect(fake).toMatchObject({ muted: true, volume: 0 });
  // Up unmutes.
  expect(handlePlayerKey(key("ArrowUp"), player, null, actions)).toBe(true);
  expect(fake).toMatchObject({ muted: false, volume: 0.1 });
});

test("capabilities are probed with the Media Source Extensions hls.js plays through, managed ones included", async () => {
  // A browser with only `ManagedMediaSource` (an iPhone's Safari 17.1+): its video element answers nothing here.
  const managed = { isTypeSupported: (type: string) => /avc1\.|mp4a\.40\.2/.test(type) };
  Object.assign(globalThis, { window: { ManagedMediaSource: managed }, document: { createElement: () => ({ canPlayType: () => "" }) } });
  const capabilities = await import("../src/platform/capabilities");
  const caps = capabilities.detectCapabilities();
  expect(caps.videoCodecs).toEqual(["h264"]);
  expect(caps.audioCodecs).toEqual(["aac"]);
  expect(caps.hls).toBe(true);
  const { mediaSource } = capabilities;
  expect(mediaSource()).toBe(managed);
  // Both kinds (Safari 17+ on a Mac or an iPad): the managed one, as hls.js picks; neither: none.
  const plain = { isTypeSupported: () => false };
  Object.assign(globalThis, { window: { MediaSource: plain, ManagedMediaSource: managed } });
  expect(mediaSource()).toBe(managed);
  Object.assign(globalThis, { window: { MediaSource: plain } });
  expect(mediaSource()).toBe(plain);
  Object.assign(globalThis, { window: {} });
  expect(mediaSource()).toBeNull();
});

test("query retries: capped for every kind of failure, never for 4xx or a network failure", () => {
  // Not an API error (a bug in a query function): retried, but not forever.
  expect([0, 1, 2, 3].map((failures) => shouldRetry(failures, undefined))).toEqual([true, true, false, false]);
  expect([0, 1, 2].map((failures) => shouldRetry(failures, 503))).toEqual([true, true, false]);
  expect(shouldRetry(0, 404)).toBe(false);
  expect(shouldRetry(0, 0)).toBe(false);
});

test("shell bridge: version window and feature detection", () => {
  // Nothing there, or not a bridge: the browser.
  expect(resolveBridge(undefined)).toBeNull();
  expect(resolveBridge({ name: "x" })).toBeNull();
  expect(resolveBridge({ version: "1", name: "x" })).toBeNull();
  // Older than the oldest supported major: ignored (with a warning), never half-used.
  expect(resolveBridge({ version: MIN_BRIDGE_VERSION - 1, name: "old" })).toBeNull();
  // The current major and one behind it (shells update later than servers) are used.
  expect(resolveBridge({ version: BRIDGE_VERSION, name: "now" })?.name).toBe("now");
  expect(MIN_BRIDGE_VERSION).toBeLessThanOrEqual(Math.max(1, BRIDGE_VERSION - 1));
  // A newer major than this UI knows (an older server): accepted, members still checked one by one.
  const newer = resolveBridge({ version: BRIDGE_VERSION + 1, name: "new", tv: true });
  expect(newer?.tv).toBe(true);
  expect(newer?.createPlayer).toBeUndefined();
});

test("messages to the viewer queue once each, in the order they were sent, up to a limit", () => {
  const message = (id: number, sentAt = id * 1000) => ({ id, text: `m${id}`, sentAt, senderName: "Sam" });
  const showing = [message(1)];
  // A report that brings nothing new changes nothing (same array: no re-render).
  expect(queueMessages(showing, [])).toBe(showing);
  expect(queueMessages(showing, [message(1)])).toBe(showing);
  // New ones go behind what's showing; one answer carrying a message twice adds it once.
  expect(queueMessages(showing, [message(2), message(3), message(2)]).map((m) => m.id)).toEqual([1, 2, 3]);
  // Answers that crossed on the way: still in sending order.
  expect(queueMessages([message(1), message(3)], [message(2)]).map((m) => m.id)).toEqual([1, 2, 3]);
  // A viewer away from the screen keeps the newest few.
  const many = Array.from({ length: MAX_SHOWN + 3 }, (_, i) => message(i + 1));
  const kept = queueMessages([], many);
  expect(kept).toHaveLength(MAX_SHOWN);
  expect(kept[0]!.id).toBe(4);
});
