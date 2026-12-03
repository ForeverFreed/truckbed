/**
 * Notices a stream that keeps running out of buffer. The player screen watches streams with nothing
 * to switch down to (the original file, or a single rendition) while Auto is on, and moves to a
 * stream with lower renditions when this says so (docs/decisions.md, "Quality switching works like
 * YouTube's").
 *
 * Pure: the caller feeds in the engine's state and the time.
 */

/** One stall this long is too much. */
export const STALL_LONG_MS = 3000;
/** So are this many stalls starting within `STALL_WINDOW_MS`, however short. */
export const STALL_REPEATS = 2;
export const STALL_WINDOW_MS = 60_000;

export class StallWatch {
  /** Played since the start: waiting for the first picture isn't a stall. */
  private started = false;
  /** Waiting after a seek isn't a stall either, until the picture is back. */
  private seeking = false;
  private stallSince: number | null = null;
  private starts: number[] = [];

  /** The viewer seeked. */
  seek() {
    this.seeking = true;
    this.stallSince = null;
  }

  /** The engine's state changed. True when playback has stalled too much. */
  update(state: { loading: boolean; paused: boolean }, now: number): boolean {
    if (!state.loading) {
      this.seeking = false;
      this.stallSince = null;
      if (!state.paused) this.started = true;
      return false;
    }
    if (!this.started || this.seeking || state.paused) return false;
    if (this.stallSince === null) {
      this.stallSince = now;
      this.starts = this.starts.filter((t) => now - t < STALL_WINDOW_MS);
      this.starts.push(now);
      if (this.starts.length >= STALL_REPEATS) return true;
    }
    return this.tick(now);
  }

  /** Call now and then during a stall: true once it has lasted too long. */
  tick(now: number): boolean {
    return this.stallSince !== null && now - this.stallSince >= STALL_LONG_MS;
  }
}
