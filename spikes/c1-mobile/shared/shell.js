// C1 spike: the `window.truckbedShell` bridge (apps/ui/src/platform/bridge.ts, version 1) for an
// Android shell whose player is native Media3. Injected at document start by the shell (Tauri:
// plugin js_init_script; Capacitor: WebViewCompat.addDocumentStartJavaScript), so it exists
// before the server-hosted UI's scripts run. Calls go to native through the framework's own
// plugin IPC; native state/events come back through window.__truckbedNative.emit (evaluateJavascript).
(function () {
  if (window.truckbedShell || window.top !== window) return;
  var NAME = window.__truckbedShellName || "android-shell";
  var injectedAt = { readyState: document.readyState, scripts: document.scripts.length, perf: performance.now() };

  function transport() {
    var t = window.__TAURI_INTERNALS__;
    if (t && t.invoke) return function (p) { return t.invoke("plugin:truckbed|call", p); };
    var c = window.Capacitor && window.Capacitor.Plugins && window.Capacitor.Plugins.TruckBedShell;
    if (c) return function (p) { return c.call(p); };
    return null;
  }
  // The framework's IPC may be injected after this script (Capacitor's is): wait for it briefly.
  function native(method, args) {
    var payload = { method: method, args: args || {} };
    return new Promise(function (resolve, reject) {
      var tries = 0;
      (function attempt() {
        var send = transport();
        if (send) return send(payload).then(resolve, reject);
        if (++tries > 150) return reject(new Error("truckbed shell: no native transport"));
        setTimeout(attempt, 20);
      })();
    });
  }
  function send(method, args) {
    native(method, args).catch(function (e) {
      console.error("truckbed shell: " + method + " failed", e);
    });
  }

  var current = null;
  window.__truckbedNative = {
    emit: function (msg) {
      if (current) current._native(msg);
    },
    // Native Back: lets the page say whether it handled Back (unused by the UI today).
    injectedAt: injectedAt,
  };

  // Native video is drawn behind the WebView: the player screen and its ancestors must be see-through.
  function seeThrough(video) {
    var saved = [];
    for (var el = video; el; el = el.parentElement) {
      saved.push([el, el.style.background]);
      el.style.background = "transparent";
    }
    // Android WebView paints a grey default poster on an empty <video> (Capacitor shows it; wry
    // supplies a blank one): keep the element (its clicks toggle play) but don't draw it.
    var opacity = video.style.opacity;
    video.style.opacity = "0";
    return function () {
      video.style.opacity = opacity;
      saved.forEach(function (s) {
        s[0].style.background = s[1];
      });
    };
  }

  function NativePlayer(video) {
    this.engine = "media3";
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
    this.error = null;
    this._stats = { dropped: 0, decoded: 0 };
    this._listeners = {};
    this._restore = seeThrough(video);
    current = this;
  }
  NativePlayer.prototype = {
    _emit: function (e) {
      var set = this._listeners[e];
      if (set) set.slice().forEach(function (fn) { fn(); });
    },
    _native: function (msg) {
      var s = msg.state || {};
      var self = this;
      ["currentTime", "duration", "paused", "ended", "loading", "bufferedEnd", "levels", "level", "playingLevel"].forEach(function (k) {
        if (k in s) self[k] = s[k];
      });
      if ("error" in s) this.error = s.error;
      if (s.stats) this._stats = s.stats;
      (msg.events || []).forEach(function (e) { self._emit(e); });
      this._emit("state");
    },
    load: function (src) {
      this.error = null;
      this.ended = false;
      this.loading = true;
      this.currentTime = src.startSec;
      this.levels = [];
      this.level = -1;
      this.playingLevel = -1;
      var abs = function (u) { return new URL(u, location.href).href; };
      send("load", {
        url: abs(src.url),
        kind: src.kind,
        startSec: src.startSec,
        hasVideo: src.hasVideo,
        // Not in PlayerSource (bridge proposal): the notification/lock screen needs a title.
        title: document.title,
        subtitles: src.subtitles.map(function (t) {
          return { key: t.key, url: abs(t.url), language: t.language || null, label: t.label };
        }),
      });
      this._emit("stream");
      this._emit("state");
    },
    play: function () { send("play"); },
    pause: function () { send("pause"); },
    seek: function (sec) {
      this.currentTime = sec;
      this._emit("seeking");
      this._emit("state");
      send("seek", { sec: sec });
    },
    setMuted: function (m) { this.muted = m; send("setVolume", { volume: m ? 0 : this.volume }); this._emit("state"); },
    setVolume: function (v) { this.volume = v; if (!this.muted) send("setVolume", { volume: v }); this._emit("state"); },
    setLevel: function (i) { this.level = i; send("setLevel", { index: i }); this._emit("stream"); },
    setLevelCap: function (i) { send("setLevelCap", { index: i }); },
    setSubtitle: function (key) { send("setSubtitle", { key: key }); },
    setSubtitleOffset: function (ms) {
      // Media3 has no cue offset for side-loaded WebVTT; a real shell would re-time cues itself.
      if (ms) console.warn("truckbed shell: subtitle offset not supported by the Media3 spike", ms);
    },
    stats: function () { return this._stats; },
    on: function (e, fn) {
      var set = (this._listeners[e] = this._listeners[e] || []);
      set.push(fn);
      return function () {
        var i = set.indexOf(fn);
        if (i >= 0) set.splice(i, 1);
      };
    },
    destroy: function () {
      send("destroy");
      this._restore();
      if (current === this) current = null;
    },
  };

  window.truckbedShell = {
    version: 1,
    name: NAME,
    createPlayer: function (video) { return new NativePlayer(video); },
    // MediaCodecList, computed natively and injected before this script (window.__truckbedCaps).
    playbackCapabilities: function () { return window.__truckbedCaps && window.__truckbedCaps.capabilities; },
  };

  // Evidence for the spike: when the shell was injected, and when the UI became usable.
  send("mark", { name: "shell-injected", href: location.href, injectedAt: injectedAt });
  if (location.protocol.indexOf("http") === 0) {
    var obs = new MutationObserver(function () {
      var ready = document.querySelector("input[type=password]") || document.querySelector("main a[href]");
      if (!ready) return;
      obs.disconnect();
      send("mark", {
        name: "ui-interactive",
        href: location.href,
        perf: Math.round(performance.now()),
        what: ready.tagName,
        uiSawShell: !!(window.truckbedShell && window.truckbedShell.name === NAME),
      });
    });
    obs.observe(document, { childList: true, subtree: true });
  }
})();
