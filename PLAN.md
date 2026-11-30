# PLAN: MyFlix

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
- **2026-11-29: Metadata default is TMDB.** MyFlix registers its own project TMDB API key and bundles it, so it works out of the box, the way Jellyfin does. Owners can override it with their own key. Local NFO/sidecar files always take priority.
- **2026-11-29: Scope is movies and TV first.** Music and books come later but are designed for now. The schema uses a generic `items` table (with `kind` and `parent_id`), and kind-specific detail tables, so new media kinds can be added without migrating existing data. Provider, scanner and UI interfaces take a media kind rather than assuming video. Nothing music- or book-specific gets built until after v1.
- **2026-11-29: Test hardware.**
  - NVIDIA (NVENC), AMD Radeon (VAAPI on Linux) and Intel (VAAPI/QSV).
  - Backend order: software (libx264) as the reference → **VAAPI** (one backend covers both AMD and Intel on Linux) → **NVENC** → QSV as an Intel-specific optimisation. AMF and VideoToolbox are untested and community-supported until we have hardware for them.
  - CI uses software encoding only, so every HW backend needs a scripted manual test (`dev/hwtest`) that you can run on each machine.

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
| R9 | Multiple themes, default dark with a deep purple accent | Design tokens; themes are data, not code |
| R10 | One repo for server, web, desktop, mobile and TV | Monorepo with a single API contract, generated clients, and CI that fails if anything drifts |

## 2. Architecture overview

```
                ┌─────────────────────── myflix-server (Rust) ───────────────────────┐
 clients ──HTTP─►  api (axum)  ── auth ── settings registry ── plugin host (wasmtime) │
  (web/TV/      │      │                                                             │
   mobile/      │      ├── library (scanner, watcher, db)                            │
   desktop)     │      ├── metadata (provider trait: local, TMDB, Wikidata, plugins) │
                │      └── stream (direct play │ remux │ HLS ABR transcode)          │
                │                                   └── transcoder (ffmpeg, HW accel)│
                └───────────────────────────────── SQLite / Postgres ────────────────┘
```

### Server stack *(proposed)*
- **Runtime/web:** tokio + axum + tower. OpenAPI generated from code with `utoipa`. That spec is the contract every client is generated from (see §4).
- **DB:** `sqlx`. SQLite by default (zero setup), Postgres optional for large installs. Same migrations, CI tests both.
- **Media probing and transcoding:** an **ffmpeg subprocess** behind a `Transcoder` trait. Rust ffmpeg bindings and GStreamer are both possible, but the subprocess model is what keeps HW-accel coverage broad and crash isolation free (a bad file kills a child process, not the server). Ship or point at a pinned ffmpeg build (like jellyfin-ffmpeg).
- **Background jobs:** in-process job queue (scan, metadata refresh, trickplay/thumbnail generation), visible and controllable from the dashboard.
- **Single binary.** The web UI is embedded with `rust-embed`, so `myflix-server` alone gives a working server and UI. Docker image as well.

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
- `MetadataProvider` trait with a priority order per library. Built-in providers: **local** (NFO, sidecar images, embedded tags), **TMDB** (the de facto source, using MyFlix's bundled project key; see §0), **Wikidata** (genuinely open, thinner coverage), **OpenSubtitles** for subtitles. Everything else, e.g. TVDB or AniDB, comes as plugins.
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
- Versioned interfaces (`myflix:plugin@1.x`) with semver promises, plus a plugin manifest (id, version, required capabilities, min server version). Installing a plugin is done from the dashboard (upload or repository URL).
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
- **One TypeScript UI** (SolidJS or React + Vite) in `apps/ui`, with a responsive layout plus a "10-foot" TV layout and a spatial-navigation focus system.
- **One shared Rust core** in `crates/client-core` with the API client, models, sync/offline logic and download manager. It is compiled to native for Tauri and to WASM where useful.
- **The API client is generated** from the server's OpenAPI spec into both Rust and TS. CI regenerates it and fails on any diff, so clients and server can't fall out of sync. This is the whole point of the monorepo.
- **The player is the one piece that goes native per platform**, behind a single `Player` interface: hls.js on web/TV-web, Media3/ExoPlayer on Android, AVPlayer on Apple. The UI code doesn't change.
- tvOS gets a thin native SwiftUI app later, reusing `client-core` through UniFFI-generated Swift bindings.

Alternatives considered:
- **Flutter + flutter_rust_bridge:** good on mobile and Android TV, no webOS/Tizen.
- **Dioxus/Slint (all Rust):** elegant, but video playback and TV support are immature.

The web-first approach covers the most platforms with one UI codebase.

### Theming
- Design tokens (colors, radii, spacing, typography) are stored as JSON in `packages/themes` and compiled to CSS variables (and to Swift/Kotlin constants for native shells).
- **Default theme "Midnight":** near-black surfaces (`#0E0B14` / `#17121F`) with a deep purple accent (`#6D28D9`, hover `#7C3AED`). Also ships Light, OLED black and High-contrast themes. Themes are selectable per user, and plugins can add more.

## 4. Repository layout *(proposed)*

```
myflix/
├── Cargo.toml                 # workspace
├── crates/
│   ├── server/                # binary: myflix-server
│   ├── api/                   # axum routes + OpenAPI (utoipa)
│   ├── core/                  # domain types shared by server + clients
│   ├── db/                    # sqlx, migrations (sqlite + postgres)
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
│   ├── ui/                    # TS UI shared by web, desktop, mobile, TV
│   ├── tauri/                 # desktop + Android/iOS shell
│   ├── webos/  tizen/         # packaging only
│   ├── android-tv/            # WebView shell + Media3 bridge
│   └── tvos/                  # later
├── packages/
│   ├── api-client-ts/         # GENERATED from openapi.json
│   └── themes/                # design tokens
├── openapi.json               # GENERATED, committed, CI-checked
├── dev/                       # Docker-based toolchain, sample media generator
└── docs/
```

Tooling: `cargo` workspace and `pnpm` workspace, with a `just`/`xtask` entry point (`xtask codegen`, `xtask dev`, `xtask test-media`). The dev toolchain runs in Docker, as with the Jellyfin project, so nothing gets installed on the host.

## 5. Phases

Each phase ends with something runnable. The first goal is a **walking skeleton**: a thin path through the whole stack before any single part gets deep.

- **Phase 0: Skeleton.** Workspace, CI (fmt, clippy, tests, codegen-drift check), Docker dev env, sample-media generator (H.264/HEVC/HDR/multi-audio/subbed clips), `/health`, OpenAPI export, empty UI that calls the server through the generated client.
- **Phase 1: Library and direct play.** Admin bootstrap user, one movie library, scan + ffprobe, local/NFO metadata, browse grid, direct-play a file in the browser (HTTP range).
- **Phase 2: Transcoding.** `Transcoder` trait, software x264, HLS single rendition, VAAPI/NVENC detection, GPU picker in a stub dashboard. Audio track selection, WebVTT subtitles.
- **Phase 3: ABR.** Ladder generation, lazy per-rendition jobs, aligned segments, switching tests (automated: md5/PTS checks per rung, as in the Jellyfin fixtures), encoder-speed feedback, TV shows (series/season/episode).
- **Phase 4: Accounts.** Users/roles, sessions, signup/invite toggles, SMTP + password reset, TOTP, then passkeys, quick-connect.
- **Phase 5: Settings registry and full dashboard.** Schema-driven forms, migrate every ad-hoc config into the registry, jobs/logs/sessions/devices views.
- **Phase 6: Plugin host v1.** WIT interfaces for hooks, metadata provider, settings and scheduled tasks. Example plugins: a TVDB provider and a webhook notifier. Install/enable/disable from the dashboard.
- **Phase 7: Themes and TV/mobile UI.** Token pipeline, theme switcher, 10-foot layout + spatial nav, Tauri desktop/mobile builds, webOS/Tizen packaging, Android TV shell with Media3.
- **Later:** HDR tone mapping, trickplay thumbnails, offline downloads, SyncPlay/watch-together, live TV/DVR, tvOS, music, books, optional Jellyfin compat layer.

## 6. Open questions (need your input)

1–4. *Resolved: see §0.*
5–6. *Resolved: see §0.*
7. **Sketch depth:** stop at this plan + a Phase 0 skeleton for now, or keep going into Phase 1? *(Pending: plan review first.)*