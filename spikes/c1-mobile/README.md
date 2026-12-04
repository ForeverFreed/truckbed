# C1: Can a thin Android shell drive a native Media3 player behind the server-hosted UI?

> **Evidence from the 2026-12-02 run:** the screenshots and logs cited below lived in the spike's worktree under `dev/state/` and were deleted when the worktree was removed after merging. The figures and verdicts here are as recorded during the run; `run` regenerates the evidence.

Throwaway spike for the mobile shell decision ([`docs/decisions.md`](../../docs/decisions.md#mobile-shell-capacitor), 2026-12-02/03). Two shells, **Tauri 2** and **Capacitor 9**,
built the same way: a bundled server picker opens the server's own UI in the WebView, the shell
injects `window.truckbedShell` (bridge v1, `apps/ui/src/platform/bridge.ts`) at document start, and
its `createPlayer` hands the `Player` interface to one ExoPlayer (AndroidX Media3 1.8.0) drawn on a
`PlayerView` **behind a transparent WebView**. `apps/ui` was not changed.

Everything ran on an **Android 15 (API 35, Google APIs, x86_64) emulator, headless** (`-no-window
-no-audio -gpu swiftshader_indirect`, KVM) in Docker, against a throwaway server on 127.0.0.1:8421
with synthetic media only. Software rendering and a headless emulator make every time/frame number
here rough; real decode, PiP feel and audio need a real phone. iOS: **untested** (no Mac).

## Layout

| Path | What |
|---|---|
| `Dockerfile`, `run` | Toolchain image (`truckbed-dev` + JDK 21, SDK 35/36, NDK 27, emulator, API 35 image) and the runner (server, emulator, builds, adb), all containers `truckbed-c1-*`, host uid, adb on port 5137 inside the emulator container |
| `shared/shell.js` | The bridge: `NativePlayer` (mirror of native state, events), `playbackCapabilities()`, timing marks. Same file in both shells |
| `shared/android/TruckBedMedia.kt` | Native half: ExoPlayer, PlayerView behind the WebView, cookies, levels, subtitles, events via `evaluateJavascript`, MediaCodecList capabilities, PiP, Back |
| `shared/android/PlaybackService.kt` | `MediaSessionService`: notification, lock screen, foreground service (background audio) |
| `shared/picker/index.html` | Server picker (field + Connect, remembered) |
| `tauri/` | Tauri 2.13 app: inline `truckbed` plugin (`src-tauri/src/lib.rs`, ACL in `build.rs`, `capabilities/default.json`), Kotlin plugin + activity in `gen/android` |
| `capacitor/` | Capacitor 9.0 app: `TruckBedCapPlugin.kt` + `MainActivity.kt` in `android/app/src/main/java/dev/truckbed/shell` |
| `shot.sh`, `signin.sh`, `coldstart.sh`, `mem.sh` | Evidence helpers (screencap, sign in with the spike's generated admin, cold start, PSS) |

## Run

```sh
dev/truckbed ui && dev/truckbed cargo build -p truckbed-server   # the UI and server being served
spikes/c1-mobile/run image          # once
spikes/c1-mobile/run server         # 127.0.0.1:8421, data in dev/state/c1/server, admin in dev/state/c1/admin.env
spikes/c1-mobile/run emulator       # headless; boot takes ~1 min
spikes/c1-mobile/run tauri          # -> tauri/src-tauri/gen/android/app/build/outputs/apk/universal/release/
spikes/c1-mobile/run capacitor      # -> capacitor/android/app/build/outputs/apk/release/
spikes/c1-mobile/run adb install -r /src/spikes/c1-mobile/<apk>
spikes/c1-mobile/run emulator-stop; spikes/c1-mobile/run server-stop
```

Extra synthetic clips (made with ffmpeg in the dev container, under `dev/state/c1/media`, library
"C1 extra"): a 5-minute 720p H.264 + 5.1 AAC clip, a 60 s AV1 + Opus MKV, a 30 s 4K HEVC Main10
HDR10 MP4. Screenshots: `dev/state/c1/shots/` (not committed).

## Results

Same result for both shells unless noted; the shared Kotlin/JS is identical.

| Capability | Tauri 2 | Capacitor 9 | Evidence |
|---|---|---|---|
| Picker → server UI → sign in | works | works (picker restarts the bridge with the server as `server.url`) | `tauri-01..03`, `cap-01..04` |
| `truckbedShell` before the UI's scripts | works | works | mark `shell-injected` on `http://10.0.2.2:8421/`: `readyState: loading, scripts: 0`; info overlay "Player: media3 · tauri-android" / "media3 · capacitor-android" (`tauri-07-info`, `cap-07-hevc-hdr`) |
| Native video behind transparent WebView, web controls on top | works | works with caveat: the empty `<video>`'s grey default poster covered it until shell.js set the element's opacity to 0 | `tauri-06-controls`, `cap-07-hevc-hdr` |
| Direct file (cookie-authenticated `/stream`) | works (MKV H.264 → `c2.goldfish.h264.decoder`) | works (MKV AV1+Opus → `c2.android.av1-dav1d.decoder`, `c2.android.opus.decoder`) | logcat `video decoder …`; `tauri-07-info`, `cap-08-av1-direct` |
| HLS master (transcode/remux ladder) | works: 3–4 renditions mapped to `levels`, Auto shows the playing height | works | `tauri-17-quality-hls` ("Auto (720p)", 720/480/360p), `cap-07` ("360p · 1.6 Mbps") |
| `setLevel` in place | works (360p picked → `video format 640x360`, same position) | same code | `tauri-18-level-360` + logcat |
| seek / seeking / seeked, play/pause, ended, ready, stream, error | works (state 3 `seeked` after a seek-bar tap; pause from the lock screen shows Play in the web UI at the same time) | same code | logcat `state 3 seeked`, `tauri-16-paused-from-system` |
| `playbackCapabilities()` from MediaCodecList | works: `h264,hevc,vp9,av1` / `aac,flac,mp3,opus`, `hdr:false` (emulator display has no HDR10) → server converted the HEVC10 HDR clip ("HDR isn't supported") and direct-played AV1 | same | logcat `capabilities {...}`, `cap-07`, `cap-08` |
| Background audio (foreground MediaSessionService) | works: screen off, `PLAYING`, position 45.6 s → 53.4 s in 8.2 s; `isForeground=true types=0x2`; AudioTrack `state:started usage=USAGE_MEDIA` | works: 21.1 s → 30.2 s while asleep | `dumpsys media_session / activity services / audio` |
| Notification + lock-screen controls | works: card "C1 Long Clip · TruckBed", pause/play from the lock screen and `KEYCODE_MEDIA_PLAY` drive the player | works | `tauri-15-lockscreen`, `cap-10-lockscreen`, `cap-11-notification` |
| PiP on Home while playing | works (Android 12+ auto-enter; WebView hidden in PiP, video only) | works | `tauri-13-pip`, `cap-09-pip`; `screenrecord` (`cap-13-pip-back.mp4`) shows the PiP window as the app-icon placeholder while screencap shows video: check on the phone |
| System Back | works: closes the open sheet (history entry), then leaves the player (`destroy`), on the first page goes to the background (`moveTaskToBack`) without exiting; relaunch is HOT | works | logcat `back: …`, `tauri-09`, `tauri-11` |
| Unlisted server origin | Tauri ACL: no IPC reached native from `http://localhost:8421` (not in the capability); `10.0.2.2:8421` did. Runtime `add_capability` not tried | n/a (origin comes from the runtime `server.url`) | `tauri-21-unlisted-origin`, no `mark` in logcat |
| Subtitles (side-loaded WebVTT, `setSubtitle`) | implemented, **untested** | same | — |
| `setSubtitleOffset` | not supported (Media3 has no cue offset) | same | — |
| iOS (AVPlayer) | untested: no Mac | untested | — |

## Measurements (emulator, rough)

| | Tauri 2 | Capacitor 9 |
|---|---|---|
| Release APK (x86_64 only) | 10.9 MB (Rust `.so` 7.95 MB stored + dex 3.0 MB) | 2.5 MB (dex 2.3 MB, R8) |
| Cold start: `am start` TotalTime | 387–530 ms | 699–863 ms |
| Cold start → UI interactive (launch intent → signed-in home links in DOM) | 2.3, 2.5, 3.0, 3.4, 3.2 s | 2.3, 2.9, 2.9 s |
| PSS while playing the 720p HLS clip: app / WebView renderer | 104 MB / 63 MB | 80 MB / 64 MB |

Tauri's cold start loads the picker page first and then replaces it with the server (two page
loads); Capacitor loads the server directly once a server is remembered. A Tauri APK for all four
ABIs would carry four `.so` files (about +8 MB each, estimate); per-ABI splits or an AAB avoid that.

## Problems hit and workarounds

- **Tauri ACL on remote pages.** An inline plugin's commands are rejected without an ACL manifest
  (`InlinedPlugin` in `build.rs`, then `truckbed:default` in a capability with `remote.urls`). The
  capability lists the server origin at build time; a real shell must add the chosen server's
  origin at runtime (`Manager::add_capability`), not tested here.
- **Tauri init scripts on remote URLs** depend on `WebViewCompat.addDocumentStartJavaScript`
  (WebView 124 here has it). Without it wry falls back to `onPageStarted`, which isn't guaranteed to
  run before the page's scripts. Kotlin `@Command`s are callable from JS as `plugin:truckbed|call`
  with no Rust wrapper.
- **Tauri Back**: wry and Tauri's AppPlugin register their own `OnBackPressedCallback`s; ours is
  registered later (in the plugin's `load`), so it wins.
- **Capacitor only injects its bridge into the app origin** (`appUrl`; `allowNavigation` hosts get
  the message listener but not the script). So a page you merely navigate to has no
  `window.Capacitor`. Workaround: the picker's Connect saves the URL and recreates the activity with
  `CapConfig.Builder().setServerUrl(url)`; then the server is the app origin. Changing server later
  needs a native "change server" action.
- **Capacitor has no init-script API**: shell.js is injected by our plugin with
  `addDocumentStartJavaScript`, which runs before Capacitor's own script, so shell.js waits for
  `window.Capacitor` before its first call (up to 3 s).
- **Capacitor 9 + AGP 9 built-in Kotlin**: needs `main.kotlin.srcDirs` for shared Kotlin and
  explicit `androidx.webkit` / `androidx.activity` dependencies (transitive ones aren't exported).
- **Android WebView's default `<video>` poster** (grey play icon) covers the native surface in
  Capacitor; wry supplies a blank poster. Fixed in shell.js (video opacity 0, still clickable).
- **ExoPlayer doesn't share WebView cookies**: the direct `/stream` URL needs the session cookie, so
  native copies it from `CookieManager` into the HTTP data source on every `load`.
- **HLS `BANDWIDTH` vs chunk bitrate** differ, so the playing level is matched by height.
- **Cleartext HTTP**: Tauri's template sets `usesCleartextTraffic=false` for release (overridden);
  Capacitor's `cleartext: true` writes a permissive network security config. Production needs a
  policy for LAN `http://` servers (network security config, or HTTPS-only with a LAN exception).
- **Edge-to-edge**: Tauri's template draws behind the status bar, and the UI's top bar overlaps it
  (WebView 124 gives no safe-area insets for it); Capacitor 9 insets the WebView.
- **Toolchain in Docker**: Node's `os.userInfo()` (Capacitor CLI) fails for a uid without a
  passwd entry; the runner mounts `/etc/passwd` read-only. `avdmanager` writes AVDs to
  `$ANDROID_USER_HOME/avd`. Otherwise everything built in containers without trouble: the first
  Tauri build (Rust release + Gradle download) took ~4 min, later ones ~1 min; Capacitor ~1–3 min.

## Bridge proposals (not built; apps/ui unchanged)

1. `PlayerSource` gains optional metadata (`title`, `subtitle`, `artworkUrl`) for the media
   notification and lock screen; the spike reads `document.title`.
2. When the engine isn't the browser's, the UI hides the `<video>` itself (or sets a transparent
   poster) and makes the player screen's ancestors transparent; the spike does both from shell.js.
3. `playbackCapabilities()` stays synchronous, so native must precompute it (injected
   `window.__truckbedCaps`). Document that.
4. Optional `ShellBridge.safeAreaInsets` (or CSS variables set by the shell) for edge-to-edge
   WebViews older than safe-area support.
5. `setSubtitleOffset` is optional per engine (Media3 can't); or the shell re-times cues itself.
6. Optional `ShellBridge.changeServer()` so the UI can offer "switch server" in a shell.
7. Optional `Player.pip?()` / an `isPlaying` signal the shell can use to decide PiP (the spike
   uses native `isPlaying`).

## Verdict: VALIDATED for both, recommend Capacitor (narrowly)

Both shells load the server-hosted UI, inject the bridge before the UI runs, and drive Media3
behind `Player` with the web controls composited over native video, plus background audio,
notification/lock-screen controls, PiP and system Back. The native code (~450 lines of Kotlin) and
shell.js are shared, so the framework is a thin layer either way.

**Capacitor** is the better phone shell for this architecture: a 2.5 MB APK vs 10.9 MB per ABI, ~25 MB
less memory, plain Kotlin/Gradle with no Rust, and no ACL to keep in step with user-chosen origins.
Its costs are a native-side bridge injection and a restart to switch servers. **Tauri** works too
and would make sense if the desktop app (C2) is Tauri and shared Rust matters, but on a phone the
Rust runtime only adds size and the remote-origin ACL, and the plugin model forces Kotlin anyway.
Fallback status: not needed; a native phone app in its own repo stays the fallback only if real
devices show WebView/SurfaceView compositing problems.

### Untested here (needs a real phone)
- Hardware decode of HEVC 10-bit/HDR10, Dolby Vision, AV1 on real silicon; HDR display capability.
- Audio actually heard: Bluetooth, audio focus with calls/other apps, becoming-noisy.
- PiP gestures/feel, PiP controls, auto-enter from the gesture nav; `screenrecord` didn't show video in PiP.
- Rotation/full screen on the player, gesture-nav predictive Back animation.
- Battery/thermal during long playback; process death while backgrounded.
- Subtitles (side-loaded WebVTT), multi-audio switching, 5.1 passthrough.
- Runtime Tauri capability for arbitrary server origins; HTTPS servers; Play Store review (cleartext,
  foreground-service-type declaration for media playback, remote-code policy for a WebView app
  loading its UI from a user's server).
- iOS (AVPlayer, Tauri/Capacitor iOS) entirely.
