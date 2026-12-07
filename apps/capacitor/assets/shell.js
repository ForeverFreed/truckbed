// @ts-check
/// <reference path="../types/shell.d.ts" />

// The Android shell's half of `window.truckbedShell` (apps/ui/src/platform/bridge.ts, bridge
// version 1). The shell injects this file at document start into pages of the chosen server
// only, so the bridge exists before the server-hosted UI's scripts run. Calls go to native code
// through the shell's Capacitor plugin (ShellPlugin.kt); the Media3 player's state and events
// come back as that plugin's `player` events.
(function () {
  if (window.truckbedShell || window.top !== window) return;

  /** What native code worked out before the page loaded (ShellPlugin.kt writes it ahead of this file). */
  const init = window.__truckbedInit;
  if (!init) return;

  /** Capacitor's script runs after this one, so the plugin is looked up at each call. */
  const plugin = () => window.Capacitor?.Plugins?.TruckBedShell;

  /**
   * @param {"player" | "toggleFullscreen" | "pipHint" | "changeServer" | "tabBar"} method
   * @param {Record<string, unknown>} [args]
   */
  function send(method, args) {
    const p = plugin();
    if (!p) return console.error(`truckbed shell: ${method} before the native bridge loaded`);
    p[method](args ?? {}).catch((/** @type {unknown} */ e) => console.error(`truckbed shell: ${method} failed`, e));
  }

  /** @param {string} method @param {Record<string, unknown>} [args] */
  const player = (method, args) => send("player", { method, args: args ?? {} });

  /** @type {NativePlayer | null} */
  let current = null;

  let subscribed = false;
  /** The native player's state and events, subscribed to with the first player. */
  function subscribe() {
    const p = plugin();
    if (subscribed || !p) return;
    subscribed = true;
    void p.addListener("player", (msg) => current?.fromNative(msg));
  }

  /** @param {string} url */
  const absolute = (url) => new URL(url, location.href).href;

  /**
   * `Player` over the shell's one Media3 player. The properties mirror the native state, which
   * arrives with every native event and a few times a second while playing.
   * @implements {Player}
   */
  class NativePlayer {
    engine = "media3";
    /** @type {"under-page"} */
    surface = "under-page";
    currentTime = 0;
    duration = 0;
    paused = true;
    ended = false;
    loading = false;
    bufferedEnd = 0;
    muted = false;
    volume = 1;
    /** @type {PlayerLevel[]} */
    levels = [];
    level = -1;
    playingLevel = -1;
    /** @type {PlayerError | null} */
    error = null;
    /** @type {PlayerStats} */
    #stats = { dropped: 0, decoded: 0 };
    /** @type {Partial<Record<PlayerEvent, Set<() => void>>>} */
    #listeners = {};
    /** Counts `load` calls, so state from a source that was since replaced is dropped. */
    #load = 0;
    /**
     * A seek is on its way to the native player or not finished there. It counts as `loading`,
     * like a media element's `seeking`: the state that arrives in between still says "playing",
     * and the wait that follows would look like the stream running out of buffer.
     */
    #seeking = false;

    constructor() {
      subscribe();
      subscribeScreen();
      current = this;
    }

    /** @param {PlayerEvent} event */
    #emit(event) {
      this.#listeners[event]?.forEach((fn) => fn());
    }

    /** @param {NativePlayerMessage} msg */
    fromNative(msg) {
      if (msg.load !== this.#load) return;
      const s = msg.state;
      this.currentTime = s.currentTime;
      this.duration = s.duration;
      this.paused = s.paused;
      this.ended = s.ended;
      if (msg.events.includes("seeked") || s.ended || s.error) this.#seeking = false;
      this.loading = s.loading || this.#seeking;
      this.bufferedEnd = s.bufferedEnd;
      this.levels = s.levels;
      this.level = s.level;
      this.playingLevel = s.playingLevel;
      this.error = s.error;
      this.#stats = s.stats;
      for (const event of msg.events) this.#emit(event);
      this.#emit("state");
    }

    /** @param {PlayerSource} source */
    load(source) {
      this.#load++;
      this.#seeking = false;
      this.error = null;
      this.ended = false;
      this.paused = false;
      this.loading = true;
      this.currentTime = source.startSec;
      this.bufferedEnd = source.startSec;
      this.levels = [];
      this.level = -1;
      this.playingLevel = -1;
      const metadata = source.metadata;
      player("load", {
        load: this.#load,
        url: absolute(source.url),
        kind: source.kind,
        startSec: source.startSec,
        hasVideo: source.hasVideo,
        volume: this.muted ? 0 : this.volume,
        // WebVTT only: the capabilities list no other subtitle format.
        subtitles: source.subtitles
          .filter((t) => (t.format ?? "vtt") === "vtt")
          .map((t) => ({ key: t.key, url: absolute(t.url), language: t.language ?? null, label: t.label })),
        title: metadata?.title ?? document.title,
        subtitle: metadata?.subtitle ?? null,
        artworkUrl: metadata?.artworkUrl ? absolute(metadata.artworkUrl) : null,
      });
      this.#emit("stream");
      this.#emit("state");
    }

    play() {
      player("play");
    }

    pause() {
      player("pause");
    }

    /** @param {number} sec */
    seek(sec) {
      this.#seeking = true;
      this.loading = true;
      this.currentTime = sec;
      this.#emit("seeking");
      this.#emit("state");
      player("seek", { sec });
    }

    /** @param {boolean} muted */
    setMuted(muted) {
      this.muted = muted;
      player("setVolume", { volume: muted ? 0 : this.volume });
      this.#emit("state");
    }

    /** @param {number} volume */
    setVolume(volume) {
      this.volume = volume;
      if (!this.muted) player("setVolume", { volume });
      this.#emit("state");
    }

    /** @param {number} index */
    setLevel(index) {
      this.level = index;
      player("setLevel", { index });
      this.#emit("stream");
    }

    /** @param {number} index */
    setLevelCap(index) {
      player("setLevelCap", { index });
    }

    /** @param {string | null} key */
    setSubtitle(key) {
      player("setSubtitle", { key });
    }

    /** @param {boolean} visible */
    setControlsVisible(visible) {
      player("setControlsVisible", { visible });
    }

    retry() {
      this.error = null;
      this.loading = true;
      this.#emit("state");
      player("retry");
    }

    stats() {
      return this.#stats;
    }

    /** @param {PlayerEvent} event @param {() => void} fn */
    on(event, fn) {
      const set = (this.#listeners[event] ??= new Set());
      set.add(fn);
      return () => void set.delete(fn);
    }

    destroy() {
      this.#load = -1;
      // Full screen is the shell's (the system bars and the rotation): it ends with the player.
      player("stop");
      if (current === this) current = null;
    }
  }

  /**
   * Full screen is native code's to decide (Screen.kt): on a phone it follows how the phone is
   * held while the player is open, and the button turns the screen. The page asks and listens.
   */
  let fullscreen = false;
  /** @type {Set<() => void>} */
  const fullscreenListeners = new Set();

  /**
   * What the page keeps clear of at each edge (`ShellBridge.safeArea`). Zero outside full
   * screen, where the shell pads the page itself; in full screen the page reaches the screen's
   * edges and native code sends the camera cutout's insets.
   * @type {SafeAreaInsets}
   */
  let insets = { top: 0, right: 0, bottom: 0, left: 0 };
  /** @type {Set<() => void>} */
  const safeAreaListeners = new Set();
  let screenSubscribed = false;
  /** Native code's insets and full screen state, subscribed to at first use. */
  function subscribeScreen() {
    const p = plugin();
    if (screenSubscribed || !p) return;
    screenSubscribed = true;
    void p.addListener("safeArea", (edges) => {
      insets = edges;
      safeAreaListeners.forEach((fn) => fn());
    });
    void p.addListener("fullscreen", ({ on }) => {
      fullscreen = on;
      fullscreenListeners.forEach((fn) => fn());
    });
  }

  /** @type {Set<(id: string) => void>} */
  const tabListeners = new Set();
  let tabsSubscribed = false;
  /** Taps on the app's tab bar (TabBar.kt), subscribed to at first use. */
  function subscribeTabs() {
    const p = plugin();
    if (tabsSubscribed || !p) return;
    tabsSubscribed = true;
    void p.addListener("tab", ({ id }) => tabListeners.forEach((fn) => fn(id)));
  }

  /** @type {ShellBridge} */
  const bridge = {
    version: 1,
    name: init.name,
    createPlayer: () => new NativePlayer(),
    // What Media3 decodes on this device, in place of what the WebView could play.
    playbackCapabilities: (detected) => ({ ...detected, ...init.capabilities }),
    // Media3 can't send the page's session cookie.
    streamToken: true,
    changeServer: () => send("changeServer"),
    pipHint: (eligible) => send("pipHint", { eligible }),
    safeArea: () => insets,
    on(event, fn) {
      if (event !== "safeArea") return () => {};
      subscribeScreen();
      safeAreaListeners.add(fn);
      return () => void safeAreaListeners.delete(fn);
    },
    // The app draws the phone tab bar below the page.
    tabBar: {
      set: (state) => send("tabBar", state ?? { tabs: null }),
      onSelect(fn) {
        subscribeTabs();
        tabListeners.add(fn);
        return () => void tabListeners.delete(fn);
      },
    },
    // The WebView has no element full screen: the shell hides the system bars and lets the
    // video fill the screen instead.
    fullscreen: {
      active: () => fullscreen,
      toggle: () => send("toggleFullscreen"),
      subscribe(fn) {
        subscribeScreen();
        fullscreenListeners.add(fn);
        return () => void fullscreenListeners.delete(fn);
      },
    },
  };
  window.truckbedShell = bridge;
})();
