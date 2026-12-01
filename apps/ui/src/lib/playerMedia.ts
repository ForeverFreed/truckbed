/**
 * Chapter helpers for the player's scrub bar and Shift+←/→ (DESIGN.md §8, §8.1).
 * Pure functions, so tests can import them without React or i18next.
 */

export type ChapterMarker = {
  startMs: number;
  endMs: number;
  title?: string | null;
};

export type ChapterTick = {
  /** 0..100 position along the scrub track. */
  percent: number;
  startMs: number;
  title: string | null;
};

/** Tick marks inside `(0, durationSec)` for the scrub bar (chapter 0 at 0s needs no tick). */
export function chapterTickPositions(chapters: readonly ChapterMarker[], durationSec: number): ChapterTick[] {
  if (!Number.isFinite(durationSec) || durationSec <= 0) return [];
  const durationMs = durationSec * 1000;
  const ticks: ChapterTick[] = [];
  for (const chapter of chapters) {
    if (chapter.startMs <= 0 || chapter.startMs >= durationMs) continue;
    ticks.push({
      percent: (chapter.startMs / durationMs) * 100,
      startMs: chapter.startMs,
      title: chapter.title?.trim() || null,
    });
  }
  return ticks;
}

/** Chapter containing `timeSec` (`startMs <= t < endMs`), or `null` if none matches. */
export function chapterAt(chapters: readonly ChapterMarker[], timeSec: number): ChapterMarker | null {
  if (!Number.isFinite(timeSec) || timeSec < 0) return null;
  const ms = Math.round(timeSec * 1000);
  for (const chapter of chapters) {
    if (ms >= chapter.startMs && ms < chapter.endMs) return chapter;
  }
  return null;
}

/**
 * Target time (seconds) for `Shift+←` (`direction = -1`) or `Shift+→` (`direction = 1`).
 * Going back within the first 3 seconds of a chapter jumps to the previous chapter; otherwise
 * it restarts the current chapter. Returns `null` when there is no chapter in that direction.
 */
export function neighborChapterStartSec(chapters: readonly ChapterMarker[], timeSec: number, direction: -1 | 1): number | null {
  if (chapters.length === 0 || !Number.isFinite(timeSec)) return null;
  const ms = Math.max(0, Math.round(timeSec * 1000));
  if (direction === 1) {
    const next = chapters.find((chapter) => chapter.startMs > ms + 500);
    return next ? next.startMs / 1000 : null;
  }
  let currentIndex = -1;
  for (let i = 0; i < chapters.length; i++) {
    if (chapters[i]!.startMs <= ms) currentIndex = i;
    else break;
  }
  if (currentIndex < 0) return null;
  const current = chapters[currentIndex]!;
  if (ms - current.startMs > 3000) return current.startMs / 1000;
  const prev = currentIndex > 0 ? chapters[currentIndex - 1] : null;
  return prev ? prev.startMs / 1000 : current.startMs / 1000;
}