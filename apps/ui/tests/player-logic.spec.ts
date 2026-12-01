import { expect, test } from "@playwright/test";
import { chapterAt, chapterTickPositions, neighborChapterStartSec } from "../src/lib/playerMedia";
import { clampOffset, formatOffset, MAX_OFFSET_MS, shiftSubtitleCues } from "../src/lib/subtitleOffset";

// Pure player logic: no page needed, so it runs once rather than per layout tier.
// Playwright requires a destructuring pattern for the (unused) fixtures argument.
// eslint-disable-next-line no-empty-pattern
test.beforeEach(({}, info) => test.skip(info.project.name !== "lg", "pure logic, tier-independent"));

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

test("subtitle offset text and limits", () => {
  expect(formatOffset(0)).toBe("0 s");
  expect(formatOffset(250)).toBe("+0.25 s");
  expect(formatOffset(-1500)).toBe("\u22121.5 s");
  expect(formatOffset(-250, false)).toBe("0.25 s");
  expect(clampOffset(MAX_OFFSET_MS + 1)).toBe(MAX_OFFSET_MS);
  expect(clampOffset(-MAX_OFFSET_MS - 1)).toBe(-MAX_OFFSET_MS);
});

test("player shortcuts: cycles, next, digits and Shift+arrows", async () => {
  // PlayerControls touches `document` at import (full-screen helpers).
  Object.assign(globalThis, { document: { documentElement: {} } });
  const { handlePlayerKey } = await import("../src/components/PlayerControls");
  const calls: string[] = [];
  const actions = {
    cycleSubtitles: () => calls.push("subs"),
    cycleAudio: () => calls.push("audio"),
    next: () => calls.push("next"),
    chapters: CHAPTERS,
  };
  const video = { currentTime: 12, duration: 40 } as HTMLVideoElement;
  const key = (k: string, shiftKey = false) => ({ key: k, shiftKey, target: null }) as unknown as KeyboardEvent;

  expect(handlePlayerKey(key("c"), video, null, actions)).toBe(true);
  expect(handlePlayerKey(key("A"), video, null, actions)).toBe(true);
  expect(handlePlayerKey(key("n"), video, null, actions)).toBe(true);
  expect(calls).toEqual(["subs", "audio", "next"]);

  expect(handlePlayerKey(key("5"), video, null, actions)).toBe(true);
  expect(video.currentTime).toBe(20);
  expect(handlePlayerKey(key("0"), video, null, actions)).toBe(true);
  expect(video.currentTime).toBe(0);

  video.currentTime = 12;
  expect(handlePlayerKey(key("ArrowRight", true), video, null, actions)).toBe(true);
  expect(video.currentTime).toBe(25); // next chapter
  // Without chapters, Shift+arrows move 60 s, clamped to the video.
  const plain = { ...actions, chapters: [] };
  video.currentTime = 30;
  handlePlayerKey(key("ArrowLeft", true), video, null, plain);
  expect(video.currentTime).toBe(0);
  handlePlayerKey(key("ArrowRight", true), video, null, plain);
  expect(video.currentTime).toBe(40);
});
