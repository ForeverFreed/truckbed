/**
 * The player engine behind the player screen (PLAN.md Track C0). `routes/Player.tsx` and
 * `PlayerControls` talk only to this; the engine is the browser's video element with hls.js
 * (`./web.ts`), or a native player a shell provides (Media3, AVPlayer, Tizen AVPlay, webOS
 * video, mpv) through `ShellBridge.createPlayer`. Shaped like a small media element, so a
 * native bridge maps onto it directly: read-only properties give the current state, methods
 * act, and events say when to read again. (Methods rather than setters: a bridge forwards
 * calls naturally, and React Compiler treats state objects as immutable.)
 */
export interface Player {
  /** Which engine is playing, for the playback info overlay ("html5", "hls.js", a shell's name). */
  readonly engine: string;
  /** Start a new source (replacing the current one) at `startSec`. */
  load(source: PlayerSource): void;
  play(): void;
  pause(): void;
  /** Seconds. */
  readonly currentTime: number;
  seek(sec: number): void;
  /** Seconds; 0 while unknown. */
  readonly duration: number;
  readonly paused: boolean;
  readonly ended: boolean;
  /** Waiting for picture: starting up, after a seek, or out of buffer while playing. */
  readonly loading: boolean;
  /** End (seconds) of the buffered stretch the playhead is in. */
  readonly bufferedEnd: number;
  readonly muted: boolean;
  setMuted(muted: boolean): void;
  /** 0 to 1. */
  readonly volume: number;
  setVolume(volume: number): void;
  /** Renditions of an adaptive stream, lowest bitrate first; empty for a single one. */
  readonly levels: readonly PlayerLevel[];
  /** The rendition picked by the viewer, or -1 for automatic. */
  readonly level: number;
  /** Pick a rendition (-1: automatic), switching in place on the same timeline. */
  setLevel(index: number): void;
  /** The rendition playing now (-1 while unknown). */
  readonly playingLevel: number;
  /** Highest rendition automatic selection may pick, or -1 for no cap. */
  setLevelCap(index: number): void;
  /** Show a text subtitle (a key from the source's `subtitles`), or none. */
  setSubtitle(key: string | null): void;
  /** Text subtitle timing, positive = later. */
  setSubtitleOffset(ms: number): void;
  /** Set when an `error` event fired; cleared by `load`. */
  readonly error: PlayerError | null;
  /** Frames decoded and dropped so far, for the playback info overlay. */
  stats(): { dropped: number; decoded: number };
  /** Sending the stream to another screen, where the engine can (the browser's Remote Playback for plain files). */
  readonly cast?: PlayerCast;
  /** Subscribe; returns the unsubscribe. */
  on(event: PlayerEvent, fn: () => void): () => void;
  /** Stop and release the engine. State reads keep their last values. */
  destroy(): void;
}

/**
 * - `state`: anything the controls show changed (time, buffer, play/pause, volume, duration, loading);
 * - `play`, `pause`, `seeking`, `seeked`, `ended`: as on a media element;
 * - `ready`: the source's metadata loaded and the start position is applied;
 * - `stream`: `engine`, `levels`, `level` or `playingLevel` changed (also on every `load`);
 * - `error`: playback stopped, see `error`.
 */
export type PlayerEvent = "state" | "play" | "pause" | "seeking" | "seeked" | "ended" | "ready" | "stream" | "error";

export type PlayerSource = {
  url: string;
  /** `file`: a file the engine plays as is; `hls`: an HLS master playlist. */
  kind: "file" | "hls";
  startSec: number;
  /** The file has a picture: an engine that decodes only its audio fails with `no-picture`. */
  hasVideo: boolean;
  /** Text subtitles as WebVTT, for engines that draw them (keys match `subtitle`). */
  subtitles: { key: string; url: string; language?: string; label: string }[];
};

export type PlayerLevel = { height: number; bitrate: number };

export type PlayerError = {
  kind: "network" | "unsupported";
  /** `no-picture`: the engine plays the sound but can't decode the video. */
  code?: "no-picture";
  /** Technical detail, shown behind "Details". */
  detail?: string;
};

export type PlayerCast = {
  /** Calls `fn` with whether a cast target is available for the current source; returns the unsubscribe. */
  watch(fn: (available: boolean) => void): () => void;
  prompt(): void;
};
