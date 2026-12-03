# PLAN: Nitrate

Turns `IDEA.md` into an architecture and a phased roadmap, and records what has been built. It is a living document: decisions go into §0 as they're made, and each phase's entry in §5 says what shipped and what didn't. Anything marked *(proposed)* is a recommendation that still needs the owner's sign-off. The open questions are at the bottom (§6).

**Where things stand (2026-12-02):** Phases 0, 1, 4, 5 and 6 are done. Phase 2 (transcoding) and Phase 3 (ABR) are done apart from NVIDIA and Intel hardware, which wait on test hardware. The UI rework (Track D, D0–D7) is done. Track C0 (the `Player`/`Platform` interfaces) is done; its spikes wait on hardware.

## 0. Decisions log

- **2026-11-29: Client stack.** A web-first TypeScript UI, shared across every client. Condition from the user: it must be snappy and must not break between clients. That means:
  - a performance budget enforced in CI (bundle size, time-to-interactive, 60 fps scroll on virtualized grids, measured on a low-end TV profile);
  - Playwright tests running against every target's web runtime (Chromium, WebKit, the webOS/Tizen engine versions);
  - platform differences kept only behind the `Player` and `Platform` interfaces.
- **2026-11-29: Licence is GPL-3.0-or-later.** The plugin interface and SDK are MIT OR Apache-2.0 (decided 2026-12-02, below).
- **2026-11-29: Ground-up design. The native API is designed fresh.** Jellyfin compatibility, if it happens at all, is a separate, optional translation layer (`crates/compat-jellyfin`). It is off by default, scheduled late, and the core never bends to fit it. Clean-room rules:
  - no Jellyfin source is copied, translated or used as a reference for implementation;
  - the compat layer is written only from Jellyfin's published OpenAPI spec and observed client traffic;
  - "Jellyfin" is used only descriptively ("works with Jellyfin clients"), never in product names or branding.
- **2026-11-29: Metadata default is TMDB.** Nitrate registers its own project TMDB API key and bundles it, so it works out of the box, the way Jellyfin does. Owners can override it with their own key. Local NFO/sidecar files always take priority.
  - **2026-12-02: the project key is committed in the source** (`crates/metadata/src/lib.rs`), so every build includes it: source, Docker and CI alike. It's public once the repo is, as it would be in any shipped binary. `NITRATE_TMDB_API_KEY` at build time replaces it (forks), and an owner's own key wins over both. The e2e harness runs with `metadata.tmdb_enabled = false`, so CI never calls TMDB and the pixel baselines don't depend on its data.
- **2026-11-29: Scope is movies and TV first.** Music and books come later but are designed for now. The schema uses a generic `items` table (with `kind` and `parent_id`), and kind-specific detail tables, so new media kinds can be added without migrating existing data. Provider, scanner and UI interfaces take a media kind rather than assuming video. Nothing music- or book-specific gets built until after v1.
- **2026-11-29: Test hardware.**
  - NVIDIA (NVENC), AMD Radeon (VAAPI on Linux) and Intel (VAAPI/QSV).
  - Backend order: software (libx264) as the reference → **VAAPI** (one backend covers both AMD and Intel on Linux) → **NVENC** → QSV as an Intel-specific optimisation. AMF and VideoToolbox are untested and community-supported until we have hardware for them.
  - CI uses software encoding only, so every HW backend needs a scripted manual test (`dev/hwtest`) that you can run on each machine.
  - **The NVENC test card is Pascal-class, 4 GB** (GP107, 6th-gen NVENC). That gives it:
    - H.264 and HEVC 8/10-bit encode, but **no HEVC B-frames and no AV1 encode or decode**;
    - NVDEC for H.264, HEVC and VP9;
    - no consumer session cap (it's a workstation card);
    - 4 GB of VRAM, which limits concurrent 4K transcodes.
  - This is the oldest and weakest NVENC we'll support, so it becomes the floor for NVENC: ladders target H.264 or HEVC, and AV1 sources fall back to CPU decode. It is also where segment-alignment quirks get tested (fixed GOP, `-forced-idr`).
- **2026-11-29: The UI framework is React** (React 19 + React Compiler, Vite). It runs fine on 2022-era TVs if we stay disciplined:
  - virtualized rows and grids;
  - no runtime CSS-in-JS;
  - CSS transforms for focus animation;
  - lazily loaded routes;
  - a JS budget enforced in CI;
  - performance tests on real low-end TVs.

  It also keeps React Native (incl. `react-native-tvos`) open as a route to tvOS/Roku-class targets that have no WebView. Escape hatch if a TV profile misses its budget: alias `react` → `preact/compat` for that build only.
- **2026-11-29: Minimum smart TVs are 2022 models.** That means LG webOS 22 (Chromium 87) and Samsung Tizen 6.5 (Chromium M85). M85 is the floor, so the JS build target is `chrome85`. Every modern feature we rely on exists there: ES2020, MSE, fMP4 HLS through hls.js, IntersectionObserver. The CI test matrix includes a Chromium 85 profile.
- **2026-11-29: Linux and Docker are the primary targets.** Windows is secondary but supported. See §2 "Deployment".
- **2026-11-29: Production target.** Eventually a Docker VM with an NVIDIA GPU passed through. **Jellyfin stays the production server** until Nitrate is tested and stable, so nothing here may assume or touch the live Jellyfin setup.
- **2026-11-29: Image name is `ghcr.io/foreverfreed/nitrate`** (repo `ForeverFreed/nitrate`) for now.
- **2026-11-29: Default port is 8420** (Jellyfin uses 8096, so both can run side by side during testing).
- **2026-11-29: "MyFlix" is a working name only.** The conflict search found:
  - a US trademark application for MYFLIX by MyFlix Holdings LLC (serial 88028001, class 35, online film retail);
  - Hannover House's "MyFlix" streaming service;
  - an existing self-hosted media server called "Myflix" (pastapojken/farfalleflickan, AGPL, 310★, archived), plus its successor "cmyflix";
  - dozens of "MyFlix" APKs, which would cause app-store confusion;
  - "-flix" names also invite Netflix trademark objections.

  So it was renamed (see below). Rename before any public release, app-store listing or announcement. Code identifiers (`myflix-*` crates, `@myflix/*` packages, `MYFLIX__` env vars) are confined so a rename is one mechanical pass.
- **2026-11-30: Working name is now "Nitrate"** (after nitrate film stock). Every identifier was renamed: `nitrate-*` crates, `@nitrate/*` packages, `NITRATE__` env vars, the `nitrate_session` cookie, image `ghcr.io/foreverfreed/nitrate`. A quick search found no media server by that name; there is an older open-source test-case manager called Nitrate (Python) and the FilmConvert Nitrate colour plugin, both in other niches. Still a working name: do a proper trademark check before any public release. *Superseded 2026-12-02: Nitrate is the official name.*
- **2026-11-30: Base OS is Debian 13 "trixie"** (current stable) for the dev, build and release images. Phase 0 had defaulted to bookworm (now oldstable) without a decision. Trixie gives ffmpeg 7.1 (vs 5.1) and Mesa 25 in the main archive, so current AMD/Intel GPUs work without backports. A pinned ffmpeg build with every HW backend is still the long-term plan.
- **2026-11-30: `DESIGN.md` is the source of truth for the UI.** Where it disagrees with older entries here, it wins:
  - **Look:** dark only for v1 with a **warm amber accent** (`#E8A23A`), replacing "Midnight" (deep purple) and the Light/OLED/High-contrast themes. A light theme comes after v1. Atkinson Hyperlegible Next and JetBrains Mono, self-hosted. Lucide icons.
  - **Stack additions:** React Router (replaces wouter), TanStack Query (replaces the hand-rolled fetching), react-i18next, Radix Primitives behind our own wrappers, and CSS Modules over one global token file (replaces the four global stylesheets).
  - **Scope:** desktop, tablet, phone and TV/10-foot are all **v1 requirements**. The 10-foot layout and spatial navigation move out of Phase 7 into Track D. Phase 7 keeps only packaging and testing on real TVs.
  - **Constraints that stay:** the Chromium 85 floor, and a CI-enforced JS budget (re-set by D0, below). DESIGN.md's CSS must be compiled down for Chromium 85; see D0.
  - The existing UI is rewritten to match, in **Track D** (§5). Server work it needs is listed there.
- **2026-11-30: UI budgets raised for the DESIGN.md stack** (D0 measured it). The locked libraries alone are ~146 KB gzip, against the old 100 KB initial-JS budget. New CI budgets:
  - initial JS: **180 KB**, under DESIGN.md's 200 KB ceiling;
  - total JS: **300 KB**;
  - HLS engine: 130 KB, unchanged;
  - CSS: **30 KB**;
  - fonts: **80 KB**.

  TV smoothness is protected by lazy routes, virtualization, the React Compiler, and the Chromium 85 smoke test plus real-TV profiling (D7, Phase 7), not by a tighter byte cap.
- **2026-12-01: Admin-only JS has its own budget** (D5). The Server area (settings, activity, logs, about, libraries, users) and the problems indicator are lazy chunks that only admins load, so the budget script counts them as **admin JS: 60 KB** instead of total JS. TVs and everyday clients never download them. Without the split, D5 would have pushed total JS to ~318/300 KB with no effect on what a TV loads. Initial JS (what every device pays) stays 180 KB.
- **2026-12-01: On-demand JS has its own budget** (D6). The power-user layer (command palette, shortcut sheet, "More filters", bulk bar, smart-view dialog) loads only when someone opens it, so the budget script counts it as **on-demand JS: 30 KB** instead of total JS. A remote-driven TV never fetches it. Without the split, D6 put total JS at ~305/300 KB; initial JS stays 180 KB.
- **2026-12-01: Account settings apply when saved** (Phase 4). Sign-up, email, two-step sign-in, quick connect, the public address and trusted proxies carry no `x-restart`: saving them swaps the live sign-in policy (`SettingsAdmin::account_policy`). "Restart required" now compares only `x-restart` fields, so other settings can follow the same path later. Email links are built only from `server.public_url`, never from the request's `Host` (a forged header would send reset links elsewhere).
- **2026-12-01: Passkeys through `webauthn-rs` 0.6** (MPL-2.0, no OpenSSL since 0.6, so the static and Windows builds are unaffected); TOTP through `totp-rs`, mail through `lettre` with rustls. Short-lived sign-in state (second-step challenges, passkey ceremonies, quick-connect codes) stays in memory: a restart only means starting that step again.
- **2026-12-02: TV and mobile apps load the UI from the server.** The webOS, Tizen, Android TV, Android and iOS shells don't bundle `apps/ui`. Each shell is a server picker, plus the native `Player`/`Platform` bridge, plus whatever a store requires (icon, splash, a "can't reach your server" screen). After a server is picked, the shell opens that server's UI, the same build `rust-embed` already serves to browsers. Why:
  - The UI is always the version that matches the server. Installed apps update on their own schedule (store review, TV firmware, users who never update), so a bundled UI would run against older and newer servers indefinitely.
  - UI fixes ship with a server update, not with store re-approval on five platforms.
  - The cost: the first load needs the server (a media client needs it anyway), and the version skew moves to the boundary between the UI and the shell bridge. The bridge is therefore versioned (next entry), and the UI feature-detects it and degrades gracefully, e.g. falls back to hls.js when a shell has no native player.
  - Offline downloads (Later) will need the shell to cache a UI build. That gets designed with downloads, not now.
  - Desktop (Tauri) loads the UI from the server too (C2, Q14; owner decision 2026-12-02 below).
- **2026-12-02: API and bridge compatibility policy** *(proposed details, the principle is decided)*. Sharing one repo keeps clients in sync *at build time* only. Deployed clients run against servers of other versions, so compatibility is a policy, not a CI side effect:
  - **HTTP API:** `/api/v1` changes are additive only (new endpoints, new optional fields, new enum values that clients must tolerate). Removing or changing the meaning of anything needs a deprecation that lasts at least two minor server releases or six months, whichever is longer, and ends in `/api/v2`. Deprecated operations are marked in the OpenAPI document.
  - **Discovery:** the public `GET /system/info` reports the API version range the server supports and a list of feature flags, so clients check for features instead of comparing version numbers.
  - **Client identification:** every client sends its kind and version (header). The server can refuse a client below a minimum version with a clear, localizable error code rather than failing in strange ways.
  - **Shell bridge:** the `Platform`/`Player` bridge that shells inject carries its own version and capability list. The server-hosted UI must keep working with shells at least one major bridge version old, because shell updates lag behind server updates.
  - **CI:** a check compares `openapi.json` against the last released version and fails on breaking changes that lack a deprecation. Tool to be chosen when it's built.
- **2026-12-02: "Nitrate" is the official name, no longer a working name.** The last MyFlix-era identifier went with it: the dev wrapper `dev/mf` is now `dev/nitrate`, and its opt-in env vars are `NITRATE_DEV_VAAPI`, `NITRATE_DEV_VAAPI_DEVICE`, `NITRATE_DEV_HOSTNET` and `NITRATE_DEV_MEDIA_SECONDS` (were `MF_*`). The 2026-11-30 advice still stands: a proper trademark check before the first public release or store listing.
- **2026-12-02: `Player` and `Platform` interfaces before more player work.** The interfaces from the 2026-11-29 client-stack entry don't exist yet: `routes/Player.tsx` drives `hls.js/light` directly, and `lib/tv.ts` and `lib/capabilities.ts` detect the platform from the user agent and browser APIs. Every player feature added like this makes the native-player swap (Media3, AVPlayer, Tizen AVPlay, webOS native video, possibly mpv) harder. So the extraction (Track C, C0) comes before any further player features. hls.js becomes the first `Player` implementation.
- **2026-12-02: Repo boundaries. The repo stays `nitrate`.** It holds the server, `apps/ui`, the generated clients and the thin shells (Tauri, webOS, Tizen, Android TV, mobile), everything that shares the UI or must build against the same contract. Clients that share only the HTTP API live in **their own repos** (tvOS, Roku, and a native phone app if the mobile spike fails). They consume the published, versioned `openapi.json` like any third-party client, and their toolchains (Xcode, Android Studio, BrightScript) stay out of `dev/nitrate`. Generated clients for other languages (Swift, Kotlin) can be published from this repo when one of them needs it.
- **2026-12-02: Client-platform spikes move out of Phase 7** into Track C (§5), so the riskiest assumptions are tested before more UI is built on them. They are: Tauri mobile with a native player, Android TV WebView on low-end hardware, Linux desktop playback (WebKitGTK vs mpv), and native TV players for HDR/DV/passthrough. Phase 7 keeps packaging, store work and full real-TV performance passes.
- **2026-12-02: CI fits the free Actions allowance** (the repo is private: about 2,000 Linux-minutes a month). The Linux checks (x86_64 and aarch64) run on pushes and PRs to `main`, except docs-only changes. The Windows job runs weekly, on version tags and on demand. The release image (amd64 + arm64, the arm64 half compiled under emulation) is built only for `v*` tags (also moving `:latest`) and on demand, so nothing is published from `main` pushes. `dev/nitrate check` already runs the Linux checks locally before every commit. The first CI run found, and this fixed:
  - `intel-media-va-driver` is amd64-only in Debian, so both Dockerfiles install it on amd64 only;
  - Windows: tests that spelled paths with `/` (the code joins with the platform separator), and a real-ffprobe test that now needs `NITRATE_SAMPLE_MEDIA` like the other real-tool tests. A local Wine run of the Windows test binaries (x86_64-pc-windows-gnu) passed 144/144 before pushing;
  - **lost keystrokes on slow devices** (seen on the 2-core runner, reproduced with `--cpus=2`): the settings search and the "More filters" text value were bound straight to the URL, so React restored the old value before the URL caught up and the next key landed on it. Inputs that write to the URL keep a draft (`lib/useDraft.ts`);
  - the Chromium 85 smoke waited for Home's cards instead of the library page, so on a slow machine the page switch moved focus out of the profile menu mid-test. It now waits for the library page and reports the focused element on failure.
  The `admin.*` strings only the Server area's pages use moved from `en.ts` to `src/i18n/admin.ts` (loaded with those pages, like `account.ts`), which paid for the draft hook: initial JS 151.5/180 KB, total 298.3/300.
- **2026-12-02: JS/CSS size budgets are report-only for now.** The owner's call, until the app is more finished: `apps/ui/scripts/check-budget.mjs` still prints every class, but going over no longer fails `dev/nitrate check` (`NITRATE_ENFORCE_BUDGETS=1` brings that back). The Chromium 85 CSS guards keep failing the build. The plugins pages went back to React Compiler (admin JS ~60 KB). Revisit before a release.
- **2026-12-02: Plugins (Phase 6).** Decided with the owner before building:
  - **Licence:** the plugin interface and SDK (`plugin-api/`) are **MIT OR Apache-2.0**, so plugins can use any licence; the server stays GPL-3.0-or-later. Plugins are separate WebAssembly components that talk to the server only through the WIT interface, never linked into it.
  - **Install:** upload a `.wasm` file in the dashboard, or drop it into the plugins folder. Repository URLs come later: they need a signing and trust model first.
  - **Capabilities:** the manifest declares them (network hosts, storage, the events it sees); the admin approves that list when enabling the plugin, and an update that asks for more stops the plugin until it's approved again.
  - **Example plugins:** a webhook notifier, Wikidata metadata, and TVDB metadata using the owner's own API key (a plugin setting); no project TVDB key.
  - **Design, chosen while building 6a:** one world (`nitrate:plugin@1.0.0`) with every export; the SDK fills in what a plugin doesn't provide, and the manifest's `provides` says what it does. The manifest comes from an export (`manifest`), read in a sandbox with no capabilities, so a plugin is one file. Events cross as kind + JSON, so new events and fields never change the WIT types; 1.x versions only add interfaces and functions. Network access is a host function (`http-fetch`) checked against the approved hosts, redirects included, not raw `wasi:sockets` (which stay off with the filesystem and environment). Plugin ids are `snake_case`, because they name the settings table (`[plugin.<id>]` in `nitrate.toml`) and env vars (`NITRATE__PLUGIN__<ID>__<KEY>`). Each plugin runs in its own store (128 MiB memory, a time budget per call through epoch interruption); a crash throws the instance away, and three in a row turn the plugin off.
- **2026-12-02: The shell bridge and `Player` interface, as built (Track C0).** A shell injects `window.nitrateShell` before the UI loads: `{ version, name }` plus optional `tv`, `createPlayer(video)`, `playbackCapabilities()`, `isBackKey(e)`, `fullscreen`, `mediaKeys(active)`. Capability detection is per member (a missing one falls back to the browser), not a list the UI compares. `version` is the bridge's major: the UI accepts `MIN_BRIDGE_VERSION` (one major behind the current) and anything newer, and ignores an older bridge entirely with a console warning rather than half-using it. `Player` is media-element-shaped with methods for every action (no setters): bridges forward calls naturally, and React Compiler treats state objects as immutable. Native players get the page's `<video>` element and may leave it empty. The hls.js glue counts against the HLS engine budget, since it only loads with hls.js.
- **2026-12-02: Track C scope, set by the hardware at hand.** Decided with the owner before starting C1 and C2:
  - **C4 (webOS/Tizen native players) is shelved for the foreseeable future:** no webOS 22 or Tizen 6.5 TV is available to this project. Until that changes, the C4 fallback is the working assumption for those TVs (hls.js in the server UI, with the server tone-mapping or transcoding what MSE can't carry), and their Phase 7 shells and real-TV passes are on hold. The Chromium 85 floor and the 10-foot UI stay, since Android TV and browsers on TVs use them too.
  - **C3 (Android TV) waits for a real Android TV device**; the owner says when. Also check there whether a real remote's key repeat while OK is held reaches the card menu's first item (Play) once the menu takes focus: Playwright sends no repeats, so no test covers it.
  - **C1 (mobile)** builds **both Tauri 2 and Capacitor** on Android and compares them, instead of Capacitor only as a fallback. It runs on an Android emulator in Docker (KVM) first; real hardware decode, PiP feel and lock-screen behaviour are re-checked later on a real phone. **iOS is skipped** (no Mac) and recorded as untested.
  - **C2 (desktop)** covers Linux only (WebKitGTK vs libmpv). The Windows WebView2 check is deferred until a Windows machine or VM is worth setting up.
  - **Spike containers may use the desktop:** the owner allowed passing the Wayland socket, PipeWire/Pulse socket and GPU render node into spike containers (only those), so the Tauri and mpv windows can run on the dev machine with sound and VAAPI. C1's emulator runs headless anyway (evidence through `adb`), so only C2 puts windows on the owner's desktop. The toolchains (Android SDK/NDK, JDK, tauri-cli, WebKitGTK, GStreamer, libmpv) live in each spike's own Dockerfile, never on the host.
  - C1 and C2 run in parallel, each in its own worktree and branch (`spike-c1-mobile`, `spike-c2-desktop`).
- **2026-12-02: C1/C2 results, accepted by the owner the same day: Capacitor for mobile, the web player by default on desktop.** Details in `spikes/c1-mobile/README.md` and `spikes/c2-desktop/README.md`.
  - **Mobile shell: Capacitor, narrowly over Tauri 2.** Both passed everything the emulator can show (UI from the server, bridge before the UI's scripts, Media3 under a transparent WebView, background audio, lock-screen controls, PiP, Back). The native code (Kotlin `NitrateMedia`, `PlaybackService`) and `shell.js` are framework-neutral, so switching later is cheap. Capacitor wins on APK size (2.5 vs 10.9 MB per ABI), ~25 MB less memory, no Rust in the Android build, and no Tauri capability list to extend for server addresses chosen at run time. Its costs: `shell.js` is injected from Kotlin, and picking a server restarts the activity. The native-app fallback isn't needed unless a real phone shows compositing problems.
  - **Desktop: the web player by default, libmpv later as an optional engine.** WebKitGTK + GStreamer decoded H.264, HEVC 8/10-bit, AV1, VP9 and 4K on VA-API with no dropped frames and no extra dependencies; the server already covers its gaps (HDR tone-mapping, stereo downmix). libmpv under a transparent webview works on Wayland and plays everything direct (TrueHD/DTS/7.1, ASS, real tone mapping), but costs ~50 MB of libraries and has no ABR, so it waits for a "play the original" option.
  - **Q14: desktop loads the UI from the server too,** like every other shell: nothing in C2 argued for bundling.
  - **Bugs the spikes found in shipped code (fixed 2026-12-02, see the C2 bullet in §5):** (1) `WebPlayer` decides `no-picture` on `loadedmetadata`, but WebKit sometimes fires it ~7 ms before the video size (1 start in 10 on WebKitGTK), forcing a needless transcode or an error; Safari-family browsers may hit it too. (2) Engines without `SourceBuffer.changeType` (WebKitGTK) stall when ABR switches from a copied HEVC/AV1 rung to an H.264 rung: report `changeType` in the capabilities and keep such ladders in one codec. (3) Switching from the copy rung to a transcoded rung jumped the playhead 9.5 s: the copy rung's segment boundaries don't line up with the transcoded rungs in that case, despite the Phase 3c tests.
  - **Bridge additions to consider for v1 (all optional members, no major bump):** media metadata on `PlayerSource` (lock screen), a transparent-player-surface request instead of shells overriding CSS, `playbackCapabilities()` extending the browser's detection rather than replacing it, safe-area insets, `changeServer()`, a PiP hint, a shell-to-page event channel, native subtitle formats, and short-lived signed stream URLs so native players don't need the HttpOnly cookie. `setSubtitleOffset` is a no-op on Media3.

## 1. Goals, restated as requirements

| # | Requirement (from IDEA.md) | What it means in practice |
|---|---|---|
| R1 | Rust server, Jellyfin-like library sharing | Scan movies/TV, serve them to authenticated users, track watch state |
| R2 | GPU transcoding, owner picks the GPU | Hardware-accel backends (VAAPI, NVENC, QSV, AMF, VideoToolbox) plus software fallback; pick the device in the dashboard |
| R3 | Fast ABR, realtime, nothing re-encoded on disk | HLS ladder built on the fly, only the rung being watched gets encoded, segments are aligned so switches are seamless |
| R4 | Metadata from open sources | Pluggable metadata providers, local NFO/sidecar files first |
| R5 | Subtitle and audio track management | Track selection, external subs, burn-in only when the client can't render them, per-user defaults |
| R6 | One unified dashboard for every setting | A single typed settings registry. The dashboard is *generated* from it, so nothing can be left out |
| R7 | Strong plugin API, no reinstall needed | Sandboxed, hot-loadable plugins with stable interfaces |
| R8 | Optional email signup, password reset, MFA | Each one toggled by the owner; SMTP config in the dashboard |
| R9 | Multiple themes, default dark with a deep purple accent | Superseded by `DESIGN.md` (see §0): dark only for v1, amber accent, all colours from semantic tokens so a light theme is just a second token block after v1 |
| R10 | One repo for server, web, desktop, mobile and TV | Monorepo for the server, the shared UI, generated clients and thin shells, with a single API contract and CI that fails if anything drifts. Clients that share only the API (tvOS, Roku) get their own repos, and a compatibility policy covers version skew between deployed clients and servers (§0, 2026-12-02) |

## 2. Architecture overview

The target architecture. All of it exists today (the plugin host since Phase 6); HLS packaging and sessions live in `crates/transcode` rather than a separate `stream` crate.

```
                ┌─────────────────────── nitrate-server (Rust) ───────────────────────┐
 clients ──HTTP─►  api (axum)  ── auth ── settings registry ── plugin host (wasmtime) │
  (web/TV/      │      │                                                             │
   mobile/      │      ├── library (scanner, watcher, db)                            │
   desktop)     │      ├── metadata (provider trait: local, TMDB, plugins)           │
                │      └── stream (direct play │ remux │ HLS ABR transcode)          │
                │                                   └── transcoder (ffmpeg, HW accel)│
                └───────────────────────────────────── SQLite ───────────────────────┘
```

### Server stack
Built as described here; the crate for each part is in §4.
- **Runtime/web:** tokio + axum + tower. OpenAPI generated from code with `utoipa`. That spec is the contract every client is generated from (see §4).
- **DB:** `sqlx` with **SQLite only for v1** (WAL mode, zero setup). All queries go through a repository layer in `crates/db` and avoid SQLite-only SQL, so Postgres can be added later without touching call sites.
- **Media probing and transcoding:** an **ffmpeg subprocess** behind a `VideoEncoder` backend trait (`crates/transcode`). Rust ffmpeg bindings and GStreamer are both possible, but the subprocess model is what keeps HW-accel coverage broad and crash isolation free (a bad file kills a child process, not the server). Ship or point at a pinned ffmpeg build (like jellyfin-ffmpeg).
- **Background jobs:** in-process job queue (scan, metadata refresh, trickplay/thumbnail generation), visible and controllable from the dashboard.
- **Single binary.** The web UI is embedded with `rust-embed`, so `nitrate-server` alone gives a working server and UI.
- **Internal event bus** from Phase 1 (`ItemAdded`, `PlaybackStarted`, `UserCreated`…), built on tokio broadcast. Server features and, later, plugins subscribe to the same bus, so plugin hooks don't need retrofitting.

### Deployment: Linux first, Docker native
- **Tier 1, built and tested in CI for every change:**
  - Linux x86_64 and aarch64;
  - an official multi-arch **OCI image** (`ghcr.io/foreverfreed/nitrate`).
- **Tier 2: Windows x86_64.** It is built and its unit tests run in CI. HW accel uses NVENC/QSV/AMF via D3D11. No Windows-only features.
- **Container conventions:**
  - Separate volumes for `/config`, `/data` (DB, metadata) and `/cache` (transcodes, which can live on tmpfs), plus read-only media mounts.
  - `PUID`/`PGID` support, and runs as non-root by default.
  - `HEALTHCHECK` against `/health`.
  - Clean SIGTERM shutdown: active encodes are stopped and the DB is checkpointed.
  - Logs go to stdout as structured JSON or pretty text.
  - Every setting can also be overridden by an environment variable (`NITRATE__SECTION__KEY`).
- **GPU in containers:**
  - VAAPI/QSV: pass `/dev/dri`, with group mapping for `render`/`video`.
  - NVIDIA: NVIDIA Container Toolkit (`--gpus`, `NVIDIA_DRIVER_CAPABILITIES=video,compute,utility`).
  - The image bundles ffmpeg with the HW backends (Debian's build for now; a pinned build later). The dashboard GPU probe explains what's missing, e.g. "no /dev/dri in the container".
- **Bare metal** *(not built yet)*: a systemd unit with hardening (`ProtectSystem=strict`, `DynamicUser` optional), plus a tarball and an Arch PKGBUILD. Deb/RPM packages come later.
- **Paths and FS:** UTF-8 and non-UTF-8 filenames, case-sensitive file systems, network file systems (NFS/SMB, no inotify) and slow disks are all first-class. Windows path handling stays behind the same abstraction.

### Streaming and ABR (R2, R3)
Lessons carried over from the owner's earlier ABR work on Jellyfin (a separate project; only the lessons carry over, no code):
- **HLS with fMP4/CMAF segments** only. It plays natively on Apple platforms, through hls.js on web/Tizen/webOS, and through ExoPlayer/Media3 on Android/Android TV. Skip DASH.
- **Rendition identity is part of every segment URL and on-disk path** from day one (`/api/v1/playback/{session}/{rendition}/{file}`). This avoids the shared-output bug Jellyfin has.
- **Lazy per-rendition encoding.** Only the rung currently being pulled has a live encoder. On a switch, a new job starts at the requested segment. The old job is stopped, but its segments are kept so switching back is cheap.
- **Segment alignment:** forced keyframes at `n × segment_len` and a fixed frame rate on every rung. For stream-copied top rungs, use the source keyframes (needs keyframe extraction at scan time). Some HW encoders (NVENC/QSV/AMF/VideoToolbox) don't honor `-force_key_frames source`. Handle this with fixed GOP plus a scene-cut-off config per backend, and test it per backend.
- **Same codec family across the ladder.** Player ABR logic (hls.js at least) won't switch back up across codec families.
- **Two ABR signals:** client bandwidth (handled by the player's own ABR) *and* server encode speed. If the encoder drops below 1× realtime, the server stops advertising or serving the higher rungs. This is the "based on stream performance" part a plain player can't see.
- **GPU selection:** at startup, enumerate devices (`/dev/dri/renderD*`, `nvidia-smi`, etc.) and probe each backend with a 1-second test encode. Show the results in the dashboard and let the owner pick a device and a per-device max number of concurrent sessions.
- **Tone mapping** (HDR→SDR) on GPU where available. This is a later phase, but the pipeline is designed with a filter slot for it.

### Library and metadata (R1, R4, R5)
- Scanner plus filesystem watcher (`notify` crate). Fallback to periodic rescans for NFS/SMB, where inotify doesn't work. This matters for NFS-mounted libraries.
- `MetadataProvider` trait with a priority order per library. Built-in providers: **local** (NFO, sidecar images, embedded tags), **TMDB** (the de facto source, using Nitrate's bundled project key; see §0), and **OpenSubtitles** for subtitles. Everything else comes as plugins: Wikidata, TVDB, AniDB, and so on.
- Tracks: probe all audio/subtitle streams at scan time. External `.srt/.ass/.vtt` are picked up by filename convention. Text subs are converted to WebVTT for HLS. Image subs (PGS/VobSub) are burned in only when the client can't render them. Per-user language preferences decide the defaults.

### Auth and accounts (R8)
- Passwords: `argon2id`. Sessions: opaque tokens stored hashed in the DB, revocable from the dashboard. Device list per user.
- Toggles, all off by default except local accounts:
  - open signup;
  - signup with email verification;
  - invite-only links;
  - forgot-password (requires SMTP);
  - MFA via TOTP and/or passkeys/WebAuthn (`webauthn-rs`), optional or enforced per role.
- Email via `lettre`, SMTP settings in the dashboard with a "send test email" button.
- Quick-connect style device pairing (code shown on the TV, approved on the phone). Typing passwords on a TV is miserable.
- Roles/permissions (admin, user, restricted/kid) with per-library access.

### Settings registry and dashboard (R6)
- Every setting is declared once in Rust (`#[derive(Setting)]` or a schema macro) with type, default, validation, help text, category and "requires restart" flag.
- The registry exposes a JSON Schema. The dashboard **renders forms from the schema**, so a new setting shows up in the UI without any frontend work.
- Plugins register their settings into the same registry, so they appear in the same dashboard rather than in a separate plugin page.
- Settings changes are audit-logged. Export/import is available as a backup.

### Plugin API (R7): WebAssembly components (built in Phase 6; `docs/plugins.md`)
- Plugins are **WASM components** loaded by `wasmtime`, with interfaces defined in WIT files kept in this repo (`plugin-api/wit/`).
- Why WASM instead of native Rust dylibs:
  - Rust has no stable ABI, so native plugins break on every compiler or server update;
  - WASM is sandboxed (capabilities are granted explicitly: network, fs paths, DB scopes);
  - it is language-agnostic (Rust, Go, JS/TS, Python, C#);
  - it can be hot-loaded and unloaded without restarting.
- Extension points, roughly in order of value (v1 has 1–3 and 5; the rest come later as new 1.x interfaces):
  1. **event hooks** (item added, playback started/stopped, user created…);
  2. **metadata providers**;
  3. **scheduled tasks**;
  4. **custom HTTP routes** under `/plugins/{id}/…`;
  5. **settings** (via the registry);
  6. **auth providers** (LDAP/OIDC);
  7. **UI extensions**: declarative dashboard panels at first, sandboxed iframes later.
- Versioned interfaces (`nitrate:plugin@1.x`) with semver promises, plus a plugin manifest (id, version, required capabilities, min server version). Installing a plugin is done from the dashboard (upload, or the plugins folder; repository URLs later, with signing).
- Escape hatch: an out-of-process plugin over gRPC/HTTP for heavy work that WASM can't do (e.g. ML).

## 3. Clients (R9, R10). The big decision.

The hard constraint: smart TV platforms run very different stacks.

| Platform | Runtime | Shares a web UI? | Risk (see Track C) |
|---|---|---|---|
| Web | browser | yes | none |
| LG webOS / Samsung Tizen | web apps | yes, directly | hls.js/MSE covers the basics, but DV, HDR10+ and audio passthrough want the TV's own player (Tizen AVPlay, webOS native video) behind `Player` |
| Desktop (Win/macOS/Linux) | Tauri 2, web player (C2) | yes, loaded from the server | Windows (WebView2) untested, macOS (WKWebView) low risk. On Linux, WebKitGTK + GStreamer played every codec with VA-API (C2); libmpv under a transparent webview works on Wayland and can come later as an optional engine |
| Android / iOS | Capacitor + Media3 / AVPlayer (C1) | yes, loaded from the server, with a native player | Validated on an Android emulator (C1): Media3 under a transparent WebView, background audio, lock screen, PiP, Back. Real-phone decode/HDR/PiP feel and all of iOS are untested |
| Android TV / Google TV | WebView shell + Media3 | mostly; needs a D-pad focus engine (done in D7) | WebView speed on low-end sticks (Chromecast HD / Fire TV Lite class); Media3 needed for passthrough and DV |
| Apple tvOS | **no WebView** | no. Needs a native SwiftUI shell | Separate UI, separate repo |
| Roku | BrightScript | no. Out of scope / a separate future target | Separate UI, separate repo |

**Proposal:**
- **One TypeScript UI** (React + Vite; see §0) in `apps/ui`, with a responsive layout plus a "10-foot" TV layout and a spatial-navigation focus system.
- **TV and mobile shells load that UI from the user's server** instead of bundling it (§0, 2026-12-02). A shell is a server picker plus the native bridge, so the UI always matches the server it talks to.
- **One shared Rust core** in `crates/client-core` with the API client, models, sync/offline logic and download manager. It is compiled to native for Tauri and to WASM where useful.
- **The API client is generated** from the server's OpenAPI spec into both Rust and TS. CI regenerates it and fails on any diff, so in-repo clients and the server can't drift *at build time*. This is the whole point of the monorepo. Deployed clients still meet servers of other versions; the compatibility policy in §0 (2026-12-02) covers that.
- **The player is the one piece that goes native per platform**, behind a single `Player` interface: hls.js on web/TV-web, Media3/ExoPlayer on Android, AVPlayer on Apple, possibly AVPlay/native video on TVs; the web player on desktop, with mpv as a later option. The UI code doesn't change. Everything else that differs (back key, media keys, fullscreen, keep-awake, casting, device name, deep links) sits behind a `Platform` interface. Both interfaces exist since Track C0.
- tvOS comes later, in **its own repo**. It gets either a thin native SwiftUI app reusing `client-core` through UniFFI-generated Swift bindings, or `react-native-tvos` reusing UI logic. Decide when we get there.

Alternatives considered:
- **Flutter + flutter_rust_bridge:** good on mobile and Android TV, no webOS/Tizen.
- **Dioxus/Slint (all Rust):** elegant, but video playback and TV support are immature.

The web-first approach covers the most platforms with one UI codebase.

### Theming
- Defined by `DESIGN.md` §3–4. All tokens (colour, type, space, radius, elevation, motion, z-index) live in one CSS file (`apps/ui/src/styles/tokens.css`). Components use semantic tokens only, enforced by stylelint.
- v1 is dark only. A light theme comes later as a second token block, with System/Dark/Light per user. For native shells, constants are generated from `tokens.css` when those shells exist; `packages/themes` is dropped until then.

## 4. Repository layout

What exists today, with planned parts marked *(planned)*:

```
nitrate/
├── Cargo.toml                 # workspace
├── crates/
│   ├── server/                # binary: nitrate-server (CLI, config, UI embedding, lifecycle)
│   ├── api/                   # axum routes + OpenAPI (utoipa)
│   ├── core/                  # domain types shared by server + clients
│   ├── db/                    # sqlx, migrations (SQLite; Postgres-ready)
│   ├── events/                # internal event bus (tokio broadcast)
│   ├── library/               # scanner, watcher, probing
│   ├── metadata/              # local NFO/artwork + TMDB
│   ├── transcode/             # playback decision, ffmpeg driver, HW backends, HLS sessions, ABR ladder
│   ├── auth/                  # accounts, sessions, TOTP, passkeys, email
│   ├── settings/              # registry + schema export
│   ├── plugin-host/           # wasmtime host: sandbox, manifests, capabilities, events, tasks
│   └── client-core/           # shared client logic for Tauri/UniFFI (planned)
├── plugin-api/                # WIT interface, Rust SDK, example + test plugins (MIT OR Apache-2.0, own workspace)
├── apps/
│   ├── ui/                    # TS UI shared by web, desktop, mobile, TV (layout: DESIGN.md §18)
│   ├── tauri/                 # desktop shell, web player (planned, Phase 7)
│   ├── capacitor/             # Android/iOS shell with the native player (planned, Phase 7)
│   ├── webos/  tizen/         # shell: server picker + bridge; loads the UI from the server (planned)
│   └── android-tv/            # same, plus the Media3 bridge (planned)
│                              # tvOS and Roku: separate repos (§0, 2026-12-02)
├── packages/
│   └── api-client-ts/         # GENERATED from openapi.json
├── openapi.json               # GENERATED, committed, CI-checked
├── settings.schema.json       # GENERATED, committed, CI-checked
├── docker/                    # release Dockerfile, entrypoint, compose examples (VAAPI, NVIDIA)
├── packaging/                 # systemd unit, PKGBUILD, Windows (planned)
├── dev/                       # Docker-based toolchain (dev/nitrate), scripts, sample media generator, hwtest
├── spikes/                    # throwaway experiments with written verdicts (d0-stack)
└── docs/                      # user-facing docs (settings.md is the dashboard's "Learn more" target)
```

Tooling: `cargo` workspace and `pnpm` workspace. The single entry point is `dev/nitrate` (`dev/nitrate image|check|codegen|ui|ui-e2e|server|ui-dev|gen-media|<cmd>`), which runs everything in the Docker dev image (`dev/Dockerfile`), so nothing gets installed on the host. CI runs the same `dev/nitrate check`.

## 5. Phases

Each phase ends with something runnable. The first goal is a **walking skeleton**: a thin path through the whole stack before any single part gets deep. Foundations that everything else depends on (settings registry, auth, event bus) are built first, so later phases never have to retrofit them.

- **Phase 0: Skeleton.** ✅ Built 2026-11-29 (local `dev/nitrate check` green; GitHub Actions first ran on 2026-12-02, see §0). Toolchain: Rust 1.100, axum 0.8, utoipa 5, schemars 1, figment 0.10; React 19.3 + React Compiler 1.0, Vite 8 (Rolldown), TypeScript 7 (the API-client package pins TS 5.9 because openapi-typescript still needs it); pnpm 10.
  - Cargo + pnpm workspaces and a Docker dev toolchain.
  - CI: fmt, clippy, tests, codegen-drift check, Linux x86_64/aarch64 + Windows builds, and the OCI image.
  - **Settings registry core**: typed declarations, file + env-var layering, JSON Schema export.
  - Sample-media generator (H.264/HEVC/HDR/multi-audio/subbed clips).
  - `/health`, OpenAPI export.
  - An empty React UI that calls the server through the generated client.
  - Runs in Docker from day one.
- **Phase 1: Library, accounts and direct play.** ✅ Built 2026-11-29 in three checked chunks: 1a (database, event bus, auth, library scanning), 1b (metadata, HTTP API, server wiring), 1c (web UI, real-ffprobe tests, release image and docs).
  - **Basic auth**: first-run admin setup, users, roles, per-library access, login/logout, hashed session tokens.
  - **Event bus**.
  - Generic `items` schema; **movie and TV libraries** (series/season/episode).
  - Scanner + watcher with NFS fallback, ffprobe and keyframe extraction.
  - Local/NFO + TMDB metadata, browse grids, direct play in the browser (HTTP range), watch state/resume.
- **Phase 2: Transcoding.** ✅ Done 2026-11-30 except NVENC and Intel in 2c, which wait on test hardware. Sub-phases, each committed separately:
  - **2a. Pipeline.** `nitrate-transcode` crate:
    - a playback decision (direct play / remux / transcode, with reasons) from client capabilities;
    - an ffmpeg command builder and a `VideoEncoder` backend seam, with software x264 as the reference;
    - HLS fMP4 single rendition with server-generated VOD playlists, so seeking anywhere works immediately;
    - per-rendition job directories, lazy restart on seek, throttling, idle cleanup.
    - API: `POST /items/{id}/playback`, plus `/playback/{session}/...` for the playlists and segments.
  - **2b. Tracks.** Done 2026-11-30.
    - Audio: any track, by starting a session with `audioStreamIndex` (track switches start a new session at the current position).
    - Playback info lists subtitle tracks (`s<index>` embedded, `x<id>` external) with a format (`text`/`image`) and, for text, a WebVTT URL. WebVTT is converted once per track and cached; it stays on the source timeline, so it lines up with direct play and HLS.
    - Burn-in via `burnSubtitle`: image subtitles (PGS/VobSub/DVB) are overlaid, and text ones (embedded or external, keeping ASS styling and the file's embedded fonts) are rendered with libass. Subtitles are drawn after tone-mapping and before scaling.
    - External files that aren't UTF-8 are read as Windows-1252.
    - Test media gained `Subtitle Test (2022)`: styled ASS and PGS (from `dev/scripts/make-pgs.py`, since ffmpeg can't encode image subtitles from text), plus an external `.fr.ass`.
    - ffmpeg quirks (re-checked on 7.1): a `.sup` input is shifted to start at 0 unless `-copyts` (gen-media checks the first caption is at 1 s); an image caption already on screen where a job starts isn't drawn. On 5.1, a stream-copied audio track also delayed image subtitles after a seek, so image burn-in re-encoded audio; that's gone on 7.1 and audio is copied again.
  - **2c. GPU.** VAAPI done 2026-11-30 (AMD tested); NVENC and Intel still to do.
    - Probe at startup: `vainfo` for decode/encode profiles, then a one-frame `h264_vaapi` encode and a `tonemap_vaapi` test through ffmpeg. Settings: `transcoding.hardware_acceleration` (`auto`/`none`/`vaapi`) and `vaapi_device`. `GET /system/transcoding` reports the encoder, device and capabilities.
    - Pipeline: GPU decode when the driver decodes the codec/bit depth (else CPU decode and upload), GPU scaling, H.264 VBR with forced keyframes on segment boundaries. Tone-mapping on the GPU where the driver has a filter (Intel), else scale on the GPU first, then tone-map on the CPU at the output size (4K HDR: ~3x faster than tone-mapping at 4K). Subtitles are burned in on the CPU at the output size.
    - A session whose GPU job fails before its first segment continues in software. Init segments are byte-identical across restarted VAAPI jobs.
    - `dev/hwtest vaapi [node]` runs the GPU tests (`NITRATE_DEV_VAAPI=1` passes only the render node into the dev container).
    - Tested on a Radeon 860M (RDNA 3.5, gfx1152), Mesa 25.0.7 (trixie), ffmpeg 7.1: H.264 decode, HEVC 10-bit HDR (CPU tone-map), MPEG-4 (CPU decode), PGS and ASS burn-in, from the start and after a seek. 4K HDR → 1080p: ~3x realtime; 1080p H.264: ~10x.
    - Findings: bookworm's Mesa 22.3 couldn't drive current AMD GPUs (`vaInitialize` fails); one reason for moving to trixie. Mesa has no VAAPI tone-mapping. On RDNA 3.5 Mesa logs `SIVPE ERROR ... si_vpe_construct_blt` for some scale_vaapi conversions, but the output is correct. The GPU also encodes HEVC and AV1 (ffmpeg 7.1 has `av1_vaapi`); output codecs beyond H.264 come with ABR (Phase 3). The release image is large (~840 MB: ffmpeg, Mesa and LLVM).
  - **2d. UI.** Done 2026-11-30.
    - Player: asks `POST /items/{id}/playback` with what the browser can decode (MSE probes) and the screen's height, plays direct files natively and HLS through hls.js (light build, loaded only when needed; native HLS only without MSE). Menu for audio track, subtitles (text as WebVTT `<track>`s, image ones and "original styling" ASS burned in) and a quality cap. Changes that alter the stream restart the session at the current position; a file the browser fails on is retried once as a transcode. Sessions end on leaving the player or the page.
    - Settings: `GET /settings` (schema, values with secrets masked, env-set keys, restart-required flag) and `PUT /settings/{section}` (validated before writing; keeps comments and other sections of `nitrate.toml`; `null` resets to the default; masked secrets keep their value). Admin → Settings renders a form per section from the schema, with a transcoding-hardware panel and a GPU picker.
    - Budget: hls.js counts against its own 130 KB budget (112 KB), so it can't hide app growth.
  - Findings from the ffmpeg spike, 2026-11-30 (found on 5.1, still true on 7.1 unless noted):
    - The hls muxer rebases every job to t=0. `-output_ts_offset T` plus `-hls_segment_options movflags=+frag_discont` keeps restarted jobs on the source timeline.
    - `-fflags +bitexact` (plus the per-stream flags) makes `init.mp4` byte-identical across restarts.
    - Matroska input seeks land one GOP early in copy mode, so ffmpeg's segment numbers can't be trusted. The server reads each finished segment's `tfdt` and files it under the matching playlist index.
    - Transcode segments are fixed at 6 s, with forced keyframes and scene-cut off. Remux segments are one per source GOP, from the keyframe index; with no index, fall back to a transcode.
    - A transcode job started with an input seek must also cut at the output (`-ss 0` after `-i`): the seek lands on the keyframe before the start, decoded video is trimmed, but stream-copied audio keeps the packets in between. They reached segments seconds early, and hls.js then reported the wrong duration (26 s for a 20 s clip). Tests check every track of a seeked segment starts on its boundary.
- **Track D: Design system and UI rework (`DESIGN.md`).** ✅ D0–D7 done 2026-11-30 to 2026-12-01; the UI described in `DESIGN.md` v0.11 is built. Left from it: Storybook and component-level visual baselines, plus real-TV profiling (Phase 7). Latest budgets (measured 2026-12-02, after Track C0): initial JS 151.8/180 KB, total JS 299.4/300, admin 45.1/60, on-demand 13.0/30, account 30.9/40 (proposed class, §6 Q17), HLS engine 112.4/130, CSS 24.5/30, fonts 57.3/80. Budgets are report-only for now (§0, 2026-12-02). Original framing: runs alongside the numbered phases. D0–D2 go before Phase 3 because every screen built on the old base is rework later. D3–D4 follow. D5 merges with Phase 5, D6 comes after it, and D7 must land before v1. Every stage passes the `DESIGN.md` §19 checklist, with screenshots at `xs`/`md`/`lg`/TV. Each stage also walks the §17 edge-case catalog for the screens it touches.
  - **What gets rewritten:** all UI styling (`theme.css`, `app.css`, `admin.css` and `player.css` become `tokens.css`, `base.css` and per-component CSS Modules). The rewrite also covers:
    - `Shell` (top bar → sidebar; this replaces the top-right Admin button from `626fc80`), `Cards`, `States`, `Dialog` (→ Radix) and `TechDetails` (→ ⓘ panel);
    - the player chrome and menus;
    - `AdminSettings`, plus the routing and data layers.

    Things that stay: the playback/hls.js session logic, browser capability probing, the generated API client, and all server code apart from the additions below.
  - **D0. Spike.** Done 2026-11-30; see `spikes/d0-stack/README.md`. The whole stack runs on a real Chromium 85 (85.0.4183) with no polyfills. Lightning CSS lowers logical shorthands, `inset` and nesting. Avoid logical border radii (they become a bulky `:lang()` fallback). The libraries cost ~146 KB gzip before app code, so the budget changes (see §0). Chromium 85 runs in the dev container (`dev/scripts/chromium85.sh`, driven by puppeteer-core 5.2). Original brief: (throwaway, `spike` skill). This checks that the stack `DESIGN.md` locks in can run on Chromium 85 within budget:
    - Build a minimal app with React Router, TanStack Query, react-i18next, Radix (menu, dialog, slider, tooltip), lucide-react, and CSS Modules through Lightning CSS targeting `chrome85`. Run it in a real Chromium 85 build (webOS 22 is Chromium 87; Tizen 6.5 is M85).
    - Find out:
      - which libraries use APIs newer than Chromium 85 (`Array.prototype.at`, `Object.hasOwn`, `structuredClone`…), and whether a small targeted polyfill set covers them;
      - whether Lightning CSS compiles logical properties and `inset` down, since Chromium 85 has neither and §15 requires logical properties (`aspect-ratio` and bare `:focus-visible` have no fallback, so lint bans them);
      - the gzip cost of each library against the 100 KB initial budget. If the locked stack can't fit, raise the budget with a logged decision, never above `DESIGN.md`'s 200 KB;
      - the subset font sizes, which set a fonts budget;
      - how to run Chromium 85 under Playwright in the dev container.
  - **D1. Foundations.** Done 2026-11-30. The old UI was replaced wholesale rather than ported screen by screen, so the existing screens (home, library, item, search, profile, player, admin) were rebuilt on the new base here; their §6–§8 redesigns are still D3–D5. Notes:
    - **Chromium 85 CSS:** Lightning CSS can't lower logical *shorthands* with `var()` values (all of ours), and lowers start/end offsets to `:lang()` selectors Chromium 85 drops. The first real-app run had the sidebar off-screen and no page gutters. Longhands plus `[dir="rtl"]` overrides now; stylelint bans the rest, and the budget script fails on either pattern in built CSS (DESIGN.md v0.3, §18.1).
    - **Tests:** `dev/scripts/ui-e2e.sh` (in `dev/nitrate check`) starts a throwaway server, runs setup and a scan on the synthetic media, then the Chromium 85 smoke (sign-in, layout, menus, Back, search, admin, phone tab bar) and Playwright (axe WCAG 2.1 AA, no horizontal overflow, no script errors, URL state; every screen at `xs`/`md`/`lg`/TV). Pixel-baseline visual regression waits for D3, when the screens stop changing.
    - **Lint:** TypeScript 7 has no API yet, so `typescript` is aliased to `@typescript/typescript6` for typescript-eslint; `tsc` is TS 7 (`@typescript/native`).
    - **Budgets at D1:** initial JS 173/180 KB (react-dom ~60, i18next ~15, router ~12, query ~11, Radix ~25); total JS 251/300; CSS 12/30; fonts 57/80. Later trimmed to **138.3/180 KB** (`d2e1873`, 41.7 KB headroom) by deferring `Home`, `ProfileMenu`, `Toaster` and Radix tooltips (`AGENTS.md`).
    - **Moved to D3:** Storybook (with the card/row/table variants it's for).

    Original scope:
    - **Tokens and styles:** `tokens.css` exactly as in §4. `base.css` holds the reset, `@font-face` (self-hosted, subset woff2, OFL licence files in the repo), the 2px accent focus ring and reduced-motion rules, with `color-scheme: dark`.
    - **Lint:** stylelint (no raw colours, px font sizes or z-index outside `tokens.css`; logical properties; the Chromium 85 bans), ESLint with `jsx-a11y` and `react-hooks`. Both run in `dev/nitrate check`.
    - **Structure and libraries:** an `@/` alias and the `DESIGN.md` §18 folder layout (`components/`, `api/`, `i18n/`, `routes/`). wouter → React Router. Data → TanStack Query hooks in `src/api/`; they wrap `@nitrate/api-client`, so the AGENTS.md rule holds.
    - **Strings and formats:** every string moves to `i18n/en`. `Intl` formatters cover dates, sizes and numbers, plus the §7.2/§14 formats (`1h 52m`, `32m left`, relative dates, plurals). Server-supplied reasons are shown as codes mapped to localized text, never server English.
    - **Components:** `@/components` Radix wrappers (button and icon button with tooltip, menu and context menu, dialog/bottom sheet, popover, select, tabs, switch, slider, toast), plus skeleton (300 ms delay), badge, chip and disclosure.
    - **State views:** the full §9 set (empty variants, inline and page errors with Details, offline banner, permission denied, not found, top progress line).
    - **Tooling and docs:**
      - Storybook in the dev container, with every component in every state;
      - Playwright visual regression and axe at `xs`/`md`/`lg`/TV, plus the Chromium 85 run, all added to `dev/nitrate check`/CI;
      - AGENTS.md points UI work at `DESIGN.md`.
  - **D2. App shell and navigation (§5).** Done 2026-11-30. The shell shipped with D1; D2 verified and fixed the §5 behaviour, covered by `apps/ui/tests/shell.spec.ts` at every tier:
    - Back closes a dialog first, and closing with Esc leaves no stray history entry. Detection moved to `popstate`, because a fast Back right after opening was missed.
    - Back restores list scroll. Fixed: the position was saved after the next page rendered, when the browser had already clamped it to the shorter page.
    - The collapsed rail lost every style (NavLink's function `className` inside a Radix Slot); active links are now styled from `aria-current`.
    - Sidebar state is remembered, search lives in the URL, deep virtualized pages load.
    - `gen-media` now builds the 260-title `many/` library (hard links, ~50 KB) that these tests scroll through.

    Original scope:
    - **Layouts:** a sidebar at `lg` (Home, libraries, Search, then admin items under a divider; collapsible, remembered). Icons only at `md`. On phones, a bottom tab bar: Home, Search, Libraries, Profile, with Downloads added when offline downloads exist. The top bar holds the title/breadcrumb, a search trigger, the admins' active-sessions indicator and the profile menu.
    - **URLs and navigation:** every view, filter, sort, tab and open panel lives in the URL. Back closes overlays first, and scroll position is restored.
    - **Search:**
      - a page for titles and people;
      - server: a search endpoint (none exists yet).
  - **D3. Browse and details (§6.2–6.4, §7).** Done 2026-12-01. Notes:
    - **Built:** cards with Play/⋯ on hover/focus, long-press and `W`/`.`/`Shift+F10`, colour fill then fade-in for artwork, opt-in 4K/HDR badges; the library grid/list toggle with filter chips (watched, resolution, HDR, codec, added, missing info) and six sorts, all URL-backed and remembered per library; the shared `DataTable` (sticky header, sortable/resizable/toggleable columns, virtualized); details page with logo title, "Play ▾" (from the beginning, version picker; the default version is the best one this device plays directly), `W` with Undo, "More like this", and Technical details whose open state is remembered, with admin actions inside. Preferences (badges, autoplay, single-key shortcuts) are on the Profile page until D5.
    - **Server:** `GET/PUT /me/preferences`, `GET /libraries/{id}/filters`, `GET /items/{id}/similar`, filter params on library items, image colours, article-insensitive sort keys, `MIN_RESUME_MS` at 2 min.
    - **Tests:** `tests/browse.spec.ts` (per-tier viewer accounts, so remembered views don't leak between runs).
    - **Not done, moved:** square cards (no music libraries yet) and middle-truncated, click-to-copy paths in tables (with the admin file views, D5); Storybook and pixel baselines (D6, when the screens stop changing); a series-level "Play next episode" button (D4, with next-episode logic).
    - **Cards:** poster, landscape and square; artwork box reserved, fallbacks, blur-up/dominant colour; watched, progress and unplayed overlays; technical badges behind the user toggle. Hover/focus shows play and ⋯; long-press opens the menu.
    - **Rows and library views:** rows hide when empty and scroll by arrows, swipe or D-pad. The library grid is fluid and virtualized. A list view uses a shared table component (sticky header, sortable/resizable/toggleable columns, mono middle-truncated paths, click-to-copy). Filter chips and sort are URL-backed and remembered per library.
    - **Details page:** in the §7.4 order, with a collapsed ⓘ Technical details panel and admin actions. Multi-version items get a version picker and a "Play ▾" split button. Mark watched (`W` and the ⋯ menu) offers undo.
    - **Server:**
      - a per-user preferences store and API (badges, density, autoplay, subtitle styling, disclosure state, per-library view/sort/filters/columns, shortcut toggle);
      - a dominant colour or tiny placeholder per image;
      - "not started" goes from 30 s to 2 min (`MIN_RESUME_MS`), per §7.3;
      - article-insensitive sort keys and locale-aware collation;
      - filter fields: resolution, codec, added date, size, missing metadata.
  - **D4. Player (§8).** Done 2026-12-01.
    - **Controls:** separate Audio and Quality menus with human track labels (language, codec, channels, title; Forced/SDH/Commentary/image tags, no duplicate `"Stereo · Stereo"` or `"Commentary (Commentary)"`); quality menu lists every HLS rendition with its bitrate and the live Auto level, switching in place without a new playback session; loading indicator (`PlayerControls`, delayed 300 ms, outside the idle-fading controls, `aria-busy` + polite live region, reduced-motion static ring + label) on startup, seeks and buffering; speed-aware ABR capping. A cast button appears in the top bar only when the browser's Remote Playback API reports a device for a direct-play URL (MSE/hls.js streams can't be cast; Chromium on Android and some TVs).
    - **Scrub bar:** chapter ticks (`ChapterTicks` in the `Slider` track overlay); the slider's accessible value includes the current chapter title.
    - **Advanced layer:** playback info overlay (`I` or the top-bar info button: direct/remux/transcode and why, source and current stream, buffer, dropped/decoded frames, encoder speed). Subtitle timing lives under "Advanced" in the subtitles menu (±0.25 s steps, reset): WebVTT cues shift on the client (`lib/subtitleOffset.ts`, absolute so steps never drift); burn-in sends `subtitleOffsetMs` (±10 min) and restarts at the current position 800 ms after the last step. Not remembered between titles.
    - **Shortcuts:** the full §8.1 set in `handlePlayerKey`: `C` and `A` cycle subtitles (Off → each track) and audio, `N` next episode, `0–9` jump to 0–90 %, `Shift+←/→` previous/next chapter (back within 3 s of a chapter start goes to the one before), or ±60 s without chapters.
    - **Errors:** the overlay keeps the last frame, says what happened in plain words, offers one action (Retry, or "Try a lower quality" for unsupported media) and hides the technical reason behind a "Details" toggle.
    - **Next episode:** `GET /items/{id}/next-episode` (series → first unwatched; episode → the following one, across seasons, skipping missing files). The player shows a bottom-right prompt at the end that counts down 10 s when the "Play the next episode automatically" preference is on, waits otherwise, and is cancelable; the series details page gets a "Play next episode" button.
    - **Remembered tracks:** `GET/PUT /items/{id}/track-preferences` stores audio and subtitle identity (language, title, channels / forced, SDH, burn) per user per series (`user_series_tracks`); the player matches them against each episode's tracks before starting, and an explicit "Off" is remembered too.
    - **Probe:** commentary disposition (`isCommentary` on streams and subtitle tracks) and chapters (`media_chapters`, exposed on `MediaFileDto` and `PlaybackInfo`). Files probed before this refresh once on the next scan (`probe_metadata_at`).

      Intro/credit markers and thumbnail previews stay under Later.
  - **D5. Settings and admin (§11, §6.4–6.8). Merged with Phase 5.** Done 2026-12-01: D5a (server) and D5b/c (UI). DESIGN.md v0.6 records the design decisions.
    - **D5a, server (done):**
      - **Schema:** `x-category` (the dashboard page; a section's `SettingsSection::CATEGORY`, overridable per field), `x-advanced`, `x-docs` (relative links resolve against `docs/`; `docs/settings.md` is the "Learn more" target). A field's title is the first doc paragraph when it's a short line; wrapped lines are joined. Every server setting now has a title and a one-line plain description. Everything read only at startup is marked `x-restart` (server name, sessions, logging were missing it). `software_preset` became an enum.
      - **Saving:** `GET /settings` returns a version per section; `PUT` with a stale `If-Match` is a 412 `settings_changed` and writes nothing. Every change is audit-logged (`settings_audit`, migration 0006; `GET /settings/audit`, secrets masked, usernames kept after deletion). `GET /settings/export` gives a `nitrate.toml` without secrets; `POST /settings/import` validates the whole file first and keeps settings it doesn't mention.
      - **Restart:** `POST /system/restart` shuts down gracefully (connections, encoders, DB checkpoint), then the binary re-execs itself with the same arguments (same pid on Unix, so Docker and systemd don't notice; Windows spawns and exits). Verified on the dev server: back within a second.
      - **Live:** a tracing layer keeps the last 5000 log lines in memory (`GET /system/logs`, level/text/after filters). `GET /events` is SSE: bus events filtered per user (own watch state and account, accessible libraries; admins get all), `ready`/`lagged` for refetching, and for admins `activity`/`sessions` on change and log lines with `?logs=true`.
      - **Admin data:** `GET /system/problems` (ffmpeg/ffprobe missing, GPU fallback, missing library folders, errors logged in 24 h, restart pending; codes plus params, so clients localize). Devices: `GET/DELETE /me/sessions[/{id}]`, `GET/DELETE /users/{id}/sessions`. `GET /playback` names user, title, episode and position. Bulk `POST /items/bulk/played|refresh` carry on past failures and list them (UI in D6).
      - **Export/import** carry only what the config file sets: no defaults (so later versions' defaults still apply), no secrets, no settings from environment variables (import skips those too; they describe the deployment).
      - **Shutdown** ends the live event streams (`Lifecycle::begin_shutdown`), so a restart doesn't wait out the 10 s grace period while clients are connected.
      - **Not done:** localized schema text (descriptions are server English, like before).
    - **D5b/c, UI (done):**
      - **Areas:** "My settings" (`/settings/<page>`: profile, playback, subtitles, display, devices) and "Server" (`/admin/<page>`: general, libraries, users, transcoding, networking, activity, logs, about, plus a page for any unknown `x-category`). Sticky sub-nav with search; on phones the index is the page list. The sidebar's admin group is "Server settings" and "Activity"; ProfileMenu and the phone Profile tab lead to My settings. `/profile` and `/admin/settings` redirect.
      - **Server form** (`routes/settings/SettingsForm.tsx`): one form per page across sections, built from the schema (title, description, default, reset, restart marker, Learn more, env-set read-only, secrets, choices, number limits). Advanced is collapsed and remembered per page. Sticky save bar; 412 conflicts offer "Load their changes" / "Save mine anyway". Restart notice with confirmation, `/health` polling and refetch. URL-backed search across pages that focuses the field.
      - **Leave guard without a data router:** `useLeaveGuard` (`lib/useBackToClose.ts`) holds in-app links, catches Back with a same-URL history entry, and adds `beforeunload`. `createBrowserRouter` would have cost ~18 KB of initial JS.
      - **Live:** one EventSource for the app (`api/events.ts`, lazy): refetch on reconnect/`lagged`, own watch state from other devices, library changes; admins' activity and sessions go straight into the query cache and polling slows while connected.
      - **Operations:** Activity (scan progress with phase, queue, playing-now table with Stop), Logs (virtualized live tail, level and text filters in the URL, pause, download, click to copy), problems indicator in the top bar (admins, only when there are problems), About (info, restart, export/import, settings history), devices with sign-out, "Sign out everywhere" per user.
      - **Subtitles:** size, background, colour (white/yellow/cyan/green) and letter edges (outline/drop shadow/raised/depressed/none) apply in the player through `::cue`, with a live sample on the page.
      - **Fixed on the way:** dialogs dropped the URL's query string (`useBackToClose`); the lazy app-wide TooltipProvider remounted the app when it loaded (each tooltip now has its own provider); DataTable header roles (axe).
      - **Budgets after D5:** initial JS 141.7/180 KB, total 280.3/300, admin 37.4/60.
    - **Cleanup (done 2026-12-01):**
      - **Contrast:** `--danger-text` (`#EC6E64`, ≥ 4.5:1 up to `--surface-3`) for destructive and failed text: the Danger button, danger menu items and badges, field errors and error toasts (`--danger` text was 3.9:1 on `--surface-3`). Sign out (device, other devices) and Stop playback now use the Danger button.
      - **Conflicts:** `settings.spec.ts` causes a real 412 (another admin's save through the API while the form is open) and checks both "Load their changes" and "Save mine anyway".
      - **Rescan hints:** `x-rescan` on metadata language, TMDB and artwork downloads. Saving one (with libraries present, also by import) sets `metadata_refresh_suggested` in `meta`; `GET /settings` reports `metadataRefreshSuggested`, every Server page shows a notice with "Refresh all metadata" (only after a pending restart), and `POST /libraries/scan?refreshMetadata=true` clears it. Fields carry "Existing titles change after a metadata refresh" and a Learn more link.
      - **Scan failures:** each library stores the last scan's failures (`last_scan_failures`, migration 0008: unreadable files, probe and metadata failures; missing folders stay their own problem). `GET /system/problems` reports `scan_failures` (warning) until a clean scan; the indicator links to the log's warnings.
    - **Layout:** "My settings" and "Server" are separate areas, each with a left sub-nav and a search field. Each page shows common options first, with a collapsed Advanced section. Every field shows its effective default and a reset button.
    - **Saving:** server settings use an explicit save with a sticky bar and an unsaved-changes guard; user preferences save automatically with a "Saved" confirmation.
    - **Restart:** changes that need a restart say so before saving and offer "Restart now".
    - **Admin screens:** tables, destructive confirmations that name the consequence, a live log tail (virtualized, mono), an activity panel with determinate progress for scans and jobs, an active-sessions view, and a single server-problem indicator for admins.
    - **Server:**
      - `x-category`, `x-advanced`, `x-docs` and `x-rescan` schema extensions, with every description in plain language;
      - an ETag/`If-Match` check on `PUT /settings/{section}` for the last-write warning;
      - a restart action;
      - an SSE event stream from the event bus (scan/job progress, logs, sessions, and watch-state changes from other devices);
      - bulk endpoints that report partial failures.
  - **D6. Power-user layer (§10).** Done 2026-12-01 (D6a palette/shortcuts, D6 server, D6b/c UI). DESIGN.md v0.9 records the details.
    - **Command palette** (`Ctrl/⌘+K`, lazy): titles (quick search), pages, every My settings and Server setting, actions (scan, refresh all metadata, restart via About's confirmation, sign out), shortcut hints, recent choices first. Choosing replaces its history entry, so Back returns to where it was opened.
    - **Global shortcuts** (`lib/globalShortcuts.ts`): `/` (the page's own search field, else Search), `G then H/L/S`, `?` cheat sheet (also a button in My settings > Display). Single-key ones follow the preference; none fire while typing or in an overlay.
    - **Multi-select:** `X`, the corner checkbox, the card menu's "Select", or a checkbox column in list view; while selecting, click/Enter select (Shift: range), `Ctrl/⌘+A` selects the whole view (`GET /libraries/{id}/items/ids`), `Esc` clears. A selection store keeps a card's re-render local (§16). The bulk bar marks watched/unwatched and refreshes metadata (admins), 1000 ids per request with progress; failures stay selected with "View details".
    - **More filters:** a rule builder (all/any, one level of nested groups) over title, genre, year, rating, runtime, resolution, codec, HDR, added, size, watched, missing info; server model in `nitrate_db::items::FilterExpr`, sent as `filter` JSON, kept in the URL (`where`).
    - **Smart views:** `smart_views` (migration 0009), `/me/views`; "Save view" on a library, listed in the sidebar (and the phone Libraries tab), with save changes, rename, save as new, delete with Undo. A smart view's changes aren't remembered as the library's view.
    - **Not done:** "Add to collection" and "Delete" bulk actions (no collections or item deletion yet); people in the palette (no people data yet); Storybook and pixel baselines (moved to D7, when TV mode stops changing the screens); reordering smart views.
  - **D7. TV and touch (§12).** Done 2026-12-01 (D7a 10-foot mode and remote navigation, D7b touch, D7c pixel baselines; built on branch `d7-tv-touch`, merged into `main` the same day). DESIGN.md v0.11 (§4.9.1, §12.2, §12.4) records the details.
    - **10-foot mode:** per device, not per user (`lib/tv.ts`, localStorage): Automatic for TV user agents (webOS/Web0S, Tizen, SMART-TV, Android/Google TV, Fire TV, BRAVIA, HbbTV), or On/Off in My settings > Display > TV layout; `?tv=1/0/auto` for testing. `data-tv` on `<html>` (set before first paint) switches one token block: type ×1.5 via the root size, controls/icons/sidebar/top bar scaled to match, posters 240–300 px, a focused card at 1.08 with the accent ring, 5% overscan margins on the shell and the player chrome. The full sidebar stays (expanded at ≥ 1200 px); Left reaches it. Table column widths scale with the type.
    - **Spatial navigation** (`lib/spatialNav.ts`, in-house, ~2 KB in the initial chunk): geometric arrow moves, scoped to the topmost dialog, never while typing or inside menus/listboxes or on keys a control used; Up/Down stay in the same region (content, sidebar, top bar) and leave sliders and selects; the first press on a page enters at its first card or its Play. Outside 10-foot mode arrows move between the cards of a row or grid. **Focus is never lost:** a removed focused element hands focus to its nearest neighbour or `<main>` (after Radix had its turn); Back to a list puts focus back on the card; our dialogs now return focus to their opener (they open from state, so Radix couldn't), card menus to the card. **Back:** webOS 461, Tizen 10009, `BrowserBack`, Backspace close an overlay first and never leave the app from its first page. Holding OK (600 ms) opens a card's menu. **Player:** D-pad between controls and rows, OK plays/pauses, Up/Down focus Play on a TV, focus returns to the player when the controls hide so Left/Right seek again.
    - **Touch:** pull-to-refresh on Home, a library and Search (`components/PullToRefresh.tsx`: touch only, from the top, refetches the page's active queries, `--pull-distance`, reduced motion respected; the browser's pull-to-reload is off); menus open as bottom sheets on phones (the `Menu` wrapper renders its items into the Dialog's sheet below 600 px, so every menu gets it, card long-press included); 44×44 targets on coarse pointers (chips, fields, selects, menu items, disclosures, table headers, toggles' labels, "See all", brand, sessions; column-resize handles hidden on touch). Rows keep native swipe with snapping.
    - **Performance:** `tests/perf.spec.ts` installs a minimal React DevTools hook before the production app loads and counts which components render per commit (told apart by their DOM, names are minified): hovering three cards and moving focus with arrows on Home and in a library grid in 10-foot mode renders no row, no grid and no card (0/0/0). Nothing added to the bundle. Real-TV profiling stays in Phase 7.
    - **Tests:** `tests/dpad.spec.ts` (tv tier, webOS user agent: rows → sidebar → details → player → remote Back ×2 with focus back on the card; 14 rows down a virtualized grid and back; holding OK; dialog scope; Back keys via CDP with their key codes; `?tv=`). RED before the fix: 5 failed, 222 passed. `tests/touch.spec.ts` (xs: pull-to-refresh by CDP touch and not by mouse, long-press → bottom sheet → item → Back, touch-target audit of 8 screens). Chromium 85 smoke: `?tv=1`, arrows along and across rows, OK opens details, Tizen Back (10009) returns with focus on the card. `tests/pixels.spec.ts`: baselines in `tests/__screenshots__` for home, library grid and list, details, search, a settings page and the paused player at xs/md/lg/tv (fresh non-admin account per tier, explicit sorts, the Catalog library, dates/clock/video masked; stable across three fresh servers). `ui-e2e.sh` takes `E2E_SKIP_C85` and `E2E_PW_ARGS` for working on one spec.
    - **Fix (2026-12-02): D-pad moves that outrun a virtualized grid.** The "14 rows down and back" test failed now and then under the full suite (focus on the library toolbar's Watched chip, `href: null`); reruns passed, so it had been waved through as flaky. Cause: the window virtualizer renders rows when it hears about a scroll, a frame or more after the press that scrolled. Presses faster than that (a busy machine, a held key, a slow TV) found no rendered row past the overscan, and spatial navigation took the nearest thing that way: the toolbar. Up/Down inside a `data-nav-group="grid"` that goes on that way now stay in it and wait for the row (up to a second, absorbing presses). Regression test: `dpad.spec.ts` "presses that outrun a virtualized grid's rendering stay in the grid" delays the page's scroll listeners by 150 ms (RED before the fix, failing on the way down as well); the old test's Up loop now reports the whole focused element. Reproduced first with the full suite plus 30 repeats of the test against the same server (5/30 failed); CPU throttling alone and library scans alone didn't reproduce it.
    - **Fix (2026-12-02): the hold-OK test's card moved under it.** "Card menu by holding OK…" failed once under heavy load: after Back closed the menu, `expect(card).toBeFocused()` saw `/item/268` "inactive". Cause: the test, not the app. Home's rows load one by one (Catalog's, first by name, usually last), the test started once any "Recently added" heading showed, and `card` was a lazy `.first()` locator: when Catalog's row arrived late, the test opened the menu of a Movies card, focus correctly went back to it, and the assertion looked at Catalog's first card instead. A focus/key/history timeline of the menu close (Radix's focus return vs spatial navigation's recovery, also with Radix delayed or Back pressed as the menu mounts) always ended on the menu's card. Fix: the tests pin the card by its address and report the whole focused element on failure; `touch.spec.ts` (long-press sheet) had the same lazy `.first()` and `perf.spec.ts` now waits for every row; Playwright keeps traces of failures. Regression test: `dpad.spec.ts` "a card menu returns focus to its card when a row loads above it meanwhile" holds Catalog's `items/latest` response until the menu is open (with the old locator: 5/5 failed with the original signature, 14 × `/item/268`, "inactive"; with the fix 10/10 passed). Not reproduced by load alone: 30 repeats of `dpad.spec.ts`, then 60 repeats in parallel with the full suite (load average ~20), then 10 at `--cpus=1.5`, all passed.
    - **Budgets after D7:** initial JS 148.2/180 KB (was 145.7), total 298.2/300 (was 292.0: 10-foot + spatial nav ~3.5, pull-to-refresh and menu sheets ~2.5), admin 36.7/60, on-demand 12.8/30, CSS 23.4/30 (was 22.2). Total JS has under 2 KB left: the next everyday feature needs a trim or a decision first.
    - **Not done:** Storybook (its packages are in devDependencies, but stories for every component in every state need providers and API mocks, well over the hour this stage allowed, and building it in `dev/nitrate check` adds a toolchain to CI; the page-level pixel baselines cover the screens meanwhile); component-level visual baselines; Tizen `tvinputdevice.registerKey` for media keys and webOS `disableBackHistoryAPI` (Phase 7 packaging); real-TV profiling (Phase 7).
    - **Worktree note:** `dev/nitrate check`'s codegen-drift step runs `git diff` inside the container; in a git worktree the `.git` file points at the main checkout, which isn't mounted, so the check fails there unless that `.git` directory is mounted too.
- **Track C: Client platform** (pulled forward from Phase 7, §0 2026-12-02). Runs alongside the numbered phases. C0 comes before any further player features. The C1–C4 spikes are time-boxed and throwaway (`spikes/`, like `spikes/d0-stack`). Each ends with a short written verdict here and, where it changes the plan, a §0 entry. The fallback for each is listed up front so a failed spike is a decision, not a stall. **C0, C1 and C2 done 2026-12-02 (spikes, §0 has the decisions); C3 waits for a real Android TV device; C4 shelved (no webOS/Tizen TV, §0 2026-12-02).**
  - **C0: `Player` and `Platform` interfaces.** ✅ Done 2026-12-02 (see §0 for the bridge and interface decisions).
    - **`apps/ui/src/player/`:** the `Player` interface (`types.ts`), shaped like a small media element: read-only state (`currentTime`, `duration`, `paused`, `loading`, `bufferedEnd`, `levels`, `level`, `playingLevel`, `error`…), methods that act (`load`, `play`, `seek`, `setVolume`, `setLevel`, `setLevelCap`, `setSubtitle`, `setSubtitleOffset`, `destroy`), optional `cast`, and events (`state`, `play`, `pause`, `seeking`, `seeked`, `ended`, `ready`, `stream`, `error`). `WebPlayer` (`web.ts`) is the browser implementation: files and native HLS straight into the `<video>`, other HLS through hls.js, text subtitles as `<track>`s it manages, Remote Playback for plain files. The hls.js glue (`hls.ts`) is loaded with hls.js and counts against the HLS engine budget. `createPlayer(video)` picks the shell's player when there is one.
    - **`apps/ui/src/platform/`:** the shell bridge (`bridge.ts`: `window.nitrateShell`, `BRIDGE_VERSION` 1, `MIN_BRIDGE_VERSION` 1, `resolveBridge`), the platform (`index.ts`: TV detection, remote Back keys, full screen, media keys, each overridable by the shell) and playback capability detection (`capabilities.ts`, moved from `lib/`; a shell with its own player reports its own). `lib/tv.ts` keeps the 10-foot layout preference and asks the platform whether the device is a TV.
    - **Ported:** `routes/Player.tsx` and `components/PlayerControls.tsx` (state, shortcuts, encoder feedback, info overlay, errors, subtitles, casting) use only `Player`; neither imports hls.js or touches the video element's playback API. The info overlay gained a "Player" row (engine, plus the shell's name).
    - **Behaviour changes on the way:** the quality menu checks "Auto" while Auto is on (it used to check the level playing) and updates as soon as a level is picked; an HLS stream the browser can't decode (a remux) is retried once as a transcode, like a direct file already was; the final progress report on leaving the player now has the position for HLS streams too (hls.js used to reset the element first); a failure is cleared by the action that restarts playback instead of inside the session effect (React Compiler's lint now analyses `Player.tsx`, which it couldn't while the component read refs during render).
    - **Tests:** `tests/player.spec.ts` (lg): a fake engine injected through the bridge drives the whole screen (load with the server's URL and start position, play/pause, digit seek and the clock, the quality menu switching in place, info overlay with engine, shell and stats, an engine failure with Details and "Try again" resuming at 0:30, media keys claimed and released); a bridge older than `MIN_BRIDGE_VERSION` is ignored and the real hls.js engine plays the sample (position moves past 1 s); text subtitles show as tracks, move with the timing control and turn off. `tests/player-logic.spec.ts`: shortcuts against a `Player`, the bridge version window. The existing player tests (pixels, D-pad, Chromium 85 smoke) pass unchanged.
    - **Budgets:** initial JS 151.8/180 KB (+0.3, the platform module), total 299.4/300 (+1.1: the interface layer in the player chunk), HLS engine 112.4/130 (hls.js plus its glue). Total JS had 0.6 KB left; budgets became report-only the same day (§0).
    - **Not done:** media-key registration on Tizen and webOS's `disableBackHistoryAPI` stay with the shells (Phase 7); they plug in through `ShellBridge.mediaKeys` and `isBackKey`. No shell implements the bridge yet: C1/C3 are the first.

    Original scope:
    - Move the hls.js handling out of `routes/Player.tsx` into a `Player` implementation (load a master playlist or a direct URL, play/pause/seek, list and pick audio, subtitle and quality tracks, Auto level and its cap, events for time, buffering, errors and level switches, playback stats for the info overlay).
    - Move user-agent and capability detection (`lib/tv.ts`, `lib/capabilities.ts`) and the platform-specific bits (back key, fullscreen, media keys) behind `Platform`. The browser implementation is the default; a shell can inject another.
    - Version the bridge and add capability detection from the start, so the server-hosted UI can run against older shells (§0 compatibility policy).
    - Done when the existing player e2e and Chromium 85 smoke pass unchanged and `Player.tsx` imports no player engine directly. Also add a fake `Player` for tests, which proves a second implementation can be plugged in.
  - **C1: Mobile spike.** ✅ Spike done 2026-12-02 (Android emulator only; iOS untested, no Mac). Verdict: VALIDATED for both Tauri 2 and Capacitor 9; Capacitor recommended (narrowly).
    - Both shells open the server's UI from a picker, inject `window.nitrateShell` before the UI runs, and drive one Media3 ExoPlayer behind `Player`: native video under a transparent WebView with the web controls on top, HLS levels and in-place switching, direct files, MediaCodecList capabilities, background audio (foreground MediaSessionService), notification and lock-screen controls, PiP and system Back.
    - The Kotlin and JS are shared; the framework is a thin layer. Capacitor: 2.5 MB APK vs Tauri's 10.9 MB per ABI, ~25 MB less memory, no Rust, no ACL for user-chosen origins; it needs native-side bridge injection and an activity restart to switch servers. Tauri needs a runtime capability per server origin.
    - Emulator only (headless, software rendering): hardware decode, HDR, real audio and PiP feel wait on a real phone. Bridge proposals (media metadata in `PlayerSource`, hiding `<video>` for native engines, safe-area insets, `changeServer`) are in the write-up.
    - Write-up: `spikes/c1-mobile/README.md`.
  - **C2: Linux desktop playback spike.** ✅ Done 2026-12-02 (Linux only; Windows WebView2 deferred by the owner, untested). Verdict: **web player by default, libmpv as an optional engine later; load the UI from the server.**
    - WebKitGTK 2.54 + GStreamer 1.26 in a Tauri 2 shell played H.264, HEVC 8/10-bit, AV1, VP9 and 4K with VA-API decoding and 0 dropped frames (16–26% CPU); its gaps: no HDR (the server tone-maps; the UI's `hdr: false` is right), stereo only, no codec switch inside MSE (`changeType` missing: HEVC/AV1 remux ladders with H.264 rungs stall on a switch), and a `loadedmetadata`-before-size race that turns ~1 in 10 remux starts into a needless transcode (UI fix prototyped).
    - libmpv rendered into a GtkGLArea under a transparent WebKitWebView works on Wayland with the UI's controls on top; behind the existing bridge it played all 16 clips direct (TrueHD/DTS/7.1/ASS/HDR tone-mapped), 0 dropped, but needs libmpv (~50 MB with FFmpeg), no ABR, its own subtitle styling, and the embedded path costs as much CPU as the web player (9% only in mpv's own window).
    - Q14: nothing argues for bundling: bridge injection, the HttpOnly cookie, runtime-scoped IPC and ~330 ms start-up all work with the server's UI.
    - Evidence, numbers and bridge/UI proposals: `spikes/c2-desktop/README.md`.
    - **Bugs it found, fixed 2026-12-02:** (1) `WebPlayer` (`player/web.ts`) no longer judges "no picture" on `loadedmetadata`: a source without a size waits up to 1.5 s for a `resize` with one (`tests/player.spec.ts` replays WebKit's late size and asserts no fallback transcode). (2) `ClientCapabilities.codecSwitch` (the UI reports `SourceBuffer.changeType`, or `true` for the browser's own HLS player; absent means `true`): without it, a remuxed non-H.264 video gets no H.264 rungs below it (`ladder.rs`, `no_codec_change_for_players_that_cant_switch`), so WebKitGTK plays it without ABR instead of stalling. (3) The copy-to-transcoded switch "jump" was the picture freezing until the next source keyframe after a manual quality pick (segments were aligned; hls.js flushes the playing frames): `player/hls.ts` seeks in place once the new rendition covers the playhead (Phase 3 bullet, `tests/abr-switch.spec.ts`). Not re-checked on WebKitGTK, where the spike also logged a `bufferStalledError`.
    - **Open:** one early run of `abr-switch.spec.ts` (before the fix) showed "Couldn't start playback." before the Quality button appeared; it didn't recur in 10+ runs and the cause wasn't captured. Treat a repeat as a real start-up bug, not flakiness.
  - **C3: Android TV WebView spike.** A minimal shell loading the server UI in 10-foot mode on a high-end Android TV box (ADB already set up) and on a low-end stick (Chromecast HD / Fire TV Lite class; borrow or buy one, see §6). Measure startup, D-pad latency, grid scroll frame rate and memory against the D7 budgets. Wire Media3 behind `Player` for one title to prove the bridge. **Fallback:** a lighter TV build (the `preact/compat` alias from §0), then a native Android TV UI in its own repo.
  - **C4: Native TV players spike.** On a real webOS 22 and Tizen 6.5 TV, compare hls.js/MSE with Tizen AVPlay and the webOS native video path for HEVC, HDR10, DV and audio passthrough, in a shell that loads the server UI. Includes a first real-TV performance check of the 10-foot UI. **Fallback:** hls.js only, with the server tone-mapping or transcoding what MSE can't carry.

- **Phase 3: ABR.** ✅ Done 2026-12-01 (3a–3c and follow-ups); only the NVENC row of the alignment matrix is left, waiting on test hardware like Phase 2c.
  - **3a, done:** ladder generation (`crates/transcode/src/ladder.rs`: the client's best rendition on top, H.264 rungs at 1080/720/480/360 below it, each ≤60% of the bitrate above, same audio and burn-in, HDR tone-mapped); sessions hold one rendition per rung on one segment timeline, each with a lazy ffmpeg job (starts at the player's position when first fetched, stops after 30 s unused); rungs under a remux use `-force_key_frames source` so their segments cut where the copy's do; master playlists list every rung (codec strings predicted for rungs not yet encoded); `transcoding.abr_renditions` setting (default 4, 1 = off); per-rendition speed and a `slow` flag in `GET /playback`. hls.js switches by bandwidth on its own. Test: `abr_renditions_align_with_the_remux` (segment times match the remux on switch, bytes differ).
  - **3b, done:** encoder feedback: `GET /playback/{session}` reports each rendition's speed and `slow` (under realtime for 10 s+ and never throttled); the player polls it every 5 s and caps hls.js's Auto below slow renditions. The quality menu shows the level Auto is on ("Auto (720p)").
  - **3c, done:** switching stress test (`abr_switching_every_segment_stays_on_the_timeline`): every segment of the file from a different rendition, for a transcoded top (6 s grid) and a remuxed top (source GOPs); each segment's tracks start on the shared timeline. Alignment matrix: software ✓, VAAPI ✓ (RDNA 3.5, Mesa, 2026-12-01, `NITRATE_DEV_VAAPI=1` with `NITRATE_VAAPI_DEVICE`), NVENC pending test hardware (Phase 2c). Fixed 2026-12-02 (C2 spike, item 3): picking a quality under a remux froze the picture until the next source keyframe (10.4 s in the sample); the segments were aligned, but hls.js's immediate switch flushes the frames being played and Media Source resumes only at the next keyframe, so `apps/ui/src/player/hls.ts` now seeks in place once the new rendition covers the playhead (test: `apps/ui/tests/abr-switch.spec.ts`).
  - **Left:** NVENC row of the alignment matrix (waiting on test hardware, Phase 2c).
  - **Follow-ups done (2026-12-01):**
    - **CPU tone-map cap:** HDR shown on an SDR client with no GPU tone-mapping (anything but Intel VAAPI) is re-encoded at most 1080p, in `start_playback` before the decision is made; the ladder below follows.
    - **Speed-aware ABR:** the manager remembers each rendition's measured encoding speed (by rendition id, across sessions) and reports it with `slow` even before the job runs; the player applies the cap at once on start and every 3 s, so a known-slow rendition is never picked or climbed back to.
    - **Player loading indicator:** moved to D4 status above.
- **Phase 4: Account extras.** ✅ Done 2026-12-01 (4a server, 4b UI). Signup/invite toggles, SMTP + password reset, TOTP, then passkeys, quick-connect device pairing, device/session management.
  - **4a, server (done 2026-12-01):**
    - **Settings** (live, see §0): `auth.open_signup`, `signup_all_libraries`, `verify_email`, `password_reset`, `require_mfa` (`off`/`admins`/`everyone`), `quick_connect` (default on); new `[email]` section (SMTP host, port, STARTTLS/TLS/none, username, password as a secret, sender); `server.public_url` and `server.trusted_proxies` (networking; default loopback + private networks). `docs/settings.md` has the details.
    - **Schema** (migration 0010): `users.email` (unique, case-insensitive), `email_verified`, `awaiting_email`, `webauthn_id`; `invites`, `email_tokens`, `user_totp`, `recovery_codes`, `passkeys`. Tokens and codes are stored as SHA-256.
    - **Sign-up:** `GET /auth/options`; `POST /auth/signup` with an invite (always works) or when open; `GET /auth/invites/{token}`. Invites (`/invites`, admin) say which libraries the account sees, how many accounts (1–100) and for how long (1–90 days), and can be emailed; signing up with the address an invite went to counts as confirmed. With `verify_email`, the account waits (`awaiting_email`, 202) until `POST /auth/verify-email`; signing in before that resends the link (at most every 5 min).
    - **Email:** `lettre` over SMTP; `POST /system/email/test`; reset (1 h) and confirmation (2 days) links, single use, a newer one replaces an older one; reset requests always answer 202 and send at most one email per 5 min. A confirmed address also works as the username. `PATCH /me` changes your own address (unconfirmed until its link is opened); admins' addresses count as confirmed. `email_links_unavailable` problem when reset/confirmation is on but SMTP or the public address is missing.
    - **Two-step sign-in:** password login answers 202 `{mfaToken, methods}` for accounts with TOTP or passkeys; `POST /auth/login/mfa` takes an authenticator code (replay-protected per 30 s step) or a recovery code (10, single use); 5 wrong codes end the challenge. `/me/totp` (status, begin with password + QR SVG, confirm, disable, new recovery codes). Enforcement: users the policy covers who have no second step get 403 `mfa_setup_required` everywhere except `/auth/*`, `/me/totp*`, `/me/passkeys*`, `/me/preferences`; `UserDto.mfaSetupRequired` tells the UI. Admins reset someone's second step with `DELETE /users/{id}/mfa`.
    - **Passkeys:** register with the password (`/me/passkeys/start|finish`, rename, delete); sign in passwordless (discoverable, `/auth/passkey/start|finish`) or as the second step (with `mfaToken`). The relying party is the page's host (Origin must match Host or the public address).
    - **Quick connect:** `POST /auth/quick-connect` (6-character code, 10 min), the device polls `/auth/quick-connect/poll` (202 until approved, then signs in once), someone signed in approves with `POST /me/quick-connect`.
    - **Proxies:** `X-Forwarded-For` is only believed from `trusted_proxies` and read from the right (it used to be taken from anyone, which let a client dodge login throttling).
    - **Tests:** `crates/api/tests/accounts.rs` (invites, open sign-up with confirmation, reset, TOTP/recovery/enforcement/admin reset, quick connect, passkeys registered and used with a software ES256 authenticator, test email); `nitrate-auth` sends a real SMTP conversation to a fake server and checks the RFC 6238 vectors.
    - **Device/session management** was done in D5 (devices list, sign out one/others/everywhere).
  - **4b, UI (done 2026-12-01):** DESIGN.md v0.10 (§11, new §11.1) records the patterns.
    - **Built:** sign-in with "Username or email", the second step (authenticator code, "Use a recovery code instead", "Use a passkey"), "Sign in with a passkey" (passwordless, only in a secure context), "Sign in with a code" (first on TVs: `data-tv` or ≥ 1600 px) and links to "Forgot password?"/"Create account" from `GET /auth/options`; `useLogin` handles the 202 challenge. Lazy signed-out pages: quick connect (code in 3 + 3, polls every 2 s while visible, "Get a new code"), `/signup` (invite or open sign-up; closed, bad-invite and "Check your email" states), `/forgot-password`, `/reset-password`, `/verify-email` (sent once per token even under StrictMode; also works signed in, for an address change). My settings → Security (authenticator with QR on a `--qr-ground` box, key to copy, recovery codes with Copy all/Download and an "I saved these" gate; new codes; turn off; passkeys list/add/rename/remove; one `PasswordConfirmDialog`), email on Profile ("Not confirmed" badge), "Approve a device" on Devices. Forced setup replaces the app while `me.mfaSetupRequired`; any 403 `mfa_setup_required` refetches `me`. Server → Users: email and two-step state per user, "Confirm email address" and "Reset two-step sign-in" in the ⋯ menu, email in the user dialog, invites (dialog, one-time link with copy, emailed/failed, list with status and revoke), "Send test email" on the Email section's heading; the `email_links_unavailable` problem; list settings (trusted proxies) edited one per line. `lib/webauthn.ts` converts the server's base64url options and the credential by hand (Chromium 85 has no `toJSON`); cancelling the browser's prompt is silent.
    - **Tests:** `tests/accounts.spec.ts` (lg): invite → sign-up in a fresh browser; forgot/reset through a fake SMTP server in the test (node:net), reading the link from the mail, plus "Send test email"; authenticator setup with RFC 6238 codes computed in the test, then sign-in with a code and with a recovery code; quick connect between two browsers; passkeys with Chromium's virtual authenticator on `localhost` (add, passwordless sign-in, passkey as the second step); trusted proxies one per line. Every tier: the forced-setup screen (`me` mocked) and, in `ui.spec.ts`, axe/overflow/screenshots of the signed-out pages and the Security page. 260 passed.
    - **Budgets after 4b:** initial JS 152.4/180 KB (was 145.7: the strings), total 294.9/300 (was 292.0), admin 43.0/60, on-demand 12.8/30, CSS 23.3/30. **Proposed, needs a §0 decision:** an "account JS" class (40 KB, 28.8 used) for first-run setup, the signed-out pages besides sign-in, Security and the passkey helper; without it total JS is ~324 KB while a TV's everyday download is unchanged. **After merging D7 (2026-12-01):** total JS reached 301.2; the account-page strings moved out of `en.ts` into `src/i18n/account.ts`, which loads with those pages (merged into the same namespace), giving initial 153.5/180, total 299.8/300, account 30.9/40, CSS 24.5/30. Total JS has 0.2 KB left: the next everyday feature needs a trim (the 2.6 KB of `admin.*` strings are the obvious next candidate) or a budget decision.
    - **Not done:** a real forced-setup flow in e2e (the policy is server-wide, so the screen is tested with `me` mocked); TV-mode scaling of the sign-in and code screens came with the D7 merge (`data-tv`). Both server asks from 4b are done: passkey registration options now say `residentKey: "preferred"` (webauthn-rs says "discouraged", and passwordless sign-in can't find a non-discoverable key), and `GET /auth/options` has `emailLinks`, so Profile only says a confirmation link went out when one could.
- **Phase 5: Full dashboard.** ✅ Done 2026-12-01 as Track D5 (above). Every setting gets a schema-driven form (nothing to migrate, because the registry has existed since Phase 0), plus jobs/logs/sessions/devices/GPU views and settings audit log and export, following `DESIGN.md` §11.
- **Phase 6: Plugin host v1.** Done 2026-12-02 (decisions in §0, 2026-12-02; reference in `docs/plugins.md`).
  - **6a, host core (done 2026-12-02):**
    - **Interface:** `plugin-api/wit/plugin.wit` (`nitrate:plugin@1.0.0`): imports `host` (log, settings, `http-fetch`, storage), exports `plugin` (manifest, `on-event`, `run-task`) and `metadata` (`lookup`). `plugin-api/` is its own Cargo workspace for `wasm32-wasip2` (MIT OR Apache-2.0): the Rust SDK (`nitrate-plugin-sdk`: `Plugin` trait with defaults, `export_plugin!`, log/settings/http/storage helpers) and `testing/probe`, the plugin the host's tests run. `dev/scripts/plugins.sh` builds them; `dev/nitrate check` lints and builds them and passes them to the tests (`NITRATE_TEST_PLUGINS`). A release build of the probe is 137 KB.
    - **Host:** `crates/plugin-host` (wasmtime 51, component model, WASI 0.2 with no files, sockets or environment; stdout/stderr go to the log). Loads every `.wasm` in the plugins folder (bad files and second copies of an id are reported, not fatal), installs uploads (`<id>.wasm`, replacing other files with that id), enable with approved capabilities / disable / remove (file, storage, approval), states Off / On / Needs approval / Needs settings. Events from the bus go to subscribed plugins through a queue per plugin (256), with the item, user and library filled in; scheduled tasks run on their interval (last runs kept in `meta`, so a restart doesn't rerun them); metadata lookups ask running providers in id order; artwork downloads stay within a plugin's hosts. Settings are checked against the manifest's schema (a flat JSON Schema subset: string/enum, integer, number, boolean, list of strings, with min/max, `x-secret`, `x-advanced`); invalid settings keep a plugin from starting and say why.
    - **Limits:** 128 MiB memory, time per call (manifest 5 s, event and lookup 60 s, task 10 min), HTTP 30 s / 16 MiB / 5 redirects, storage 256-byte keys, 1 MiB values, 10 000 keys. Migration 0011 (`plugins`, `plugin_storage`).
    - **Tests:** `crates/plugin-host/tests/host.rs` runs the real probe component: install → approve (less than asked is refused) → enable, restart keeps it, an update asking for more waits for approval, remove deletes file and storage; broken and duplicate files; settings defaults and saved values, network only to approved hosts (direct, by redirect, non-HTTP schemes), invalid settings; events delivered only while on and only those subscribed, with details; metadata lookups; running out of time (trap within the budget), memory, a panic, the sandbox restarting, three crashes turning it off.
  - **6b, server and API (done 2026-12-02):**
    - **Settings:** a `[plugins]` section (`enabled`, `directory`; both `x-restart`, page `plugins`). Each plugin's own settings are `[plugin.<id>]` in `nitrate.toml`: the registry stores that table without validating it (`SettingsRegistry::reserve`, `table`, `save_table`), environment variables work as for every setting (`NITRATE__PLUGIN__<ID>__<KEY>`, listed as env overrides), and export/import carry them (export leaves out secrets, and everything of plugins that aren't loaded, since nothing says which fields are secret). The host checks them against the manifest's schema.
    - **API** (admins, tag `plugins`): `GET /plugins` (with files that couldn't be loaded and the folder), `POST /plugins` (the `.wasm` as the body, up to 64 MiB), `POST /plugins/rescan`, `GET`/`DELETE /plugins/{id}`, `POST /plugins/{id}/enable` (with the capabilities shown; 409 `capabilities_changed` if it asks for more), `/disable`, `POST /plugins/{id}/tasks/{task}` (202, runs in the background), `GET`/`PUT /plugins/{id}/settings` (schema with `x-env`, masked secrets, `If-Match` versions and 412, checked before writing, audit-logged as section `plugin.<id>`, restarts the plugin). 503 `plugins_disabled` when plugins are off.
    - **Server:** starts the host at startup (a failure is the `plugins_unavailable` problem, not fatal); metadata plugins run after local files and TMDB in `MetadataService`, filling empty fields, adding ids (never replacing known ones) and artwork for kinds the item has none of (`source = plugin:<id>`, downloaded within the plugin's hosts). Problems: `plugin_needs_approval`, `plugin_misconfigured`, `plugin_stopped` (turned off after crashing), `plugin_file_invalid`.
    - **Tests:** `crates/api/tests/plugins.rs` (plugins off; admins only; junk upload; install over the default body limit; approval 409; settings with versions, 412, invalid values writing nothing, masked secrets, audit, the plugin seeing them, export without the secret; misconfigured problem; disable, remove); `nitrate-settings` reserved tables; `nitrate-metadata` `plugins_fill_the_gaps` (the probe fills fields and the poster, a known id stays).
  - **6c, example plugins (done 2026-12-02):** in `plugin-api/examples`, built and linted by `dev/scripts/plugins.sh` (release builds 120–200 KB each).
    - **`webhook`:** events (`item_added` for movies and shows, seasons/episodes optional; `item_played` when finished; `library_scan_finished`; `user_created`) as JSON (`event`, `text`, `data`), Discord (`content`) or Slack (`text`), with an optional Authorization header (secret); task "Send a test message". Network `*`, since the URL is the admin's.
    - **`wikidata`:** movies and shows. One SPARQL query by IMDb/TMDB/TVDB id (ids are checked to be alphanumeric before they go into the query), else `wbsearchentities` by title, keeping the first candidate of a film/show class with a release year within one of the item's. Reads ids, label, original title, earliest release (date only at day precision), running time (seconds/minutes/hours), genres ("science fiction film" → "Science fiction"), studios or network, poster (P3383) and logo (P154) from Commons. The live check found that Commons redirects images to `thumb.wikimedia.org`, now in its hosts.
    - **`tvdb`:** shows, seasons (official-order poster) and episodes, with the owner's key and optional PIN; signs in once and keeps the token in its storage for 25 days (tagged with a hash of the key, so a new key signs in again), renews it once on a 401; titles and overviews from the translation in the metadata language (`de-DE` → `deu`), falling back to the original; age rating for a chosen country; ids `tvdb`, `imdb`, `tmdb`. Without a key every lookup fails with "no TheTVDB API key", which the dashboard shows.
    - **Host:** `Limits::extra_hosts` lets tests point plugins at a local mock server (always empty on a real server); the SDK gained `http::encode`.
    - **Tests:** `crates/plugin-host/tests/examples.rs` runs the built plugins against wiremock: the webhook's choice of events and formats, header, HTTP errors and missing URL; Wikidata by id (and the SPARQL it sends) and by title among candidates, wrong year, an id that can't be put in a query (no request at all), from trimmed real responses (`tests/fixtures`, Big Buck Bunny, CC0); TheTVDB without a key, series by title and by IMDb id, translated and original text, season poster, episode, one sign-in for everything, token renewal on 401. `wikidata_live` (ignored; `--ignored`) checks the real Wikidata and a Commons download.
  - **6d, UI (done 2026-12-02):** Server → Plugins (`/admin/plugins`, after Networking in the sub-nav and the palette) replaces the generic schema page and keeps the `[plugins]` settings below the list. Install (hidden file input behind our button; the server's reason inline on 400/503; 64 MiB checked first; toast, then the new row is scrolled to, focused and outlined), Rescan folder, the folder (click to copy), empty and turned-off states with "Learn more" (`docs/plugins.md`). One row per plugin: name (link to its page), version, state badge in words (On, Off, Needs approval, Needs settings, Stopped after crashing), description (2 lines), what it provides, the problem in words with the server's text under Details, Turn on / Turn off / Review and approve, ⋯ (open, remove behind a confirmation naming what's deleted and that settings stay). Files that couldn't be loaded are listed apart. Turning on opens the approval dialog: network hosts or "any site", storage, the events in plain words, "New" on what an update adds over `granted`; it sends exactly that list and re-shows it on 409. A plugin's page (`/admin/plugins/:id`, own back link on every tier): state and error, what it can do, tasks (schedule in words, last start relative, Run now with a toast; `plugin_not_running` said plainly), its settings through the server settings form (`SchemaForm`, the same field anatomy, save bar, leave guard and 412 dialog; settings errors shown above it), and the file facts. Problems indicator: the five plugin codes, linking to the plugin or the page. Strings in `i18n/admin.ts` (the indicator now loads them too); hooks in `api/plugins.ts`. The three plugin page modules opt out of React Compiler (`"use no memo"`): it cost 5.4 KB gzip there, which would have left the admin budget at 59.98 of 60 KB. Budgets: admin JS 45.1 → 54.6 KB, on-demand 13.0 → 14.6 KB (the palette lists plugins), total 299.4 → 299.6 KB, initial 151.8 → 151.9 KB, CSS 24.5 → 25.5 KB. Tests: `tests/plugins.spec.ts` (the probe through install, approval, settings, tasks, off, remove on lg with each screen audited at every tier; plugins off, a crowded list and the plugin problems' words and links with the server's answers replaced, every tier).
    - **Followed up on main:** the settings' order is kept as `x-order` in the schema (serde_json maps sort keys), and uploads are `format: binary` in the contract.
  - **Phase 6 v1 is done.** Later, as new 1.x interfaces: custom HTTP routes, auth providers, UI extensions, repository installs with signing.
  - WIT interfaces for event hooks (on the existing bus), metadata providers, settings and scheduled tasks.
  - Example plugins: Wikidata and TVDB providers, and a webhook notifier.
  - Install/enable/disable plugins from the dashboard.
  - Licence: MIT OR Apache-2.0 for `plugin-api/` (§0, 2026-12-02).
- **Phase 7: Client packaging.** Theming and the 10-foot layout moved to Track D, and the client-platform spikes to Track C (see §0).
  - Full performance passes of the 10-foot UI (D7) on real webOS 22 / Tizen 6.5 TVs, after C4's first check.
  - Production shells following the Track C verdicts. TV and mobile shells load the UI from the server (§0): Tauri desktop builds with the web player (libmpv later as an optional engine), webOS/Tizen shells, the Android TV shell with Media3, and Capacitor mobile shells (Media3 on Android, AVPlayer on iOS).
  - Store work: signing, listings, review requirements, update channels.
  - The CI check for breaking API changes from the §0 compatibility policy, before the first store release at the latest.
- **Later:** light theme (`DESIGN.md` §4.2), intro/credit markers, music cards and views, HDR tone mapping, trickplay thumbnails, offline downloads (including a cached UI build in the shells, §0), SyncPlay/watch-together, live TV/DVR, tvOS (own repo), Roku (own repo, if ever), Postgres backend, music, books, optional Jellyfin compat layer.

## 6. Open questions (need your input)

1–4. *Resolved: see §0.*
5–6. *Resolved: see §0.*
7. *Resolved: Phase 0 was reviewed and Phase 1 built (§5).*
8–9. *Resolved: see §0.*
10. **Final project name.** Needed before anything public; see the conflict findings in §0. Candidates should be checked against USPTO/EUIPO, GitHub, Flathub, the Play Store and domain availability.
11. *Resolved: Track D ran D0–D2 before Phase 3 and is now done through D7 (§5).*
12. *Resolved: `DESIGN.md` v0.2 took the `apps/ui` paths and the Chromium 85 floor (§18.1), and §16 defers to the stricter CI budget.*
13. **Compatibility policy details** (§0, 2026-12-02). The principle is decided; the proposed numbers need sign-off: a deprecation lasting two minor releases or six months, whichever is longer; UI support for shells one major bridge version old; a header for client kind and version.
14. *Resolved by C2: load it from the server (§0, 2026-12-02, C1/C2 results).* **Desktop: bundle the UI or load it from the server?** Loading from the server matches TV and mobile and avoids version skew. Bundling suits a desktop app that may later play local files or manage several servers. If C2 picks mpv, the shell gets bigger either way.
15. **Hardware for the Track C spikes.** *Mostly resolved: see §0 (2026-12-02, Track C scope).* No Mac (iOS untested), no webOS/Tizen TV (C4 shelved), C1 on an emulator then a real phone, C3 on a real Android TV device later. Still open: a low-end Android TV stick for C3.
16. *Resolved: C1 and C2 run now; C3 when a device is available; C4 shelved (§0, 2026-12-02).*
17. **Account JS budget class.** *Parked: budgets are report-only until the app is more finished (§0, 2026-12-02).* The script already reports the class (40 KB): first-run setup, the signed-out pages besides sign-in, Security and the passkey helper. Decide together with the other budgets before a release.
18. *Superseded: total JS over 300 KB no longer fails the check while budgets are report-only (§0, 2026-12-02); revisit before a release.*