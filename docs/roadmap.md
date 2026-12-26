# Roadmap

What's built, what's next, what's still open, and the [known issues](#known-issues). TruckBed is pre-alpha: there are no releases yet. How the pieces work is in [`architecture.md`](architecture.md); the decisions behind them are in [`decisions.md`](decisions.md).

When work changes the status of an area, update this file in the same commit.

## Before the first release

*Proposed list, for the maintainer to edit.* The first tagged release is the server and the web UI. The Android shell, the desktop and TV apps, Intel QSV and further plugin UI extensions wait until after it.

- [ ] **Fix a wrong match** *(planned)*: search the provider from a title's page, pick the right one, and keep it through later refreshes.
- [ ] **Use it for real:** the release image on a real library for a week, with one TV, one phone and one slow connection. Each "not tried" line under [Open items by feature](#open-items-by-feature) is either tried or moved to after the release, and one real message goes through each kind of notification destination.
- [ ] **Release mechanics:** the tag scheme and a changelog (see [Known issues](#known-issues)).
- [ ] **Compatibility starts at the first tag:** remove what is kept for older clients, then apply the [policy](decisions.md#api-and-bridge-compatibility-policy) from that tag on.
- [ ] **The Seerr plugin moves out** *(planned)*: to a repository of its own, with `dev/seerr-test`, once the plugin interface is frozen ([decision](decisions.md#the-seerr-plugin)). Until then nothing is added to it.
- [ ] **Decide the size budgets** ([open question](#open-questions)).

## Audit: medium findings *(planned)*

What is left of a plan. An audit in December 2026 left medium findings open, of which this plan still holds 1; their full text is kept outside the repository until each is fixed or moved into [Known issues](#known-issues). Most were not checked by hand, so every fix starts by reproducing the finding with a failing test, and one that can't be reproduced is dropped as wrong. Each wave runs in parallel worktrees split by the files they own, is merged and checked on `main`, and deletes its line here.

**Wave 2: what is left of it**
- **The bulk bar after the whole list** (`apps/ui/src/components/BulkBar.tsx`): after selecting a title, a keyboard user tabs through every other card to reach "Mark watched". It waits for a decision on whether a list is one tab stop. UICOMP-021.

**After each wave:** the check on the merged tree, the fixed lines deleted here and under Known issues, and the items of [Before the first release](#before-the-first-release) that the wave finished deleted with them. The audit's low findings are not planned.

## Demo server and scripted screenshots *(planned)*

A plan. A public demo is the ordinary server with [visitors](decisions.md#demo-visitors), [qualities made ahead of time](decisions.md#qualities-made-ahead-of-time), [a total rate for remote streams](decisions.md#a-total-rate-for-remote-streams) and [conversion turned off](decisions.md#transcode-slots). It [follows `main`](decisions.md#the-demo-follows-main), and the README's images are [made from its library](decisions.md#readme-screenshots-are-made-by-a-script). Those decisions are the spec. Each wave runs in parallel worktrees that share no hand-written file, is merged and checked on `main`, and deletes its lines here. Work that changes the API contract merges before the UI work that reads it.

**Wave 1**
- **Never convert** (`crates/transcode`, `start_playback` in `crates/api/src/routes/playback.rs`, the two caps in `crates/server/src/config.rs`): a cap of 0 turns that kind of conversion off, and a playback that needs it gets 422 `conversion_off` before the stream it replaces ends.
- **The demo library** (new folders under `dev/` and `docker/`): the list of sources with checksums and licenses, the NFO files, the script that fetches them, the credits made from the list, and the demo's compose file and settings.

**Wave 2**
- **Demo visitors** (`crates/db`, `crates/api`, `server.demo`): the migration, `POST /auth/demo`, the visitor role, the gate and its closed list, the narrowed user pages and the hourly cleanup. A test walks the API contract as a visitor.
- **Prepared qualities in a session** (`crates/transcode`): the folder layout, the fingerprint, the lookup when a session is created, and making one rendition to its end. A prepared session serves every segment with an ffmpeg that can't start.
- **The screenshot command** (`dev/truckbed`, `docs/screenshots/`, `README.md`): `dev/truckbed screenshots` builds the library with stand-ins, fills a throwaway server and captures the README's images. Two runs in a row stay inside the threshold.

**Wave 3**
- **A total rate for remote streams** (a meter module in `crates/api`, `crates/api/src/playbacks.rs`, the two places video leaves, `playback.remote_total_bitrate_mbps`): the meter, the places and 503 `remote_rate_limit`. Its tests run on a paused clock.

**Wave 4**
- **The demo in the web UI** (`apps/ui`, `DESIGN.md`): "Try the demo", the badge and the notice, one toast for a refused change, and the player's notices for `conversion_off` and `remote_rate_limit`. A spec of its own switches demo mode on and restores it.
- **`truckbed-server prepare`** (`crates/server`, `start_playback`, `transcoding.prepared_dir`): the command, the list of request shapes, and the wiring. After `prepare`, every listed request plays with both caps at 0.

**Wave 5**
- **Activity names a prepared quality** (`apps/ui`): the label, and a logic spec that holds the player's quality table equal to the list of request shapes.
- **The update script** (beside the demo's compose file): the script and its nightly systemd timer, proven against stand-ins for `docker`, `git` and `curl`: nothing to do, updated, and failed and put back.

**CI, by the maintainer** (a workflow is proven only by a push)
- **The `:edge` image** (`.github/workflows/ci.yml`): any time after wave 1.
- **The weekly screenshots job** (a workflow of its own): after the screenshot command.

**A demo can go live without `prepare`,** once never convert, the library, visitors, the total rate, the UI and `:edge` are merged. It plays files as they are. A quality pick is refused and says so, and the two HDR titles wait for `prepare`.

**After each wave:** `dev/truckbed codegen` and the check on the merged tree, the *(planned)* marks removed from the decisions the wave built, and its lines deleted here.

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
| [Desktop and mobile apps](#desktop-and-mobile-apps) | Planned, after the first release |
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
- Not run on a graphics card: the burned-in image subtitle graph, tone mapping for clients that show HDR, the capped forced-keyframe expression, the longer GOP when a film's last segment is long, and grouped segments for files with very close keyframes. Their command lines are unit-tested for VAAPI and NVENC only.
- A file the card refuses (4:2:2 video) costs one failed start before the CPU decodes it, on every playback and seek. The scan knows the pixel format, so the first try could be skipped.

### Streaming and adaptive bitrate

**Done:** HLS ladders with lazy per-rendition encoding on one segment timeline, encoder-speed feedback that caps Auto below slow renditions, in-place quality switching, and the Auto fallback from direct play to an adaptive stream ([decision](decisions.md#quality-switching-works-like-youtubes)).

**Open:**
- The Auto fallback hasn't been tried on a real slow network.
- Players that map media time themselves (Safari's own HLS player, mpv, AVPlay) are untested with the 10 s media time offset: when each is first built, check that playback position still starts at 0. Media3 does: checked on an emulator with the shell at the tag `archive/android-shell`.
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

**Also wanted in the UI:**
- A Trailer action on the details page; the scanner skips trailer files *(planned)*.
- "Open file location" on the details page, for who manages libraries *(planned)*.
- Specials named "Special · Title" *(planned)*.
- Absolute and anime episode numbering, chosen per series *(planned)*.
- A credits marker that counts a title as watched *(planned)*.
- Skip intro and Skip credits in the player, from [markers](#later) *(planned)*.
- Chapter cards *(planned)*.
- An Atmos badge on cards *(planned)*.
- A Density setting; the server stores the preference and nothing reads it *(planned)*.
- An ambient tint from the backdrop on the details page *(planned)*.
- A "You're all caught up" state *(planned)*.
- A user setting for ignoring leading articles when sorting; the server drops the English ones for everyone *(planned)*.
- Parental controls *(planned)*.
- Gamepad input *(planned)*.

### Plugins

**Done:** the WebAssembly plugin host with event hooks, metadata providers, scheduled tasks and settings; capability approval; install by upload or plugins folder; the Rust SDK; example plugins (webhook, Wikidata, TheTVDB); the Server → Plugins pages. Reference: [`docs/plugins.md`](plugins.md).

**Built:** [HTTP routes](decisions.md#plugin-routes) under `/api/v1/plugins/{id}/http/…` ([reference](plugins.md#routes)).

**Built** on the routes, with no interface change: [UI extensions](decisions.md#plugin-ui-extensions) ([reference](plugins.md#ui-extensions)). A plugin adds a section of results with actions to search, pages shown in a sandboxed frame with a bridge to its own routes, and, with `plugins.allow_scripts` on and its own approval, scripts that run in the app.

**Open:**
- No end-to-end test loads a real plugin's script or draws a real plugin's search section; both run against faked answers, and the server's side has API tests.
- On a TV the arrows can't leave a plugin page; Back does.
- Other open clients see a plugin's new extensions at their next load or return to the app.

**Later:** auth providers (LDAP, OIDC), and installing from repositories with signing.

### Player and platform interfaces

**Done:** the `Player` and `Platform` interfaces, the versioned shell bridge with its optional members (stream tokens, native subtitles, safe areas, Switch server, picture-in-picture hints), and a fake engine in the tests ([decision](decisions.md#player-and-platform-interfaces)).

### Desktop and mobile apps

**Done:** spikes that settled the stack: [Capacitor for mobile](decisions.md#mobile-shell-capacitor), [Tauri with the web player for desktop](decisions.md#desktop-shell-tauri-with-the-web-player), both loading the UI from the server.

**Android shell** ([decision](decisions.md#android-shell)): out of the tree at the tag `archive/android-shell`, to return after the first release. It has a server picker and Media3 playback, runs on an emulator and has had a first look on one phone.

To settle when it returns:
- **Stuck on a server:** when the stored address answers with something else, the app can be left with no way back to the server picker.
- **Connect anyway** never connects when the server was found through a redirect.
- **Its dev server** starts without sample media and leaves a half-made setup behind.
- **Its build fails without a message** when the host's pnpm made `node_modules`: the container's `pnpm install` wants to remove the folder and has no terminal to ask on.
- **A real device:** hardware decode, HDR, audio focus and Bluetooth, picture-in-picture gestures, rotation and battery use are unchecked.
- **Release builds:** signing, the application ID, the app icon on a device (themed too) and a run of the minified build.
- **CI** doesn't build the APK, and Dependabot doesn't cover the Gradle dependencies.
- **The http:// warning** is tested through the picker's unit tests only, not on screen.
- **Playback:** surround sound (the app reports stereo), timing and styling for subtitles the player draws, and a report when the HDMI or audio output changes (`capabilities` event).
- **Screens:** edge-to-edge outside full screen, zooming a narrower picture to fill the screen, turning by button and then by hand on a real phone, and a tablet check.
- **The app's own views:** translations of the picker, the tab bar's system typeface and late first appearance, and surfaces that stay dark in every theme.

**Next,** after the first release: the Android app, the desktop shell, store work (signing, listings, review requirements, update channels).

**Open:**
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

- No end-to-end test signs in with a role that only manages plugins.
- A role only invites use shows "0 users" with Delete enabled; the server then refuses the delete.

### Every playback is a session the server knows

[Decision](decisions.md#every-playback-is-a-session).

- With the real hls.js engine, only the end of a title is covered; the other reports are covered through the fake engine's tests.

### Themes

[Decision](decisions.md#themes), `DESIGN.md` §4.2.

- No theme has been looked at on a real TV.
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
- Not tried on a TV.

### Default audio and subtitle languages

[Decision](decisions.md#default-audio-and-subtitle-languages), `DESIGN.md` §8, §11.

- The settings offer about 50 common languages; a file tagged with another one (`isl` is in, `fil` isn't) can't be asked for.
- The subtitle mode "only when the audio isn't in the subtitle language" is decided once, at the start: changing the audio in the player doesn't turn subtitles on or off.
- The player test covers one sample (German audio, Spanish sidecar subtitles); the samples have no forced or hearing-impaired tracks, so those rules are covered by the unit tests only.
- An account's own change reaches its other open devices at their next load, not live.
- A change to a role's default languages reaches its accounts' open clients at their next load or reconnect, not live: the client doesn't refetch the account on `role_updated`.

### Session control and messages

[Decision](decisions.md#messages-to-players), `DESIGN.md` §8, §10.

- Messages live in memory with the playback: a restart drops the ones not delivered yet.
- The player opens a live feed of its own (the app shell's isn't mounted under it). A message sent while that feed reconnects comes with the next timed report, up to 10 seconds later.
- No end-to-end test messages everyone watching or saves the two settings: the specs share one server. The API tests cover them; the e2e spec fakes the paused-timeout answer and the server's last event.
- Not tried on a TV with a remote.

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
- TruckBed's own mark (`DESIGN.md` §5.1) has been looked at in TruckBed Dark only: not in a light or an animated theme, where the truck's white fills and black outlines sit on other backgrounds.
- First-run setup hasn't been looked at with the whole mark, and no pixel baseline covers it or the signed-out pages; the branding spec checks the mark's size and shape on one signed-out page.
- The README's logo is one file for light and dark pages: its name is white letters with a black outline, where the drawing has plain black letters. The letters are outlines made from Adwaita Sans, compared with the drawing by eye.

### Seerr requests in search

Decisions: [the plugin](decisions.md#the-seerr-plugin), [results name their title](decisions.md#slot-results-name-the-title-they-are). [Reference](plugins.md#example-plugins).

- Tried in a desktop browser with the dark theme only: the Requests page hasn't been looked at in a light theme, on a phone or in 10-foot mode.
- The plugin's texts are English; it gets the viewer's language and uses it only for Seerr's titles.
- A request can't be cancelled from the Requests page, and the page has no posters (a plugin approved for any host gets no picture hosts in a page).
- 4K requests and picking seasons aren't offered.
- The offline checks run the plugin against a mock Seerr; the test against a real one (`seerr_live`, with `dev/seerr-test`) is run by hand.
- `dev/seerr-test` keeps its state in the checkout that first ran `up`; run from a second checkout while that container exists, it fails at setup.

## Open questions

- **Compatibility policy numbers.** Proposed: deprecations last two minor releases or six months, whichever is longer; the UI supports shells one major bridge version old; a header identifies the client's kind and version.
- **Hardware for the Android TV spike:** a low-end Android TV stick.
- **Android application ID.** It must be chosen before the app's first published build and can't change after it ([decision](decisions.md#android-shell)): a domain the project owns, or the GitHub-based form.
- **Account JS budget class.** The budget script already reports it (40 KB: first-run setup, the signed-out pages besides sign-in, Security, the passkey helper). Decide with the other budgets before a release; budgets are [report-only](decisions.md#size-budgets-are-report-only) until then.

## Maintainer tasks

- [ ] The logo as the repository's social preview image (a GitHub setting), and better screenshots and media for the README: the ones there were taken before fields had an edge and before the marks for a button that is on and the current phone tab.
- [ ] **The demo's first start** *(planned)*: the machine, the reverse proxy, the address and the first sign-in are the maintainer's, once the [demo plan](#demo-server-and-scripted-screenshots-planned) has a demo that can go live.

## Known issues

Problems found by a review of the whole repository in December 2026 and still present, each checked against the code afterwards. They aren't blockers for going public. An ID is only a handle for commits and discussion; each entry says what's wrong and what to do. When one is fixed, delete its line in the same commit.

### Server (Rust crates and the plugin API)

**Fix first**
- **RUST-073** (`crates/api/src/routes/users.rs`). Reported while fixing, not re-checked: someone with `manage_users` can change their own email address or password through `PATCH /users/{id}` without the current password, which `PATCH /me` asks for. A reset link already sent to an old address still works for up to an hour after the address changes. Ask for the password when the account is the caller's own, and end an account's reset links when its address changes.
- **RUST-072** (`crates/metadata/src/lib.rs`, `with_plugin_metadata`). A plugin's failed lookup is reported by the host (`Lookup::retry`), but the refresh doesn't act on it: the title counts as refreshed and the plugin isn't asked again until the next full refresh. Marking the title to be fetched again at once would look up every title at every scan while a plugin is misconfigured. Store a next-try time per title and plugin instead, and say so in `docs/plugins.md`.

**Smaller**
- **RUST-074** (`crates/library/src/naming.rs`). A movie stored under a title the name parser misread (two years in the name) keeps that title: a scan and a full refresh look it up by the stored title or id. An NFO with the right id plus a full refresh corrects one. Decide whether a full refresh reads file names again, which would also change titles people are happy with; the wrong-match editor may be the better place.
- **RUST-071** (`crates/transcode/src/session.rs`). Left open by the segment cleanup: where the encoder can't be paused (Windows) a playback keeps everything ahead of the player, and Windows was linted, not run. Making a deleted part of a repackaged file's lower quality again needs a free conversion slot and answers 503 on a full server; it takes a skip back of over 3 minutes near the end of a film with every slot taken, and the copied quality still plays. In `mfa_login` (`crates/api/src/routes/account.rs`) a database error after the challenge was taken still loses the challenge.
- **RUST-080** (`crates/api/src/routes/users.rs`, `crates/api/src/routes/playback.rs`). Reported while fixing, not re-checked: signing an account out, resetting its two-step sign-in, clearing its history and sending it a reset email compare the caller's reach with the account before the write, outside its transaction. A running conversion keeps serving its playlists and segments after the account lost the library. Quick-connect polls, the reuse of one two-step challenge and email confirmation links have no test with overlapping requests.
- **RUST-081** (`crates/api/src/routes/settings.rs`). An import with a section the server doesn't have answers "settings section not found" without naming the section, so the dashboard can't say which one.
- **RUST-078** (`crates/api/src/routes/items.rs`, `crates/api/src/routes/settings.rs`). Reported while fixing, not re-checked: 412 and 416 on the file routes (the original file, images, HLS files, subtitles) come from the file-serving layer without the API's error body. `POST /settings/import` answers 404 for a file with an unknown section, where 400 fits. A broken config file on disk makes `GET /settings` answer 400 and `GET /settings/export` answer 500. Give the two range answers codes of their own and settle the settings answers.
- **RUST-075** (`crates/transcode`). Reported while fixing, not re-checked: when a file's last frame can't be read within 5 s the playlist may list a last segment that is never made; a repackaged MPEG-TS file can have sound up to 0.5 s before the picture after a seek; HEVC with parameter sets inside the stream is tagged `hvc1` without removing them; in a file with very close keyframes, segments made by different jobs can differ by one frame at the join. Try each on a real file before changing anything.
- **RUST-076** (`crates/plugin-host/src/lib.rs`). Reported while fixing, not re-checked: the plugin host puts whole URLs into its error messages, and a URL can carry a key. A plugin setting that pairs an address with a key keeps the key when the address changes, as notification destinations did. If an admin's connection drops while a plugin is switched on or off, the handler can stop between the database write and the change in memory.
- **RUST-077** (`crates/settings/src/lib.rs`, `crates/server/src/startup.rs`). Reported while fixing, not re-checked: a plugin's text setting that looks like a number still arrives from the environment as a number; two servers that share only a custom `transcoding.transcode_dir` aren't noticed; the keyframe pass of the library index runs outside the shared ffprobe limit; the sign-in throttle keeps a typed name of any length for a minute.
- **RUST-083** (`crates/api/src/dto.rs`, `crates/api/src/routes/invites.rs`). `POST /users`, `PATCH /users/{id}` and `POST /invites` ignore fields they don't know, so a script that sends `allLibraries: false` with a new account gets one that sees all of its role's libraries. Decide before the first tag whether requests refuse unknown fields.
- **RUST-084** (`crates/api/src/routes/users.rs`, `KEPT_WHEN_LEFT_OUT`). `PUT /me/preferences` keeps three language fields when a request leaves them out, for clients from before they existed.
- **RUST-085** (`crates/db/src/items.rs`). `DESIGN.md` §15 asks for locale-aware sorting; the server sorts by a key with accents removed and only English articles dropped.
- **RUST-086** (`crates/api/src/routes/security.rs`). Decided, not built: removing a passkey asks for no password. It becomes `POST /me/passkeys/{id}/remove` with one ([decision](decisions.md#changing-how-you-sign-in-asks-for-the-password)); `DESIGN.md` §11 and the dialog follow.

### Web UI logic (API hooks, player, platform, tooling)

**Smaller**
- **TS-047** (`apps/ui/src/lib/preferences.ts`). A preference change fetches the server's copy, applies its one field and writes the whole object back, so two devices saving at the same moment can still overwrite each other. Add a field-level `PATCH /me/preferences` on the server and use it.
- **TS-048** (`apps/ui/src/components/Boundary.tsx`). Reported while fixing, not re-checked: the add-to-playlist menu is a lazy chunk inside cards and the bulk bar, and the profile picture lives in the account menu's chunk; when either can't be loaded the page is replaced by the reload message. A deferred piece that failed to load stays missing until the page is reloaded. Give the menu a boundary of its own, move the picture into a file of its own, and try the import again when the piece is next needed.
- **TS-043** (`apps/ui/src/api/playback.ts`). `reportProgress` and `stopPlayback` call the typed client without `call()`, and `waitForRestart` (`api/live.ts`) and `playerEvents.ts` fetch `/health` themselves, beside the two fetches in `api/connection.ts`, so their failures skip the shared error and reachability handling. Route them through `call()` or one health helper, keeping `keepalive` where the page is closing.
- **TS-044** (`apps/ui/src/api/pluginPages.ts`). `callPluginRoute` still sends its body with a `body: ""` workaround instead of `binaryBody`, which takes a `Blob` only (a plugin's body is a string or bytes), and `lib/webauthn.ts` casts the WebAuthn options through `unknown`. Widen `binaryBody` and use it, and type the options in the Rust schema.

### Web UI screens (components, CSS, copy, accessibility)

**Fix first**
- **UI-063** (`apps/ui/src/lib/pressFeedback.ts`). Owner report from a phone: the touch ripple feels odd on the settings pages' buttons and rows. Not yet looked into: reproduce it on the settings lists first (the ripple's shape on full-width rows, its 80 ms wait, and whether it shows after the page has already changed are the places to start).

**Smaller**
- **UI-065** (`apps/ui/src/routes/admin/AdminUsers.tsx`, `crates/api/src/routes/users.rs`). The Add user form finds the email field of a 409 from the message's text, because creating and updating a user answer every conflict with the code `conflict`. Give the two conflicts codes of their own (`username_taken`, `email_taken`) and switch the form to them.
- **UI-068** (`apps/ui/tests/verify-email.spec.ts`). Reported while fixing, not re-checked: the confirmation page's Try again test fails about one run in eighty (the heading "Email address confirmed" doesn't show), with and without the changes to the look. Read a failing run's trace before changing the test.
- **UI-066** (`apps/ui/src/components/AddToPlaylist.tsx`, `apps/ui/src/App.tsx`, `apps/ui/src/components/SignInMethods.tsx`). Reported while fixing, not re-checked: when the answer to "create playlist" itself is lost, Create and add tried again still makes a second playlist; it needs one request that creates and fills, or a key the server recognizes a repeat by. The screen stays blank while the player's own code loads. Two calls in the sign-in methods and the test email put their messages in per-call `mutate` callbacks, which are dropped when the page is left.
- **UI-033** (`apps/ui/src/routes/Player.tsx`). `PlayerView` (about 800 lines) still holds session start, the progress reports, the ended-session handling, keys and subtitle timing; the menus, overlays, engine and reconnect handling are their own modules. A reports hook needs an Effect Event across the hook boundary, which `react-hooks/rules-of-hooks` refuses: find a shape that passes the lint without mirrored refs, then extract the session and report logic.
- **UI-069** (`apps/ui/index.html`, `apps/ui/vite.config.ts`). `DESIGN.md` §16 says fonts are preloaded; neither file preloads one.
- **UI-070** (`apps/ui/src/api/client.ts`). `DESIGN.md` §17 asks that an action interrupted by an expired session is kept and resumed after signing in again; nothing resumes it.
- **UI-071** (`apps/ui/src/components/Dialog.tsx`). `DESIGN.md` §6.7 asks for a typed confirmation before irreversible server-wide actions; no dialog uses one.
- **UI-073** (`apps/ui/src/components/BulkBar.tsx`). Reported while fixing, not re-checked: the selection bar covers the card that has the focus after arrowing down (by 112 px on a phone, 60 on a tablet, 48 on a desktop), against `DESIGN.md` §13. Fix it together with the bar's tab order, which waits for a decision.
- **UI-074** (`apps/ui/src/styles/base.css`). Reported while fixing, not re-checked: tabbing into the top bar on a scrolled page scrolls the page up (on a desktop from 600 px to 144), probably through the page's top scroll padding. Try a scroll margin on the page's content, as the save bar's form has.
- **UI-075** (`apps/ui/src/routes/Player.tsx`). Reported while fixing, not re-checked: a finger doesn't extend the controls' 3 seconds, so they can fade during a long drag on the seek bar; and when an error appears while they are hidden, the top bar stays hidden until the next input (the error has a Back of its own).
- **UI-076** (`apps/ui/src/App.tsx`). Read in the code, not run: when the file that loads plugin scripts can't be fetched (a page open across a server update), the `import()` rejects unhandled, the scripts don't run and nothing says so. Give it a failure path, as the player's engine has.
- **UI-077** (`apps/ui/src/routes/settings/Metrics.tsx`). Decided, not built: the graphs become a section of Server → Activity and the Metrics page goes ([decision](decisions.md#system-metrics)).

**Polish**
- **UI-026** (`apps/ui/eslint.config.js`). The UI has no formatter, so mis-indented blocks and uneven wrapping come back. Choose one (and its line width: the code wraps at about 170 columns today), reformat once, and run its check in the UI lint.

### Tests, build and CI

**Smaller**
- **TB-027** (`apps/ui/scripts/check-budget.mjs`). The header of `check-budget.mjs` still calls the account JS class "PROPOSED, pending a decision" although the script reports it like the others; settle the open question in `docs/roadmap.md` and drop the wording.
- **TB-045** (`crates/api/src/routes/items.rs`, `apps/ui/tests/power.spec.ts`). Marking many titles at once (`POST /items/bulk/played`) writes them one transaction at a time; 260 titles took 5 s on a loaded machine, and the multi-select test then fails waiting for its toast in a narrowed run (5 s; the full run allows 15 s). Write them in one transaction.
- **TB-046** (`apps/ui/playwright.config.ts`). The pixel comparison's threshold of 0.01 was measured on one machine: a hosted runner that draws slightly differently would show it on its first run. `maxDiffPixelRatio: 0.002` still lets a wrong color pass on a small area, and a wrong accent on Home isn't caught.
- **TB-047** (`apps/ui/tests/roles.ts`). The history, languages, notifications, playlists and users specs name what they create by the millisecond, so two workers can pick the same name. Use `unique` from `roles.ts`, which adds the worker's index.
- **TB-044** (`dev/truckbed`). Reported while fixing, not re-checked: `dev/truckbed server` started right after a UI build on the host (`pnpm --filter @truckbed/ui build`) serves a UI build without the server's license notices, so About's link to them is broken until `dev/truckbed ui` has run. Add the notices as the browser tests do. The CI changes of December 2026 (the docs-only job, the queue of pushes, what publishing waits for) are proven only by the first push that carries them.
- **TB-036** (`.github/workflows/ci.yml`). The `image` job pushes the multi-arch image on a `v*` tag, but asks for no SBOM, provenance or signature, and nothing creates a GitHub release. Turn on provenance and SBOM and add the release step, once the tag scheme and signing are decided. Its `docker/metadata-action` tags and labels haven't run yet: check them on the first tag push.

**Tooling to consider**
- `cargo-machete` in the check, so an unused crate dependency fails it instead of waiting for a review (knip already does this for the UI). It needs the tool in `dev/Dockerfile`.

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
