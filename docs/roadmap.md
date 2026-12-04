# Roadmap

What's built, what's next, and what's still open. Nitrate is pre-alpha: there are no releases yet. How the pieces work is in [`architecture.md`](architecture.md); the decisions behind them are in [`decisions.md`](decisions.md).

When work changes the status of an area, update this file in the same commit.

## Status

| Area | Status |
|---|---|
| [Foundations](#foundations) | Done |
| [Library and metadata](#library-and-metadata) | Done |
| [Accounts and sign-in](#accounts-and-sign-in) | Done |
| [Transcoding](#transcoding) | Software and VAAPI done; NVENC and QSV next |
| [Streaming and adaptive bitrate](#streaming-and-adaptive-bitrate) | Done |
| [Dashboard and settings](#dashboard-and-settings) | Done |
| [Web UI, TV mode and touch](#web-ui-tv-mode-and-touch) | Done |
| [Plugins](#plugins) | v1 done |
| [Player and platform interfaces](#player-and-platform-interfaces) | Done |
| [Desktop and mobile apps](#desktop-and-mobile-apps) | Spikes done; apps next |
| [TV apps](#tv-apps) | Android TV spike next; webOS and Tizen on hold |
| [API compatibility](#api-compatibility) | Policy decided; tooling planned |
| [Later](#later) | Planned |

### Foundations

**Done:** Cargo and pnpm workspaces with a sandboxed Docker toolchain (`dev/nitrate`), the typed settings registry, the event bus, OpenAPI export with a generated TS client and drift check, a synthetic sample-media generator, the release image, and CI on GitHub Actions.

### Library and metadata

**Done:** movie and TV libraries on a generic `items` schema, the scanner and file watcher with periodic rescans, ffprobe with keyframe, chapter and commentary detection, local NFO and artwork, TMDB, watch state and resume, next episode, and audio and subtitle choices remembered per series.

**Not yet:**
- Per-user language preferences for default tracks.
- People data (cast and crew pages, people in the command palette).
- Collections and item deletion (and the bulk actions that need them).

### Accounts and sign-in

**Done:** first-run setup, roles and per-library access, open sign-up, invites, email confirmation and password reset over SMTP, two-step sign-in (TOTP with recovery codes, passkeys), passwordless passkey sign-in, quick connect, devices and session management.

**Not yet:** a restricted (kids) role.

### Transcoding

**Done:** direct play, remux and transcode with reasons; software (x264) and VAAPI (tested on AMD; Intel tone mapping on the GPU); audio track choice; WebVTT conversion; burn-in of image subtitles and styled ASS; HDR → SDR tone mapping (GPU on Intel, CPU elsewhere).

**Next:** NVENC and Intel QSV, waiting on test hardware. AMF and VideoToolbox are community-supported until the project has hardware for them.

### Streaming and adaptive bitrate

**Done:** HLS ladders with lazy per-rendition encoding on one segment timeline, encoder-speed feedback that caps Auto below slow renditions, in-place quality switching, and the Auto fallback from direct play to an adaptive stream ([decision](decisions.md#quality-switching-works-like-youtubes)).

**Open:**
- The NVENC row of the segment-alignment test matrix (software and VAAPI pass).
- The Auto fallback hasn't been tried on a real slow network.
- Players that map media time themselves (Safari's own HLS player, Media3, mpv, AVPlay) are untested with the 10 s media time offset: when each is first built, check that playback position still starts at 0.
- Seen once each, not reproduced: a "Couldn't start playback" before the quality menu appeared, and an end-to-end run where one sample movie was missing from the library. Treat a repeat as a real bug; `dev/scripts/ui-e2e.sh` keeps the server log of a failed run in `dev/state/e2e-server-failed.log`.

### Dashboard and settings

**Done:** schema-driven server settings with search, defaults, reset, restart flow, conflict detection, audit log and export/import; My settings; Activity, live logs, devices and the problems indicator; a live event stream.

**Not yet:** localized setting descriptions (they're server English).

### Web UI, TV mode and touch

**Done:** the UI in [`DESIGN.md`](../DESIGN.md): app shell, browse and details, player, settings, the power-user layer (command palette, shortcuts, multi-select, filter builder, smart views), 10-foot mode with spatial navigation and remote Back keys, touch gestures and bottom sheets, axe and pixel-baseline tests at four screen sizes, and a Chromium 85 smoke test.

**Not yet:**
- Storybook and component-level visual baselines (page-level pixel baselines cover the screens meanwhile).
- Reordering smart views.
- Real-TV profiling of the 10-foot UI.
- On a real remote, check that a held OK key's repeats don't activate the card menu's first item.

### Plugins

**Done:** the WebAssembly plugin host with event hooks, metadata providers, scheduled tasks and settings; capability approval; install by upload or plugins folder; the Rust SDK; example plugins (webhook, Wikidata, TheTVDB); the Server → Plugins pages. Reference: [`docs/plugins.md`](plugins.md).

**Later**, as new 1.x interfaces: custom HTTP routes, auth providers (LDAP, OIDC), UI extensions, and installing from repositories with signing.

### Player and platform interfaces

**Done:** the `Player` and `Platform` interfaces, the versioned shell bridge with its optional members (stream tokens, native subtitles, safe areas, Switch server, picture-in-picture hints), and a fake engine in the tests ([decision](decisions.md#player-and-platform-interfaces)).

### Desktop and mobile apps

**Done:** spikes that settled the stack: [Capacitor for mobile](decisions.md#mobile-shell-capacitor), [Tauri with the web player for desktop](decisions.md#desktop-shell-tauri-with-the-web-player), both loading the UI from the server.

**Next:** production shells, store work (signing, listings, review requirements, update channels).

**Open:**
- Mobile was tested on an Android emulator only: hardware decode, HDR, real audio and picture-in-picture need a real phone.
- iOS is untested (no Mac).
- Desktop was tested on Linux only; Windows (WebView2) is untested.
- libmpv as an optional desktop engine for a "play the original" mode.

### TV apps

**Next:** an Android TV spike: a WebView shell loading the server UI in 10-foot mode on a mid-range device and a low-end stick (Chromecast HD or Fire TV Lite class), measuring start-up, D-pad latency, scroll frame rate and memory, with Media3 behind `Player` for one title. Fallback: a lighter build (`preact/compat`), then a native Android TV UI in its own repo.

**On hold:** webOS and Tizen shells, their native players and real-TV performance passes, until a webOS 22 or Tizen 6.5 TV is available ([decision](decisions.md#native-tv-players-are-shelved)). Tizen media-key registration and webOS's `disableBackHistoryAPI` come with those shells, through the bridge's `mediaKeys` and `isBackKey`.

### API compatibility

The [policy](decisions.md#api-and-bridge-compatibility-policy) is decided. Still to build: feature flags in `GET /system/info`, a client kind and version header, and a CI check for breaking changes in `openapi.json`, before the first store release at the latest.

### Later

- Light theme (`DESIGN.md` §4.2).
- Intro and credit markers.
- Trickplay (thumbnail previews on the scrub bar).
- Offline downloads, including a cached UI build in the shells.
- Watch-together (SyncPlay-style).
- Live TV and DVR.
- Music (libraries, square cards and views) and books.
- tvOS (own repo) and Roku (own repo, if ever).
- Postgres backend.
- Bare-metal packaging: systemd unit, tarball, Arch PKGBUILD, then Deb and RPM.
- A pinned ffmpeg build with every hardware backend.
- An optional Jellyfin compatibility layer.

## Open questions

- **Trademark check.** Nitrate is the official name; a proper trademark search (USPTO, EUIPO, app stores, Flathub, domains) is still due before the first release or store listing.
- **Compatibility policy numbers.** Proposed: deprecations last two minor releases or six months, whichever is longer; the UI supports shells one major bridge version old; a header identifies the client's kind and version.
- **Hardware for the Android TV spike:** a low-end Android TV stick.
- **Account JS budget class.** The budget script already reports it (40 KB: first-run setup, the signed-out pages besides sign-in, Security, the passkey helper). Decide with the other budgets before a release; budgets are [report-only](decisions.md#size-budgets-are-report-only) until then.

## Before going public

The pre-public checklist. IDs such as RUST-001 refer to the maintainer's audit notes of 2026-12-03; the decided items are recorded in [Decisions for going public](decisions.md#decisions-for-going-public).

**API contract.** Breaking changes cost little now and a lot once plugin authors and clients rely on the API.
- [x] **RUST-005 (decided: switch).** Server events (`crates/core/src/events.rs`) use camelCase keys, in the server, `docs/plugins.md`, `apps/ui/src/api/events.ts` and the example plugins.
- [x] **RUST-006.** Give `/setup` and `/auth/login` (`crates/api/src/routes/auth.rs`) an empty `security()`, so the OpenAPI contract doesn't say they need sign-in.
- [x] **RUST-004.** Check plugins' `minServerVersion` (`crates/plugin-host/src/manifest.rs`): an older server refuses the plugin.

**Server security and resource limits**
- [x] **RUST-001.** Stop compressing video, audio and HLS segment responses (`CompressionLayer` in `crates/server/src/lib.rs`).
- [x] **RUST-002.** Make the transcode cap atomic, and count every encoder, including the lower ABR qualities of a remuxed stream. Add a per-user cap ([Transcode slots](decisions.md#transcode-slots), `crates/transcode/src/slots.rs`).
- [x] **RUST-015.** Put subtitle-conversion ffmpeg runs (`crates/api/src/routes/playback.rs`) under the shared limit, and merge duplicate runs.
- [x] **RUST-010.** Give thumbnail temp files (`crates/api/src/routes/items.rs`) unique names.
- [x] **RUST-013.** Write `nitrate.toml` with mode 0600 (`crates/settings/src/lib.rs`), and keep the existing mode when replacing it.
- [x] **RUST-007.** Send security headers (`crates/server/src/lib.rs`): `X-Content-Type-Options`, `frame-ancestors`/`X-Frame-Options`, `Referrer-Policy` ([decision](decisions.md#response-headers-and-compression)).
- [x] **RUST-014.** Re-check the user on open SSE streams (`crates/api/src/routes/system.rs`) after sign-out, demotion or disabling.
- [x] **RUST-008 (decided).** Make the trusted-proxy default (`crates/server/src/config.rs`) loopback only (`127.0.0.0/8`, `::1`), and document how to add a reverse proxy.
- [x] **RUST-009.** Normalise the login-throttle key (`crates/api/src/routes/auth.rs`): trim it, and use the resolved account.
- [x] **RUST-003.** Make the plugin memory cap (`crates/plugin-host/src/runtime.rs`) cover all of a plugin's memories.

**UI bugs a first tester would hit**
- [x] **UI-001 and UI-002.** Visible focus on text fields, including invalid ones (`apps/ui/src/components/Field.module.css`), and on Select options (`Select.module.css`).
- [x] **UI-005.** The player's Back (`apps/ui/src/routes/Player.tsx`) must not leave Nitrate when a `/play` link was opened from outside.
- [x] **UI-006.** Fix "Unknown×" for the encoder speed in Playback info (`apps/ui/src/routes/Player.tsx`).
- [x] **UI-008 and UI-009.** Fix the silent Watched column in list view (`apps/ui/src/routes/Library.tsx`) and the log's live region that announces every line (`apps/ui/src/routes/settings/Logs.tsx`).

**Tests and CI**
- [x] **Test time: one audited screen per test.** The crowded-plugins test (`apps/ui/tests/plugins.spec.ts`) ran three audits in one test and came within 2 s of the 30 s limit on a CI runner; each screen is its own test.
- [ ] **TB-019 (priority: test time).** Replace the fixed sleeps in the UI tests (0.7 s in every `audit`, 19 in all) with waits for the condition, and give the negative checks a later event to wait for.
- [ ] **TB-034 (priority: CI minutes).** Measure what the CI cache saves against what it costs to restore and save, cache the test browsers and the plugin build, and save the cache when the job fails too.
- [x] **TB-001 and TB-002.** Turn env-gated early-return tests (e.g. `crates/transcode/tests/ffmpeg.rs`) into `#[ignore]` tests run with `--include-ignored` in CI, and fix the instructions that don't work (e.g. `crates/library/src/probe.rs`).
- [x] **TB-017.** Remove `updateSnapshots: "missing"` from `apps/ui/playwright.config.ts`, so a missing baseline fails CI.
- [x] **TB-022.** Make the wait loops in `dev/scripts/ui-e2e.sh` fail on timeout.
- [ ] **TB-030.** Run Windows, including clippy, on every PR (`.github/workflows/ci.yml`). Public repos get free runners.
- [x] **TB-031 (actions pinned).** Actions in `.github/workflows/ci.yml` are pinned by commit SHA, and checkouts don't keep the token.
- [x] **TB-032 (licences).** cargo-deny with a licence allow-list (`deny.toml`) runs in `dev/nitrate check`; every dependency is GPL-3-compatible. CI looks up advisories weekly.
- [ ] **TB-032 (Dependabot).** Add `.github/dependabot.yml` (cargo for the workspace and `plugin-api`, npm, github-actions, docker), so the pinned actions and images get updates. Each of its PRs runs CI.
- [ ] **Advisories.** Fix what the first lookup found: `quick-xml` 0.38 (RUSTSEC-2026-0194 and -0195; it parses NFO files in `crates/metadata`), the SQLite bundled by `sqlx` 0.8 (RUSTSEC-2026-0459), and the yanked `pin-project-lite` and `sha2` versions in `Cargo.lock`.
- [ ] **TB-033.** Build the release image (`docker/Dockerfile`) on PRs, or at least on `main`.
- [x] **TB-039.** Add `.env*` to `.dockerignore`.

**Repo contents and history**
- [x] **DOC-028.** Remove the private infrastructure details from the current files. *(Decided: history is kept as-is.)*
- [ ] **TB-042 and DOC-051 (decided).** Keep `spikes/c2-desktop`. Tag the current tree as an archive, then delete `spikes/c1-mobile` and `spikes/d0-stack` from `main`, along with every mention of them in the docs.
- [x] **TMDB key (decided: stays committed).** TMDB's API terms have no confidentiality clause, and staff call it the publisher's choice.
- [ ] **TMDB attribution.** Show the TMDB logo and the current required notice ("This product uses TMDB and the TMDB APIs but is not endorsed, certified, or otherwise approved by TMDB.") on the app's About page. Today it's only in the README, with older wording.
- [ ] Remove phase and track codes from code comments (about 40 lines in about 34 files), per the rule in `AGENTS.md`.

**Community and legal files**
- [ ] **DOC-001.** Add CONTRIBUTING.md (how to run things, commit style, how AI-assisted PRs are handled), CODE_OF_CONDUCT.md, SUPPORT.md, and issue and PR templates.
- [ ] **DOC-002.** Add SECURITY.md, and turn on GitHub private vulnerability reporting.
- [ ] **DOC-003.** Add third-party licence notices for the npm and cargo dependencies shipped in the binary and image, and a copyright line for the GPL code.
- [ ] **DOC-005.** Expand the AI disclosure in `README.md`: which tools are used, how output is reviewed and tested, and the policy for AI-assisted contributions.

**README**
- [ ] **DOC-006.** Fix the Compose route in `README.md`, which points at a `:latest` image that was never published.
- [ ] **DOC-008.** Add `crates/plugin-host` and `plugin-api/` to the README's layout table.
- [x] **DOC-009.** Add the plugin docs (`docs/plugins.md`, `plugin-api/README.md`) to the README's docs table.
- [ ] **DOC-010.** Say in `README.md` that the example plugins are built from source, not bundled.
- [ ] **DOC-012.** Rewrite the README's roadmap table without internal phase and track codes.
- [ ] **DOC-014.** Retake the screenshots in `docs/screenshots/`, which predate the plugins work.
- [ ] **DOC-016.** Say in `plugin-api/README.md` that the plugin SDK isn't on crates.io yet, and show how to depend on it.

**Planning docs and DESIGN.md**
- [x] **DOC-029 (decided).** Split the planning log into `docs/architecture.md`, `docs/decisions.md` and `docs/roadmap.md`, with the full log in the archive tag `archive/plan-worklog`; update the README and `AGENTS.md`.
- [x] **DOC-022 to DOC-035.** Fix the planning log's stale or contradictory statements: the name question, the status line, "exists today", CI claims, the React Compiler opt-outs, the admin sidebar, the "Later" list.
- [ ] **DOC-040 to DOC-043.** Fix the `DESIGN.md` errors: the fonts path, `polyfills.ts`, WCAG 2.2 versus 2.1 tests, budget wording.
- [ ] **DOC-019.** Split the `AGENTS.md` UI paragraph into separate bullets.

**GitHub settings at publish time (not in the repo)**
- [ ] Branch protection on `main` with required CI, private vulnerability reporting, Discussions (or a support channel), and a description, topics and social preview image.
