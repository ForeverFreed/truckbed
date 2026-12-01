/** One press of "Earlier"/"Later" in the subtitle menu. */
export const OFFSET_STEP_MS = 250;

/** The server accepts ±10 minutes. */
export const MAX_OFFSET_MS = 600_000;

export function clampOffset(ms: number): number {
  return Math.max(-MAX_OFFSET_MS, Math.min(MAX_OFFSET_MS, Math.round(ms)));
}

/** `+0.25 s`, `−1.5 s`, `0 s` (or without the sign, for step sizes). */
export function formatOffset(ms: number, signed = true): string {
  const seconds = Math.abs(ms) / 1000;
  const text = `${Number(seconds.toFixed(2))} s`;
  if (!signed || ms === 0) return text;
  return `${ms > 0 ? "+" : "\u2212"}${text}`;
}

/** Original timings are kept per cue so changing the offset never accumulates drift. */
const originalTimes = new WeakMap<TextTrackCue, { start: number; end: number }>();

/** Shift loaded WebVTT cues. Positive offsets delay captions; call again after each track load. */
export function shiftSubtitleCues(track: TextTrack, offsetMs: number): void {
  if (!track.cues || !Number.isFinite(offsetMs)) return;
  for (const cue of Array.from(track.cues)) {
    let original = originalTimes.get(cue);
    if (!original) {
      original = { start: cue.startTime, end: cue.endTime };
      originalTimes.set(cue, original);
    }
    const start = Math.max(0, original.start + offsetMs / 1000);
    const end = Math.max(0, original.end + offsetMs / 1000);
    // Keep the interval valid throughout both assignments, including big positive shifts.
    if (start > cue.endTime) {
      cue.endTime = end;
      cue.startTime = start;
    } else {
      cue.startTime = start;
      cue.endTime = end;
    }
  }
}
