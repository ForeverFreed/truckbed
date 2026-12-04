// Injected by the C2 shell before the server's UI loads (Tauri initialization script). Defines
// `window.truckbedShell` (apps/ui/src/platform/bridge.ts, version 1). With C2_PLAYER=mpv-* the
// bridge's `createPlayer` returns a `Player` (apps/ui/src/player/types.ts) backed by libmpv
// through the shell's Rust commands. Throwaway spike code.
(() => {
  if (window.top !== window) return;
  const cfg = window.__C2__ || {};
  const invoke = (cmd, args) => window.__TAURI_INTERNALS__.invoke(cmd, args || {});
  const log = (line) => invoke("log", { line: String(line) }).catch(() => {});
  const abs = (u) => new URL(u, location.href).href;

  class MpvPlayer {
    constructor() {
      this.engine = "mpv";
      this.error = null;
      this.currentTime = 0;
      this.duration = 0;
      this.paused = true;
      this.ended = false;
      this.loading = false;
      this.bufferedEnd = 0;
      this.muted = false;
      this.volume = 1;
      this.levels = [];
      this.level = -1;
      this.playingLevel = -1;
      this.props = {};
      this.listeners = new Map();
      this.subs = [];
      this.subIds = new Map();
      this.wantSub = null;
      this.videoTracks = [];
      this.loaded = false;
      this.timer = setInterval(() => this.poll(), 200);
      document.documentElement.classList.add("c2-mpv");
      window.__c2player = this;
    }
    emit(e) {
      this.listeners.get(e)?.forEach((fn) => fn());
    }
    on(e, fn) {
      if (!this.listeners.has(e)) this.listeners.set(e, new Set());
      this.listeners.get(e).add(fn);
      return () => this.listeners.get(e)?.delete(fn);
    }
    load(src) {
      this.error = null;
      this.loaded = false;
      this.ended = false;
      this.loading = true;
      this.levels = [];
      this.level = -1;
      this.playingLevel = -1;
      this.subs = src.subtitles;
      this.subIds = new Map();
      this.src = src;
      this.emit("stream");
      invoke("mpv_set", { name: "pause", value: "no" }).catch(() => {});
      invoke("mpv_load", { url: abs(src.url), start: src.startSec }).catch((e) => this.fail("network", e));
    }
    fail(kind, detail) {
      this.error = { kind, detail: String(detail) };
      this.loading = false;
      this.emit("error");
      this.emit("state");
    }
    play() {
      if (this.ended) this.seek(0);
      invoke("mpv_set", { name: "pause", value: "no" });
    }
    pause() {
      invoke("mpv_set", { name: "pause", value: "yes" });
    }
    seek(sec) {
      this.currentTime = sec;
      this.loading = true;
      invoke("mpv_command", { args: ["seek", String(sec), "absolute"] });
      this.emit("seeking");
      this.emit("state");
    }
    setMuted(m) {
      invoke("mpv_set", { name: "mute", value: m ? "yes" : "no" });
    }
    setVolume(v) {
      invoke("mpv_set", { name: "volume", value: String(Math.round(v * 100)) });
    }
    setLevel(i) {
      // mpv has no ABR: every HLS variant is a video track; picking one switches in place.
      this.level = i;
      const t = this.videoTracks[i === -1 ? this.videoTracks.length - 1 : i];
      if (t) invoke("mpv_set", { name: "vid", value: String(t.id) });
      this.emit("stream");
    }
    setLevelCap() {
      // No automatic selection to cap.
    }
    setSubtitle(key) {
      this.wantSub = key;
      if (!this.loaded) return;
      if (key === null) return void invoke("mpv_set", { name: "sid", value: "no" });
      const known = this.subIds.get(key);
      if (known) return void invoke("mpv_set", { name: "sid", value: String(known) });
      const s = this.subs.find((x) => x.key === key);
      if (!s) return;
      invoke("mpv_command", { args: ["sub-add", abs(s.url), "select", s.label, s.language || ""] }).then(
        () => invoke("mpv_poll", { tracks: true }).then((r) => {
          const subs = (r.props["track-list"] || []).filter((t) => t.type === "sub");
          const last = subs[subs.length - 1];
          if (last) this.subIds.set(key, last.id);
        }),
        (e) => log(`sub-add failed: ${e}`),
      );
    }
    setSubtitleOffset(ms) {
      invoke("mpv_set", { name: "sub-delay", value: String(ms / 1000) });
    }
    stats() {
      const n = (k) => Number(this.props[k] || 0);
      return { dropped: n("frame-drop-count") + n("decoder-frame-drop-count"), decoded: n("estimated-frame-number") };
    }
    destroy() {
      clearInterval(this.timer);
      invoke("mpv_stop").catch(() => {});
      document.documentElement.classList.remove("c2-mpv");
    }
    async poll() {
      let r;
      try {
        r = await invoke("mpv_poll", { tracks: !this.loaded });
      } catch (e) {
        return;
      }
      const p = (this.props = r.props);
      const wasPaused = this.paused;
      for (const ev of r.events) {
        if (ev.event === "file-loaded") {
          this.loaded = true;
          // keep-open pauses at the end of the previous file, which can win over load()'s unpause.
          invoke("mpv_set", { name: "pause", value: "no" });
          const tracks = p["track-list"] || [];
          // HLS variants: one video track each (ffmpeg's demuxer), with the variant's bitrate.
          this.videoTracks = tracks
            .filter((t) => t.type === "video")
            .sort((a, b) => (a["hls-bitrate"] || 0) - (b["hls-bitrate"] || 0));
          this.levels =
            this.videoTracks.length > 1
              ? this.videoTracks.map((t) => ({ height: t["demux-h"] || 0, bitrate: t["hls-bitrate"] || 0 }))
              : [];
          log(`mpv file-loaded: ${tracks.length} tracks, video ${JSON.stringify(this.videoTracks.map((t) => [t.id, t["demux-w"], t["demux-h"], t["hls-bitrate"], t.codec, t.selected]))}`);
          this.emit("stream");
          this.emit("ready");
          if (this.wantSub) this.setSubtitle(this.wantSub);
        } else if (ev.event === "end-file" && ev.error) {
          this.fail("unsupported", ev.error);
        } else if (ev.event === "seek") {
          this.emit("seeking");
        } else if (ev.event === "playback-restart") {
          this.loading = false;
          this.emit("seeked");
        }
      }
      const num = (k) => (p[k] === undefined ? NaN : Number(p[k]));
      if (!Number.isNaN(num("time-pos"))) this.currentTime = num("time-pos");
      if (!Number.isNaN(num("duration"))) this.duration = num("duration");
      if (!Number.isNaN(num("demuxer-cache-time"))) this.bufferedEnd = num("demuxer-cache-time");
      this.paused = p.pause === "yes";
      this.muted = p.mute === "yes";
      if (!Number.isNaN(num("volume"))) this.volume = num("volume") / 100;
      const ended = p["eof-reached"] === "yes";
      this.loading = !this.error && this.src !== undefined && (!this.loaded || p["paused-for-cache"] === "yes" || p.seeking === "yes");
      if (this.videoTracks.length > 1) {
        const i = this.videoTracks.findIndex((t) => String(t.id) === p.vid);
        if (i !== this.playingLevel) {
          this.playingLevel = i;
          this.emit("stream");
        }
      }
      if (wasPaused !== this.paused) this.emit(this.paused ? "pause" : "play");
      if (ended && !this.ended) {
        this.ended = true;
        this.emit("ended");
      } else if (!ended) this.ended = false;
      this.emit("state");
    }
  }

  const mpv = typeof cfg.player === "string" && cfg.player.startsWith("mpv");

  // WebKitGTK workaround (prototype of a UI fix, see README): with MSE, WebKitGTK sometimes fires
  // `loadedmetadata` while videoWidth is still 0 and only reports the size a few ms later
  // (`resize`). The web player's "no picture" check runs on `loadedmetadata`, so that race
  // turns into a needless server transcode or a "can't play" error. Hold `loadedmetadata`
  // listeners on <video> until the first non-zero `resize` (max 1 s).
  if (!mpv && cfg.shim) {
    const add = EventTarget.prototype.addEventListener;
    const remove = EventTarget.prototype.removeEventListener;
    const wrapped = new WeakMap();
    HTMLVideoElement.prototype.addEventListener = function (type, fn, opts) {
      if (type !== "loadedmetadata" || typeof fn !== "function") return add.call(this, type, fn, opts);
      let w = wrapped.get(fn);
      if (!w) {
        w = function (e) {
          const v = this;
          if (v.videoWidth > 0) return fn.call(v, e);
          let done = false;
          const onResize = () => v.videoWidth > 0 && go();
          const go = () => {
            if (done) return;
            done = true;
            remove.call(v, "resize", onResize);
            log(`shim: held loadedmetadata until ${v.videoWidth}x${v.videoHeight}`);
            fn.call(v, e);
          };
          add.call(v, "resize", onResize);
          setTimeout(go, 1000);
        };
        wrapped.set(fn, w);
      }
      return add.call(this, type, w, opts);
    };
    HTMLVideoElement.prototype.removeEventListener = function (type, fn, opts) {
      return remove.call(this, type, (type === "loadedmetadata" && wrapped.get(fn)) || fn, opts);
    };
  }
  const fsListeners = new Set();
  const bridge = {
    version: 1,
    name: "linux-desktop",
    // The Tauri window goes full screen (the element's own full screen would only fill the webview).
    fullscreen: {
      state: false,
      active() {
        return this.state;
      },
      toggle() {
        this.state = !this.state;
        invoke("set_fullscreen", { on: this.state }).then(() => fsListeners.forEach((fn) => fn()));
      },
      subscribe(fn) {
        fsListeners.add(fn);
        return () => fsListeners.delete(fn);
      },
    },
  };
  if (mpv) {
    bridge.createPlayer = () => new MpvPlayer();
    // ffprobe codec names, which is what the server's decision compares against.
    bridge.playbackCapabilities = () => ({
      containers: ["mp4", "mkv", "webm", "avi", "ts", "other"],
      videoCodecs: ["h264", "hevc", "av1", "vp9", "vp8", "mpeg4", "mpeg2video", "vc1"],
      audioCodecs: ["aac", "mp3", "opus", "flac", "ac3", "eac3", "truehd", "dts", "vorbis", "pcm_s16le", "pcm_s24le"],
      hls: true,
      // mpv tone-maps HDR itself (gpu-next); the server needn't.
      hdr: true,
      maxHeight: null,
      maxBitrate: null,
      maxAudioChannels: 8,
    });
    // Let mpv's picture (under the page in embed mode) show through the player screen.
    const css = document.createElement("style");
    css.textContent =
      "html.c2-mpv, html.c2-mpv body, html.c2-mpv #root, html.c2-mpv #root > *, html.c2-mpv [class*='player'], html.c2-mpv [class*='Player'], html.c2-mpv video { background: transparent !important; }";
    document.addEventListener("DOMContentLoaded", () => document.head.appendChild(css));
  }
  window.truckbedShell = bridge;
})();
