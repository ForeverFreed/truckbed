<div align="center">

<h1><img src="docs/logo/truckbed.svg" alt="TruckBed" width="240"></h1>

**A self-hosted media server designed to be exceptionally good at being a media server. Expandable via plugins, and built for the future. Built in Rust.**

[![CI](https://github.com/ForeverFreed/truckbed/actions/workflows/ci.yml/badge.svg)](https://github.com/ForeverFreed/truckbed/actions/workflows/ci.yml) [![License: GPL-3.0-or-later](https://img.shields.io/badge/license-GPL--3.0--or--later-blue.svg)](LICENSE)

[Screenshots](#screenshots) · [Features](#features) · [Running it](#running-it) · [Development](#development) · [Roadmap](#roadmap) · [Docs](#documentation)

<img src="docs/screenshots/hero.webp" alt="TruckBed on a TV in 10-foot mode, on a laptop showing a title's details page, and on a phone">

</div>

> [!WARNING]
> **Pre-alpha.** TruckBed is under active development and probably isn't ready to hold your library yet: there are no releases or published images, and the database schema still changes. Build it from source to try it, and feel free to contribute! If you do point it at your own library, make sure to mount the library readonly.

## What is it? (or at least, what are we building?)
TruckBed is a media server built to be fast, intuitive, and powerful for every type of server admin. Whether you have an enormous library full of thousands of movies, or just a few TV shows you like binging on the go, TruckBed is built to handle it all like a breeze. It includes modern transcoding features such as HLS, giving you a YouTube-like experience on slow networks, as well as powerful administration features allowing you to control every aspect of your server. TruckBed is designed to integrate cleanly with the rest of your current media stack, delivering a better, well-refined experience to both you and your users.

## Screenshots

![Home: continue watching and recently added rows over poster artwork](docs/screenshots/home.jpg)

| Title details | Player |
|---|---|
| ![Details page with backdrop, metadata line and Resume button](docs/screenshots/details.jpg) | ![The player on Spring, with the scrub bar and controls](docs/screenshots/player.jpg) |
| **Library** | **Server settings** |
| ![A movie library as a poster grid with filter chips](docs/screenshots/library.jpg) | ![Server → Transcoding settings, generated from the settings schema](docs/screenshots/settings.jpg) |

<table>
<tr><th>10-foot TV mode</th><th>Phone</th></tr>
<tr>
<td><img src="docs/screenshots/tv.jpg" width="640" alt="Home in 10-foot TV mode with a card focused by the D-pad"></td>
<td><img src="docs/screenshots/phone.jpg" width="200" alt="Phone layout with the bottom tab bar"></td>
</tr>
</table>

<sub>Shown with <a href="https://studio.blender.org/films/">Blender Studio's open movies</a> (© Blender Foundation, licensed CC BY; their artwork is the studio's own) and a few public domain films. Titles, descriptions and the public domain films' artwork come from <a href="https://www.themoviedb.org/">TMDB</a>.</sub>

## Features

What works today:

**Library**
- Movie and TV libraries (series → seasons → episodes), watched for changes, with periodic rescans for NFS/SMB shares that don't report them. A scan fills in titles and artwork quickly; reading every file (ffprobe, the seek index) runs in the background and can be paused.
- Metadata from local Kodi-style `.nfo` files and artwork first, then [TMDB](https://www.themoviedb.org/). Multiple versions of a title, chapters, commentary tracks and external subtitles are picked up.
- Watch state and resume per user, "next episode", and audio and subtitle choices remembered per series. Default audio and subtitle languages per user, with a role's defaults for users who set none.
- Libraries sort by title, date added, release date, rating, runtime, size or resolution, and group by genre. How many titles Continue watching shows, and how far back it looks, are server settings.
- Playlists of movies and episodes per user, filled from any title's menu or a selection and played in order, with a per-role switch.
- A watch history per user, with statistics (time watched, devices, how titles played) and the most played movies and series for admins. Clearing it starts watched marks and Continue watching over.

**Playback**
- Direct play when the device can, repackaging (remux) when only the container is wrong, and conversion (transcode) only when it must. The player's info overlay says which, and why.
- **Adaptive bitrate streaming** (HLS, fMP4): a ladder of qualities per playback, where only the quality a player is actually pulling gets converted. All qualities share one segment timeline, so switching is seamless, and the server stops offering a quality its converter can't keep up with.
- **GPU conversion** through VAAPI (AMD and Intel on Linux) and NVENC (NVIDIA), falling back to the processor automatically, with a switch per codec for decoding and encoding on the card, and separate caps on conversions at once for the card and the processor. HDR → SDR tone-mapping, and burned-in image (PGS/VobSub) or styled ASS subtitles when a device can't draw them itself.
- A player that matches the app: audio, subtitle and quality menus with readable track names, subtitle timing and styling, chapter ticks, keyboard shortcuts, and casting where the browser supports it.

**Accounts**
- First-run setup with a one-time token. Roles you define: which libraries a role sees, whether it sees file details, which parts of the server it manages, and how many streams from outside your local network each of its accounts may run at once.
- Remote streams: you say which networks are local; streams from anywhere else can be held to a bitrate limit, and Activity shows which streams are remote.
- Optional open sign-up, invite links, email confirmation and password reset over SMTP.
- Two-step sign-in with an authenticator app (plus recovery codes) or passkeys, optionally required for admins or everyone. Passwordless sign-in with a passkey.
- Quick connect: a TV shows a code, you approve it from your phone.
- Admins see when each account was last active, list the accounts inactive for 3, 6 or 12 months, and can email someone a password reset link.

**Dashboard**
- Every server setting in one place, rendered from the typed settings registry, so nothing can be missing: search, defaults and reset per field, a restart flow, an audit log, export/import.
- **Themes:** eleven built in (dark, light and three animated ones), plus custom themes made in a configurator with a live preview. The server has a theme, and a role decides whether its users pick their own.
- **Branding:** the app, the sign-in page and the browser tab show the server's name, and an uploaded logo (PNG, JPEG or WebP) in place of TruckBed's mark.
- Notifications to Discord, ntfy, Telegram, email or any webhook when someone starts watching, titles are added, someone signs up or something fails, each destination with its own events.
- Live activity (scans, what's playing, conversion speed), a live log tail and a single "problems" indicator for admins. Admins can message someone watching (or everyone), stop a stream with a message, end playbacks left paused, and leave a message for players when the server restarts. Graphs show the server's processor, memory, graphics card and network use over the last hour up to 30 days.

**Plugins**
- WebAssembly plugins in a sandbox: they react to server events, add metadata sources, run scheduled tasks, answer HTTP requests from signed-in accounts, add their own results, with actions, to search, and add pages to the app (sandboxed, themed like it; scripts only for plugins the owner trusts completely). They reach only the sites, storage and events an admin approved when turning them on. Install by upload in the dashboard or by dropping a file into the plugins folder; no restart.
- Four example plugins are in the source, not in the server or its image: a webhook notifier (JSON, Discord, Slack), Wikidata metadata, TheTVDB metadata (with your own key) and Seerr requests from search, with a Requests page. Build them with `dev/scripts/plugins.sh` and upload the `.wasm` files. The interface and Rust SDK are MIT/Apache-2.0, so plugins can use any license ([`docs/plugins.md`](docs/plugins.md)).

**One UI for every screen**
- Desktop, tablet, phone and TV are all first-class: a 10-foot mode with spatial D-pad navigation and remote Back keys, touch gestures and bottom sheets on phones, full keyboard control, a command palette (`Ctrl/⌘+K`), multi-select with bulk actions, a filter builder and saved smart views.
- Runs on **Chromium 85**, the engine in 2022 Samsung TVs. CI checks it on a real Chromium 85 build, reports JS sizes against TV budgets, and runs axe accessibility checks and pixel baselines at four screen sizes.

Not yet: Intel QSV conversion, packaged TV/mobile/desktop apps, music and books. See the [roadmap](#roadmap).

## Running it

There are no releases yet, so build the image yourself. Docker is all the host needs:

```sh
git clone https://github.com/ForeverFreed/truckbed.git && cd truckbed
docker build -f docker/Dockerfile -t ghcr.io/foreverfreed/truckbed:dev .
docker run -d --name truckbed -p 8420:8420 \
    -v ./config:/config \
    -v /path/to/media:/media:ro \
    --tmpfs /cache \
    ghcr.io/foreverfreed/truckbed:dev
```

If the build stalls while downloading packages, add `--network host` to `docker build`; it only helps when downloads stall on Docker's build network.

**First run:** open `http://<host>:8420`. You'll be asked for a one-time setup token, which proves you're the server owner. It's printed in the server log and saved in the config folder (`docker exec truckbed cat /config/setup-token`). Create your admin account, then add libraries using the paths *inside the container* (e.g. `/media/movies`).

**Compose:** [`docker/compose.yaml`](docker/compose.yaml) uses the `:dev` image built above (`docker compose -f docker/compose.yaml up -d`). The container drops to `PUID`/`PGID` (default 1000), keeps all its state (settings, database, images, plugins) in `/config`, writes transcodes to `/cache` (disposable; mount a tmpfs there, as the compose file does), and has a built-in `HEALTHCHECK` on `/health`.

**Backups and upgrades:** back up the config folder. An upgrade copies the database before it changes it. [How to back up, restore and go back](docs/settings.md#backing-up-and-upgrading).

**GPU conversion (AMD/Intel):** pass the render node with `--device /dev/dri` (or the `devices:` block in the compose file); the entrypoint adds the right groups. Server → Transcoding shows what was found.

**GPU conversion (NVIDIA):** install the [NVIDIA Container Toolkit](https://docs.nvidia.com/datacenter/cloud-native/container-toolkit/latest/install-guide.html) on the host, then pass the card with `--gpus all`, or add [`docker/compose.nvidia.yaml`](docker/compose.nvidia.yaml) to the compose command. Tested on a Quadro P1000 (Pascal); see the [roadmap](docs/roadmap.md#transcoding) for what's still open.

**Metadata:** local `.nfo` files and artwork (`poster.jpg`, `fanart.jpg`, `<name>-poster.jpg`, …) always win; TMDB fills in the rest, using the key TruckBed ships with; you can set your own in the dashboard (free from themoviedb.org → Settings → API). Turn TMDB off (`metadata.tmdb_enabled`) to use local files only.

### Configuration

Everything can be changed in the dashboard (Server settings). The same settings can be set in `<config dir>/truckbed.toml`, or with environment variables `TRUCKBED__<SECTION>__<KEY>`, which win over the file and show as read-only in the dashboard:

```toml
[server]
name = "Living Room"
public_url = "https://media.example.com"   # needed for links in emails

[library]
scan_interval_minutes = 360   # periodic rescan; NFS/SMB shares don't report changes

[metadata]
tmdb_api_key = "..."          # optional: your own v3 key or v4 read-access token
language = "en-US"

[transcoding]
hardware_acceleration = "auto"   # auto | none | vaapi | nvenc
```

Unknown keys are errors, so typos don't fail silently. [`docs/settings.md`](docs/settings.md) explains the technical settings, [`settings.schema.json`](settings.schema.json) lists every setting with its default, and `truckbed-server settings` prints the effective values.

## Development

Day-to-day work uses a host toolchain; what depends on the machine runs in a Docker dev container ([`dev/Dockerfile`](dev/Dockerfile): Rust, Node/pnpm, ffmpeg, Chromium). The [decision](docs/decisions.md#host-toolchain) has the reasons.

**On the host** you need:
- rustup, which installs the Rust version, components and targets that [`rust-toolchain.toml`](rust-toolchain.toml) names on first use;
- Node 24 ([`.node-version`](.node-version)) and pnpm through corepack (`corepack enable`; the version is `packageManager` in `package.json`);
- optionally the MinGW-w64 C compiler (`x86_64-w64-mingw32-gcc`), for the Windows-target clippy: without it the host part says it skipped that lint;
- `cargo-deny` at the version `ARG CARGO_DENY` pins in `dev/Dockerfile` (`cargo install --locked cargo-deny@<version>`);
- Docker, for the image part only. ffmpeg, cargo-about and Chromium stay in the image.

The host builds into `target/`, the container into `dev/state/target`; dev data, caches and sample media live in `dev/state/`. A check that passes ends by deleting build output no build has used for a week from its build folder (`dev/scripts/prune-target.sh`).

```sh
dev/truckbed check host  # the host part alone, no Docker, about 40 s warm: fmt, clippy (Linux; Windows with MinGW-w64), licenses, plugins, tests, codegen drift, UI typecheck/lint/build
dev/truckbed check docs  # on the host: the two checks that read the docs, which CI runs for a docs-only change
dev/truckbed image       # build the dev image (once, and when dev/Dockerfile changes)
dev/truckbed check image # in the image: Windows clippy, real ffmpeg tests, license notices, browser tests
dev/truckbed check       # the full check: the host part, then the image part, on every CPU. For everyday work, before it is merged
dev/truckbed check push  # the full check as CI runs it (browser tests on 4 CPUs). Before a push
dev/truckbed ui-e2e      # the browser tests alone; Playwright arguments narrow them (tests/player.spec.ts)
dev/truckbed codegen     # regenerate openapi.json, settings.schema.json and the TS client
dev/truckbed ui          # build the web UI into apps/ui/dist, with the third-party license notices; run it before the server has a UI to serve
dev/truckbed server      # run the server on http://127.0.0.1:8420, serving apps/ui/dist
dev/truckbed ui-dev      # Vite dev server on http://127.0.0.1:5173 (with dev/truckbed server running)
dev/truckbed gen-media   # synthetic sample library in dev/state/media
dev/truckbed cargo test -p truckbed-transcode   # any other command, in the container
```

Plain `cargo ...`, `pnpm ...`, `dev/scripts/codegen.sh` and `dev/scripts/plugins.sh` work on the host; the other `dev/truckbed` subcommands run in the container.

`TRUCKBED_DEV_VAAPI=1 dev/truckbed server` passes a GPU render node into the container, and `dev/hwtest vaapi` runs the GPU tests. `dev/hwtest vaapi <ssh host>` and `dev/hwtest nvenc [ssh host]` run them on another machine's AMD, Intel or NVIDIA card, in a container with the release image's ffmpeg and drivers.

`dev/android` builds the Android shell and runs it on a headless emulator, in a container with the Android SDK ([`apps/capacitor/README.md`](apps/capacitor/README.md)).

`dev/seerr-test up` runs a throwaway [Seerr](https://github.com/seerr-team/seerr) on http://127.0.0.1:5155 for trying the Seerr plugin: set up without a person, with test accounts and no download services; `info`, `down` and `reset` do the rest.

Before contributing, read [`CONTRIBUTING.md`](CONTRIBUTING.md) (setting up, making a change, AI-assisted contributions), [`AGENTS.md`](AGENTS.md) (the working rules, for people and AI agents alike), [`docs/decisions.md`](docs/decisions.md) (decisions already made) and, for UI work, [`DESIGN.md`](DESIGN.md). In short: `dev/truckbed check` must pass before your work is merged (`dev/truckbed check host` is the half that needs no Docker, and CI runs both on the pull request); generated files (`openapi.json`, `settings.schema.json`, `packages/api-client-ts/src/schema.d.ts`) are never edited by hand; test media is synthetic only. TruckBed is a clean-room design: don't copy or consult the source code of Jellyfin, Emby or Plex.

### Repository layout

| Path | What |
|---|---|
| `crates/server` | The `truckbed-server` binary: CLI, config, UI embedding, lifecycle |
| `crates/api` | axum routes and the OpenAPI contract (`/api/v1`) |
| `crates/core` | Domain types shared by server and clients |
| `crates/db` | SQLite through sqlx: migrations and queries |
| `crates/events` | Internal event bus (scans, playback, accounts) |
| `crates/auth` | Passwords, sessions, TOTP, passkeys, email |
| `crates/library` | Scanner, file watcher, ffprobe |
| `crates/metadata` | NFO and local artwork, TMDB |
| `crates/transcode` | Playback decision, ffmpeg driver, GPU backends, HLS sessions, ABR ladder |
| `crates/metrics` | System metrics: CPU, memory, GPU and bandwidth sampling |
| `crates/notifications` | Notifications: events to Discord, ntfy, Telegram, email or a webhook |
| `crates/settings` | Typed settings registry: file/env layering, JSON Schema |
| `crates/plugin-host` | WebAssembly plugin host (wasmtime): sandbox, manifests, capabilities, events, tasks, routes |
| `plugin-api/` | Plugin interface (WIT), Rust SDK, example plugins. MIT OR Apache-2.0, a Cargo workspace of its own |
| `apps/ui` | React UI shared by every client (web, TV and the Android shell today; desktop and iOS shells later) |
| `apps/capacitor` | The Android shell: server picker, native player (Media3) and the bridge to the UI. Emulator-tested only ([its README](apps/capacitor/README.md)) |
| `packages/api-client-ts` | Typed TS client, **generated** from `openapi.json` |
| `openapi.json`, `settings.schema.json` | **Generated** contracts, committed and checked in CI |
| `docker/` | Release image, entrypoint, compose examples |
| `dev/` | Dev entry point (`dev/truckbed`), its image, scripts, sample-media generator, GPU tests, the Android toolchain (`dev/android`), a test Seerr (`dev/seerr-test`) |
| `docs/` | User documentation, the logo and README screenshots |
| `spikes/c2-desktop` | The Linux desktop playback experiment, kept for WebKitGTK re-checks |

**Stack:** Rust (tokio, axum, sqlx/SQLite, utoipa) with ffmpeg as a subprocess; React 19 with the React Compiler, Vite, TypeScript, React Router, TanStack Query, Radix Primitives, CSS Modules and hls.js.

## Roadmap

| | Status |
|---|---|
| Library and metadata: movies and TV, scanning, local files and TMDB, watch state | ✅ Done |
| Playback: direct play, remux, transcoding in software and on AMD/Intel (VAAPI) and NVIDIA (NVENC) GPUs | ✅ Done |
| Adaptive bitrate streaming | ✅ Done |
| Accounts: sign-up, invites, email, two-step sign-in, passkeys, quick connect | ✅ Done |
| Dashboard and settings | ✅ Done |
| One UI for desktop, tablet, phone and TV | ✅ Done |
| WebAssembly plugins | ✅ Done |
| Intel QSV conversion | Next, waiting on test hardware |
| Android TV app | Next: a trial on real devices |
| Desktop and mobile apps | Android app started (builds from source, emulator-tested only); desktop and iOS planned |
| webOS and Tizen apps | On hold until a TV is available to test on |
| Later: intro/credit markers, trickplay, offline downloads, watch-together, music, books | Planned |

The detailed status, what's next and open questions are in [`docs/roadmap.md`](docs/roadmap.md); every decision and the reasons behind it are in [`docs/decisions.md`](docs/decisions.md).

## Documentation

| File | For |
|---|---|
| [`docs/settings.md`](docs/settings.md) | Server owners: the technical settings explained |
| [`docs/plugins.md`](docs/plugins.md) | Server owners and plugin authors: the plugin reference |
| [`plugin-api/README.md`](plugin-api/README.md) | Plugin authors: writing a plugin with the SDK |
| [`apps/capacitor/README.md`](apps/capacitor/README.md) | Contributors: the Android app, building and running it |
| [`docs/architecture.md`](docs/architecture.md) | Contributors: how TruckBed is built and why |
| [`docs/decisions.md`](docs/decisions.md) | Decisions already made, and the reasons |
| [`docs/roadmap.md`](docs/roadmap.md) | Status, what's next, open questions |
| [`DESIGN.md`](DESIGN.md) | The UI source of truth: principles, tokens, components, input methods, accessibility |
| [`CONTRIBUTING.md`](CONTRIBUTING.md) | Contributors: setting up, making a change, AI-assisted contributions |
| [`AGENTS.md`](AGENTS.md) | Working rules for contributors and AI agents |
| [`SUPPORT.md`](SUPPORT.md) | Where to ask questions and report bugs |
| [`SECURITY.md`](SECURITY.md) | Reporting a security problem privately |
| [`CODE_OF_CONDUCT.md`](CODE_OF_CONDUCT.md) | How people taking part treat each other |
| [`docs/IDEA.md`](docs/IDEA.md) | The original brief |

## License

Copyright (C) 2026 The TruckBed contributors. TruckBed is free software under the [GPL-3.0-or-later](LICENSE); the plugin interface and SDK in [`plugin-api/`](plugin-api/) are MIT OR Apache-2.0. The bundled fonts (Atkinson Hyperlegible Next, JetBrains Mono) are under the SIL Open Font License; their license texts ship with the UI build.

The licenses of the Rust crates and npm packages built into the server and the web UI are collected at build time; Server → About links to them, and to the font licenses.

This product uses TMDB and the TMDB APIs but is not endorsed, certified, or otherwise approved by TMDB.
