# C2: Linux desktop playback — WebKitGTK web player or libmpv?

> **Evidence from the 2026-12-02 run:** the screenshots and logs cited below lived in the spike's worktree under `dev/state/` and were deleted when the worktree was removed after merging. The figures and verdicts here are as recorded during the run; `run.sh` regenerates the evidence.

> Throwaway spike for the desktop shell decision ([`docs/decisions.md`](../../docs/decisions.md#desktop-shell-tauri-with-the-web-player), 2026-12-02). Nothing here ships; the code exists to
> produce the evidence below. Windows WebView2 was deferred by the owner: **untested**.

**Question.** For a Tauri 2 desktop app on Linux, should playback use the existing web player
(`WebPlayer`: WebKitGTK `<video>` + hls.js/MSE, decoding through GStreamer) or libmpv behind the
UI's `Player` bridge? And (an open question at the time) should the desktop app bundle the UI or load it from the
server like the other shells?

**Short answer.** Web player by default; it plays every codec we threw at it with VA-API hardware
decoding, 0 dropped frames, and it needs no extra dependencies. libmpv embedded under the page
works on Wayland and is the more capable engine (native HDR tone mapping, TrueHD/DTS/ASS/MKV
without the server, no MSE quirks; lower CPU only in its own window), so keep it as an *optional*
engine behind the existing bridge, not the default. Load the UI from the server: nothing found argues for bundling. Details and
numbers below.

## What was built

`shell/` is a minimal Tauri 2 app (`truckbed-c2-shell`):

- **Server picker** (`picker/index.html`) or `C2_SERVER=<url>`; the window then opens the server's
  own UI. IPC is granted at runtime to that server's origin only (`app.add_capability` with
  `remote.urls = ["<origin>/*"]`), not to arbitrary remote pages.
- **`window.truckbedShell`** injected with `initialization_script` before the UI's scripts
  (`inject/shell.js`): `{ version: 1, name: "linux-desktop", fullscreen }` (the Tauri window goes
  full screen), plus, with `C2_PLAYER=mpv-embed|mpv-window`, `createPlayer()` → `MpvPlayer` and
  `playbackCapabilities()`. `MpvPlayer` maps every `Player` member onto libmpv through Rust
  commands (`mpv_load/command/set/poll/stop`): load (with the server's HttpOnly session cookie read
  from WebKit's cookie store and passed as an HTTP header), play/pause/seek/volume/mute, levels (each
  HLS variant is an mpv video track with `hls-bitrate`; `setLevel` sets `vid`), subtitles
  (`sub-add` the server's WebVTT URL, `sid`, `sub-delay`), stats (`frame-drop-count`,
  `estimated-frame-number`) and events (polled every 200 ms: `file-loaded`→`ready`/`stream`,
  `seek`/`playback-restart`→`seeking`/`seeked`, `end-file` error→`error`, `eof-reached`→`ended`).
- **libmpv** through ~100 lines of hand-written FFI (`src/mpv.rs`, client + OpenGL render API):
  - `mpv-embed`: `vo=libmpv` rendered into a `GtkGLArea` placed *under* the WebKitWebView in a
    `GtkOverlay` (Tauri's `default_vbox()`), the webview's background made transparent, and the
    page's player background made transparent by injected CSS. VA-API interop gets the
    `wl_display` from GDK.
  - `mpv-window`: `vo=gpu-next`, mpv opens its own Wayland window; the web UI stays the remote.
- **Harness** (`inject/harness.js`, only with `C2_HARNESS=plans/*.json`): signs in through the real
  login form, browses Home and an item page, then opens `/play/<id>` for each clip and measures
  start-up, playback rate, dropped/decoded frames, CPU/PSS/GPU-engine time per process (`/proc`,
  amdgpu `fdinfo`), the PipeWire stream format (`pw-dump`), seeks, manual level switches through
  the Quality menu, subtitles through the Subtitles menu; it records every playback request the UI
  sends (capabilities) and the server's decision, and screenshots via GTK (`snapshot` command:
  WebKit's own snapshot and the whole GTK window drawn into an image). `plans/hls.json`/`abr.json`
  drive the UI's own hls.js glue (`/assets/hls-*.js`, `attachHls`) directly to see every hls.js
  error, which the player screen hides.
- `gen-media.sh`: synthetic clips (`dev/state/c2/media`): H.264 1080p/4K, HEVC 8/10-bit,
  HEVC HDR10, AV1 (8/10-bit, 4K HDR10), VP9, and AAC 5.1/7.1, AC-3, E-AC-3, Opus 5.1, FLAC 7.1,
  TrueHD (ffmpeg's encoder caps it at **5.1**, so "TrueHD71" is 5.1), DTS 5.1. Plus the dev sample
  library (`dev/state/media`: HDR10 4K HEVC + E-AC-3 5.1, subtitles SRT/ASS/PGS).

## How to run

Everything runs in containers as your uid; nothing is installed on the host. The shell container
gets the Wayland socket, the PipeWire and Pulse sockets and `/dev/dri/renderD128` (approved for
spike containers), and host networking to reach the loopback-only server.

```sh
dev/truckbed ui && dev/truckbed cargo build -p truckbed-server     # the server and UI under test
spikes/c2-desktop/run.sh image                                   # truckbed-c2-desktop:latest
spikes/c2-desktop/run.sh gen-media                               # dev/state/c2/media
spikes/c2-desktop/run.sh server                                  # 127.0.0.1:8422, seeded admin, TMDB off
spikes/c2-desktop/run.sh build --release
C2_RELEASE=1 C2_PLAYER=web C2_SHIM=1 C2_HARNESS=/src/spikes/c2-desktop/plans/matrix.json \
    spikes/c2-desktop/run.sh shell > dev/state/c2/matrix-web.log   # or mpv-embed / mpv-window
spikes/c2-desktop/run.sh exec bash spikes/c2-desktop/summarize.sh /state/c2/matrix-web.log
spikes/c2-desktop/run.sh server-stop
```

Without `C2_HARNESS` the shell is a normal app on your desktop (`C2_SERVER` unset → picker).

**Headless (no window on your desktop):** `C2_HEADLESS=1` before `run.sh shell` or `run.sh exec`
runs a headless Weston (GL renderer on the render node, so dmabuf and VA-API still work) inside the
container and points the shell at its private socket; the host Wayland socket isn't mounted and
`DISPLAY` is unset. Audio still goes to PipeWire/Pulse. `C2_PRINT=1` prints the `docker run`
command instead of running it, to check what's mounted. WebKit's `snapshot` screenshots still work.

```sh
C2_HEADLESS=1 C2_RELEASE=1 C2_PLAYER=web C2_SHIM=0 C2_HARNESS=/src/spikes/c2-desktop/plans/bug3.json \
    spikes/c2-desktop/run.sh shell > dev/state/c2/bug3-web.log
```

Plans for spike bug 3: `bug3.json` (quality picks measured: jumps, freezes, stalls; `"sbTrace": true`
adds every SourceBuffer append/remove), `bug3-short.json`, and `bug3-mse.json` (the switch replayed
on a bare MediaSource, one variable at a time: `prefill`, `flush`, `seek`, `tso`, `play`, `to`).

**Stack measured:** Debian trixie, WebKitGTK 2.54.3 (webkit2gtk-4.1), GStreamer 1.26.2 (with the
`va` plugin), mpv 0.40.0 / libplacebo 7.349 / FFmpeg 7.1, Mesa 25.0.7 radeonsi VA-API on an AMD
Radeon 860M (gfx1152), KDE Plasma (KWin) Wayland, PipeWire 1.6, Tauri 2.11.6 / wry 0.55.

## Results

Status: **works**, **works with caveats**, **fails**, **untested**. "1080p" clips are 1920×1080
23.976 fps; CPU is the whole shell (Tauri process + WebKit web/network processes, % of one core)
over an 8 s window of steady playback; all release builds unless noted.

### Shell and UI

| Capability | Status | Evidence |
|---|---|---|
| Tauri shell loads the server's UI, bridge injected before it loads | works | every run: `page Finished http://127.0.0.1:8422/`; playback info shows "hls.js · linux-desktop" / "mpv · linux-desktop" (`web-h264-window.png`, `mpv-embed-h264-window.png`) |
| Sign in through the form, browse, open the player | works | `matrix-web.log`: "signed in through the form"; `web-login/home/item-window.png` |
| Session kept across launches | works | later runs start already signed in (`ui-ready (A)`) |
| IPC from the remote origin, scoped to it | works | runtime capability for `http://127.0.0.1:8422/*`; all commands callable from the page |
| Window full screen through `ShellBridge.fullscreen` | untested by eye | implemented (`set_fullscreen`), not exercised by the harness |
| Start-up, process start → login/home interactive | works | release, warm: window 102–106 ms, UI interactive 329–339 ms (`smoke-release-*.log`); first ever launch (cold GStreamer/font caches, debug) 2.4 s |

### Web player in WebKitGTK (`C2_PLAYER=web`)

What the UI reports (`detectCapabilities`, sent with every playback request):
`containers [mp4, webm]`, `videoCodecs [h264, hevc, av1, vp9]`, `audioCodecs [aac, mp3, opus,
flac, ac3, eac3]`, `hls true`, `hdr false`, `maxAudioChannels 2`. `MediaSource.isTypeSupported`
says yes to H.264, HEVC (hvc1/hev1, Main10), AV1 (8/10-bit), VP9 (webm and mp4), AAC, MP3, Opus,
FLAC, AC-3, E-AC-3; no to TrueHD (`mlpa`) and DTS (`dtsc`); `canPlayType("video/x-matroska")`
is "maybe" (GStreamer's matroskademux), but MSE refuses MKV. `(dynamic-range: high)` is false.
`SourceBuffer.changeType` is **missing**; `ManagedMediaSource` exists.

| Clip (UI's own capabilities) | Server decision | Result (`matrix-web-shim.log`) |
|---|---|---|
| H.264 1080p + AAC 5.1 | remux (audio → AAC 2.0) | works: rate 1.00, 0/193 dropped, CPU 24%, start 2.8 s |
| HEVC 8-bit + AC-3 5.1 | remux | works: 0 dropped, 22% |
| HEVC 10-bit + E-AC-3 5.1 | remux | works: 0 dropped, 21% |
| AV1 10-bit + Opus 5.1 | remux | works: 0 dropped, 26%; seek 0.7 s |
| VP9 + Opus (webm) | direct | works: 0 dropped, 16%, start 1.1 s |
| H.264 **4K** | direct | works: 2160p, 0/240 dropped, **17%** |
| HEVC HDR10 1080p | transcode (HDR → SDR on the server) | works: 48% (incl. playback), start 5.2 s |
| HEVC HDR10 4K (MKV, E-AC-3 5.1) | transcode | works: start 6.1 s, ABR started at 480p in the debug run (encoder 2.3×) |
| AV1 HDR10 4K | transcode | works: 49%, start 6.0 s |
| FLAC 7.1 / AAC 7.1 / TrueHD 5.1 / DTS 5.1 | remux, audio → AAC 2.0 | works (0 dropped, 23–25%), always **downmixed to stereo** |
| MKV + SRT, WebVTT subtitles via `<track>` | remux | works: cue shown and styled by the UI (`web-tp1-subs-window.png`) |
| MKV + ASS (default) | remux | plays; the styled ASS is only available as a server burn-in |
| Forced transcode, ABR ladder 360/480/720/1080 | transcode | works; manual switches in place in ~1 s (`abr-web.log`, 3/3 runs), **one stall** in the player screen (below) |
| Seeking (direct, remux, transcode) | — | works: 0.6–0.9 s to resume, every clip tested |
| Hardware decode | — | works: GStreamer creates `vah264dec`, `vah265dec`, `vaav1dec` (`caps-web-gst.log`, `GST_ELEMENT_FACTORY:4`; VP9's decoder wasn't logged in that run) and `webkitglvideosink`; audio through `a52dec`/`dtsdec`/`flacdec`/`opusdec` → `pulsesink`; the WebKit web process accumulates video-engine time (amdgpu fdinfo `drm-engine-enc`, where this VCN 4+ GPU accounts its unified decode/encode queue): 350 ms per 8 s at 1080p, 1.25 s at 4K, the same figures mpv shows with `hwdec=vaapi` (363 / 1232 ms) |
| A/V sync | — | not measurable from the page (no API); no drift seen in rate (1.00) or by eye in screenshots |

With **extended capabilities** a desktop shell could report (`plans/caps.json`: `mkv` container,
`truehd`/`dts`, 8 channels, through the bridge's `playbackCapabilities()`), WebKitGTK's plain
`<video>` (GStreamer playbin, not MSE) direct-plays all of it: MKV H.264, AV1 + Opus 5.1, HEVC 10 +
E-AC-3, FLAC 7.1 and AAC 7.1 as **8-channel** PipeWire streams, TrueHD and DTS 5.1 as 6-channel,
HEVC HDR10 4K at 2160p, 0 dropped, 20–25% CPU, start 1.2–1.6 s (`caps-web.log`).

**HDR.** WebKitGTK ignores the PQ/BT.2020 tags: the direct-played HDR10 clip looks exactly like the
SDR bars (`web-caps-hdr4k-window.png`), while mpv's tone-mapped picture is visibly converted
(`mpv-embed-hdr4k-window.png`); real HDR masters would look washed out. The UI already reports
`hdr: false` here, so the server tone-maps (`web-hdr4k-window.png`) and that path is correct. A shell
must not claim `hdr: true` for the web player. (Synthetic bars are a weak HDR test; a real HDR10
master was not available.)

**WebKitGTK/MSE problems found:**

1. **`loadedmetadata` before the picture size (race).** WebKitGTK sometimes fires
   `loadedmetadata` with `videoWidth == 0` and reports 1920×1080 ~7 ms later (`resize`). The web
   player's "no picture" check runs on `loadedmetadata`, so it fails the remux session and the UI
   restarts it as a forced transcode (start 8–12 s instead of 3 s); if the race hits again, "This
   video can't play on this device" (the very first smoke run). Seen in 1/21, 1/9 and 2/16
   starts without a workaround (`race-noshim.log`, `repro-web.log`, `matrix-web.log`; diag line
   `loadedmetadata 0x0`). A shim in the shell that holds `loadedmetadata` listeners until the first
   non-zero `resize` (`C2_SHIM=1`) held 3–4 races and turned 0/21 + 0/16 starts into transcodes
   (`race-shim.log`, `matrix-web-shim.log`). This is a UI fix (proposal 1).
2. **No codec change inside one MSE stream.** `SourceBuffer.changeType` is missing, so switching
   from the remux ladder's copy rung (HEVC, AV1) to its H.264 rungs gives "SourceBuffer error.
   MediaSource readyState: closed" → `mediaSourceRequiresReset`, then a stall (`abr-web.log`:
   HEVC 10 stuck at t=1.1 s, readyState 1; AV1 recovered at 720p, then stalled on the next
   switch). H.264 copy ↔ H.264 transcode switches work. The player screen's Auto ABR can pick a
   lower rung on a slow link, so on WebKitGTK a remux of HEVC/AV1 is a stall waiting to happen
   (proposal 2).
3. **Copy rung and transcoded rungs aren't aligned.** Switching from the H.264 copy rung to a
   transcoded rung at t=1.0 s jumped the playhead to 10.6 s (`bufferStalledError`, buffered from
   10.4 s; `abr-web.log`). Not WebKit-specific: the server's copy segments follow source keyframes
   and the transcoded ones don't line up with them. Server follow-up, not a C2 decision.
   *Resolved 2026-12-03:* segments were aligned; their timestamps weren't. At t=0 the muxer shifted
   each rendition by its own video reordering delay, so hls.js put the 360p rendition's first
   keyframe at −0.02 s, and WebKit drops a GOP whose keyframe is before the append window (all of
   segment 0). The server now offsets every job by a constant 10 s; 0/11 jumps after
   ([`docs/architecture.md`](../../docs/architecture.md#streaming-and-adaptive-bitrate), "One timeline").
4. **One stall after a manual level switch** in the player screen (1080p → 360p → 1080p, forced
   transcode; "Loading…" for 60 s, `web-abr-abr-window.png`, `matrix-web-shim.log`). The same
   sequence passed in the debug matrix and 3/3 direct hls.js runs; not reproduced, cause unknown.
5. Minor: `stopPlayback`'s request on page unload is blocked ("Fetch API cannot load … due to access
   control checks"), so a session isn't stopped when the window reloads/closes mid-playback; WebKit
   logs aborted XHRs the same way (harmless). Each player page leaves an idle PipeWire stream behind
   in the web process. GStreamer logs "Cannot map External OES textures" when the GTK snapshot reads
   the video (screenshot-only).

### libmpv behind `Player`

Capabilities reported by the shell: `containers [mp4, mkv, webm, avi, ts, other]`, video `h264
hevc av1 vp9 vp8 mpeg4 mpeg2video vc1`, audio `aac mp3 opus flac ac3 eac3 truehd dts vorbis pcm`,
`hdr true` (mpv tone-maps), `maxAudioChannels 8`. The server's decision compares ffprobe codec names,
so a shell can list anything FFmpeg decodes: every clip went **direct** (no server work at all).

| Capability | mpv-embed (in the Tauri window) | mpv-window (own window) |
|---|---|---|
| Compositing on Wayland | **works**: picture under the page, the UI's controls, menus, info overlay and subtitles menu on top (`mpv-embed-h264-window.png`, `-tp1-subs-`, `-hdr4k-`) | works, but a second window; the web UI is only a remote |
| All 16 matrix items (H.264/HEVC 8+10/AV1/VP9/4K/HDR10, all audio, subtitles, forced transcode) | works: direct (except the forced one), `hwdec=vaapi` on every clip incl. AV1 and VP9, 0 dropped, rate 0.99–1.00, avsync ≈ 0.00001 s (`matrix-mpv-embed-release.log`) | same (`matrix-mpv-window-release.log`) |
| Multichannel | works: 7.1 → 8-ch PipeWire stream, 5.1 → 6-ch, TrueHD/DTS decoded | same |
| HDR10 | works: PQ/BT.2020 detected and tone-mapped to SDR (libplacebo); KWin advertises `wp_color_manager_v1`, so `gpu-next` could output real HDR on an HDR display (**untested**: no HDR display) | same |
| Seek | works: 0.7–1.1 s | works: 0.6–1.0 s |
| Levels (forced transcode HLS) | works: 4 variants seen as video tracks with `hls-bitrate`; Quality menu switches 360p ↔ 1080p; **no automatic ABR** (mpv picks one variant) | same |
| Subtitles | works: server WebVTT via `sub-add` (`mpv-embed-tp1es-subs-window.png`), embedded **ASS rendered styled by mpv** without burn-in (`mpv-embed-subs-window.png`); caveat: mpv draws them itself (its font, at the bottom edge under the control bar) and auto-selects the file's default track without telling the UI | not checked by eye |
| Auth for stream URLs | works: HttpOnly cookie from `cookies_for_url` → `http-header-fields` | same |
| Start-up of a clip | 1.0–1.2 s (direct) | 1.0–1.2 s |
| Screenshots | GTK window draw captures the GLArea + page | mpv's window not captured (separate surface) |

Problem hit: with `keep-open`, the end of the previous file re-pauses mpv after `load()` unpaused it
(Subtitle Test stuck at 0:00 after a clip that ran to the end); fixed by unpausing on `file-loaded`.
X11-style embedding (`--wid`) was not attempted: under GDK's Wayland backend there is no X window
id, and the GLArea render path made it unnecessary.

## Measurements

| | Web player | mpv-embed | mpv-window |
|---|---|---|---|
| CPU, 1080p H.264 (whole app) | 24% remux / 16–17% direct | 18% | 9% |
| CPU, 4K H.264 direct | 17% | 23% | 14% |
| CPU, 4K HEVC HDR10 | 34% (server transcode) | 20% (direct, tone-mapped by mpv) | 11% |
| Dropped frames (all clips) | 0 | 0 | 0 |
| Memory, idle on Home (PSS) | 472 MB | 507 MB | 480 MB |
| Memory while playing (PSS) | 604–898 MB (grows over a session) | 564–732 MB | 586–733 MB |
| Process start → UI interactive | 329 ms | 339 ms | 336 ms |
| Shell binary (release, stripped) | 10.3 MB (3.5 MB gzip), mpv linked dynamically | same binary | same binary |
| Extra runtime deps vs web | — | libmpv2 (3 MB) + libplacebo (9 MB) + FFmpeg libs (~36 MB: avcodec 16.6, avfilter 14.2, avformat 3.0, …) + libass | same |

Package-size estimate. A `.deb`/`.rpm`/Flatpak-on-GNOME-runtime build depends on the system's
WebKitGTK (97 MB `.so` + JavaScriptCore 33 MB) and GStreamer, so the TruckBed package itself is
~4 MB compressed either way; mpv adds a dependency on `libmpv2` (~50 MB installed with FFmpeg and
libplacebo, usually already present on desktops with mpv/VLC/ffmpeg). An AppImage that bundles
everything would be roughly 60–80 MB compressed for the web player (WebKitGTK + GStreamer plugins +
gst-libav) and ~20 MB more with libmpv (estimate from installed sizes, not built). Licensing: mpv's
source is GPL-2+/LGPL-2.1+ (LGPL when built with `-Dgpl=false`); Debian's build has `gpl` enabled
and its copyright file says the binaries are GPL-3+ (linked to libsmbclient). Either is fine for
this GPL-3.0-or-later project; a bundled build should use an LGPL or GPL-3-compatible config.

CPU/GPU caveats: GPU-busy % is system-wide and the C1 Android emulator shared the GPU during part of
the runs (none was running at 21:29 when the release matrices ran); per-process CPU is from this
container only. Numbers are from single 8 s windows; treat ±5 points as noise.

## Verdict

- **Desktop playback: the web player by default, libmpv as an optional engine later.** WebKitGTK
  2.54 + GStreamer 1.26 played every video codec here with VA-API decoding and no dropped frames;
  its gaps are well defined and cheap: no HDR (the server tone-maps), stereo only through the
  UI's own capabilities (direct play reaches 7.1 if the shell reports it), TrueHD/DTS/MKV only via
  direct play, no codec switches inside MSE. The two real bugs (the `loadedmetadata` race and
  mixed-codec ladders) are UI/server fixes that also protect other WebKit-based clients.
- **libmpv in the window works on Wayland** (GtkGLArea under a transparent WebKitWebView) and is
  the stronger engine: everything direct (no server transcode for TrueHD/DTS/ASS/HDR), real HDR
  tone mapping, 0 dropped frames on all 16 clips, and less CPU in its own window (1080p 9%, 4K 14%)
  though not when embedded (1080p 18%, 4K 23%, vs 16–24% / 17% for the web player: the GtkGLArea
  path costs extra GPU/CPU). It costs a C-library dependency, a GL compositing path that is
  Linux-GTK-specific (Windows/macOS would need their own), own subtitle styling, and no ABR. It
  fits behind the existing bridge without any UI change, so it can come later as a
  "Use mpv for playback" desktop option or for files the web player can't direct-play.
- **Server fallback cost** for what WebKitGTK can't direct-play, measured: HDR → SDR transcodes
  start in 5–6 s instead of ~1–3 s and cost the server a VAAPI encode per viewer (4K HDR10 HEVC ran
  at 2.3× realtime and began on the 480p rung); surround → stereo AAC re-encodes are cheap (start
  2.7–2.9 s, mostly the remux session). Reporting `mkv`, 8 channels and the GStreamer-decodable
  audio codecs from the desktop shell would remove most remuxes.
- **Q14: load the UI from the server.** Nothing here argues for bundling: the injected bridge works
  before the UI loads, the HttpOnly session cookie (SameSite=Lax) and the server's same-origin API
  just work when the page comes from the server (a bundled `tauri://` UI would need CORS and token
  auth), IPC can be scoped to the picked server at runtime, start-up to an interactive UI is ~330 ms
  on loopback, and mpv, if used, is native code in the shell either way. Offline/local files would
  still argue for a cached UI later, as for the other shells.

## Bridge and UI proposals

1. **UI: don't judge "no picture" on `loadedmetadata`** in `WebPlayer` (`player/web.ts`); wait for
   the first non-zero `resize`/`loadeddata` (with a timeout) before failing with `no-picture`.
   Prototyped as the `C2_SHIM` in `inject/shell.js`.
2. **Server/UI: avoid codec changes inside one MSE stream** for engines without
   `SourceBuffer.changeType` (WebKitGTK): the UI can report `changeType` support in the capabilities
   and the server can then build the remux ladder in one codec (or cap Auto at the copy rung).
3. **Bridge: let `playbackCapabilities()` extend rather than replace** the browser's detection
   (e.g. `{ ...detect(), containers: [..., "mkv"], maxAudioChannels: 8 }`): a desktop shell with the
   web player wants exactly that. Today the shell must re-implement detection to add one field.
4. **Bridge: native players need a transparent page** (`Player.surface: "under-page"` or a
   `ShellBridge` flag) so the player screen drops its background, instead of the shell's CSS
   override of `[class*=player]` used here.
5. **Bridge: stream auth for native players.** mpv needed the HttpOnly cookie read through the shell
   (`cookies_for_url`); short-lived signed stream URLs from the server would make every native
   player (mpv, Media3, AVPlayer, AVPlay) simpler.
6. **Bridge/UI: subtitle capability and placement.** A native player that renders ASS/PGS itself
   should say so (e.g. `capabilities.subtitleFormats`) so the server stops burning them in; and the
   UI should tell the player when its controls are visible so it can lift subtitles above them
   (mpv `sub-margin-y`), and which track is selected (mpv auto-selected the default ASS without the
   UI knowing).
7. **Player events instead of polling.** The bridge works with 200 ms polling; a shell-to-page
   event channel (Tauri events from the mpv event thread) would cut latency and IPC chatter.

## Untested

- Windows WebView2 (deferred by the owner) and macOS.
- Real HDR output on an HDR display (no HDR display; KWin's colour-management protocol is present).
- X11/Xwayland sessions, NVIDIA/Intel GPUs, software decoding only (no VA-API).
- A real HDR10/Dolby Vision master; real TrueHD 7.1/Atmos (ffmpeg's TrueHD encoder is 5.1 max);
  bitstream passthrough to a receiver.
- A/V sync with a measurement (no camera/loopback rig); judged only by mpv's `avsync` and rates.
- Long sessions (memory growth past a few minutes), suspend/resume, multiple monitors, media keys,
  full screen through the bridge.
- Flatpak/AppImage packaging (sizes above are estimates from installed package sizes).

## Open items

- `tauri-macros` 2.8.0 (newest) doesn't compile against tauri 2.11.6 (`Error::UnexpectedMenuKind`
  missing); `Cargo.lock` pins tauri-macros 2.6.3. Recheck before a real desktop shell.
- The mpv-embed GL path draws through GTK3's `GtkGLArea`; its extra GPU time (gfx engine) vs.
  mpv-window should be profiled before shipping it (see Measurements).
- Debian's WebKitGTK prints "Unable to get session D-Bus address" in the container (no session bus
  passed in); harmless here, real installs have one.
