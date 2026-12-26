# Architecture

What TruckBed is built from, and why. This is for contributors; [`decisions.md`](decisions.md) records the decisions behind it and [`roadmap.md`](roadmap.md) what's built and what's next. Anything not built yet is marked *(planned)*.

## Requirements

From the original brief ([`IDEA.md`](IDEA.md)):

| # | Requirement | In practice |
|---|---|---|
| R1 | A Rust server that shares a library, like Jellyfin | Scan movies and TV, serve them to signed-in users, track watch state |
| R2 | GPU transcoding, owner picks the GPU | Hardware backends plus a software fallback; the device is picked in the dashboard |
| R3 | Fast adaptive bitrate, nothing re-encoded on disk ahead of time | An HLS ladder built on the fly; only the quality being watched is encoded; segments line up so switches are seamless. An owner can opt in to a folder of qualities made ahead of time *(planned, [decision](decisions.md#qualities-made-ahead-of-time))* |
| R4 | Metadata from open sources | Pluggable metadata providers, local NFO and sidecar files first |
| R5 | Subtitle and audio track management | Track selection, external subtitles, burn-in only when the client can't draw them |
| R6 | One dashboard for every setting | A typed settings registry; the dashboard is generated from it, so nothing is left out |
| R7 | A strong plugin API, no reinstall needed | Sandboxed plugins, loaded at run time, behind a stable interface |
| R8 | Optional email sign-up, password reset, MFA | Each one toggled by the owner, SMTP configured in the dashboard |
| R9 | Themes | Four built-in themes (dark, light and an animated one) and custom ones made on the server ([decision](decisions.md#themes), [`DESIGN.md`](../DESIGN.md) §4.2); every color is a semantic token, so a theme is a block of token values |
| R10 | One repo for server, web, desktop, mobile and TV | Server, shared UI, generated clients and thin shells share one API contract; clients that share only the API live in their own repos |

## Overview

```
                ┌──────────────────────── truckbed-server (Rust) ────────────────────────┐
 clients ──HTTP─►  api (axum)  ── auth ── settings registry ── plugin host (wasmtime)   │
  (web/TV/      │      │                                                               │
   mobile/      │      ├── library (scanner, watcher, probing)                         │
   desktop)     │      ├── metadata (local files, TMDB, plugins)                       │
                │      └── transcode (direct play │ remux │ HLS ABR transcode)         │
                │                └── ffmpeg subprocesses (software, VAAPI, NVENC)      │
                └────────────────────────────────────── SQLite ────────────────────────┘
```

## Server

### Server stack

- **Runtime and web:** tokio, axum and tower. The OpenAPI document is generated from the handlers with `utoipa`; it's the contract every client is generated from.
- **API errors:** every error is an `ApiErrorBody { code, message }`, also when the server can't read a request: handlers use the API's own extractors (`crates/api/src/extract.rs`), not axum's. The API tests hold each answer's status to the ones its operation documents.
- **Database:** `sqlx` with SQLite (WAL mode, no setup). All SQL lives in `crates/db`, behind repository functions. Some of it uses SQLite-specific syntax (`INSERT OR IGNORE`, `COLLATE NOCASE`), so a Postgres backend *(planned)* means porting those queries. Pending migrations run when the database opens, after `VACUUM INTO` has made a copy of it beside it ([going back to one](settings.md#backing-up-and-upgrading)); without a copy nothing is migrated.
- **Probing and transcoding:** ffmpeg and ffprobe run as subprocesses behind a `VideoEncoder` backend trait (`crates/transcode`). Subprocesses keep hardware coverage broad and isolate crashes: a bad file kills a child process, not the server.
- **Background work:** library scans, with the metadata they fetch, go through a de-duplicated queue (`crates/library`). Two workers run beside it: one refreshes the titles somebody asked for, the other, the library index, reads the files. Plugins' scheduled tasks run in the plugin host. The progress of scans and of the index shows in the dashboard's Activity page.
- **Single binary:** the web UI is embedded with `rust-embed`, so `truckbed-server` alone gives a working server and UI.
- **One server per folder:** the server locks its data and cache folders (`truckbed.lock` in each) and takes its port before it changes anything, so a second one started by mistake ends with an error and the running one isn't touched. The operating system drops the locks with the process, so a crash leaves nothing to clean up.
- **Event bus:** a tokio broadcast bus (`crates/events`) carries events such as `ItemAdded`, `PlaybackProgress` and `UserCreated`. Server features, the live event stream (`GET /events`) and plugins all subscribe to it.
- **Notifications** (`crates/notifications`) follow the bus too. Each event that can notify becomes one message, queued for the destinations that want it (rows in the database); a worker delivers the bounded queue with a few retries, so nothing that causes a notification waits for it ([decision](decisions.md#notifications-are-built-in)).

### Deployment

- **Tier 1:** Linux x86_64 and aarch64, and a multi-arch OCI image (`ghcr.io/foreverfreed/truckbed`). See [CI](#tooling-and-ci) for what's checked when.
- **Tier 2:** Windows x86_64. It builds and runs its tests; there's no hardware transcoding on Windows yet (NVENC, QSV or AMF through D3D11 *(planned)*). No Windows-only features.
- **Container:**
  - One volume, `/config`, for all state (settings, database, images, plugins); `/cache` for transcodes (disposable, not a volume, tmpfs recommended); read-only media mounts.
  - `PUID`/`PGID` support: the entrypoint drops root before starting the server.
  - A `HEALTHCHECK` on `/health`.
  - On SIGTERM, open connections get a [grace period](settings.md#shutdown-grace-period), then active encodes are stopped and the database is checkpointed.
  - Logs go to stdout as pretty text or JSON (`logging.format`).
  - Every setting can be overridden by an environment variable (`TRUCKBED__<SECTION>__<KEY>`).
- **GPU in containers:** for VAAPI, pass `/dev/dri`; the entrypoint adds the render and video groups. For NVENC, pass the card with the NVIDIA Container Toolkit (`--gpus all`, or `docker/compose.nvidia.yaml`). The image uses Debian's ffmpeg; a pinned build with every backend is *(planned)*.
- **Bare metal** *(planned)*: a hardened systemd unit, a tarball and an Arch PKGBUILD; Deb and RPM packages later.
- **File systems:** network shares (NFS, SMB) don't report changes, so periodic rescans (`library.scan_interval_minutes`) back up the file watcher. Paths go through the platform's separator, so Windows paths work.

### Streaming and adaptive bitrate

- **HLS with fMP4 segments** only. It plays natively on Apple platforms, through hls.js on the web, Tizen and webOS, and through Media3 on Android. No DASH.
- **Playback decision:** each playback is direct play, remux (only the container changes) or transcode, decided from the client's reported capabilities, with the reasons in the API.
- **Every playback is a session,** direct play included ([decision](decisions.md#every-playback-is-a-session)): who watches what, on which device, from where and how. `crates/api/src/playbacks.rs` holds them in memory and publishes the start, pause, resume and stop of each as events.
- **Rendition identity is in every URL and path** (`/api/v1/playback/{session}/{rendition}/{file}`), so renditions never share output.
- **Lazy per-rendition encoding:** only a rendition being fetched has a running ffmpeg job. A switch or seek starts a job at the requested segment; an unused job stops after 30 s. Finished segments are kept [near the player's position](decisions.md#segments-are-kept-near-the-playhead) and deleted beyond it; one that is asked for again is made again.
- **Qualities made ahead of time** *(planned)*: with `transcoding.prepared_dir` set, a session serves a rendition it finds in that folder instead of starting a job for it. `truckbed-server prepare` makes the folders with the session code ([decision](decisions.md#qualities-made-ahead-of-time)).
- **Ladder:** the client's best rendition on top (a stream copy when it can play the codec), H.264 rungs below it at 1080p/720p/480p/360p, each at most 60 % of the bitrate above, with the same audio and burn-in. `transcoding.abr_renditions` sets the count.
- **One codec per ladder** when the player can't switch codecs inside Media Source (no `SourceBuffer.changeType`, e.g. WebKitGTK): a copied HEVC or AV1 top gets no H.264 rungs below it.
- **Segment alignment:** transcoded segments are 6 s with forced keyframes and scene-cut off. Segments are cut at video frames, so the time of the video's last frame is read from the end of the file when a conversion starts: sound that goes on after it is part of the last segment. Remux segments follow the source's keyframes (indexed at scan time; where those are only frames apart, as in camera files, segments are about 2 s instead), and rungs under a remux use `-force_key_frames source` so their segments cut in the same places. Encoders that ignore it get a fixed GOP per backend. MPEG-TS can't be sought by keyframe, so a job that converts one starts reading before its first segment and drops what comes too early.
- **One timeline:** every job runs a constant 10 s ahead of playlist time (`MEDIA_TIME_OFFSET_MS`), so the muxer never shifts a job by its encoder's reordering delay. Every rendition and every restarted job carries the source's timestamps, counted from the file's start time, as keyframe indexes are (files from discs and broadcasts rarely start at 0).
- **Two ABR signals:** the player's own bandwidth estimate, and the server's encode speed. A rendition that runs under realtime is reported as `slow`, and the player caps Auto below it. Measured speeds are remembered across sessions.
- **GPU:** at startup the server probes VAAPI (`vainfo`, then a one-frame test encode and a tone-mapping test) or NVENC (test encodes, and a test decode of a short clip per codec, since the driver offers no list). `auto` prefers an NVIDIA card when its driver is there. The owner picks `transcoding.hardware_acceleration` (`auto`, `none`, `vaapi`, `nvenc`) and, for VAAPI, the device; Server → Transcoding shows what was found and why a backend is missing. A session whose GPU job fails before its first segment is retried with the CPU decoding and the GPU encoding, then continues in software. A job that fails later is started again where the player is, twice a minute at most, before the playback fails. QSV *(planned)*.
- **Limits:** `transcoding.max_cpu_transcodes` and `transcoding.max_gpu_transcodes` cap the videos converted at once on the processor and on the graphics card, and `transcoding.max_transcodes_per_user` how many of both one account may have. A video counts by the encoder it starts with and keeps that slot if it falls back to the processor; a full kind refuses the next one even when the other has room. A transcode holds a slot until it ends, also while it is paused; a remux takes one only while a lower quality of its ladder is encoded. A session runs at most two encoders (the quality playing and the one being switched to). Slots are taken in one step, before anything is awaited (`crates/transcode/src/slots.rs`). Per-device limits *(planned)*.
- **Remote streams:** a playback from outside `server.local_networks` is remote for its whole life. `playback.remote_max_bitrate_mbps` caps what it is sent, as a client's own `maxBitrate` would: a video converted to fit gets the largest size the limit gives at least half of that size's usual bitrate. A role's `remote_streams` caps how many one account runs at once; the place is counted and taken in one step before the stream is set up, and handed to the playback when it is registered (`Playbacks::reserve_remote` in `crates/api/src/playbacks.rs`).
- **Total rate for remote streams** *(planned)*: `playback.remote_total_bitrate_mbps` holds what all remote playbacks are sent together ([decision](decisions.md#a-total-rate-for-remote-streams)).
- **HDR to SDR:** a converted video is 8-bit H.264, so HDR is tone-mapped whenever it is converted; a client that shows HDR gets it only as a copy. Tone mapping runs on the GPU where it can (`tonemap_vaapi` on Intel, `tonemap_opencl` on NVIDIA), otherwise (AMD) on the CPU after GPU scaling. CPU tone mapping is capped at 1080p.

### Library and metadata

- **Scanning:** a scanner plus a file watcher (`notify`), with periodic rescans as the fallback. A scan walks the folders, stores the titles and fetches their metadata; it doesn't open the files, so a new library fills in quickly. A file a scan no longer finds is marked missing and its title hidden; it is deleted when it is still missing 30 days later, and nothing changes under a folder that can't be read or has lost all its files. The files under a folder taken out of the library count as gone ([decision](decisions.md#a-scan-never-deletes-at-once)). A title keeps its id, and with it everyone's watch state, when its file is replaced by a better copy.
- **Library index:** a worker of its own reads the files while scans go on: ffprobe for every file's audio and subtitle streams and chapters, then each video's keyframes (a read of the whole file). Someone who manages libraries can pause and resume it on the Activity page; a pause stops the read in flight and survives a restart. Playback analyzes a file on the spot if the index hasn't reached it. A file counts as unreadable only when ffprobe ran and refused it; after any other failure it waits for its library's next scan ([decision](decisions.md#only-ffprobes-verdict-marks-a-file-unreadable)).
- **Metadata providers,** in order: local files (Kodi-style NFO, sidecar artwork), then TMDB with the project's bundled key ([decision](decisions.md#bundled-tmdb-key)), then metadata plugins, which fill only empty fields. Other sources (Wikidata, TheTVDB, …) come as plugins. A subtitle provider such as OpenSubtitles *(planned)* would be a plugin too.
- **Tracks:** external `.srt`, `.ass` and `.vtt` files are picked up by file name. Text subtitles are converted to WebVTT once per track and cached. Image subtitles (PGS, VobSub) and styled ASS are burned in only when the client can't draw them. Audio and subtitle choices are remembered per user per series; where nothing is remembered, the account's default languages, then its role's, pick the tracks ([decision](decisions.md#default-audio-and-subtitle-languages)).

### Accounts and sign-in

- **Passwords** are hashed with argon2id. Sessions are opaque tokens stored hashed in the database, listed per user as devices and revocable.
- **Owner toggles,** all off by default: open sign-up, email confirmation, password reset (needs SMTP) and required two-step sign-in (`off`, `admins`: every role with a permission or a settings area, `everyone`). Invite links always work; quick connect is on by default.
- **Two-step sign-in:** TOTP with recovery codes, or passkeys (`webauthn-rs`), which can also sign in without a password.
- **Email** through `lettre` over SMTP, configured in the dashboard with a "Send test email" button.
- **Quick connect:** a TV shows a code, and someone signed in approves it on another device. Typing passwords with a remote is miserable.
- **Roles:** named and configurable ([decision](decisions.md#roles-and-permissions)). A role holds its accounts' library access, whether they see file details, its permissions (`manage_users`, `manage_libraries`, `manage_plugins`) and its settings areas (`SettingsArea`: `server`, `sign_in`, `email` and so on), and the API checks one of them per route. A settings section names its area (`SettingsSection::AREA`), and an account sees, saves, exports and imports the sections of the areas its role holds. In the API, the permission `manage_settings` stands for every area at once, for older clients. The built-in Admin role has everything; new accounts get the built-in default role. With file details off, the API leaves them out of its answers and refuses to sort or filter by them. Server → Roles in the web UI edits them, and the UI shows each control and page by the permission the server checks for it.
- **Behind a proxy:** `X-Forwarded-For` is believed only from `server.trusted_proxies`.

### Settings registry and dashboard

- **Declared once in Rust:** every setting is a field on a `SettingsSection` struct whose JSON Schema comes from `schemars`. The doc comment is the help text; schema extensions add the dashboard page (`x-category`), `x-advanced`, `x-restart`, `x-rescan` and `x-docs`.
- **Layering:** defaults, then `truckbed.toml`, then `TRUCKBED__<SECTION>__<KEY>` environment variables.
- **The dashboard renders forms from the schema** (`settings.schema.json`), so a new setting appears without frontend work. Plugin settings use the same form on each plugin's own page.
- **Changes** are versioned per section (a stale save gets a 412), audit-logged, and can be exported and imported (without secrets). An import is all or nothing: every section in the file needs its area, and a plugin's table needs `manage_plugins` and passes the plugin's own schema.

### Plugins

Reference: [`docs/plugins.md`](plugins.md); writing one: [`plugin-api/README.md`](../plugin-api/README.md).

- **WebAssembly components** run by `wasmtime`, with the interface in WIT (`plugin-api/wit/`).
- **Why not native Rust plugins:** Rust has no stable ABI, so native plugins break with every compiler or server update. WebAssembly is sandboxed, language-agnostic, and can be loaded and unloaded without a restart.
- **Extension points:** event hooks, metadata providers, scheduled tasks, settings, HTTP routes for signed-in accounts and UI extensions. Auth providers (LDAP, OIDC) *(planned)*, as a new 1.x interface.
- **Sandbox:** no files, sockets or environment. Network only to approved hosts, through a host function. Memory cap and time budget per call ([decision](decisions.md#plugin-model)). Running wasm yields to the async runtime every 10 ms, so a plugin that computes for long doesn't hold a server thread.
- **Routes:** a plugin can answer HTTP requests under `/api/v1/plugins/{id}/http/…` for signed-in accounts ([decision](decisions.md#plugin-routes)). The server checks the manifest's route list and permissions first, passes the plugin a filtered request, and sandboxes the answer (`Content-Security-Policy: sandbox`). Calls queue behind the plugin's other calls, one at a time, with a bounded wait.
- **UI extensions:** a plugin's manifest names slots, pages and scripts under `ui`, each served by one of its routes; there's no interface of its own ([decision](decisions.md#plugin-ui-extensions)). The host checks them at load, adding to the app and scripts are two capabilities, and `GET /ui/extensions` lists what the caller's running plugins add, filtered by the routes' permissions and, for scripts, `plugins.allow_scripts`. The app draws slots from the route's JSON, frames pages without the app's origin, and loads scripts into the app itself.
- **Plugin pages in the app:** the UI fetches a page's document through the API and frames it with `srcdoc` in a sandbox without the app's origin, under a policy that allows inline code only (`apps/ui/src/plugins/`). A versioned `postMessage` bridge (`window.truckbed`) gives the page its own plugin's routes, the theme's tokens, navigation and toasts; the app checks every message against the frame and a strict validator.
- **Plugin scripts in the app:** for trusted plugins only, a lazily loaded loader runs each listed script once per page load from a `blob:` URL, and reloads the page when one that ran is no longer listed (scripts can't be unloaded). There is no script API.
- **Compatibility:** the host binds the newest interface (1.1). Plugins built for an older 1.x link by semver-compatible names; exports added later (`routes`) are looked up one by one and may be missing.
- **Out-of-process plugins** over HTTP for work WebAssembly can't do (e.g. machine learning) *(planned)*.

## Clients

### Platforms

| Platform | Runtime | Shares the web UI? | Notes |
|---|---|---|---|
| Web | browser | yes | |
| LG webOS / Samsung Tizen | web apps | yes | hls.js and MSE cover the basics; Dolby Vision, HDR10+ and audio passthrough would need the TV's own player ([shelved](decisions.md#native-tv-players-are-shelved)) |
| Desktop (Windows, macOS, Linux) | Tauri 2 *(planned)* | yes, loaded from the server | Web player by default; on Linux WebKitGTK played every codec with VA-API. Windows (WebView2) untested |
| Android | Capacitor *(planned)* with Media3 | yes, loaded from the server | Real phones untested |
| iOS | Capacitor *(planned)* with AVPlayer | yes, loaded from the server | Untested |
| Android TV / Google TV | WebView shell *(planned)* with Media3 | yes | Speed on low-end sticks is the open risk |
| Apple tvOS | no WebView | no | Native app in its own repo *(planned)* |
| Roku | BrightScript | no | Out of scope for now |

### One UI, thin shells

- **One TypeScript UI** (`apps/ui`, React and Vite) with a responsive layout, a 10-foot TV layout and spatial navigation.
- **Shells load that UI from the user's server** instead of bundling it ([decision](decisions.md#tv-and-mobile-apps-load-the-ui-from-the-server)). A shell is a server picker plus the native bridge. The native apps are *(planned)*: the UI has its side of the boundary, and no shell is built.
- **Generated API clients:** `packages/api-client-ts` is generated from `openapi.json`, and CI fails if the committed copy drifts, so in-repo clients and the server agree at build time. Deployed clients meet servers of other versions; the [compatibility policy](decisions.md#api-and-bridge-compatibility-policy) covers that.
- **The player goes native** in a shell, behind the `Player` interface: hls.js on the web; Media3 on Android, AVPlayer on Apple and possibly the TVs' own players *(planned)*. Everything else that differs (Back key, media keys, full screen, TV detection, capabilities, safe areas, a phone tab bar the shell draws itself) sits behind `Platform`; the screens stay the shared UI. A shell overrides either through the versioned bridge (`window.truckbedShell`, [decision](decisions.md#player-and-platform-interfaces)).
- **A shared Rust client core** (`crates/client-core`, compiled to native for Tauri and through UniFFI for Swift) *(planned)*, if a native client needs it.
- **tvOS** gets its own repo *(planned)*: a thin SwiftUI app or `react-native-tvos`, decided when it's built.

Alternatives considered: Flutter with flutter_rust_bridge (good on mobile and Android TV, no webOS or Tizen), and Dioxus or Slint (all Rust, but video playback and TV support are immature). The web-first approach covers the most platforms with one UI.

### Theming

- Defined by `DESIGN.md` §3–4. All tokens (color, type, space, radius, elevation, motion, z-index) live in `apps/ui/src/styles/tokens.css`; components use semantic tokens only, enforced by stylelint.
- A theme is a set of values for the color tokens ([decision](decisions.md#themes), `DESIGN.md` §4.2). `tokens.css` holds the default, TruckBed Dark; `themes.css` next to it holds one block per other built-in theme; a custom theme's colors come from the server. The server's theme, and a user's own where their role allows one, is one theme or a dark and light pair that follows the device.
- Native shells would get constants generated from `tokens.css` when they need them.

## Repository layout

```
truckbed/
├── Cargo.toml                 # Cargo workspace
├── crates/
│   ├── server/                # binary: truckbed-server (CLI, config, UI embedding, lifecycle)
│   ├── api/                   # axum routes and the OpenAPI contract (utoipa)
│   ├── core/                  # domain types and events shared across crates
│   ├── db/                    # sqlx, SQLite migrations and queries
│   ├── events/                # internal event bus (tokio broadcast), log buffer
│   ├── library/               # scanner, watcher, scan queue, library index (ffprobe)
│   ├── metadata/              # local NFO and artwork, TMDB, plugin providers
│   ├── transcode/             # playback decision, ffmpeg driver, GPU backends, HLS sessions, ABR ladder
│   ├── auth/                  # passwords, sessions, TOTP, passkeys, email
│   ├── notifications/         # notifications: bus events to Discord, ntfy, Telegram, email, webhooks
│   ├── settings/              # settings registry and schema export
│   └── plugin-host/           # wasmtime host: sandbox, manifests, capabilities, events, tasks, routes
├── plugin-api/                # WIT interface, Rust SDK, example and test plugins (MIT OR Apache-2.0, own workspace)
├── apps/
│   └── ui/                    # React UI shared by every client (layout: DESIGN.md §18)
├── packages/
│   └── api-client-ts/         # TS client, GENERATED from openapi.json
├── openapi.json               # GENERATED, committed, checked in CI
├── settings.schema.json       # GENERATED, committed, checked in CI
├── docker/                    # release Dockerfile, entrypoint, compose examples (VAAPI, NVIDIA)
├── dev/                       # dev entry point (dev/truckbed), dev image, scripts, sample media, dev/hwtest, dev/seerr-test
├── docs/                      # architecture, decisions, roadmap, settings and plugin references, screenshots
└── spikes/
    └── c2-desktop/            # Linux desktop playback spike (Tauri: WebKitGTK vs libmpv), kept for re-checks
```

*(planned)*: `crates/client-core`, `apps/tauri`, `apps/capacitor` (Android and iOS), `apps/webos`, `apps/tizen`, `apps/android-tv` and `packaging/` (systemd unit, PKGBUILD, Windows). Earlier spikes (mobile shells, the UI stack on Chromium 85) are in the git tag `archive/spikes`, not on `main`; their verdicts are in [`decisions.md`](decisions.md). An unfinished Android shell is in the git tag `archive/android-shell`.

## Tooling and CI

- **Two toolchains** ([decision](decisions.md#host-toolchain)): the host's rustup, Node and pnpm, pinned by `rust-toolchain.toml`, `.node-version` and `packageManager`, and the dev image (`dev/Dockerfile`) with ffmpeg and headless Chromium. The host's is for day-to-day work. `dev/truckbed` is the entry point to the image: `check`, `codegen`, `ui`, `ui-e2e`, `server`, `ui-dev`, `gen-media` and any other command run in it. Host and image build into `target/` and `dev/state/target`.
- **One version per tool:** the check compares the Rust and Node pins with the `FROM` lines of `dev/Dockerfile` and `docker/Dockerfile` and fails when they differ.
- **`dev/truckbed check`** gates work before it is merged. It runs every step once in the dev image, the quick ones first: toolchain pins, spelling, fmt, dependency licenses, clippy, plugin builds, UI typecheck, lint, build and size report, Rust tests, codegen drift, license notices, end-to-end tests.
- **`dev/truckbed check push`** gates a push: the same steps, with the browser tests in a hosted runner's shape. **`dev/truckbed check docs`** runs on the host, for a change to docs alone: the spelling and the settings' help links.
- **The Windows lint** (clippy for the Windows target, so `cfg(windows)` code is linted) is part of the check on a developer's machine. In CI the Windows job lints on Windows instead.
- **Rust tests that need real tools** (ffmpeg, ffprobe, the built plugins) are `#[ignore]`d, so a plain `cargo test` works without them. The check runs them together with the others.
- **The end-to-end tests** are a real Chromium 85 smoke and Playwright with axe, layout and pixel baselines.
- **Build folders are pruned:** a check that passes ends with `dev/scripts/prune-target.sh`, which deletes build output no build has used for a week. Cargo never deletes what it built for an older dependency version, toolchain or profile, so the folders would only grow.
- **The end-to-end run has one of two shapes:** the development machine's (8 Playwright workers, every CPU), or a hosted runner's (4 workers, and the server and browsers held to 4 CPUs) in CI and for the check before a push. The tiers run in parallel against one server; tests that change that server for everyone (`*.alone.spec.ts`) run afterwards, one at a time.
- **The release image** (`docker/Dockerfile`) compiles the dependencies as a layer of their own (cargo-chef), so a rebuild after a code or UI change only compiles the workspace's crates.
- **CI** (`.github/workflows/ci.yml`):
  - on pushes and PRs to `main`, skipping docs-only changes: `dev/truckbed check push` in the dev image on x86_64, and clippy and the Rust tests on aarch64 with the pinned toolchain;
  - `dev/truckbed check docs` for docs-only changes;
  - Windows clippy, build and tests on the same pushes and PRs, and weekly;
  - a test build of the release image on the same pushes and PRs, started once to see it report healthy;
  - the multi-arch release image on `v*` tags and on demand.
- **Hardware tests:** CI encodes in software only. `dev/hwtest vaapi` runs the GPU tests on a real render node, `dev/hwtest vaapi <ssh host>` on another machine's AMD or Intel card, and `dev/hwtest nvenc [ssh host]` on an NVIDIA card. The remote runs use a small container with the release image's ffmpeg and drivers.
- **A test Seerr:** `dev/seerr-test` runs a throwaway Seerr in a container on 127.0.0.1, set up without a person or a media server, with test accounts for the Seerr plugin's account matching. It has no download services, so a request can't fetch anything. It needs the internet (Seerr's TMDB data), so the offline checks don't use it.
