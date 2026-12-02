# PLAN: Nitrate

Turns `IDEA.md` into a project sketch. Status: **draft**. Anything marked *(proposed)* is a recommendation that still needs your sign-off. The open questions are at the bottom.

## 0. Decisions log

- **2026-11-29: Client stack.** A web-first TypeScript UI, shared across every client. Condition from the user: it must be snappy and must not break between clients. That means:
  - a performance budget enforced in CI (bundle size, time-to-interactive, 60 fps scroll on virtualized grids, measured on a low-end TV profile);
  - Playwright tests running against every target's web runtime (Chromium, WebKit, the webOS/Tizen engine versions);
  - platform differences kept only behind the `Player` and `Platform` interfaces.
- **2026-11-29: Licence is GPL-3.0-or-later.** The plugin SDK is still open: interfaces/SDK under a permissive licence or LGPL, or GPL with a plugin exception.
- **2026-11-29: Ground-up design. The native API is designed fresh.** Jellyfin compatibility, if it happens at all, is a separate, optional translation layer (`crates/compat-jellyfin`). It is off by default, scheduled late, and the core never bends to fit it. Clean-room rules:
  - no Jellyfin source is copied, translated or used as a reference for implementation;
  - the compat layer is written only from Jellyfin's published OpenAPI spec and observed client traffic;
  - "Jellyfin" is used only descriptively ("works with Jellyfin clients"), never in product names or branding.
- **2026-11-29: Metadata default is TMDB.** Nitrate registers its own project TMDB API key and bundles it, so it works out of the box, the way Jellyfin does. Owners can override it with their own key. Local NFO/sidecar files always take priority.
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
- **2026-11-29: "MyFlix" is a working name only.** The conflict search found:
  - a US trademark application for MYFLIX by MyFlix Holdings LLC (serial 88028001, class 35, online film retail);
  - Hannover House's "MyFlix" streaming service;
  - an existing self-hosted media server called "Myflix" (pastapojken/farfalleflickan, AGPL, 310★, archived), plus its successor "cmyflix";
  - dozens of "MyFlix" APKs, which would cause app-store confusion;
  - "-flix" names also invite Netflix trademark objections.

  So it was renamed (see below). Rename before any public release, app-store listing or announcement. Code identifiers (`myflix-*` crates, `@myflix/*` packages, `MYFLIX__` env vars) are confined so a rename is one mechanical pass.
- **2026-11-30: Working name is now "Nitrate"** (after nitrate film stock). Every identifier was renamed: `nitrate-*` crates, `@nitrate/*` packages, `NITRATE__` env vars, the `nitrate_session` cookie, image `ghcr.io/foreverfreed/nitrate`. A quick search found no media server by that name; there is an older open-source test-case manager called Nitrate (Python) and the FilmConvert Nitrate colour plugin, both in other niches. Still a working name: do a proper trademark check before any public release.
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
- **2026-11-29: Default port is 8420** (Jellyfin uses 8096, so both can run side by side during testing).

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
| R10 | One repo for server, web, desktop, mobile and TV | Monorepo with a single API contract, generated clients, and CI that fails if anything drifts |

## 2. Architecture overview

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

### Server stack *(proposed)*
- **Runtime/web:** tokio + axum + tower. OpenAPI generated from code with `utoipa`. That spec is the contract every client is generated from (see §4).
- **DB:** `sqlx` with **SQLite only for v1** (WAL mode, zero setup). All queries go through a repository layer in `crates/db` and avoid SQLite-only SQL, so Postgres can be added later without touching call sites.
- **Media probing and transcoding:** an **ffmpeg subprocess** behind a `Transcoder` trait. Rust ffmpeg bindings and GStreamer are both possible, but the subprocess model is what keeps HW-accel coverage broad and crash isolation free (a bad file kills a child process, not the server). Ship or point at a pinned ffmpeg build (like jellyfin-ffmpeg).
- **Background jobs:** in-process job queue (scan, metadata refresh, trickplay/thumbnail generation), visible and controllable from the dashboard.
- **Single binary.** The web UI is embedded with `rust-embed`, so `nitrate-server` alone gives a working server and UI.
- **Internal event bus** from Phase 1 (`ItemAdded`, `PlaybackStarted`, `UserCreated`…), built on tokio broadcast. Server features and, later, plugins subscribe to the same bus, so plugin hooks don't need retrofitting.

### Deployment: Linux first, Docker native
- **Tier 1, built and tested in CI for every change:**
  - Linux x86_64 and aarch64;
  - an official multi-arch **OCI image** (`ghcr.io/<org>/nitrate`).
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
  - The image bundles a pinned ffmpeg with all the HW backends. The dashboard GPU probe explains what's missing, e.g. "no /dev/dri in the container".
- **Bare metal:** a systemd unit with hardening (`ProtectSystem=strict`, `DynamicUser` optional), plus a tarball and an Arch PKGBUILD. Deb/RPM packages come later.
- **Paths and FS:** UTF-8 and non-UTF-8 filenames, case-sensitive file systems, network file systems (NFS/SMB, no inotify) and slow disks are all first-class. Windows path handling stays behind the same abstraction.

### Streaming and ABR (R2, R3)
Lessons carried over from the Jellyfin ABR work:
- **HLS with fMP4/CMAF segments** only. It plays natively on Apple platforms, through hls.js on web/Tizen/webOS, and through ExoPlayer/Media3 on Android/Android TV. Skip DASH.
- **Rendition identity is part of every segment URL and on-disk path** from day one (`/stream/{session}/{rendition}/{seg}.m4s`). This avoids the shared-output bug Jellyfin has.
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

### Plugin API (R7) *(proposed: WebAssembly components)*
- Plugins are **WASM components** loaded by `wasmtime`, with interfaces defined in WIT files kept in this repo (`plugin-api/wit/`).
- Why WASM instead of native Rust dylibs:
  - Rust has no stable ABI, so native plugins break on every compiler or server update;
  - WASM is sandboxed (capabilities are granted explicitly: network, fs paths, DB scopes);
  - it is language-agnostic (Rust, Go, JS/TS, Python, C#);
  - it can be hot-loaded and unloaded without restarting.
- Extension points, roughly in order of value:
  1. **event hooks** (item added, playback started/stopped, user created…);
  2. **metadata providers**;
  3. **scheduled tasks**;
  4. **custom HTTP routes** under `/plugins/{id}/…`;
  5. **settings** (via the registry);
  6. **auth providers** (LDAP/OIDC);
  7. **UI extensions**: declarative dashboard panels at first, sandboxed iframes later.
- Versioned interfaces (`nitrate:plugin@1.x`) with semver promises, plus a plugin manifest (id, version, required capabilities, min server version). Installing a plugin is done from the dashboard (upload or repository URL).
- Escape hatch: an out-of-process plugin over gRPC/HTTP for heavy work that WASM can't do (e.g. ML).

## 3. Clients (R9, R10). The big decision.

The hard constraint: smart TV platforms run very different stacks.

| Platform | Runtime | Shares a web UI? |
|---|---|---|
| Web | browser | yes |
| LG webOS / Samsung Tizen | web apps | yes, directly |
| Desktop (Win/macOS/Linux) | Tauri 2 | yes |
| Android / iOS | Tauri 2 mobile | yes, with a native player plugin |
| Android TV / Google TV | WebView shell + Media3 | mostly; needs a D-pad focus engine |
| Apple tvOS | **no WebView** | no. Needs a native SwiftUI shell |
| Roku | BrightScript | no. Out of scope / a separate future target |

**Proposal:**
- **One TypeScript UI** (React + Vite; see §0) in `apps/ui`, with a responsive layout plus a "10-foot" TV layout and a spatial-navigation focus system.
- **One shared Rust core** in `crates/client-core` with the API client, models, sync/offline logic and download manager. It is compiled to native for Tauri and to WASM where useful.
- **The API client is generated** from the server's OpenAPI spec into both Rust and TS. CI regenerates it and fails on any diff, so clients and server can't fall out of sync. This is the whole point of the monorepo.
- **The player is the one piece that goes native per platform**, behind a single `Player` interface: hls.js on web/TV-web, Media3/ExoPlayer on Android, AVPlayer on Apple. The UI code doesn't change.
- tvOS comes later. It gets either a thin native SwiftUI app reusing `client-core` through UniFFI-generated Swift bindings, or `react-native-tvos` reusing UI logic. Decide when we get there.

Alternatives considered:
- **Flutter + flutter_rust_bridge:** good on mobile and Android TV, no webOS/Tizen.
- **Dioxus/Slint (all Rust):** elegant, but video playback and TV support are immature.

The web-first approach covers the most platforms with one UI codebase.

### Theming
- Defined by `DESIGN.md` §3–4. All tokens (colour, type, space, radius, elevation, motion, z-index) live in one CSS file (`apps/ui/src/styles/tokens.css`). Components use semantic tokens only, enforced by stylelint.
- v1 is dark only. A light theme comes later as a second token block, with System/Dark/Light per user. For native shells, constants are generated from `tokens.css` when those shells exist; `packages/themes` is dropped until then.

## 4. Repository layout *(proposed)*

```
nitrate/
├── Cargo.toml                 # workspace
├── crates/
│   ├── server/                # binary: nitrate-server
│   ├── api/                   # axum routes + OpenAPI (utoipa)
│   ├── core/                  # domain types shared by server + clients
│   ├── db/                    # sqlx, migrations (SQLite; Postgres-ready)
│   ├── library/               # scanner, watcher, probing
│   ├── metadata/              # provider trait + built-ins
│   ├── stream/                # HLS packaging, ABR ladder, sessions
│   ├── transcode/             # ffmpeg driver, HW backend detection
│   ├── auth/                  # accounts, sessions, MFA, email
│   ├── settings/              # registry + schema export
│   ├── plugin-host/           # wasmtime host
│   └── client-core/           # shared client logic (Tauri, UniFFI)
├── plugin-api/
│   ├── wit/                   # versioned plugin interfaces
│   └── sdk-rust/              # plugin SDK + example plugins
├── apps/
│   ├── ui/                    # TS UI shared by web, desktop, mobile, TV (layout: DESIGN.md §18)
│   ├── tauri/                 # desktop + Android/iOS shell
│   ├── webos/  tizen/         # packaging only
│   ├── android-tv/            # WebView shell + Media3 bridge
│   └── tvos/                  # later
├── packages/
│   └── api-client-ts/         # GENERATED from openapi.json
├── openapi.json               # GENERATED, committed, CI-checked
├── docker/                    # Dockerfile, compose examples (VAAPI, NVIDIA)
├── packaging/                 # systemd unit, PKGBUILD, Windows
├── dev/                       # Docker-based toolchain, sample media generator, hwtest
└── docs/
```

Tooling: `cargo` workspace and `pnpm` workspace. The single entry point is `dev/mf` (`dev/mf check|codegen|ui|server|ui-dev|gen-media|<cmd>`), which runs everything in the Docker dev image (`dev/Dockerfile`), so nothing gets installed on the host. CI runs the same `dev/mf check`.

## 5. Phases

Each phase ends with something runnable. The first goal is a **walking skeleton**: a thin path through the whole stack before any single part gets deep. Foundations that everything else depends on (settings registry, auth, event bus) are built first, so later phases never have to retrofit them.

- **Phase 0: Skeleton.** ✅ Built 2026-11-29 (local `dev/mf check` green; GitHub Actions not yet run because the repo isn't pushed). Toolchain: Rust 1.100, axum 0.8, utoipa 5, schemars 1, figment 0.10; React 19.3 + React Compiler 1.0, Vite 8 (Rolldown), TypeScript 7 (the API-client package pins TS 5.9 because openapi-typescript still needs it); pnpm 10.
  - Cargo + pnpm workspaces and a Docker dev toolchain.
  - CI: fmt, clippy, tests, codegen-drift check, Linux x86_64/aarch64 + Windows builds, and the OCI image.
  - **Settings registry core**: typed declarations, file + env-var layering, JSON Schema export.
  - Sample-media generator (H.264/HEVC/HDR/multi-audio/subbed clips).
  - `/health`, OpenAPI export.
  - An empty React UI that calls the server through the generated client.
  - Runs in Docker from day one.
- **Phase 1: Library, accounts and direct play.**
  - **Basic auth**: first-run admin setup, users, roles, per-library access, login/logout, hashed session tokens.
  - **Event bus**.
  - Generic `items` schema; **movie and TV libraries** (series/season/episode).
  - Scanner + watcher with NFS fallback, ffprobe and keyframe extraction.
  - Local/NFO + TMDB metadata, browse grids, direct play in the browser (HTTP range), watch state/resume.
- **Phase 2: Transcoding.** In progress (2a–2d done; NVENC and Intel left in 2c). Sub-phases, each committed separately:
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
    - `dev/hwtest vaapi [node]` runs the GPU tests (`MF_VAAPI=1` passes only the render node into the dev container).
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
- **Track D: Design system and UI rework (`DESIGN.md`).** Runs alongside the numbered phases. D0–D2 go before Phase 3 because every screen built on the old base is rework later. D3–D4 follow. D5 merges with Phase 5, D6 comes after it, and D7 must land before v1. Every stage passes the `DESIGN.md` §19 checklist, with screenshots at `xs`/`md`/`lg`/TV. Each stage also walks the §17 edge-case catalog for the screens it touches.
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
    - **Tests:** `dev/scripts/ui-e2e.sh` (in `dev/mf check`) starts a throwaway server, runs setup and a scan on the synthetic media, then the Chromium 85 smoke (sign-in, layout, menus, Back, search, admin, phone tab bar) and Playwright (axe WCAG 2.1 AA, no horizontal overflow, no script errors, URL state; every screen at `xs`/`md`/`lg`/TV). Pixel-baseline visual regression waits for D3, when the screens stop changing.
    - **Lint:** TypeScript 7 has no API yet, so `typescript` is aliased to `@typescript/typescript6` for typescript-eslint; `tsc` is TS 7 (`@typescript/native`).
    - **Budgets at D1:** initial JS 173/180 KB (react-dom ~60, i18next ~15, router ~12, query ~11, Radix ~25); total JS 251/300; CSS 12/30; fonts 57/80. Later trimmed to **138.3/180 KB** (`d2e1873`, 41.7 KB headroom) by deferring `Home`, `ProfileMenu`, `Toaster` and Radix tooltips (`AGENTS.md`).
    - **Moved to D3:** Storybook (with the card/row/table variants it's for).

    Original scope:
    - **Tokens and styles:** `tokens.css` exactly as in §4. `base.css` holds the reset, `@font-face` (self-hosted, subset woff2, OFL licence files in the repo), the 2px accent focus ring and reduced-motion rules, with `color-scheme: dark`.
    - **Lint:** stylelint (no raw colours, px font sizes or z-index outside `tokens.css`; logical properties; the Chromium 85 bans), ESLint with `jsx-a11y` and `react-hooks`. Both run in `dev/mf check`.
    - **Structure and libraries:** an `@/` alias and the `DESIGN.md` §18 folder layout (`components/`, `api/`, `i18n/`, `routes/`). wouter → React Router. Data → TanStack Query hooks in `src/api/`; they wrap `@nitrate/api-client`, so the AGENTS.md rule holds.
    - **Strings and formats:** every string moves to `i18n/en`. `Intl` formatters cover dates, sizes and numbers, plus the §7.2/§14 formats (`1h 52m`, `32m left`, relative dates, plurals). Server-supplied reasons are shown as codes mapped to localized text, never server English.
    - **Components:** `@/components` Radix wrappers (button and icon button with tooltip, menu and context menu, dialog/bottom sheet, popover, select, tabs, switch, slider, toast), plus skeleton (300 ms delay), badge, chip and disclosure.
    - **State views:** the full §9 set (empty variants, inline and page errors with Details, offline banner, permission denied, not found, top progress line).
    - **Tooling and docs:**
      - Storybook in the dev container, with every component in every state;
      - Playwright visual regression and axe at `xs`/`md`/`lg`/TV, plus the Chromium 85 run, all added to `dev/mf check`/CI;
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
  - **D4. Player (§8).** Done (2026-12-01).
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
  - **D7. TV and touch (§12).** Done 2026-12-01 (D7a 10-foot mode and remote navigation, D7b touch, D7c pixel baselines; branch `d7-tv-touch`). DESIGN.md v0.10 (§4.9.1, §12.2, §12.4) records the details.
    - **10-foot mode:** per device, not per user (`lib/tv.ts`, localStorage): Automatic for TV user agents (webOS/Web0S, Tizen, SMART-TV, Android/Google TV, Fire TV, BRAVIA, HbbTV), or On/Off in My settings > Display > TV layout; `?tv=1/0/auto` for testing. `data-tv` on `<html>` (set before first paint) switches one token block: type ×1.5 via the root size, controls/icons/sidebar/top bar scaled to match, posters 240–300 px, a focused card at 1.08 with the accent ring, 5% overscan margins on the shell and the player chrome. The full sidebar stays (expanded at ≥ 1200 px); Left reaches it. Table column widths scale with the type.
    - **Spatial navigation** (`lib/spatialNav.ts`, in-house, ~2 KB in the initial chunk): geometric arrow moves, scoped to the topmost dialog, never while typing or inside menus/listboxes or on keys a control used; Up/Down stay in the same region (content, sidebar, top bar) and leave sliders and selects; the first press on a page enters at its first card or its Play. Outside 10-foot mode arrows move between the cards of a row or grid. **Focus is never lost:** a removed focused element hands focus to its nearest neighbour or `<main>` (after Radix had its turn); Back to a list puts focus back on the card; our dialogs now return focus to their opener (they open from state, so Radix couldn't), card menus to the card. **Back:** webOS 461, Tizen 10009, `BrowserBack`, Backspace close an overlay first and never leave the app from its first page. Holding OK (600 ms) opens a card's menu. **Player:** D-pad between controls and rows, OK plays/pauses, Up/Down focus Play on a TV, focus returns to the player when the controls hide so Left/Right seek again.
    - **Touch:** pull-to-refresh on Home, a library and Search (`components/PullToRefresh.tsx`: touch only, from the top, refetches the page's active queries, `--pull-distance`, reduced motion respected; the browser's pull-to-reload is off); menus open as bottom sheets on phones (the `Menu` wrapper renders its items into the Dialog's sheet below 600 px, so every menu gets it, card long-press included); 44×44 targets on coarse pointers (chips, fields, selects, menu items, disclosures, table headers, toggles' labels, "See all", brand, sessions; column-resize handles hidden on touch). Rows keep native swipe with snapping.
    - **Performance:** `tests/perf.spec.ts` installs a minimal React DevTools hook before the production app loads and counts which components render per commit (told apart by their DOM, names are minified): hovering three cards and moving focus with arrows on Home and in a library grid in 10-foot mode renders no row, no grid and no card (0/0/0). Nothing added to the bundle. Real-TV profiling stays in Phase 7.
    - **Tests:** `tests/dpad.spec.ts` (tv tier, webOS user agent: rows → sidebar → details → player → remote Back ×2 with focus back on the card; 14 rows down a virtualized grid and back; holding OK; dialog scope; Back keys via CDP with their key codes; `?tv=`). RED before the fix: 5 failed, 222 passed. `tests/touch.spec.ts` (xs: pull-to-refresh by CDP touch and not by mouse, long-press → bottom sheet → item → Back, touch-target audit of 8 screens). Chromium 85 smoke: `?tv=1`, arrows along and across rows, OK opens details, Tizen Back (10009) returns with focus on the card. `tests/pixels.spec.ts`: baselines in `tests/__screenshots__` for home, library grid and list, details, search, a settings page and the paused player at xs/md/lg/tv (fresh non-admin account per tier, explicit sorts, the Catalog library, dates/clock/video masked; stable across three fresh servers). `ui-e2e.sh` takes `E2E_SKIP_C85` and `E2E_PW_ARGS` for working on one spec.
    - **Budgets after D7:** initial JS 148.2/180 KB (was 145.7), total 298.2/300 (was 292.0: 10-foot + spatial nav ~3.5, pull-to-refresh and menu sheets ~2.5), admin 36.7/60, on-demand 12.8/30, CSS 23.4/30 (was 22.2). Total JS has under 2 KB left: the next everyday feature needs a trim or a decision first.
    - **Not done:** Storybook (its packages are in devDependencies, but stories for every component in every state need providers and API mocks, well over the hour this stage allowed, and building it in `dev/mf check` adds a toolchain to CI; the page-level pixel baselines cover the screens meanwhile); component-level visual baselines; Tizen `tvinputdevice.registerKey` for media keys and webOS `disableBackHistoryAPI` (Phase 7 packaging); real-TV profiling (Phase 7).
    - **Worktree note:** `dev/mf check`'s codegen-drift step runs `git diff` inside the container; in a git worktree the `.git` file points at the main checkout, which isn't mounted, so the check fails there unless that `.git` directory is mounted too.
- **Phase 3: ABR.** In progress (3a landed 2026-12-01).
  - **3a, done:** ladder generation (`crates/transcode/src/ladder.rs`: the client's best rendition on top, H.264 rungs at 1080/720/480/360 below it, each ≤60% of the bitrate above, same audio and burn-in, HDR tone-mapped); sessions hold one rendition per rung on one segment timeline, each with a lazy ffmpeg job (starts at the player's position when first fetched, stops after 30 s unused); rungs under a remux use `-force_key_frames source` so their segments cut where the copy's do; master playlists list every rung (codec strings predicted for rungs not yet encoded); `transcoding.abr_renditions` setting (default 4, 1 = off); per-rendition speed and a `slow` flag in `GET /playback`. hls.js switches by bandwidth on its own. Test: `abr_renditions_align_with_the_remux` (segment times match the remux on switch, bytes differ).
  - **3b, done:** encoder feedback: `GET /playback/{session}` reports each rendition's speed and `slow` (under realtime for 10 s+ and never throttled); the player polls it every 5 s and caps hls.js's Auto below slow renditions. The quality menu shows the level Auto is on ("Auto (720p)").
  - **3c, done:** switching stress test (`abr_switching_every_segment_stays_on_the_timeline`): every segment of the file from a different rendition, for a transcoded top (6 s grid) and a remuxed top (source GOPs); each segment's tracks start on the shared timeline. Alignment matrix: software ✓, VAAPI ✓ (RDNA 3.5, Mesa, 2026-12-01, `MF_VAAPI=1` with `NITRATE_VAAPI_DEVICE`), NVENC pending test hardware (Phase 2c).
  - **Left:** NVENC row of the alignment matrix (waiting on test hardware, Phase 2c).
  - **Follow-ups done (2026-12-01):**
    - **CPU tone-map cap:** HDR shown on an SDR client with no GPU tone-mapping (anything but Intel VAAPI) is re-encoded at most 1080p, in `start_playback` before the decision is made; the ladder below follows.
    - **Speed-aware ABR:** the manager remembers each rendition's measured encoding speed (by rendition id, across sessions) and reports it with `slow` even before the job runs; the player applies the cap at once on start and every 3 s, so a known-slow rendition is never picked or climbed back to.
    - **Player loading indicator:** moved to D4 status above.
- **Phase 4: Account extras.** Signup/invite toggles, SMTP + password reset, TOTP, then passkeys, quick-connect device pairing, device/session management.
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
- **Phase 5: Full dashboard.** Every setting gets a schema-driven form (nothing to migrate, because the registry has existed since Phase 0), plus jobs/logs/sessions/devices/GPU views and settings audit log and export. Built as Track D5, following `DESIGN.md` §11.
- **Phase 6: Plugin host v1.**
  - WIT interfaces for event hooks (on the existing bus), metadata providers, settings and scheduled tasks.
  - Example plugins: Wikidata and TVDB providers, and a webhook notifier.
  - Install/enable/disable plugins from the dashboard.
  - Plugin-exception licence text finalised before this ships.
- **Phase 7: Client packaging.** Theming and the 10-foot layout moved to Track D (see §0).
  - Performance tests of the 10-foot UI (D7) on real webOS 22 / Tizen 6.5 TVs.
  - Tauri desktop builds; webOS/Tizen packaging; Android TV shell with Media3.
  - **Spike first**: a native player embedded in a Tauri mobile app, before committing to mobile.
- **Later:** light theme (`DESIGN.md` §4.2), intro/credit markers, music cards and views, HDR tone mapping, trickplay thumbnails, offline downloads, SyncPlay/watch-together, live TV/DVR, tvOS, Postgres backend, music, books, optional Jellyfin compat layer.

## 6. Open questions (need your input)

1–4. *Resolved: see §0.*
5–6. *Resolved: see §0.*
7. *Resolved: Phase 0 built; Phase 1 next once reviewed.*
8–9. *Resolved: see §0.*
10. **Final project name.** Needed before anything public; see the conflict findings in §0. Candidates should be checked against USPTO/EUIPO, GitHub, Flathub, the Play Store and domain availability.
11. **When Track D starts.** Recommended: D0–D2 now, before Phase 3 (ABR), so no more screens are built on the old base. NVENC (2c) is waiting for test hardware anyway.
12. **`DESIGN.md` amendments to approve** (per its rule zero, the document changes first):
    - Paths: `/web/src/...` becomes `apps/ui/src/...`, the existing layout; same for `/web/public/fonts`.
    - Add a note that Chromium 85 is the floor: logical properties and `inset` are compiled down; `aspect-ratio` and bare `:focus-visible` are banned.
    - §16: CI keeps the stricter 100 KB initial-JS budget.