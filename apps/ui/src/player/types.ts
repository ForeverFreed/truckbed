/**
 * The player engine behind the player screen (docs/decisions.md, "Player and Platform interfaces").
 * `routes/Player.tsx` and `PlayerControls` talk only to this; the engine is the browser's video
 * element with hls.js (`./web.ts`), or a native player a shell provides (Media3, AVPlayer, Tizen
 * AVPlay, webOS video, mpv) through `ShellBridge.createPlayer`. Shaped like a small media element,
 * so a native bridge maps onto it directly: read-only properties give the current state, methods
 * act, and events say when to read again. (Methods rather than setters: a bridge forwards calls
 * naturally, and React Compiler treats state objects as immutable.)
 *
 * Members marked optional may be left out by a native engine; the player screen then does
 * without (see each). A shell's engine is created once per player screen and destroyed when
 * the screen closes; every playback start or restart (track, quality, burn-in, capability
 * change, Retry) is a new `load`.
 */
export interface Player {
  /** Which engine is playing, for the playback info overlay ("html5", "hls.js", a shell's name). */
  readonly engine: string;
  /**
   * Where the picture is drawn. `page` (the default): in the page, e.g. the `<video>` element.
   * `under-page`: a native surface below a transparent WebView; the player screen then hides
   * its `<video>`, drops its own background and sets `data-player-surface="under-page"` on
   * `<html>` while it's open, so the document and body backgrounds go transparent too. Read
   * once, when the screen creates the engine.
   */
  readonly surface?: "page" | "under-page";
  /**
   * Start a new source (replacing the current one) at `startSec`. With
   * `ShellBridge.streamToken`, `url` and the subtitle URLs already carry `st=`.
   */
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
  /**
   * Show a subtitle the engine draws (a key from the source's `subtitles`), or none. Burned-in
   * subtitles are part of the picture and never come through here.
   */
  setSubtitle(key: string | null): void;
  /**
   * Timing of the subtitle the engine draws, positive = later. Optional: without it the player
   * screen hides the timing controls for engine-drawn subtitles (burned-in ones are re-timed
   * by the server either way).
   */
  setSubtitleOffset?(ms: number): void;
  /**
   * The player screen's controls appeared (`true`) or faded out when idle. Called once at the
   * start and on every change, so an engine drawing its own subtitles can lift them clear of
   * the controls. Optional.
   */
  setControlsVisible?(visible: boolean): void;
  /** Set when an `error` event fired; cleared by `load` (and by `retry`). */
  readonly error: PlayerError | null;
  /**
   * After a `network` error: carry on loading the same source, keeping what's buffered, so a
   * short outage passes unnoticed while the buffer plays. Fails with another `error` event.
   * Optional, and an engine may have it for some sources only: without it at the error, the
   * engine is taken to have stopped there, so the player screen starts the source again
   * straight away.
   */
  retry?(): void;
  /**
   * Frames decoded and dropped so far, for the playback info overlay. `videoDecoder`: the
   * decoder drawing the picture, where the engine knows it (a native player's codec name, and
   * whether it runs on the device's video hardware).
   */
  stats(): PlayerStats;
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
  /**
   * Subtitles the engine draws (keys match `setSubtitle`). WebVTT unless `format` says
   * otherwise: `ass` and `pgs` tracks come only to engines whose `playbackCapabilities` list
   * them in `subtitleFormats` (the original `.ass` / `.sup` file). An engine skips formats it
   * doesn't know.
   */
  subtitles: PlayerSubtitle[];
  /**
   * What's playing, for the lock screen and media notification. `artworkUrl` is absolute but
   * needs the page's session cookie (it's not covered by a stream token), so a shell fetches it
   * through the page or its cookie store.
   */
  metadata?: PlayerMetadata;
};

export type PlayerSubtitle = {
  key: string;
  url: string;
  /** Absent: `vtt`. */
  format?: "vtt" | "ass" | "pgs";
  language?: string;
  label: string;
};

export type PlayerMetadata = {
  /** The movie's or episode's own title. */
  title: string;
  /** The series and episode number for an episode ("Series · Season 1 · Episode 2"), the year for a movie. */
  subtitle?: string;
  artworkUrl?: string;
};

export type PlayerLevel = { height: number; bitrate: number };

export type PlayerStats = { dropped: number; decoded: number; videoDecoder?: { name: string; hardware?: boolean } | null };

export type PlayerError = {
  kind: "network" | "unsupported";
  /**
   * `no-picture`: the engine plays the sound but can't decode the video. `engine-missing`: the
   * engine's own code couldn't be loaded, so only a reload of the page helps.
   */
  code?: "no-picture" | "engine-missing";
  /** Technical detail, shown behind "Details". */
  detail?: string;
};

export type PlayerCast = {
  /** Calls `fn` with whether a cast target is available for the current source; returns the unsubscribe. */
  watch(fn: (available: boolean) => void): () => void;
  prompt(): void;
};
