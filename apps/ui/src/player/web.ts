import { shiftSubtitleCues } from "@/lib/subtitleOffset";
import { mediaSource } from "@/platform/capabilities";
import type { HlsHandle } from "./hls";
import type { Player, PlayerCast, PlayerError, PlayerEvent, PlayerSource } from "./types";

/** Video element events that change what the controls show. */
const STATE_EVENTS = [
  "timeupdate",
  "progress",
  "play",
  "pause",
  "volumechange",
  "durationchange",
  "waiting",
  "playing",
  "seeking",
  "seeked",
  "canplay",
  "loadedmetadata",
  "loadstart",
  "emptied",
  "stalled",
  "error",
  "ended",
];
/** Passed on as player events of the same name. */
const FORWARDED = ["play", "pause", "seeking", "seeked", "ended"];

/**
 * How long a video source may report no picture size after its metadata before it counts as
 * sound only. WebKit (WebKitGTK, maybe Safari) sometimes fires `loadedmetadata` a few ms before
 * the size; Chromium playing a codec it lacks never reports one.
 */
const PICTURE_WAIT_MS = 1500;

/**
 * Play HLS with the browser's own player instead of hls.js: only without Media Source
 * Extensions (older iPhones). Recent Chromium answers "maybe" for HLS but doesn't play fMP4
 * playlists reliably, and hls.js behaves the same everywhere.
 */
function prefersNativeHls(): boolean {
  if (mediaSource()) return false;
  return document.createElement("video").canPlayType("application/vnd.apple.mpegurl") !== "";
}

/**
 * The browser's player: files and native HLS straight into the video element, other HLS
 * through hls.js (fetched on first use, `./hls.ts`). Text subtitles are `<track>`s on the
 * element, styled by the page's `::cue` rules.
 */
export class WebPlayer implements Player {
  engine = "html5";
  error: PlayerError | null = null;
  playingLevel = -1;
  readonly cast?: PlayerCast;
  private hls: HlsHandle | null = null;
  private source: PlayerSource | null = null;
  private listeners = new Map<PlayerEvent, Set<() => void>>();
  /** Whether this source has played yet (a new one, e.g. after a track change, starts over). */
  private started = false;
  /** Bumped by every `load`, so a late hls.js download doesn't attach to a newer source. */
  private generation = 0;
  private tracks: HTMLTrackElement[] = [];
  private shownSubtitle: string | null = null;
  private offsetMs = 0;
  private destroyed: { time: number } | null = null;
  /** Pending "no picture" verdict for a source whose metadata came without a size. */
  private pictureTimer: number | undefined;
  private detach: () => void;

  constructor(private video: HTMLVideoElement) {
    const onEvent = (e: Event) => {
      if (e.type === "playing") this.started = true;
      else if (e.type === "loadstart" || e.type === "emptied") this.started = false;
      else if (e.type === "loadedmetadata") this.metadataLoaded();
      else if (e.type === "error" && !this.hls && this.source && video.error)
        // hls.js reports its own errors.
        this.fail(video.error.code === MediaError.MEDIA_ERR_NETWORK ? { kind: "network" } : { kind: "unsupported", detail: video.error.message || undefined });
      if (FORWARDED.includes(e.type)) this.emit(e.type as PlayerEvent);
      this.emit("state");
    };
    const applyModes = () => this.applySubtitle();
    const onResize = () => {
      if (this.pictureTimer !== undefined && video.videoWidth > 0) {
        this.clearPictureWait();
        this.becomeReady();
      }
    };
    for (const e of STATE_EVENTS) video.addEventListener(e, onEvent);
    video.addEventListener("resize", onResize);
    video.textTracks.addEventListener("addtrack", applyModes);
    this.detach = () => {
      for (const e of STATE_EVENTS) video.removeEventListener(e, onEvent);
      video.removeEventListener("resize", onResize);
      video.textTracks.removeEventListener("addtrack", applyModes);
    };
    const remote = video.remote;
    // Casting needs a plain URL: browsers refuse remote playback of MSE (hls.js) streams.
    if (remote)
      this.cast = {
        watch: (fn) => {
          if (this.source?.kind !== "file") return () => {};
          let id: number | null = null;
          let cancelled = false;
          remote
            .watchAvailability((a) => !cancelled && fn(a))
            .then((watch) => {
              if (cancelled) void remote.cancelWatchAvailability(watch).catch(() => {});
              else id = watch;
            })
            .catch(() => {}); // NotSupportedError: no casting on this device.
          return () => {
            cancelled = true;
            if (id !== null) void remote.cancelWatchAvailability(id).catch(() => {});
          };
        },
        prompt: () => void remote.prompt().catch(() => {}),
      };
  }

  load(source: PlayerSource) {
    const video = this.video;
    const generation = ++this.generation;
    this.clearPictureWait();
    this.hls?.destroy();
    this.hls = null;
    this.error = null;
    this.playingLevel = -1;
    this.source = source;
    this.setTracks(source);
    const native = source.kind === "file" || prefersNativeHls();
    this.engine = native ? "html5" : "hls.js";
    this.emit("stream");
    if (native) {
      video.src = source.url;
      return;
    }
    // A file the element played itself would go on downloading until hls.js takes it over.
    this.clearSource();
    import("./hls").then(
      ({ attachHls }) => {
        if (generation !== this.generation) return;
        this.hls = attachHls(video, source.url, source.startSec, {
          levels: () => this.emit("stream"),
          switched: (level) => {
            this.playingLevel = level;
            this.emit("stream");
          },
          error: (e) => this.fail(e),
        });
      },
      (e: unknown) => {
        if (generation === this.generation) this.fail({ kind: "network", code: "engine-missing", detail: String(e) });
      },
    );
  }

  play() {
    void this.video.play().catch(() => {});
  }
  pause() {
    this.video.pause();
  }

  get currentTime() {
    return this.destroyed ? this.destroyed.time : this.video.currentTime;
  }
  seek(sec: number) {
    this.video.currentTime = sec;
  }
  /** Only hls.js carries on after a network error; the element is done with a source it plays itself. */
  get retry() {
    return this.hls ? this.carryOn : undefined;
  }
  get duration() {
    const d = this.video.duration;
    return Number.isFinite(d) && d > 0 ? d : 0;
  }
  get paused() {
    return this.video.paused;
  }
  get ended() {
    return this.video.ended;
  }
  /**
   * Before the first frame an autoplaying video is still `paused` (it flips on start), so
   * "starting" is: autoplay pending and not enough data. A blocked autoplay (enough data,
   * still paused) isn't loading: the Play button is the cue.
   */
  get loading() {
    const v = this.video;
    if (v.error || v.ended) return false;
    if (v.seeking) return true;
    const short = v.readyState < HTMLMediaElement.HAVE_FUTURE_DATA;
    if (!v.paused) return short;
    return !this.started && v.autoplay && short;
  }
  get bufferedEnd() {
    const v = this.video;
    let end = 0;
    for (let i = 0; i < v.buffered.length; i++) {
      if (v.buffered.start(i) <= v.currentTime + 0.5) end = Math.max(end, v.buffered.end(i));
    }
    return end;
  }
  get muted() {
    return this.video.muted;
  }
  setMuted(m: boolean) {
    this.video.muted = m;
  }
  get volume() {
    return this.video.volume;
  }
  setVolume(v: number) {
    this.video.volume = v;
  }
  get levels() {
    return this.hls?.levels ?? [];
  }
  get level() {
    return !this.hls || this.hls.autoLevelEnabled ? -1 : this.hls.currentLevel;
  }
  setLevel(index: number) {
    if (!this.hls) return;
    this.hls.currentLevel = index;
    this.emit("stream");
  }
  setLevelCap(index: number) {
    if (this.hls && this.hls.autoLevelCapping !== index) this.hls.autoLevelCapping = index;
  }
  setSubtitle(key: string | null) {
    this.shownSubtitle = key;
    this.applySubtitle();
  }
  setSubtitleOffset(ms: number) {
    this.offsetMs = ms;
    for (const el of this.tracks) shiftSubtitleCues(el.track, ms);
  }

  stats() {
    const q = this.video.getVideoPlaybackQuality?.();
    return { dropped: q?.droppedVideoFrames ?? 0, decoded: q?.totalVideoFrames ?? 0 };
  }

  on(event: PlayerEvent, fn: () => void) {
    let set = this.listeners.get(event);
    if (!set) this.listeners.set(event, (set = new Set()));
    set.add(fn);
    return () => void set.delete(fn);
  }

  destroy() {
    this.destroyed = { time: this.video.currentTime };
    this.generation++;
    this.clearPictureWait();
    this.hls?.destroy();
    this.hls = null;
    this.detach();
    this.listeners.clear();
    // The element may outlive the engine: it stops loading the source and its subtitles.
    this.setTracks(null);
    this.clearSource();
  }

  private carryOn = () => {
    if (!this.hls || this.error?.kind !== "network") return;
    this.error = null;
    this.hls.startLoad();
    this.emit("state");
  };

  private emit(event: PlayerEvent) {
    this.listeners.get(event)?.forEach((fn) => fn());
  }

  private fail(error: PlayerError) {
    this.error = error;
    this.emit("error");
  }

  private metadataLoaded() {
    const source = this.source;
    if (!source) return;
    this.clearPictureWait();
    if (source.hasVideo && this.video.videoWidth === 0) {
      // Chromium may "play" a file whose video codec it lacks as audio only, but WebKit can
      // also report the size just after the metadata: give the picture a moment (`resize`).
      const generation = this.generation;
      this.pictureTimer = window.setTimeout(() => {
        this.pictureTimer = undefined;
        if (generation !== this.generation) return;
        if (this.video.videoWidth > 0) this.becomeReady();
        else this.fail({ kind: "unsupported", code: "no-picture" });
      }, PICTURE_WAIT_MS);
      return;
    }
    this.becomeReady();
  }

  private clearPictureWait() {
    if (this.pictureTimer === undefined) return;
    window.clearTimeout(this.pictureTimer);
    this.pictureTimer = undefined;
  }

  private becomeReady() {
    // hls.js seeks by itself (startPosition); files and native HLS need it here.
    if (!this.hls && this.source && this.source.startSec > 0) this.video.currentTime = this.source.startSec;
    this.emit("ready");
  }

  /** Stops the element loading a source it plays itself (a file, native HLS). hls.js clears its own when destroyed. */
  private clearSource() {
    if (!this.video.hasAttribute("src")) return;
    this.video.removeAttribute("src");
    this.video.load();
  }

  /** One `<track>` per WebVTT subtitle of the source (none: `null`), at most one showing (the browser draws no other format). */
  private setTracks(source: PlayerSource | null) {
    for (const el of this.tracks) el.remove();
    this.tracks = (source?.subtitles ?? []).filter((s) => (s.format ?? "vtt") === "vtt").map((s) => {
      const el = document.createElement("track");
      el.id = s.key;
      el.kind = "subtitles";
      el.src = s.url;
      el.label = s.label;
      if (s.language) el.srclang = s.language;
      // Subtitle timing applies to cues once the track has loaded.
      el.addEventListener("load", () => shiftSubtitleCues(el.track, this.offsetMs));
      this.video.append(el);
      return el;
    });
  }

  private applySubtitle() {
    for (const track of Array.from(this.video.textTracks)) track.mode = track.id === this.shownSubtitle ? "showing" : "disabled";
  }
}
