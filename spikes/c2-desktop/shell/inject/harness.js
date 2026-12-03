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
    const target = which === "auto" ? items.find((x) => /Auto/.test(x.innerText)) : which === "low" ? levelItems[0] : levelItems[levelItems.length - 1];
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
    if (item.level !== undefined) hls.on("hlsManifestParsed", () => { hls.currentLevel = item.level; ev(`forced level ${item.level}`); });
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
    location.assign(it.hls ? `/?c2hls=${hit.id}` : `/play/${hit.id}`);
  }

  async function main() {
    if (item) {
      try {
        if (location.pathname.startsWith("/play/")) await playTest();
        else if (item.hls && location.search.includes("c2hls")) await hlsDirect();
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
