# Roadmap

What's built, what's next, what's still open, and the [known issues](#known-issues). TruckBed is pre-alpha: there are no releases yet. How the pieces work is in [`architecture.md`](architecture.md); the decisions behind them are in [`decisions.md`](decisions.md).

When work changes the status of an area, update this file in the same commit.

## Before the first release

*Proposed list, for the maintainer to edit.* The first tagged release is the server and the web UI. The Android shell, the desktop and TV apps, Intel QSV and further plugin UI extensions wait until after it.

- [ ] **Fix a wrong match** *(planned)*: search the provider from a title's page, pick the right one, and keep it through later refreshes.
- [ ] **Protect the database on upgrade:** copy `truckbed.db` before pending migrations run, and document how to back up and restore a server.
- [ ] **File names the scanner misreads:** two years in one name, a quality tag read as an episode range, titles that end in a word used for extras ("Short", "Interview"), and "Part 2" titles merged into one movie.
- [ ] **Email flows:** a corrected address gets its confirmation link at once, a failed send doesn't count as sent, changing the address asks for the password, and the reset request answers in the same time whether or not the account exists.
- [ ] **Settings permissions per area** *(planned, [decision](decisions.md#roles-and-permissions))*: a role holds the settings areas the owner gives it instead of all of them, and the areas that reach further (email, sign-in, the server's address, the ffmpeg program) are marked.
- [ ] **Live updates behind a reverse proxy:** the event stream reconnects after the proxy answered an error while the server restarted.
- [ ] **Accessibility:** the player's letter keys follow the single-key shortcuts setting, and focus returns to what opened a dialog or the command palette.
- [ ] **Tests:** an account limited to one library is refused on every route that takes an item, and a browser test covers first-run setup and adding a library.
- [ ] **Use it for real:** the release image on a real library for a week, with one TV, one phone and one slow connection. Each "not tried" line under [Open items by feature](#open-items-by-feature) is either tried or moved to after the release, and one real message goes through each kind of notification destination.
- [ ] **Release mechanics:** the tag scheme and a changelog (see [Known issues](#known-issues)), and the publishing job waiting for every other job.
- [ ] **Compatibility starts at the first tag:** remove what is kept for older clients, settings files and the plugin interface's older version (with its test plugin), then apply the [policy](decisions.md#api-and-bridge-compatibility-policy) from that tag on.
- [ ] **Decide the size budgets** ([open question](#open-questions)).

## Audit: medium findings *(planned)*

A plan, not started. An audit in December 2026 left 138 medium findings open that this plan fixes; their full text is kept outside the repository until each is fixed or moved into [Known issues](#known-issues). Most were not checked by hand, so every fix starts by reproducing the finding with a failing test, and one that can't be reproduced is dropped as wrong. Each wave runs in parallel worktrees split by the files they own, is merged and checked on `main`, and deletes its line here.

**Still to settle**
- The look ([open question](#open-questions)): wave 3 waits on it.
- Wave 4's simplifications are each proposed before they are done.

**Wave 1: server, scripts and web UI logic** (seven worktrees)
- **Accounts, email and notifications** (`crates/api` account, user and notification routes, `crates/notifications`): email limits per address, a failed send that doesn't count as sent, the password asked for an address change, reset timing, a saved secret asked for again when its address changes, the saved-view cap in one step, each refusal with a code of its own. API-003, API-004, API-005, API-006, API-008, API-009, API-018, API-021, DATA-004, DATA-027, DATA-028, RUST-067, RUST-069.
- **Library, names and metadata** (`crates/library` without the probe, `crates/metadata`, `crates/db` items, series and libraries): the name parser's misreads, [overlapping folders refused and a removed folder's titles kept for 30 days](decisions.md#a-scan-never-deletes-at-once), specials first, search case and accents, refresh-all, the shared ffprobe limit, the watcher's delay, the TMDB key in logs. MEDIA-005, MEDIA-006, MEDIA-007, MEDIA-008, MEDIA-009, MEDIA-010, MEDIA-011, MEDIA-035, MEDIA-037, DATA-002, DATA-003, DATA-005, DATA-006, API-019, RUST-066, RUST-070.
- **Conversion and playback** (`crates/transcode`, the probe, the playback and stream routes, new synthetic samples): start times, codec strings and tags, bitrate limits, subtitle encodings and sizes, HDR tone-mapped whenever it is converted, recovery after an ffmpeg failure, the stream route without a session, artwork resizing. MEDIA-004, MEDIA-016, MEDIA-017, MEDIA-018, MEDIA-020, MEDIA-021, MEDIA-022, MEDIA-023, MEDIA-024, MEDIA-027, API-016, API-020, RUST-071.
- **Plugin host** (`crates/plugin-host`, `plugin-api`): time budgets outside wasm, stopping a running call, the enable and rescan race, one plugin's change reloading all, lookup errors, and a redirect test that can fail. MEDIA-036, MEDIA-044, MEDIA-045, MEDIA-046, MEDIA-047, RSTESTS-001.
- **Server, settings file and container** (`crates/server`, `crates/settings`, `docker/`): the database file's mode, the port taken first, environment values that look like numbers, inline tables, the stop grace period, the compose example's server name, a copy of the database before migrations with a backup and restore doc. DATA-008, DATA-018, DATA-019, DATA-020, DATA-023, DOCS-002, SCOPE-012, RUST-068.
- **Scripts and CI** (`dev/`, `.github/`, `CONTRIBUTING.md`, the spike's README): the [check's new shape](decisions.md#quick-check-per-commit-full-check-per-push), what the publishing job waits for, a mistyped spec path, the quick check leaving the UI build without notices, the Seerr helper, the maintainer's hardware in the spike README. The CI changes are proven by a push. E2EBUILD-002, E2EBUILD-003, E2EBUILD-004, E2EBUILD-012, E2EBUILD-013, E2EBUILD-015, E2EBUILD-035, SCOPE-032, SCOPE-033.
- **Web UI logic** (`apps/ui/src/api`, `lib`, `player`): live updates behind a proxy, preferences saved over newer ones, marks that flip back, a plugin page marking the server offline, mutation scopes, remembered tracks, Back after a reload, a direct-play network error, ordered progress reports. TSLOGIC-003, TSLOGIC-004, TSLOGIC-005, TSLOGIC-006, TSLOGIC-007, TSLOGIC-014, TSLOGIC-017, TSLOGIC-018, TS-045, TS-046.

**Between the waves, alone** (it touches every route file)
- **Error answers in the contract** (`crates/api/src/routes`): every extractor error answers with the API's error body, and every handler documents the errors it returns. API-030, API-031.

**Wave 2: settings permissions, web UI screens and tests** (five worktrees, forked from the merged wave 1)
- **Settings permissions per area** ([decision](decisions.md#roles-and-permissions); the role model, every settings route, then the role editor and the Server menu): the server contract first, the UI on top of it. API-002, API-017.
- **Components, behavior only** (`apps/ui/src/components`): focus returned after dialogs and the palette, the player's letter keys and seek step, tables by keyboard and screen reader, the filter builder, live regions, field errors, create-and-add, the shelf arrows. UICOMP-002, UICOMP-003, UICOMP-004, UICOMP-007, UICOMP-008, UICOMP-009, UICOMP-012, UICOMP-016, UICOMP-017, UICOMP-018, UICOMP-019, UICOMP-020, UICOMP-021, UICOMP-032, UICOMP-033, UICOMP-034, UICOMP-037, UIPAGES-009, UI-064.
- **Screens** (`apps/ui/src/routes` without the role editor): the player before it is ready, an empty Home, remembered library views, a failed later page, dialogs that reopen or keep old input, the folder picker, Copy over plain HTTP, the Activity table's actions, the search field's two clear buttons, Save that says nothing. UIPAGES-003, UIPAGES-007, UIPAGES-010, UIPAGES-011, UIPAGES-019, UIPAGES-021, UIPAGES-022, UIPAGES-023, UIPAGES-026, UIPAGES-027, UIPAGES-028, UIPAGES-029, UIPAGES-036, UIPAGES-041, UIPAGES-049.
- **API tests** (`crates/api/tests`): library access refused on every route that takes an item, playback ownership, caps under simultaneous requests, stream tokens of a disabled account, the security routes' success paths. RSTESTS-002, RSTESTS-003, RSTESTS-004, RSTESTS-005, RSTESTS-006.
- **Browser test harness** (`apps/ui/tests`, `dev/scripts/ui-e2e.sh`): first-run setup and Add library against a fresh server, the player in the Chromium 85 smoke, its fixed sleeps, the pixel threshold. E2EBUILD-022, E2EBUILD-023, E2EBUILD-024, E2EBUILD-025.

**Wave 3: the look** (one worktree, alone, after the open question is settled)
- Contrast pairs, the phone tab marker, text over video, touch target sizes, widths as tokens, the contrast modes; every tier's baselines are remade and looked at. UICOMP-005, UICOMP-006, UICOMP-013, UICOMP-027, UICOMP-028, UICOMP-029, UICOMP-030, UICOMP-031, UICOMP-035, UICOMP-036.

**Wave 4: cuts, simplifications and docs** (each cut is its own commit)
- **Four themes** ([decision](decisions.md#themes)): TruckBed Dark, Light, Midnight and Aurora. SCOPE-007.
- **The Android shell out of the tree** ([decision](decisions.md#android-shell)): tagged, removed, and its open problems (stuck on a server with no way back to the picker, Connect anyway after a redirect, the dev server without sample media, the build that fails without a message) written under [Desktop and mobile apps](#desktop-and-mobile-apps) for when it returns. SCOPE-013, TSLOGIC-024, TSLOGIC-025, E2EBUILD-014.
- **Simplifications, proposed first:** a list setting with one possible effect, two settings that end a paused playback, the number of settings, three files that became catch-alls, `DESIGN.md`'s length. SCOPE-017, SCOPE-018, SCOPE-019, SCOPE-030, SCOPE-034.
- **Docs:** what `DESIGN.md` and two decisions describe that isn't built or was retired, the compatibility policy's start, and "built, untried" as a status in the README. DOCS-004, DOCS-005, DOCS-006, SCOPE-002, SCOPE-011.

**After each wave:** the quick check and `dev/truckbed check image` on the merged tree, the fixed lines deleted here and under Known issues, and the items of [Before the first release](#before-the-first-release) that the wave finished deleted with them. The audit's low findings are not planned.

## Status

| Area | Status |
|---|---|
| [Foundations](#foundations) | Done |
| [Library and metadata](#library-and-metadata) | Done |
| [Accounts and sign-in](#accounts-and-sign-in) | Done |
| [Transcoding](#transcoding) | Software, VAAPI and NVENC done; QSV next |
| [Streaming and adaptive bitrate](#streaming-and-adaptive-bitrate) | Done |
| [Dashboard and settings](#dashboard-and-settings) | Done |
| [Web UI, TV mode and touch](#web-ui-tv-mode-and-touch) | Done |
| [Plugins](#plugins) | v1 done |
| [Player and platform interfaces](#player-and-platform-interfaces) | Done |
| [Desktop and mobile apps](#desktop-and-mobile-apps) | Android shell started; desktop and iOS next |
| [TV apps](#tv-apps) | Android TV spike next; webOS and Tizen on hold |
| [API compatibility](#api-compatibility) | Policy decided; tooling planned |
| [Later](#later) | Planned |
| [Open items by feature](#open-items-by-feature) | Built; each group lists what is still open |

### Foundations

**Done:** Cargo and pnpm workspaces with a host toolchain for day-to-day work and a Docker dev image for the real-tool and browser tests (`dev/truckbed`), the typed settings registry, the event bus, OpenAPI export with a generated TS client and drift check, a synthetic sample-media generator, the release image, and CI on GitHub Actions.

### Library and metadata

**Done:** movie and TV libraries on a generic `items` schema, the scanner and file watcher with periodic rescans, quick scans with a separate pausable index of the files ([decision](decisions.md#scans-are-quick-the-index-is-separate)), vanished files kept for 30 days with their titles hidden ([decision](decisions.md#a-scan-never-deletes-at-once)), ffprobe with keyframe, chapter and commentary detection, local NFO and artwork, TMDB, watch state and resume, next episode, audio and subtitle choices remembered per series, and [default audio and subtitle languages](#default-audio-and-subtitle-languages) per account and role.

**Not yet:**
- Fixing a wrong match from the UI *(planned, [before the first release](#before-the-first-release))*. Until then a title is matched by an NFO file beside it or a provider id in its folder or file name, such as `[tmdbid-603]`.
- A better copy that sits beside the old one for a scan is a second title: when the old file goes, its watch state is hidden with it and deleted 30 days later. Merging the two needs versions of a title.
- People data (cast and crew pages, people in the command palette).
- Collections and item deletion (and the bulk actions that need them).

### Accounts and sign-in

**Done:** first-run setup, configurable roles with permissions and per-library access, open sign-up, invites, email confirmation and password reset over SMTP, two-step sign-in (TOTP with recovery codes, passkeys), passwordless passkey sign-in, quick connect, devices and session management.

**Not yet:** the per-role settings that belong to unbuilt features ([roles](decisions.md#roles-and-permissions)).

### Transcoding

**Done:** direct play, remux and transcode with reasons; software (x264), VAAPI (tested on AMD, including an RDNA 4 card with the release image's own Mesa 25.0; Intel tone mapping on the GPU) and NVENC (tested on a Pascal card: decode, scale, tone mapping and encode on the GPU); audio track choice; WebVTT conversion; burn-in of image subtitles and styled ASS; HDR → SDR tone mapping (GPU on Intel and NVIDIA, CPU elsewhere); a file the GPU refuses to decode is decoded on the CPU and still encoded on the GPU.

**Next:** Intel QSV, waiting on test hardware. AMF and VideoToolbox are community-supported until the project has hardware for them.

**Not yet:**
- HDR output for clients that show HDR *(planned)*. A converted video is always 8-bit H.264, so HDR reaches such a client only when the video is copied; it needs a 10-bit encoder (HEVC or AV1).
- Deinterlacing *(planned)*. The scan doesn't read a file's field order and no conversion has a deinterlacer, so DVD rips and interlaced TV recordings show comb lines on movement when they are converted.
- Dolby Vision by profile *(planned)*. Every Dolby Vision file is handled alike. Profile 5 has no HDR10 base layer: copied to an HDR client without Dolby Vision it shows green and purple, and its conversion for SDR clients starts from an unknown transfer.

**Open (hardware backends):**
- Tone-mapped frames pass through system memory between CUDA and OpenCL (stock ffmpeg can't map one to the other). On the test card 4K HDR → 1080p runs at about 5× realtime and 4K → 4K at about 2×, so two 4K HDR conversions at full size won't keep up.
- On the RDNA 4 test card (RX 9070 XT) the release image's drivers decode H.264, HEVC, VP9 and AV1 and encode H.264, HEVC and AV1. Tone mapping runs on the CPU there: the HDR sample's segments took 3.7 to 6.5 s where the SDR ones took 0.5 to 2 s.
- The CPU tone-mapping chain (AMD, software) and the GPU ones disagree on brightness: on the sample with white at 203 nits the CPU chain comes out darker than the original pattern, `tonemap_opencl` close to it. Nobody has compared them on real films.
- The release image starts on the test card and its startup probe passes (about 8 s the first time, 3 s once the driver's cache is filled). Nobody has played anything through it in a browser yet.
- Tested on one Pascal card. Newer generations (B-frames by default, AV1) are untested.
- Of several NVIDIA cards the first is always used; there's no setting to pick one.
- A file the card refuses (4:2:2 video) costs one failed start before the CPU decodes it, on every playback and seek. The scan knows the pixel format, so the first try could be skipped.

### Streaming and adaptive bitrate

**Done:** HLS ladders with lazy per-rendition encoding on one segment timeline, encoder-speed feedback that caps Auto below slow renditions, in-place quality switching, and the Auto fallback from direct play to an adaptive stream ([decision](decisions.md#quality-switching-works-like-youtubes)).

**Open:**
- The Auto fallback hasn't been tried on a real slow network.
- Players that map media time themselves (Safari's own HLS player, mpv, AVPlay) are untested with the 10 s media time offset: when each is first built, check that playback position still starts at 0. Media3 does, in the Android shell on an emulator.
- Seen once each, not reproduced: a "Couldn't start playback" before the quality menu appeared, and an end-to-end run where one sample movie was missing from the library. Treat a repeat as a real bug; `dev/scripts/ui-e2e.sh` keeps the server log of a failed run in `dev/state/e2e-server-failed.log`.

### Dashboard and settings

**Done:** schema-driven server settings with search, defaults, reset, restart flow, conflict detection, audit log and export/import; My settings; Activity, live logs, devices and the problems indicator; a live event stream; [system metrics](#system-metrics) over time.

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

**Built** as interface 1.1: [HTTP routes](decisions.md#plugin-routes) under `/api/v1/plugins/{id}/http/…` ([reference](plugins.md#routes)).

**Built** on the routes, with no interface change: [UI extensions](decisions.md#plugin-ui-extensions) ([reference](plugins.md#ui-extensions)). A plugin adds a section of results with actions to search, pages shown in a sandboxed frame with a bridge to its own routes, and, with `plugins.allow_scripts` on and its own approval, scripts that run in the app.

**Open:**
- No end-to-end test loads a real plugin's script or draws a real plugin's search section; both run against faked answers, and the server's side has API tests.
- On a TV the arrows can't leave a plugin page; Back does.
- Other open clients see a plugin's new extensions at their next load or return to the app.
- The Android shell is untested with plugin pages and scripts.

**Later:** auth providers (LDAP, OIDC), and installing from repositories with signing.

### Player and platform interfaces

**Done:** the `Player` and `Platform` interfaces, the versioned shell bridge with its optional members (stream tokens, native subtitles, safe areas, Switch server, picture-in-picture hints), and a fake engine in the tests ([decision](decisions.md#player-and-platform-interfaces)).

### Desktop and mobile apps

**Done:** spikes that settled the stack: [Capacitor for mobile](decisions.md#mobile-shell-capacitor), [Tauri with the web player for desktop](decisions.md#desktop-shell-tauri-with-the-web-player), both loading the UI from the server.

**Android shell** ([`apps/capacitor`](../apps/capacitor/README.md), [decision](decisions.md#android-shell)), built and run on an emulator, with a first look on one phone:
- **Done:** the server picker (finds the server, warns before plain http:// to a public address, says when the server can't be reached), Switch server, Media3 behind `Player` for original files and adaptive streams (quality switching in place, WebVTT subtitles, stream tokens), the media notification with title and artwork, playback in the background, picture in picture, full screen (the bars hide, the picture fills the screen under the camera cutout, the controls keep clear of it; on a phone it follows how the phone is held, and the button turns the screen), system Back, the video decoder's name in Playback info, the phone tab bar as a native view (it stays put while the page is pulled, with Android's ripple and a haptic tick), and `dev/android` to build and run it.
- **Not yet:**
  - A real device: one phone has had a first look (navigation, the player's controls, full screen), nothing more. Hardware decode, HDR, audio focus and Bluetooth, picture-in-picture gestures, rotation and battery use are all unchecked.
  - Release builds: signing and the application ID. The app icon (the logo's fox) hasn't been looked at on a device, nor as a themed icon. The minified release build compiles but hasn't been run.
  - CI doesn't build the APK, and Dependabot doesn't cover the Gradle dependencies.
  - The http:// warning was tested through the picker's unit tests only, not on screen.
  - Surround sound (the app reports stereo, so the server mixes down), subtitle timing for subtitles the player draws, and subtitle styling that follows My settings.
  - Edge-to-edge drawing outside full screen, translations of the picker, a tablet check.
  - Full screen: zooming a picture narrower than the screen to fill it. Turning the screen with the button and then by hand is checked on the emulator only, whose sensors report less often than a phone's.
  - A changed HDMI or audio output isn't reported to the UI (`capabilities` event).
  - The native tab bar: its labels are in the system's typeface, not the UI's, and it appears a moment after the first page of a launch (the page asks for it), which moves the page's bottom edge once.

**Next:** the Android items above, the desktop shell, store work (signing, listings, review requirements, update channels).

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

- Intro and credit markers.
- Trickplay (thumbnail previews on the scrub bar).
- Offline downloads, including a cached UI build in the shells. A [role permission](decisions.md#roles-and-permissions) turns them on or off.
- Watch-together (SyncPlay-style).
- Live TV and DVR.
- Music (libraries, square cards and views) and books.
- tvOS (own repo) and Roku (own repo, if ever).
- Postgres backend.
- Bare-metal packaging: systemd unit, tarball, Arch PKGBUILD, then Deb and RPM.
- A pinned ffmpeg build with every hardware backend.
- An optional Jellyfin compatibility layer.

## Open items by feature

What is still open in features that are built: paths nobody has tried, known limits and gaps. How each feature works is in the docs its group links to. When a group's last item is done, delete the group.

### Roles and permissions

[Decision](decisions.md#roles-and-permissions).

- No end-to-end test signs in with a role that only manages settings or only manages plugins.
- A role only invites use shows "0 users" with Delete enabled; the server then refuses the delete.

### Every playback is a session the server knows

[Decision](decisions.md#every-playback-is-a-session).

- Not tried in the Android shell: its native engine's `play`, `pause` and `ready` events drive the reports.
- With the real hls.js engine, the reports are covered only through the fake engine's tests.
- A direct play paused at 0:00 sends no reports, so its session ends after 90 seconds and a new one starts at the next play.

### Themes

[Decision](decisions.md#themes), `DESIGN.md` §4.2.

- No theme has been looked at on a real TV or in the Android shell. The shell's own surfaces (splash, server picker, native tab bar) keep their dark colors.
- Pixel baselines cover TruckBed Dark only. The other themes rely on the contrast lint and the accessibility sweep in a light and an animated theme.
- The contrast lint checks token pairs, not every place a color is used: a component that puts text on an unusual surface can still fall short in one theme.
- A user's own choice reaches their other devices at the next load, not live.
- No end-to-end test picks the server's theme on Server → Appearance: the specs share one server, and its theme would change under the others. The API tests cover the save.

### Stream limits and transcode caps

Decisions: [slots](decisions.md#transcode-slots), [local and remote](decisions.md#local-and-remote-networks). Settings: [local networks](settings.md#local-networks), [remote bitrate](settings.md#bitrate-limit-for-remote-streams), [conversions at once](settings.md#conversions-at-once).

- A graphics-card encoder falling back to software in mid-session is covered by a unit test of the slots only, not on a real card.
- The two API tests that start playbacks at once use a stand-in ffmpeg script and run on Unix only.
- A file whose bitrate isn't known is not converted for the remote limit, as for the client's own limit.

### Hardware codec switches

[Decision](decisions.md#hardware-codec-switches), [settings](settings.md#codecs-on-the-graphics-card), `DESIGN.md` §11.

- On an Intel card, HEVC or VP9 HDR whose decoding is off is tone-mapped on the CPU without the 4K cap the CPU chain gets elsewhere (the cap looks at the card's tone mapping, not the source's decoder).
- The NVENC side is covered by argument tests only: `dev/hwtest nvenc` runs the decode-off pass, but nobody has run it on an NVIDIA card yet. The VAAPI pass ran on an AMD card.
- No end-to-end test saves a switch through the real server: the specs share one server, and a saved transcoding setting would mark it "restart required" for all of them. The spec answers the save itself; the server tests cover the real one.
- With every switch disabled (no card), settings search opens the page with nothing focused.

### Watch history and statistics

[Decision](decisions.md#watch-history-and-statistics).

- Playing time counts from the player's reports while it says it's playing. A playback started at 0:00 reports nothing until its first 10-second report, so up to 10 seconds of it aren't counted.
- The bitrate is what the server meant to send (the file's bitrate, or the encoder's targets for the best rendition), not what the player pulled: a player that switched to a lower rendition counts at the top one.
- A history cleared while a playback runs doesn't get that playback back: its entry stays removed.
- No end-to-end test plays long enough for the default threshold: the e2e server sets it to 0 (`dev/scripts/ui-e2e.sh`). The API tests cover the threshold with a test clock.
- Not tried in the Android shell or on a TV.

### Default audio and subtitle languages

[Decision](decisions.md#default-audio-and-subtitle-languages), `DESIGN.md` §8, §11.

- The settings offer about 50 common languages; a file tagged with another one (`isl` is in, `fil` isn't) can't be asked for.
- The subtitle mode "only when the audio isn't in the subtitle language" is decided once, at the start: changing the audio in the player doesn't turn subtitles on or off.
- The player test covers one sample (German audio, Spanish sidecar subtitles); the samples have no forced or hearing-impaired tracks, so those rules are covered by the unit tests only.
- An account's own change reaches its other open devices at their next load, not live.
- Not tried in the Android shell's native player.
- A change to a role's default languages reaches its accounts' open clients at their next load or reconnect, not live: the client doesn't refetch the account on `role_updated`.

### Session control and messages

[Decision](decisions.md#messages-to-players), `DESIGN.md` §8, §10.

- On HLS, `transcoding.idle_timeout_seconds` (5 minutes by default) still ends a paused playback when it's shorter than the paused timeout. That end is silent: the player carries on at the next play, without the "paused for a long time" notice.
- Messages live in memory with the playback: a restart drops the ones not delivered yet.
- The player opens a live feed of its own (the app shell's isn't mounted under it). A message sent while that feed reconnects comes with the next timed report, up to 10 seconds later.
- No end-to-end test messages everyone watching or saves the two settings: the specs share one server. The API tests cover them; the e2e spec fakes the paused-timeout answer and the server's last event.
- Not tried in the Android shell or on a TV with a remote.

### Playlists

[Decision](decisions.md#playlists), `DESIGN.md` §5.1, §6.4, §6.6, §8.

- A playlist's page loads every entry at once (up to 5000); the list is virtualized, but the answer isn't paged.
- The add-to picker lists every playlist (up to 500) without virtualizing them.
- A single season can only be added through the API: seasons have no card or details page of their own, and the series page has no Add to playlist for one season.
- No live updates: a playlist changed on another device shows the change at the next refetch (focus, reconnect), not at once.
- The player shows no "2 of 12" or list of what's queued, and has no previous entry.
- The autoplay setting's wording ("Play the next episode automatically") covers a playlist's next entry too, without saying so.
- Dragging is tested with a mouse only; touch dragging and the remote's Move up/Move down are untested on real devices.

### System metrics

[Decision](decisions.md#system-metrics), [settings](settings.md#system-metrics), `DESIGN.md` §6 and §11.

- Intel graphics cards aren't measured *(planned)*: the page says so instead of drawing a graph.
- NVML is untested on an NVIDIA card: unit tests cover only how its figures become a sample. The AMD reader ran against a real card's sysfs files in the dev container.
- Processor and memory are only measured on Linux; Windows and macOS report them as not measured. Under cgroup v1 the machine's figures are shown, not the container's.
- On kernels whose amdgpu driver wakes the card to read `gpu_busy_percent`, sampling keeps a runtime-suspended card awake.
- No end-to-end test saves a metrics setting through the real server (they need a restart, and the specs share one server); the server tests cover saving them.
- A point's peak is the highest 5-minute average once samples are older than a day; shorter spikes are averaged away.
- A page that refetches right as a batch is written can miss that batch's samples for one refetch.

### Notifications

[Decision](decisions.md#notifications-are-built-in), [webhook body and delivery](settings.md#notification-webhooks), `DESIGN.md` §11.

- No destination kind has been tried against the real service; the tests use local fakes (wiremock, the in-memory mailer) and check the exact requests.
- A destination's delivery problem lives in memory: a restart forgets it until the next notification fails again.
- Notifications still queued when the server stops are dropped; deliveries in flight get 3 seconds.
- Telegram and Discord messages are plain text, without links to the title on the server.
- The texts are server English; they aren't translated with the UI.
- The burst guard and the retry delays are fixed in code, not settings.
- The sign-in lockout notification names the typed name and the address, not which of them (name, address or account) hit the limit.

### Library browsing and Continue watching

[Decision](decisions.md#library-sorting-grouping-and-continue-watching), `DESIGN.md` §6.4, §10.

- The Continue watching settings are covered by API tests only: saving them in the end-to-end suite would change Home for every spec sharing its server.
- Genres group without regard to the case of ASCII letters only, and sort by their bytes after that, so an accented first letter ("Épouvante") sorts after Z.
- Sort by resolution, like sort by size, works out every title's files on each page request: about 45 ms per page for 3,000 titles. A very large library may want the value stored per title.
- Group headings scroll with the page; they don't stick under the top bar.
- Cards show the year under the title whatever the sort, also when sorted by release date or resolution.

### Branding

[Decision](decisions.md#branding), `DESIGN.md` §5.1 and §11.

- The page's built-in title shows "TruckBed" until the app has loaded.
- No end-to-end test uploads a real logo; the upload is covered by the API tests and the UI by faked answers.
- The Android shell is untested with a logo.
- TruckBed's own mark (`DESIGN.md` §5.1) has been looked at in TruckBed Dark only: not in a light or an animated theme, where the truck's white fills and black outlines sit on other backgrounds.
- First-run setup hasn't been looked at with the whole mark, and no pixel baseline covers it or the signed-out pages; the branding spec checks the mark's size and shape on one signed-out page.
- The README's logo is one file for light and dark pages: its name is white letters with a black outline, where the drawing has plain black letters. The letters are outlines made from Adwaita Sans, compared with the drawing by eye.

### Seerr requests in search

Decisions: [the plugin](decisions.md#the-seerr-plugin), [results name their title](decisions.md#slot-results-name-the-title-they-are). [Reference](plugins.md#example-plugins).

- Tried in a desktop browser with the dark theme only: the Requests page hasn't been looked at in a light theme, on a phone, in 10-foot mode or in the Android shell.
- The plugin's texts are English; it gets the viewer's language and uses it only for Seerr's titles.
- A request can't be cancelled from the Requests page, and the page has no posters (a plugin approved for any host gets no picture hosts in a page).
- 4K requests and picking seasons aren't offered.
- The offline checks run the plugin against a mock Seerr; the test against a real one (`seerr_live`, with `dev/seerr-test`) is run by hand.
- `dev/seerr-test` keeps its state in the checkout that first ran `up`; run from a second checkout while that container exists, it fails at setup.

## Open questions

- **The look, for accessibility.** Several color pairs fall under the contrast the design asks for (pressed icon buttons, text over video, fields and badges at rest, shortcut hints, the current phone tab), some touch targets are under 44 px, and `DESIGN.md` promises `prefers-contrast` and forced-colors modes that no stylesheet has. Fixing them changes colors in every theme. To settle with previews: which pairs change and how, and whether the two modes are built or taken out of the design. Wave 3 of the [audit plan](#audit-medium-findings-planned) waits on it.
- **Compatibility policy numbers.** Proposed: deprecations last two minor releases or six months, whichever is longer; the UI supports shells one major bridge version old; a header identifies the client's kind and version.
- **Hardware for the Android TV spike:** a low-end Android TV stick.
- **Android application ID.** A placeholder is in use ([decision](decisions.md#android-shell)). It can't change once a build is published, so pick it before the first release: a domain the project owns, or the GitHub-based form.
- **Account JS budget class.** The budget script already reports it (40 KB: first-run setup, the signed-out pages besides sign-in, Security, the passkey helper). Decide with the other budgets before a release; budgets are [report-only](decisions.md#size-budgets-are-report-only) until then.

## Maintainer tasks

- [ ] The logo as the repository's social preview image (a GitHub setting), and better screenshots and media for the README.

## Known issues

Problems found by a review of the whole repository in December 2026 and still present, each checked against the code afterwards. They aren't blockers for going public. An ID is only a handle for commits and discussion; each entry says what's wrong and what to do. When one is fixed, delete its line in the same commit.

### Server (Rust crates and the plugin API)

**Fix first**
- **RUST-066** (`crates/db/src/items.rs`, `ScanBatch::follow_file`). A title is missing from disk and still holds its episode's numbered identity. Two copies of the episode arrive in one scan and become two titles; one is removed again. The remaining copy is then written onto the missing title, its own title is left without a file and deleted at once, and the watch state made on it is lost. Let the file's own title take the identity over from a holder that is missing, and cover it with a scan test.
- **RUST-067** (`crates/auth/src/lib.rs`, `LoginLimiter::account_key`). A typed sign-in name isn't validated, and an account's throttle key is `#<id>` passed through the same key function as typed names. Signing in as `#5` with a wrong password five times locks account 5 for a minute without knowing its name. Give account keys a prefix a typed name can't produce.
- **RUST-068** (`crates/server/src/startup.rs`, `crates/server/src/main.rs`). Settings other than the conversion folder and the log level can still end startup. `library.scan_interval_minutes` has no upper limit and is multiplied by 60 unchecked (a panic in a debug build). A save validates with environment overrides applied, so removing an override can leave a `truckbed.toml` that no longer loads. A `RUST_LOG` that doesn't parse falls back with a log line only, and a misspelled level such as `inof` is accepted as a target name. Bound the interval, validate a save against the file alone as well, and refuse a log filter with an unknown bare word.

**Smaller**
- **RUST-069** (`crates/api/src/routes/users.rs`, `crates/api/src/routes/libraries.rs`). A refused username, password, email address or library folder all answer 400 with the same error code, so the web UI finds the field from the start of the message (`apps/ui/src/lib/accountFields.ts`). Give each refusal its own code and switch the UI to it.
- **RUST-070** (`crates/api/src/routes/libraries.rs`, index state). Reported while fixing, not re-checked: Activity shows the index as running while files wait to be analyzed, also after the index stopped because ffprobe can't be started. A file that keeps failing for a passing reason is tried once per scan of any library, so several libraries mean several tries. Show the stopped state with its reason, and count a try per file, not per scan.
- **RUST-071** (`crates/transcode/src/session.rs`). Left open by the segment cleanup: where the encoder can't be paused (Windows) a playback keeps everything ahead of the player, and Windows was linted, not run. Two requests far apart in one quality at the same moment can still time one of them out. Making a deleted part of a repackaged file's lower quality again needs a free conversion slot and answers 503 on a full server. A file with very close keyframes restarts ffmpeg often. In `mfa_login` (`crates/api/src/routes/account.rs`) a database error after the challenge was taken still loses the challenge.

### Web UI logic (API hooks, player, platform, tooling)

**Smaller**
- **TS-045** (`apps/ui/src/api/playback.ts`). Progress reports carry no order, so two in flight at once can be saved in the wrong order and the older position wins. Seen only in a test that released two together. Number the reports per playback and have the server ignore an older one, or send them one at a time.
- **TS-046** (`apps/ui/src/components/ErrorBoundary.tsx`). Reported while fixing, not reproduced: when a deferred piece of the shell (the tooltip implementation, toasts, live events) can't be loaded, the whole app shows the full-page reload message. Give those pieces a boundary of their own that leaves the page usable.
- **TS-043** (`apps/ui/src/api/playback.ts`). `reportProgress` and `stopPlayback` call the typed client without `call()`, and `waitForRestart` (`api/live.ts`) and `playerEvents.ts` fetch `/health` themselves, beside the two fetches in `api/connection.ts`, so their failures skip the shared error and reachability handling. Route them through `call()` or one health helper, keeping `keepalive` where the page is closing.
- **TS-044** (`apps/ui/src/api/pluginPages.ts`). `callPluginRoute` still sends its body with a `body: ""` workaround instead of `binaryBody`, which takes a `Blob` only (a plugin's body is a string or bytes), and `lib/webauthn.ts` casts the WebAuthn options through `unknown`. Widen `binaryBody` and use it, and type the options in the Rust schema.

### Web UI screens (components, CSS, copy, accessibility)

**Fix first**
- **UI-063** (`apps/ui/src/lib/pressFeedback.ts`). Owner report from a phone: the touch ripple feels odd on the settings pages' buttons and rows. Not yet looked into: reproduce it on the settings lists first (the ripple's shape on full-width rows, its 80 ms wait, and whether it shows after the page has already changed are the places to start).

**Smaller**
- **UI-064** (`apps/ui/src/components/Row.module.css`). A shelf's previous and next buttons are hidden with `opacity: 0` alone, so on touch they take taps while invisible. Give them `pointer-events: none` while hidden, as the player's controls have, or don't render them on touch.
- **UI-033** (`apps/ui/src/routes/Player.tsx`). `PlayerView` (about 800 lines) still holds session start, the progress reports, the ended-session handling, keys and subtitle timing; the menus, overlays, engine and reconnect handling are their own modules. A reports hook needs an Effect Event across the hook boundary, which `react-hooks/rules-of-hooks` refuses: find a shape that passes the lint without mirrored refs, then extract the session and report logic.

**Polish**
- **UI-026** (`apps/ui/eslint.config.js`). The UI has no formatter, so mis-indented blocks and uneven wrapping come back. Choose one (and its line width: the code wraps at about 170 columns today), reformat once, and run its check in the UI lint.

### Tests, build and CI

**Smaller**
- **TB-027** (`apps/ui/scripts/check-budget.mjs`). The header of `check-budget.mjs` still calls the account JS class "PROPOSED, pending a decision" although the script reports it like the others; settle the open question in `docs/roadmap.md` and drop the wording.
- **TB-043** (`apps/capacitor/build.sh`). `dev/android build` fails without a message when the host's pnpm made `node_modules`: the container's `pnpm install` wants to remove the folder, has no terminal to ask on, and its output is thrown away. Show pnpm's errors, and settle how the host and the container share `node_modules` (the same pnpm on both sides, or the container's own folder). Until then, run Gradle directly: `dev/android sh 'cd apps/capacitor/android && ./gradlew --no-daemon assembleDebug'`.
- **TB-036** (`.github/workflows/ci.yml`). The `image` job pushes the multi-arch image on a `v*` tag, but asks for no SBOM, provenance or signature, and nothing creates a GitHub release. Turn on provenance and SBOM and add the release step, once the tag scheme and signing are decided. Its `docker/metadata-action` tags and labels haven't run yet: check them on the first tag push.

**Tooling to consider**
- `cargo-machete` in the quick check, so an unused crate dependency fails the check instead of waiting for a review (knip already does this for the UI). It needs the tool on the host and in both Dockerfiles.

### Documentation

**Smaller**
- **DOC-004** (`README.md`). The repo has no CHANGELOG.md. Start one (Keep a Changelog format) at the first tagged release.

### Not reviewed yet

The review read some parts only in passing, or not at all:
- **Server:** the request and response types (`crates/api/src/dto.rs`), the security, invites, series, smart-view and email routes, the playback decision, ladder, HLS and MP4 code in `crates/transcode`, the TMDB, NFO and local-artwork code in `crates/metadata`, several `crates/db` modules, and `crates/plugin-host/src/settings.rs`.
- **Plugins:** the example plugins and the test plugin in `plugin-api/` weren't read.
- **Unit tests:** the test modules inside the crates were only sampled.
- **Web UI:** the admin libraries, invites, test email, folder picker, plugin and Activity pages, the sign-up, password and setup flows, Security, and the filter builder were read quickly, without running the app.
- **Windows:** the CI job that lints and tests on Windows hasn't run since it started covering every push.
