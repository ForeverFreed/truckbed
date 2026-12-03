// C2 test harness, injected after shell.js when C2_HARNESS points at a plan (JSON). Drives the
// real server UI: sign-in form, home, an item page, then the player screen for every clip in
// the plan, measuring each and logging one JSON line per clip through the shell. Throwaway.
(() => {
  if (window.top !== window || !/^https?:/.test(location.protocol)) return;
  const plan = window.__C2__.harness;
  const cfg = window.__C2__;
  const invoke = (cmd, args) => window.__TAURI_INTERNALS__.invoke(cmd, args || {});
  const log = (line) => invoke("log", { line: typeof line === "string" ? line : JSON.stringify(line) }).catch(() => {});
  const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
  const waitFor = async (fn, ms) => {
    const end = performance.now() + ms;
    while (performance.now() < end) {
      try {
        const v = fn();
        if (v) return v;
      } catch (e) {}
      await sleep(100);
    }
    return null;
  };
  const KEY = "c2-harness";
  const st = JSON.parse(sessionStorage.getItem(KEY) || '{"i":-1}');
  const save = () => sessionStorage.setItem(KEY, JSON.stringify(st));
  const item = st.i >= 0 ? plan.items[st.i] : null;

  // Record what the UI asks the server for (capabilities) and what it decides; optionally
  // force a transcode (ABR ladder). openapi-fetch passes a Request object.
  window.__c2pb = [];
  const origFetch = window.fetch;
  window.fetch = async function (input, init) {
    const req = input instanceof Request ? input : null;
    const url = req ? req.url : String(input);
    const method = (req ? req.method : init?.method) || "GET";
    if (method === "POST" && /\/api\/v1\/items\/\d+\/playback$/.test(url)) {
      const body = req ? await req.clone().json() : JSON.parse(init.body);
      if (item?.force) body.forceTranscode = true;
      if (item?.caps) Object.assign(body.capabilities, item.caps);
      const res = await origFetch(url, { method: "POST", headers: req ? req.headers : init.headers, body: JSON.stringify(body), credentials: "include" });
      res.clone().json().then((j) => window.__c2pb.push({ req: body, res: j }));
      return res;
    }
    return origFetch.call(this, input, init);
  };

  // Diagnostics: what hls.js asks MSE for, MSE/element errors, and console errors.
  window.__c2diag = [];
  const diag = (s) => {
    window.__c2diag.push(s);
    log("DIAG " + s);
  };
  if (window.MediaSource) {
    const add = MediaSource.prototype.addSourceBuffer;
    MediaSource.prototype.addSourceBuffer = function (mime) {
      try {
        const sb = add.call(this, mime);
        diag(`addSourceBuffer ${mime}`);
        sb.addEventListener("error", () => diag(`SourceBuffer error (${mime})`));
        return sb;
      } catch (e) {
        diag(`addSourceBuffer ${mime} threw ${e}`);
        throw e;
      }
    };
  }
  if (plan.sbTrace && window.SourceBuffer) {
    // Bug-3 recheck: every append/remove on the video SourceBuffer and its buffered ranges after.
    const rng = (b) => [...Array(b.length).keys()].map((i) => b.start(i).toFixed(2) + "-" + b.end(i).toFixed(2)).join(",");
    const push = (s) => window.__c2hlsEv && window.__c2hlsEv.push({ at: performance.now(), s: "SB " + s });
    const isVideo = (sb) => sb.__c2mime && sb.__c2mime.startsWith("video");
    const origAdd = MediaSource.prototype.addSourceBuffer;
    MediaSource.prototype.addSourceBuffer = function (mime) {
      const sb = origAdd.call(this, mime);
      sb.__c2mime = mime;
      sb.addEventListener("updateend", () => isVideo(sb) && push(`updateend ${sb.__c2op} -> ${rng(sb.buffered)}`));
      return sb;
    };
    const ap = SourceBuffer.prototype.appendBuffer;
    SourceBuffer.prototype.appendBuffer = function (data) {
      this.__c2op = `append ${data.byteLength}B`;
      if (isVideo(this)) push(`append ${data.byteLength}B tsOffset=${this.timestampOffset} before=${rng(this.buffered)}`);
      return ap.call(this, data);
    };
    const rm = SourceBuffer.prototype.remove;
    SourceBuffer.prototype.remove = function (a, b) {
      this.__c2op = `remove ${(+a).toFixed(2)}-${b === Infinity ? "inf" : (+b).toFixed(2)}`;
      if (isVideo(this)) push(`remove ${(+a).toFixed(2)}-${b === Infinity ? "inf" : (+b).toFixed(2)} before=${rng(this.buffered)}`);
      return rm.call(this, a, b);
    };
  }
  document.addEventListener("error", (e) => e.target instanceof HTMLMediaElement && diag(`media error ${e.target.error?.code} ${e.target.error?.message}`), true);
  for (const k of ["loadedmetadata", "resize", "emptied"])
    document.addEventListener(k, (e) => e.target instanceof HTMLVideoElement && diag(`${k} ${e.target.videoWidth}x${e.target.videoHeight} @${Math.round(performance.now())}ms`), true);
  for (const k of ["error", "warn"]) {
    const orig = console[k];
    console[k] = (...a) => {
      diag(`console.${k} ${a.map((x) => (x instanceof Error ? x.message : typeof x === "object" ? JSON.stringify(x)?.slice(0, 300) : String(x))).join(" ")}`);
      orig.apply(console, a);
    };
  }

  const shot = (name) => invoke("snapshot", { name }).catch((e) => log(`snapshot ${name} failed: ${e}`));
  const stats = () => invoke("proc_stats");
  function diffStats(a, b, secs) {
    const by = {};
    const prev = new Map(a.procs.map((p) => [p.pid, p]));
    for (const p of b.procs) {
      const g = (by[p.comm] ||= { cpu: 0, pssMb: 0, gpuMs: {} });
      const q = prev.get(p.pid);
      g.cpu += (((p.ticks - (q ? q.ticks : 0)) / b.clkTck) * 100) / secs;
      g.pssMb += p.pssKb / 1024;
      for (const [k, v] of Object.entries(p.gpuNs)) g.gpuMs[k] = (g.gpuMs[k] || 0) + (v - ((q && q.gpuNs[k]) || 0)) / 1e6;
    }
    let cpu = 0;
    let pss = 0;
    for (const g of Object.values(by)) {
      g.cpu = Math.round(g.cpu);
      g.pssMb = Math.round(g.pssMb);
      cpu += g.cpu;
      pss += g.pssMb;
      for (const k of Object.keys(g.gpuMs)) g.gpuMs[k] = Math.round(g.gpuMs[k]);
    }
    return { cpuPct: cpu, pssMb: pss, gpuBusy: b.gpuBusy, byProcess: by };
  }

  // Native React inputs need the prototype setter plus an input event.
  function type(el, value) {
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value").set.call(el, value);
    el.dispatchEvent(new Event("input", { bubbles: true }));
  }

  function probe() {
    const v = document.createElement("video");
    const MS = window.MediaSource;
    const types = {
      h264: 'video/mp4; codecs="avc1.640028"',
      hevc_hvc1: 'video/mp4; codecs="hvc1.1.6.L120.90"',
      hevc_hev1: 'video/mp4; codecs="hev1.1.6.L120.90"',
      hevc10_hdr: 'video/mp4; codecs="hvc1.2.4.L153.B0"',
      av1: 'video/mp4; codecs="av01.0.08M.08"',
      av1_10bit: 'video/mp4; codecs="av01.0.13M.10"',
      vp9_webm: 'video/webm; codecs="vp9"',
      vp9_mp4: 'video/mp4; codecs="vp09.00.10.08"',
      aac: 'audio/mp4; codecs="mp4a.40.2"',
      mp3: "audio/mpeg",
      opus_mp4: 'audio/mp4; codecs="opus"',
      flac_mp4: 'audio/mp4; codecs="flac"',
      ac3: 'audio/mp4; codecs="ac-3"',
      eac3: 'audio/mp4; codecs="ec-3"',
      truehd_mp4: 'audio/mp4; codecs="mlpa"',
      dts_mp4: 'audio/mp4; codecs="dtsc"',
      opus_webm: 'audio/webm; codecs="opus"',
      hls: "application/vnd.apple.mpegurl",
      mkv: "video/x-matroska",
      webm: "video/webm",
      mp4: "video/mp4",
    };
    const out = {};
    for (const [k, t] of Object.entries(types)) out[k] = { mse: MS ? MS.isTypeSupported(t) : null, canPlay: v.canPlayType(t) };
    return {
      changeType: Boolean(window.SourceBuffer && SourceBuffer.prototype.changeType),
      managedMediaSource: Boolean(window.ManagedMediaSource),
      ua: navigator.userAgent,
      mse: Boolean(MS),
      hdrDisplay: matchMedia("(dynamic-range: high)").matches,
      screen: [screen.width, screen.height, devicePixelRatio],
      types: out,
    };
  }

  const adapter = () => {
    const p = window.__c2player;
    if (p)
      return {
        time: () => p.currentTime,
        duration: () => p.duration,
        seek: (s) => p.seek(s),
        q: () => p.stats(),
        height: () => Number(p.props.height || 0),
        err: () => (p.error ? JSON.stringify(p.error) : null),
        extra: () => ({
          hwdec: p.props["hwdec-current"],
          vo: p.props["current-vo"],
          ao: p.props["current-ao"],
          codec: p.props["video-codec"],
          audio: p.props["audio-codec-name"],
          channels: p.props["audio-params/channel-count"],
          avsync: p.props.avsync,
          pix: p.props["video-params/pixelformat"],
          gamma: p.props["video-params/gamma"],
          prim: p.props["video-params/primaries"],
        }),
      };
    const v = document.querySelector("video");
    return {
      time: () => v.currentTime,
      duration: () => v.duration,
      seek: (s) => (v.currentTime = s),
      q: () => {
        const x = v.getVideoPlaybackQuality ? v.getVideoPlaybackQuality() : {};
        return { dropped: x.droppedVideoFrames, decoded: x.totalVideoFrames };
      },
      height: () => v.videoHeight,
      err: () => (v.error ? `${v.error.code} ${v.error.message}` : null),
      extra: () => ({ src: v.currentSrc.slice(0, 40), audioTracks: v.audioTracks?.length, webkitAudio: v.webkitAudioDecodedByteCount, webkitVideo: v.webkitVideoDecodedByteCount }),
    };
  };
  const uiError = () => {
    const el = document.querySelector('[role="alertdialog"], [role="alert"]');
    return el && el.innerText.trim() ? el.innerText.trim().slice(0, 200) : null;
  };

  // Bug-3 recheck: every hls.js event of interest, from whichever Hls instance the page makes
  // (the player screen's included). The chunk is one ES module, so a throwaway instance gives
  // the shared prototype; `trigger` is how hls.js's components emit everything.
  window.__c2hlsEv = [];
  const HLS_EVENTS = new Set(["hlsError", "hlsBufferFlushing", "hlsBufferFlushed", "hlsLevelSwitching", "hlsLevelSwitched", "hlsFragBuffered", "hlsMediaAttached"]);
  async function hookHls() {
    if (!plan.hlsChunk || window.__c2hooked) return;
    window.__c2hooked = true;
    const { attachHls } = await import(new URL(plan.hlsChunk, location.href).href);
    const dummy = attachHls(document.createElement("video"), "data:application/vnd.apple.mpegurl,%23EXTM3U", 0, { switched() {}, levels() {}, error() {} });
    const proto = Object.getPrototypeOf(dummy);
    dummy.destroy();
    const orig = proto.trigger;
    proto.trigger = function (event, data) {
      if (this !== dummy && HLS_EVENTS.has(event)) {
        window.__c2hls = this;
        const d = data || {};
        let s = event.replace(/^hls/, "");
        if (event === "hlsError") s += ` ${d.details} fatal=${d.fatal}${d.error ? " " + String(d.error.message).slice(0, 80) : ""}`;
        else if (event === "hlsBufferFlushing") s += ` ${d.type} ${(+d.startOffset).toFixed(1)}-${d.endOffset === Infinity ? "inf" : (+d.endOffset).toFixed(1)}`;
        else if (event === "hlsFragBuffered") s += ` ${d.frag?.type} sn=${d.frag?.sn} L${d.frag?.level} ${(+d.frag?.start).toFixed(1)}+${(+d.frag?.duration).toFixed(1)}`;
        else if (event === "hlsLevelSwitching" || event === "hlsLevelSwitched") s += ` L${d.level}`;
        const v = document.querySelector("video");
        window.__c2hlsEv.push({ at: performance.now(), s: v ? `${s} [t=${v.currentTime.toFixed(2)} b=${bufStr(v)}]` : s });
      }
      return orig.call(this, event, data);
    };
  }
  const bufStr = (v) => [...Array(v.buffered.length).keys()].map((i) => v.buffered.start(i).toFixed(1) + "-" + v.buffered.end(i).toFixed(1)).join(",");

  /**
   * One quality switch, measured: playhead before/after, forward jumps (media time running ahead
   * of wall time), picture freeze (playhead advancing while the decoded-frame count stands still),
   * time until the new height shows and frames flow again, video element and hls.js events.
   */
  async function measureSwitch(v, doSwitch, want, watchSecs) {
    const ev = [];
    const h = (e) => ev.push({ at: performance.now(), s: `${e.type} t=${v.currentTime.toFixed(2)} rs=${v.readyState}` });
    const kinds = ["seeking", "seeked", "waiting", "playing", "stalled", "pause", "emptied", "resize"];
    for (const k of kinds) v.addEventListener(k, h);
    const q = () => (v.getVideoPlaybackQuality ? v.getVideoPlaybackQuality().totalVideoFrames : 0);
    const r = { tBefore: +v.currentTime.toFixed(2), hBefore: v.videoHeight, bufBefore: bufStr(v) };
    const hlsEv0 = window.__c2hlsEv.length;
    window.__c2clickAt = null;
    let label = await doSwitch();
    const c = window.__c2clickAt || performance.now();
    if (window.__c2clickAt) r.tAtClick = +window.__c2clickT.toFixed(2);
    if (label && typeof label === "object") {
      want = label.want;
      label = label.label;
    }
    r.label = label;
    r.tClick = +v.currentTime.toFixed(2);
    const samples = [];
    while (performance.now() - c < watchSecs * 1000) {
      samples.push({ ms: Math.round(performance.now() - c), t: v.currentTime, h: v.videoHeight, dec: q(), rs: v.readyState, sk: v.seeking });
      await sleep(100);
    }
    for (const k of kinds) v.removeEventListener(k, h);
    r.tAfter = +v.currentTime.toFixed(2);
    r.hAfter = v.videoHeight;
    r.bufAfter = bufStr(v);
    // Forward jump: largest media-time advance beyond wall time between samples.
    let jump = 0;
    let jumpAt = null;
    for (let i = 1; i < samples.length; i++) {
      const dj = samples[i].t - samples[i - 1].t - (samples[i].ms - samples[i - 1].ms) / 1000;
      if (dj > jump) {
        jump = dj;
        jumpAt = `${samples[i - 1].t.toFixed(2)}->${samples[i].t.toFixed(2)}@${samples[i].ms}ms`;
      }
    }
    r.maxJump = +jump.toFixed(2);
    r.jumpAt = jumpAt;
    // Freeze: longest run where the playhead advanced but no frame was decoded.
    let best = { ms: 0 };
    let run = null;
    for (let i = 1; i < samples.length; i++) {
      const a = samples[i - 1];
      const b = samples[i];
      if (b.dec === a.dec && b.t > a.t + 0.02) {
        run ||= { from: a.ms, t0: a.t };
        const len = b.ms - run.from;
        if (len > best.ms) best = { ms: len, from: run.from, t0: +run.t0.toFixed(2), t1: +b.t.toFixed(2) };
      } else if (b.dec !== a.dec) run = null;
    }
    r.freeze = best;
    // Stall: longest run where the playhead didn't move.
    let stall = 0;
    let srun = null;
    for (let i = 1; i < samples.length; i++) {
      if (Math.abs(samples[i].t - samples[i - 1].t) < 0.01) {
        srun ??= samples[i - 1].ms;
        stall = Math.max(stall, samples[i].ms - srun);
      } else srun = null;
    }
    r.stallMs = stall;
    const hi = samples.findIndex((s) => s.h === want);
    r.heightMs = hi >= 0 ? samples[hi].ms : null;
    // Resumed: new height shown, and frames decoded and playhead moving across 3 samples after it.
    let resumed = null;
    for (let i = Math.max(hi, 0) + 3; hi >= 0 && i < samples.length; i++) {
      const a = samples[i - 3];
      const b = samples[i];
      if (b.h === want && b.dec > a.dec + 3 && b.t > a.t + 0.2) {
        resumed = a.ms;
        break;
      }
    }
    r.resumedMs = resumed;
    r.decInWindow = samples.length ? samples[samples.length - 1].dec - samples[0].dec : 0;
    r.ok = resumed !== null && jump < 1;
    r.events = ev.map((e) => `${Math.round(e.at - c)}ms ${e.s}`);
    r.hls = window.__c2hlsEv.slice(hlsEv0).map((e) => `${Math.round(e.at - c)}ms ${e.s}`).filter((s) => !/FragBuffered audio/.test(s)).slice(0, 90);
    r.trace = samples.filter((_, i) => i % 5 === 0).map((s) => `${s.ms}:${s.t.toFixed(2)}/${s.h}/${s.dec}/${s.rs}${s.sk ? "S" : ""}`).join(" ");
    return r;
  }

  async function pickLevel(which) {
    const btn = document.querySelector('button[aria-label="Quality"]');
    if (!btn) return "no quality button";
    btn.dispatchEvent(new PointerEvent("pointerdown", { bubbles: true, button: 0, pointerType: "mouse" }));
    const items = await waitFor(() => {
      const xs = [...document.querySelectorAll('[role="menuitemradio"]')];
      return xs.length ? xs : null;
    }, 3000);
    if (!items) return "no menu";
    const labels = items.map((x) => x.innerText.trim());
    const levelItems = items
      .filter((x) => /\dp/.test(x.innerText) && !/Auto/.test(x.innerText))
      .sort((x, y) => parseInt(x.innerText) - parseInt(y.innerText));
    const target =
      which === "auto"
        ? items.find((x) => /Auto/.test(x.innerText))
        : which === "low"
          ? levelItems[0]
          : which === "high"
            ? levelItems[levelItems.length - 1]
            : levelItems.find((x) => parseInt(x.innerText) === Number(which));
    window.__c2clickAt = performance.now();
    window.__c2clickT = document.querySelector("video")?.currentTime;
    target?.click();
    await sleep(300);
    document.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
    return { labels, picked: target?.innerText.trim() };
  }

  async function playTest() {
    const t0 = performance.now();
    const r = { title: item.title, force: Boolean(item.force), player: cfg.player };
    const pb = await waitFor(() => window.__c2pb[0], 20000);
    if (pb) {
      r.mode = pb.res.mode;
      r.reasons = pb.res.reasons;
      r.video = pb.res.video;
      r.audio = pb.res.audio;
      r.encoder = pb.res.encoder;
      if (st.i === 0) r.capsSent = pb.req.capabilities;
    } else r.serverError = uiError() || "no playback response";
    await waitFor(() => document.querySelector("video") || window.__c2player, 10000);
    const a = adapter();
    const started = await waitFor(() => a.err() || uiError() || (a.time() > 0.5 && a.height() > 0 ? "ok" : null), item.startTimeout || 40000);
    r.startupMs = Math.round(performance.now() - t0);
    r.start = started;
    r.error = a.err();
    r.uiError = uiError();
    if (started === "ok") {
      const s0 = await stats();
      const q0 = a.q();
      const w0 = performance.now();
      const c0 = a.time();
      await sleep((item.secs || 8) * 1000);
      const secs = (performance.now() - w0) / 1000;
      const s1 = await stats();
      const q1 = a.q();
      r.rate = +((a.time() - c0) / secs).toFixed(2);
      r.height = a.height();
      r.dropped = q1.dropped - q0.dropped;
      r.decoded = q1.decoded - q0.decoded;
      r.res = diffStats(s0, s1, secs);
      r.extra = a.extra();
      try {
        const streams = await invoke("audio_streams");
        r.audioOut = streams.map((s) => `${s.app}:${(s.format && s.format[0] && s.format[0].channels) || "?"}ch/${s.state}`);
      } catch (e) {
        r.audioOut = String(e);
      }
      if (item.shot) {
        document.dispatchEvent(new KeyboardEvent("keydown", { key: "i", code: "KeyI", bubbles: true }));
        await sleep(600);
        await shot(`${cfg.player}-${item.shot}`);
        await sleep(800);
        document.dispatchEvent(new KeyboardEvent("keydown", { key: "i", code: "KeyI", bubbles: true }));
      }
      if (item.subtitle) {
        r.subtitleUi = await pickSubtitle(item.subtitle);
        a.seek(5.5);
        await sleep(2000);
        r.cues = [...(document.querySelector("video")?.textTracks || [])].map((t) => `${t.label}:${t.mode}:${t.activeCues ? t.activeCues.length : "-"}`);
        await shot(`${cfg.player}-${item.shot || "x"}-subs`);
      }
      if (item.seek) {
        const target = Math.floor(a.duration() * 0.6);
        const ts = performance.now();
        a.seek(target);
        const ok = await waitFor(() => a.time() > target + 0.5 && a.time() < target + 6, 20000);
        r.seek = { target, ok: Boolean(ok), ms: Math.round(performance.now() - ts), err: a.err() };
        const back = performance.now();
        a.seek(2);
        const ok2 = await waitFor(() => a.time() > 2.5 && a.time() < 8, 20000);
        r.seekBack = { ok: Boolean(ok2), ms: Math.round(performance.now() - back) };
      }
      if (item.abr) {
        r.abr = [];
        for (const which of ["low", "high", "low", "auto"]) {
          const pick = await pickLevel(which);
          const ts = performance.now();
          const before = a.height();
          const want = pick && pick.picked ? parseInt(pick.picked) : 0;
          const hit = want ? await waitFor(() => a.height() === want, 15000) : null;
          const switchMs = hit ? Math.round(performance.now() - ts) : null;
          await sleep(3000);
          r.abr.push({ which, pick: pick && pick.picked, before, after: a.height(), switchMs, time: +a.time().toFixed(1), err: a.err() });
        }
        if (item.shot) await shot(`${cfg.player}-${item.shot}-abr`);
      }
      if (item.picks) {
        // Bug-3 recheck: each pick through the Quality menu, measured (measureSwitch).
        r.picks = [];
        const v = document.querySelector("video");
        for (const [n, step] of item.picks.entries()) {
          if (step.at !== undefined) await waitFor(() => a.time() >= step.at, 20000);
          let picked = null;
          const m = await measureSwitch(
            v,
            async () => {
              const p = await pickLevel(step.which);
              picked = p && p.picked;
              return { label: picked || JSON.stringify(p), want: picked ? parseInt(picked) : 0 };
            },
            0,
            step.watch || 6,
          );
          m.want = picked ? parseInt(picked) : 0;
          m.which = step.which;
          r.picks.push(m);
          if (step.shot) await shot(`${cfg.player}-${item.shot || "x"}-${st.i}-${n}`);
        }
      }
      const q2 = a.q();
      r.droppedTotal = q2.dropped;
      r.decodedTotal = q2.decoded;
    } else {
      const details = [...document.querySelectorAll("button")].find((b) => b.innerText.trim() === "Details");
      if (details) {
        details.click();
        await sleep(400);
        r.details = uiError();
      }
      if (item.shot) await shot(`${cfg.player}-${item.shot}-fail`);
    }
    r.errorAfter = a.err() || uiError();
    r.sessions = window.__c2pb.map((x) => `${x.res.mode}${x.req.forceTranscode ? "(forced)" : ""}:${(x.res.reasons || []).join("+")}:v=${x.res.video?.action}${x.res.video?.codec ? "/" + x.res.video.codec : ""}:a=${x.res.audio?.action}${x.res.audio?.codec ? "/" + x.res.audio.codec + x.res.audio.channels : ""}`);
    r.diag = window.__c2diag.slice(0, 12);
    log("RESULT " + JSON.stringify(r));
  }

  async function pickSubtitle(label) {
    const btn = document.querySelector('button[aria-label="Subtitles"]');
    if (!btn) return "no subtitles button";
    btn.dispatchEvent(new PointerEvent("pointerdown", { bubbles: true, button: 0, pointerType: "mouse" }));
    const items = await waitFor(() => {
      const xs = [...document.querySelectorAll('[role="menuitemradio"]')];
      return xs.length ? xs : null;
    }, 3000);
    if (!items) return "no menu";
    const target = items.find((x) => x.innerText.includes(label));
    target?.click();
    await sleep(300);
    return { labels: items.map((x) => x.innerText.trim()), picked: target?.innerText.trim() };
  }

  async function hlsDirect() {
    // The UI's own hls.js glue (apps/ui/src/player/hls.ts), driven directly so every hls.js
    // error (fatal or not) is visible: the player screen only shows the last fatal one.
    const id = new URLSearchParams(location.search).get("c2hls");
    const r = { title: item.title, hlsDirect: true, events: [] };
    const caps = Object.assign(
      { containers: ["mp4", "webm"], videoCodecs: ["h264", "hevc", "av1", "vp9"], audioCodecs: ["aac", "mp3", "opus", "flac", "ac3", "eac3"], hls: true, hdr: false, maxAudioChannels: 2 },
      item.caps || {},
    );
    const res = await (await origFetch(`/api/v1/items/${id}/playback`, { method: "POST", credentials: "include", headers: { "content-type": "application/json" }, body: JSON.stringify({ capabilities: caps, forceTranscode: Boolean(item.force), preferredMaxHeight: 2160 }) })).json();
    r.mode = res.mode;
    const v = document.createElement("video");
    v.muted = false;
    v.autoplay = true;
    v.style.cssText = "position:fixed;inset:0;width:100vw;height:100vh;z-index:99999;background:#000";
    document.body.appendChild(v);
    const { attachHls } = await import(new URL(plan.hlsChunk, location.href).href);
    const t0 = performance.now();
    const ev = (s) => r.events.push(`${Math.round(performance.now() - t0)}ms ${s}`);
    const hls = attachHls(v, res.url, 0, { switched: (l) => ev(`switched ${l} (${v.videoHeight})`), levels: () => ev(`levels ${hls.levels.map((l) => l.height).join("/")}`), error: (e) => ev(`FATAL ${JSON.stringify(e)}`) });
    for (const e of ["loadedmetadata", "loadeddata", "resize", "playing"]) v.addEventListener(e, () => ev(`${e} ${v.videoWidth}x${v.videoHeight}`));
    hls.on("hlsError", (_e, d) => ev(`error type=${d.type} details=${d.details} fatal=${d.fatal} ${d.reason || ""} ${d.error ? d.error.message : ""} level=${d.level ?? ""} frag=${d.frag ? d.frag.sn + "@" + d.frag.level : ""}`));
    if (item.level !== undefined || item.startHeight) hls.on("hlsManifestParsed", () => {
      const lv = item.startHeight ? hls.levels.findIndex((l) => l.height === item.startHeight) : item.level;
      hls.currentLevel = lv;
      ev(`forced level ${lv} (${hls.levels.map((l) => l.height + ":" + l.bitrate).join(" ")})`);
    });
    if (item.steps) {
      // Bug-3 recheck: hls.currentLevel set directly at a given playhead, measured.
      r.steps = [];
      await waitFor(() => v.currentTime > 0.3, 15000);
      for (const step of item.steps) {
        if (step.at !== undefined) await waitFor(() => v.currentTime >= step.at, 20000);
        const lv = step.height ? hls.levels.findIndex((l) => l.height === step.height) : step.level;
        const want = hls.levels[lv].height;
        const m = await measureSwitch(v, async () => { hls.currentLevel = lv; return `L${lv} (${want}p)`; }, want, step.watch || 6);
        m.want = want;
        r.steps.push(m);
      }
    }
    if (item.switches) {
      await waitFor(() => v.currentTime > 1, 15000);
      for (const lv of item.switches) {
        const t = v.currentTime;
        hls.currentLevel = lv;
        ev(`set level ${lv} at t=${t.toFixed(1)}`);
        const ok = await waitFor(() => v.videoHeight === hls.levels[lv].height && v.currentTime > t + 1, 12000);
        ev(`${ok ? "OK" : "STALL"} level ${lv}: h=${v.videoHeight} t=${v.currentTime.toFixed(1)} ready=${v.readyState} buffered=${[...Array(v.buffered.length).keys()].map((i) => v.buffered.start(i).toFixed(1) + "-" + v.buffered.end(i).toFixed(1)).join(",")}`);
        if (!ok) break;
      }
    }
    await sleep((item.secs || 12) * 1000);
    r.time = +v.currentTime.toFixed(1);
    r.height = v.videoHeight;
    r.videoError = v.error ? `${v.error.code} ${v.error.message}` : null;
    hls.destroy();
    await origFetch(`/api/v1/playback/${res.sessionId}`, { method: "DELETE", credentials: "include" }).catch(() => {});
    log("RESULT " + JSON.stringify(r));
  }

  /**
   * Bug-3 root cause: the copy -> 360p switch replayed on a bare MediaSource (no hls.js), one
   * variable at a time. `item.mse`: { prefill, flush, seek, tso, play, from, to, sync }.
   */
  async function mseDirect() {
    const id = new URLSearchParams(location.search).get("c2mse");
    const o = Object.assign({ prefill: true, flush: true, seek: true, tso: null, play: true, from: "copy", to: "360p" }, item.mse);
    const r = { title: item.title, mse: o, steps: [] };
    const caps = { containers: ["mp4"], videoCodecs: ["h264"], audioCodecs: ["aac"], hls: true, hdr: false, maxAudioChannels: 2 };
    const res = await (await origFetch(`/api/v1/items/${id}/playback`, { method: "POST", credentials: "include", headers: { "content-type": "application/json" }, body: JSON.stringify({ capabilities: caps, preferredMaxHeight: 2160 }) })).json();
    const master = new URL(res.url, location.href);
    const text = async (u) => (await origFetch(u, { credentials: "include" })).text();
    const bin = async (u) => (await origFetch(u, { credentials: "include" })).arrayBuffer();
    const mtext = await text(master.href);
    const variants = mtext.split("\n").filter((l) => l && !l.startsWith("#"));
    const pick = (k) => variants.find((v) => (k === "copy" ? v.startsWith("copy") : v.includes(k)));
    const rend = async (k) => {
      const u = new URL(pick(k), master);
      const pl = await text(u.href);
      const init = pl.match(/URI="([^"]+)"/)[1];
      const segs = pl.split("\n").filter((l) => l && !l.startsWith("#"));
      return { init: await bin(new URL(init, u).href), segs: await Promise.all(segs.map((x) => bin(new URL(x, u).href))) };
    };
    const A = await rend(o.from);
    const B = await rend(o.to);
    const v = document.createElement("video");
    v.muted = true;
    v.style.cssText = "position:fixed;inset:0;width:100vw;height:100vh;z-index:99999;background:#000";
    document.body.appendChild(v);
    const ms = new MediaSource();
    v.src = URL.createObjectURL(ms);
    await new Promise((ok) => ms.addEventListener("sourceopen", ok, { once: true }));
    ms.duration = res.durationMs / 1000;
    const sb = ms.addSourceBuffer(o.mime || 'video/mp4;codecs="avc1.640028,mp4a.40.2"');
    const rng = () => [...Array(sb.buffered.length).keys()].map((i) => sb.buffered.start(i).toFixed(3) + "-" + sb.buffered.end(i).toFixed(3)).join(",");
    const t0 = performance.now();
    const step = (s) => r.steps.push(`${Math.round(performance.now() - t0)}ms ${s} t=${v.currentTime.toFixed(3)} rs=${v.readyState} sk=${v.seeking} buf=${rng()}`);
    const done = () => new Promise((ok) => sb.addEventListener("updateend", ok, { once: true }));
    const append = async (name, data) => { const d = done(); sb.appendBuffer(data); await d; step(`append ${name}`); };
    if (o.tso !== null) sb.timestampOffset = o.tso;
    if (o.prefill) {
      await append(`${o.from} init`, A.init);
      for (const [i, s] of A.segs.entries()) await append(`${o.from} seg${i}`, s);
      if (o.play) { v.play().catch((e) => step(`play failed ${e}`)); await waitFor(() => v.currentTime >= 1, 15000); }
      step("at switch");
      if (o.flush) { const d = done(); sb.remove(0, Infinity); await d; step("remove 0-inf"); }
    }
    await append(`${o.to} init`, B.init);
    await append(`${o.to} seg0`, B.segs[0]);
    if (!o.prefill && o.play) { v.play().catch((e) => step(`play failed ${e}`)); await waitFor(() => v.currentTime >= 1, 15000); step("playing"); }
    if (o.seek) { v.currentTime = v.currentTime; step("seek in place"); }
    if (o.sync) await waitFor(() => !v.seeking, 3000);
    await sleep(o.gapMs ?? 100);
    step("before seg1");
    await append(`${o.to} seg1`, B.segs[1]);
    await sleep(200);
    step("after seg1 +200ms");
    await append(`${o.to} seg0 again`, B.segs[0]);
    await append(`${o.to} seg2`, B.segs[2]);
    await sleep(1500);
    step("end");
    v.pause();
    await origFetch(`/api/v1/playback/${res.sessionId}`, { method: "DELETE", credentials: "include" }).catch(() => {});
    log("RESULT " + JSON.stringify(r));
  }

  async function next() {
    st.i += 1;
    save();
    if (st.i >= plan.items.length) {
      log("DONE");
      await sleep(500);
      return invoke("quit");
    }
    const it = plan.items[st.i];
    const found = await (await origFetch(`/api/v1/search?q=${encodeURIComponent(it.title)}&limit=5`, { credentials: "include" })).json();
    const hit = found.find((x) => x.title === it.title);
    if (!hit) {
      log("RESULT " + JSON.stringify({ title: it.title, error: "not in library" }));
      return next();
    }
    location.assign(it.mse ? `/?c2mse=${hit.id}` : it.hls ? `/?c2hls=${hit.id}` : `/play/${hit.id}?t=0`);
  }

  async function main() {
    if (item) {
      try {
        await hookHls().catch((e) => log(`hookHls failed: ${e}`));
        if (location.pathname.startsWith("/play/")) await playTest();
        else if (item.hls && location.search.includes("c2hls")) await hlsDirect();
        else if (item.mse && location.search.includes("c2mse")) await mseDirect();
      } catch (e) {
        log("RESULT " + JSON.stringify({ title: item.title, harnessError: String(e) }));
      }
      return next();
    }
    // First page load: the UI's startup, the sign-in form, browsing.
    const ready = await waitFor(() => document.querySelector('input[type="password"]') || document.querySelector("nav a"), 20000);
    log(`ui-ready (${ready && ready.tagName}) navStart->ready ${Math.round(performance.now())}ms`);
    if (plan.probe) log("PROBE " + JSON.stringify(probe()));
    const pw = document.querySelector('input[type="password"]');
    if (pw) {
      await shot(`${cfg.player}-login`);
      const user = document.querySelector('input[autocomplete="username"], input[name="username"], input[type="text"]');
      type(user, cfg.user);
      type(pw, cfg.password);
      pw.form.requestSubmit();
      await waitFor(() => !document.querySelector('input[type="password"]'), 10000);
      log("signed in through the form");
    }
    if (plan.browse) {
      await sleep(2500);
      await shot(`${cfg.player}-home`);
      const idle = await stats();
      const pss = {};
      for (const p of idle.procs) pss[p.comm] = (pss[p.comm] || 0) + Math.round(p.pssKb / 1024);
      log(`IDLE pssMb=${Object.values(pss).reduce((a, b) => a + b, 0)} ${JSON.stringify(pss)}`);
      const found = await (await origFetch(`/api/v1/search?q=${encodeURIComponent(plan.items[0].title)}&limit=5`, { credentials: "include" })).json();
      const hit = found.find((x) => x.title === plan.items[0].title);
      if (hit) {
        const link = document.createElement("a");
        history.pushState({}, "", `/item/${hit.id}`);
        dispatchEvent(new PopStateEvent("popstate"));
        await sleep(2500);
        await shot(`${cfg.player}-item`);
      }
    }
    return next();
  }
  if (document.readyState === "loading") document.addEventListener("DOMContentLoaded", () => main());
  else main();
})();
