# Roadmap

What's built, what's next, what's still open, and the [known issues](#known-issues). TruckBed is pre-alpha: there are no releases yet. How the pieces work is in [`architecture.md`](architecture.md); the decisions behind them are in [`decisions.md`](decisions.md).

When work changes the status of an area, update this file in the same commit.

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
| [Planned features](#planned-features) | Planned; ordered by how much existing code each one touches |

### Foundations

**Done:** Cargo and pnpm workspaces with a sandboxed Docker toolchain (`dev/truckbed`), the typed settings registry, the event bus, OpenAPI export with a generated TS client and drift check, a synthetic sample-media generator, the release image, and CI on GitHub Actions.

### Library and metadata

**Done:** movie and TV libraries on a generic `items` schema, the scanner and file watcher with periodic rescans, quick scans with a separate pausable index of the files ([decision](decisions.md#scans-are-quick-the-index-is-separate)), ffprobe with keyframe, chapter and commentary detection, local NFO and artwork, TMDB, watch state and resume, next episode, audio and subtitle choices remembered per series, and [default audio and subtitle languages](#7-default-audio-and-subtitle-languages) per account and role.

**Not yet:**
- People data (cast and crew pages, people in the command palette).
- Collections and item deletion (and the bulk actions that need them).

### Accounts and sign-in

**Done:** first-run setup, configurable roles with permissions and per-library access, open sign-up, invites, email confirmation and password reset over SMTP, two-step sign-in (TOTP with recovery codes, passkeys), passwordless passkey sign-in, quick connect, devices and session management.

**Not yet:** the per-role settings that belong to unbuilt features ([roles](#1-roles-and-permissions)).

### Transcoding

**Done:** direct play, remux and transcode with reasons; software (x264), VAAPI (tested on AMD, including an RDNA 4 card with the release image's own Mesa 25.0; Intel tone mapping on the GPU) and NVENC (tested on a Pascal card: decode, scale, tone mapping and encode on the GPU); audio track choice; WebVTT conversion; burn-in of image subtitles and styled ASS; HDR → SDR tone mapping (GPU on Intel and NVIDIA, CPU elsewhere); a file the GPU refuses to decode is decoded on the CPU and still encoded on the GPU.

**Next:** Intel QSV, waiting on test hardware. AMF and VideoToolbox are community-supported until the project has hardware for them.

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

**Done:** schema-driven server settings with search, defaults, reset, restart flow, conflict detection, audit log and export/import; My settings; Activity, live logs, devices and the problems indicator; a live event stream; [system metrics](#10-system-metrics) over time.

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
  - Release builds: signing, the application ID, an app icon. The minified release build compiles but hasn't been run.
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
- Offline downloads, including a cached UI build in the shells. A [role permission](#1-roles-and-permissions) turns them on or off.
- Watch-together (SyncPlay-style).
- Live TV and DVR.
- Music (libraries, square cards and views) and books.
- tvOS (own repo) and Roku (own repo, if ever).
- Postgres backend.
- Bare-metal packaging: systemd unit, tarball, Arch PKGBUILD, then Deb and RPM.
- A pinned ffmpeg build with every hardware backend.
- An optional Jellyfin compatibility layer.

## Planned features

None of this is built, except where a group says so. The groups are ordered by how much existing code each one touches, most first: a group near the top changes things other features rely on, so it lands before work that would have to be redone around it. Each group names what it needs from another.

In each group, **New** is something TruckBed doesn't have, and **Changes** alters something it has. Left out because they exist: Mark unwatched in the card and details menus, an admin setting a user's password, the server path of a file shown to admins only, and sorting by date added and by file size.

### 1. Roles and permissions

**Built**, except offline downloads below ([decision](decisions.md#roles-and-permissions)); the per-role theme rule is built with [themes](#3-themes), and the role's default languages with [group 7](#7-default-audio-and-subtitle-languages): named roles an admin creates and edits, with a built-in Admin role and a built-in default role for new users; library access on the role, with a user's own libraries on top of or instead of it; four permissions (manage users, libraries, settings, plugins) any role can hold; and file details (size, bitrate, codecs) shown or hidden per role. A restricted (kids) role is a role an admin makes.

- **New**, set per role, each built with the feature it belongs to:
  - Playlists on or off: **built** with [playlists](#9-playlists).
  - How many remote streams a user may run at once: **built** with [stream limits](#4-stream-limits-and-transcode-caps).
  - Offline downloads on or off (takes effect when [downloads](#later) exist).

**Open:**
- No end-to-end test signs in with a role that only manages settings or only manages plugins.
- A role only invites use shows "0 users" with Delete enabled; the server then refuses the delete.

### 2. Every playback is a session the server knows

**Built** ([decision](decisions.md#every-playback-is-a-session)): every playback, direct play included, is a session with a start, an end, the device, the client's address and the play method; the player reports playing, paused and buffering; `playback_started`, `playback_paused`, `playback_resumed` and `playback_stopped` are server events, for plugins and for [notifications](#11-notifications). [Watch history and statistics](#6-watch-history-and-statistics) and [messages to players](#8-session-control-and-messages) and [notifications](#11-notifications) are built on it; stream limits will be.

**Open:**
- Not tried in the Android shell: its native engine's `play`, `pause` and `ready` events drive the reports.
- With the real hls.js engine, the reports are covered only through the fake engine's tests.
- A direct play paused at 0:00 sends no reports, so its session ends after 90 seconds and a new one starts at the next play.

### 3. Themes

**Built** ([decision](decisions.md#themes), `DESIGN.md` §4.2): ten built-in themes (five dark, two light, three animated), custom themes made in a configurator with a live preview and contrast warnings, the server's theme (Server → Appearance), a role's rule for whether its users choose and from which themes, and each user's own choice (My settings → Display). The choice is one theme, or a dark and light pair that follows the device. A change to the server's theme, a custom theme or a role's rule reaches open clients without a reload. Animated themes stay still on TVs and with reduced motion.

**Open:**
- No theme has been looked at on a real TV or in the Android shell. The shell's own surfaces (splash, server picker, native tab bar) keep their dark colours.
- Pixel baselines cover TruckBed Dark only. The other themes rely on the contrast lint and the accessibility sweep in a light and an animated theme.
- The contrast lint checks token pairs, not every place a colour is used: a component that puts text on an unusual surface can still fall short in one theme.
- A user's own choice reaches their other devices at the next load, not live.
- No end-to-end test picks the server's theme on Server → Appearance: the specs share one server, and its theme would change under the others. The API tests cover the save.

### 4. Stream limits and transcode caps

**Built** (decisions: [slots](decisions.md#transcode-slots), [local and remote](decisions.md#local-and-remote-networks); settings: [local networks](settings.md#local-networks), [remote bitrate](settings.md#bitrate-limit-for-remote-streams), [conversions at once](settings.md#conversions-at-once)): `server.local_networks` decides which playbacks are remote; `playback.remote_max_bitrate_mbps` caps what a remote playback is sent; a role's remote stream count is taken in one step and refused with 429 `remote_stream_limit`; `transcoding.max_cpu_transcodes` and `transcoding.max_gpu_transcodes` replace `max_transcodes`, which an old config file may still set. Server → Activity marks remote streams.

**Open:**
- A graphics-card encoder falling back to software in mid-session is covered by a unit test of the slots only, not on a real card.
- The two API tests that start playbacks at once use a stand-in ffmpeg script and run on Unix only.
- A file whose bitrate isn't known is not converted for the remote limit, as for the client's own limit.

### 5. Hardware codec switches

**Built** ([decision](decisions.md#hardware-codec-switches), [settings](settings.md#codecs-on-the-graphics-card), `DESIGN.md` §11): `transcoding.hardware_decode_off` and `transcoding.hardware_encode_off` list the codecs the graphics card doesn't decode or encode, empty by default, applied at a restart. Server → Transcoding shows them as two groups of switches, one per codec, with the highest bit depth the card decodes; a codec the card can't do, or every codec while no card is in use, is a disabled switch with the reason. A codec whose decoding is off is decoded on the CPU and still encoded on the card. With H.264 encoding off, the software encoder converts video from start to end and the page still describes the card. The hardware report (`GET /system/transcoding`) lists every switch, what the card can do and why a codec is unavailable.

**Open:**
- On an Intel card, HEVC or VP9 HDR whose decoding is off is tone-mapped on the CPU without the 4K cap the CPU chain gets elsewhere (the cap looks at the card's tone mapping, not the source's decoder).
- The NVENC side is covered by argument tests only: `dev/hwtest nvenc` runs the decode-off pass, but nobody has run it on an NVIDIA card yet. The VAAPI pass ran on an AMD card.
- No end-to-end test saves a switch through the real server: the specs share one server, and a saved transcoding setting would mark it "restart required" for all of them. The spec answers the save itself; the server tests cover the real one.
- With every switch disabled (no card), settings search opens the page with nothing focused.

### 6. Watch history and statistics

**Built** ([decision](decisions.md#watch-history-and-statistics)): a playback that played for at least `playback.history_min_seconds` (default 60, Server → Playback) becomes one watch history entry, across changes of quality, audio or subtitles. An entry says what was played (by name, so it outlives the title), when, for how long, on which device and from where, the heaviest play method, how often it ran out of data, and the average bitrate sent. It is written once the playing time reaches the threshold, again at most once a minute, and when the playback ends, also on a graceful shutdown.

- My settings → History: your statistics for 7, 30 or 90 days or all time (plays, time watched, play methods, devices, buffering, the bitrate when your role shows file details), then your history with Remove per entry and Clear history.
- Server → Statistics (`manage_users`): the 10 most played movies and series and every user's totals; a user's page has their statistics and history with the same Remove and Clear.
- Clearing a history resets every watched mark and resume position of that user; removing an entry resets its title's. Open clients hear of it (`watch_history_cleared`, `item_played`).

**Open:**
- Playing time counts from the player's reports while it says it's playing. A playback started at 0:00 reports nothing until its first 10-second report, so up to 10 seconds of it aren't counted.
- The bitrate is what the server meant to send (the file's bitrate, or the encoder's targets for the best rendition), not what the player pulled: a player that switched to a lower rendition counts at the top one.
- A history cleared while a playback runs doesn't get that playback back: its entry stays removed.
- No end-to-end test plays long enough for the default threshold: the e2e server sets it to 0 (`dev/scripts/ui-e2e.sh`). The API tests cover the threshold with a test clock.
- Not tried in the Android shell or on a TV.

### 7. Default audio and subtitle languages

**Built** ([decision](decisions.md#default-audio-and-subtitle-languages), `DESIGN.md` §8, §11): an account's default audio language, default subtitle language and when subtitles show (off, always, or only when the audio isn't in the subtitle language) on My settings → Playback, each unset or its own; a role's same three in the role dialog. A choice remembered for a series wins, then the account's own, then the role's, then the file's default track. The server validates languages and stores one form of each code; `GET /auth/me` carries what applies, so the player picks at the start without another request. A change to a role reaches its open clients without a reload.

**Open:**
- The settings offer about 50 common languages; a file tagged with another one (`isl` is in, `fil` isn't) can't be asked for.
- The subtitle mode "only when the audio isn't in the subtitle language" is decided once, at the start: changing the audio in the player doesn't turn subtitles on or off.
- The player test covers one sample (German audio, Spanish sidecar subtitles); the samples have no forced or hearing-impaired tracks, so those rules are covered by the unit tests only.
- An account's own change reaches its other open devices at their next load, not live.
- Not tried in the Android shell's native player.

### 8. Session control and messages

**Built** ([decision](decisions.md#messages-to-players), `DESIGN.md` §8, §10): someone with `manage_users` sends a message to one playback (Server → Activity, **Message** on its row) or to everyone watching; the player shows it over the picture and keeps playing, queued until dismissed. Stop takes an optional message, shown with the player's stopped notice. `playback.paused_timeout_minutes` (Server → Playback, default off) ends a playback paused for longer, and the player says why. When the server stops or restarts, every live feed gets `server_stopping` last, with `playback.shutdown_message` if set, and the player shows it until the server answers again.

- API: `POST /playback/{session}/message`, `POST /playback/messages`, `POST /playback/{session}/stop` (with `message`); the progress answer carries `messages`, `stopReason` and `stopMessage`; the viewer's feed gets `playback_message`, which plugins can subscribe to.

**Open:**
- On HLS, `transcoding.idle_timeout_seconds` (5 minutes by default) still ends a paused playback when it's shorter than the paused timeout. That end is silent: the player carries on at the next play, without the "paused for a long time" notice.
- Messages live in memory with the playback: a restart drops the ones not delivered yet.
- The player opens a live feed of its own (the app shell's isn't mounted under it). A message sent while that feed reconnects comes with the next timed report, up to 10 seconds later.
- No end-to-end test messages everyone watching or saves the two settings: the specs share one server. The API tests cover them; the e2e spec fakes the paused-timeout answer and the server's last event.
- Not tried in the Android shell or on a TV with a remote.

### 9. Playlists

**Built** ([decision](decisions.md#playlists), `DESIGN.md` §5.1, §6.4, §6.6, §8): each account makes its own playlists of movies and episodes, at most 500 of them with up to 5000 titles each, both caps enforced in one statement or one transaction. Titles go in from a card's menu, the details page's menu or a selection's bar, through one add-to picker that also makes a new playlist; a series goes in as its episodes in order, and a title is in a playlist once. Playlists sit in the sidebar after the libraries and, on phones, under the Libraries tab. A playlist's page plays it from the start or from any entry, moves entries by dragging, from their menu or with `Alt+↑/↓`, removes them with Undo, and renames or deletes the playlist. The player holds the playlist as its queue: the next entry comes next, through the next-episode prompt, never the series' next episode. A role's Playlists switch (on for every role, existing ones included) hides all of it, the routes answer 403, and nothing is deleted; `GET /auth/me` carries it, and a change reaches open clients without a reload. A title that leaves the library leaves its playlists; one in a library the account can't see is hidden, not removed.

- API: `/api/v1/playlists` (list, make), `/playlists/{id}` (read with its entries, rename, delete), `/playlists/{id}/items` (add, before an entry or at the end), `/playlists/{id}/items/{item}` (remove), `/playlists/{id}/items/{item}/move`; 409 `playlist_limit` and `playlist_full` at the caps.
- The add-to picker (`AddToDialog`) and the reordering (`VirtualList`) are shared components, for collections to use when they are built ([Library and metadata](#library-and-metadata)).

**Open:**
- A playlist's page loads every entry at once (up to 5000); the list is virtualized, but the answer isn't paged.
- The add-to picker lists every playlist (up to 500) without virtualizing them.
- A single season can only be added through the API: seasons have no card or details page of their own, and the series page has no Add to playlist for one season.
- No live updates: a playlist changed on another device shows the change at the next refetch (focus, reconnect), not at once.
- The player shows no "2 of 12" or list of what's queued, and has no previous entry.
- The autoplay setting's wording ("Play the next episode automatically") covers a playlist's next entry too, without saying so.
- Dragging is tested with a mouse only; touch dragging and the remote's Move up/Move down are untested on real devices.

### 10. System metrics

**Built** ([decision](decisions.md#system-metrics), [settings](settings.md#system-metrics), `DESIGN.md` §6 and §11): the server samples its processor, memory, graphics card and HTTP traffic every `metrics.sample_seconds` (default 10) and keeps them `metrics.retention_days` (default 30); `metrics.enabled` turns recording off. All three apply at a restart. Processor and memory are what the server's environment shows it (its cgroup in a container, the container's memory limit when one is set); the graphics card is the one transcoding found, AMD through its sysfs files and NVIDIA through NVML, which is loaded when the server starts and never linked; bandwidth is the request and response bodies the server itself sends and receives, counted as they flow. Samples are held in memory and written about once a minute and at shutdown; samples older than a day become 5-minute averages. `GET /system/metrics?range=hour|day|week|month` (`manage_settings`) returns at most about 360 points with what the server measures, and Server → Metrics draws one graph per measurement with the UI's own SVG, refetched at the sample interval.

**Open:**
- Intel graphics cards aren't measured *(planned)*: the page says so instead of drawing a graph.
- NVML is untested on an NVIDIA card: unit tests cover only how its figures become a sample. The AMD reader ran against a real card's sysfs files in the dev container.
- Processor and memory are only measured on Linux; Windows and macOS report them as not measured. Under cgroup v1 the machine's figures are shown, not the container's.
- On kernels whose amdgpu driver wakes the card to read `gpu_busy_percent`, sampling keeps a runtime-suspended card awake.
- No end-to-end test saves a metrics setting through the real server (they need a restart, and the specs share one server); the server tests cover saving them.
- A point's peak is the highest 5-minute average once samples are older than a day; shorter spikes are averaged away.
- A page that refetches right as a batch is written can miss that batch's samples for one refetch.

### 11. Notifications

**Built** ([decision](decisions.md#notifications-are-built-in), [webhook body and delivery](settings.md#notification-webhooks), `DESIGN.md` §11): Server → Notifications (`manage_settings`) keeps any number of named destinations, each with a kind, its own events and an on/off switch, with Send test, Edit and Delete. Kinds: Discord (webhook), ntfy (server, topic, optional access token), Telegram (bot token and chat), email (the server's SMTP setup; offered disabled until email is set up) and a generic webhook (JSON `POST`). Destinations are rows in the database (`crates/db/src/notifications.rs`); a destination's secret is write-only in the API and kept when an edit leaves it out. Events: playback started and stopped, titles added (one notification per scan), a sign-up, an invite used, a sign-in lockout, a failed scan, a failed conversion and a plugin stopped after crashing. The ones that weren't server events before (`user_signed_up`, `sign_in_locked_out`, `library_scan_failed`, `transcode_failed`, `plugin_stopped`) are published on the bus, so plugins and the live feed get them too. `crates/notifications` turns each event into one server-English message, with names looked up when it's made, and a worker delivers a bounded queue (256, oldest dropped) one delivery per destination at a time, retrying network errors, 429 and 5xx after 2, 10 and 30 s; the same text goes to a destination at most once in 5 minutes. A destination whose last notification wasn't delivered is a `notification_failing` problem until one is, or it is changed, turned off or deleted. The webhook example plugin stays as a plugin example.

**Open:**
- No destination kind has been tried against the real service; the tests use local fakes (wiremock, the in-memory mailer) and check the exact requests.
- A destination's delivery problem lives in memory: a restart forgets it until the next notification fails again.
- Notifications still queued when the server stops are dropped; deliveries in flight get 3 seconds.
- Telegram and Discord messages are plain text, without links to the title on the server.
- The texts are server English; they aren't translated with the UI.
- The burst guard and the retry delays are fixed in code, not settings.
- The sign-in lockout notification names the typed name and the address, not which of them (name, address or account) hit the limit.

### 12. Library browsing and Continue watching

**Built** ([decision](decisions.md#library-sorting-grouping-and-continue-watching), `DESIGN.md` §6.4, §10): a library sorts by resolution, a file detail like size: the best file's picture, a series by its best episode, titles without a file last. Sort by release date replaces sort by year, a bare year counting as its 1 January; stored smart views and remembered views are converted, and old `?sort=year` links open sorted by release date. A library groups by genre in the grid and the list: a heading with a count per genre, alphabetical, "No genre" last, each group's titles loaded as it scrolls into view; the grouping is in the URL, remembered per library and kept by smart views. `playback.continue_watching_count` (default 20) and `playback.continue_watching_weeks` (default 0, however long ago) bound Continue watching, applied without a restart.

- API: `sort=release_date` and `sort=resolution` (`sort=year` is a 400); `GET /libraries/{id}/items/genres` (the sections and counts of a view); `genre` and `noGenre` on the items list and its ids; `group` in remembered views and smart views.

**Open:**
- The Continue watching settings are covered by API tests only: saving them in the end-to-end suite would change Home for every spec sharing its server.
- Genres group without regard to the case of ASCII letters only, and sort by their bytes after that, so an accented first letter ("Épouvante") sorts after Z.
- Sort by resolution, like sort by size, works out every title's files on each page request: about 45 ms per page for 3,000 titles. A very large library may want the value stored per title.
- Group headings scroll with the page; they don't stick under the top bar.
- Cards show the year under the title whatever the sort, also when sorted by release date or resolution.

### 13. User administration

**Built** ([decision](decisions.md#inactive-accounts-and-reset-emails), `DESIGN.md` §11): accounts record when they were last active; Server → Users shows it and filters to accounts inactive for 3, 6 or 12 months (`GET /users?inactiveMonths=`); Send reset email in the user dialog (`POST /users/{id}/password-reset`) mails the reset link to the account's confirmed address.

### 14. Branding

**Built** ([decision](decisions.md#branding), `DESIGN.md` §5.1 and §11): the shell, the signed-out pages and the browser tab show `server.name`; Server → Appearance uploads a logo (`PUT`, `DELETE` and a public `GET /system/logo`; `logoUrl` in `GET /system/info`) that replaces TruckBed's mark in the same places. The About page and first-run setup keep TruckBed's name.

**Open:**
- The page's built-in title shows "TruckBed" until the app has loaded.
- No end-to-end test uploads a real logo; the upload is covered by the API tests and the UI by faked answers.
- The Android shell is untested with a logo.

### 15. Seerr requests in search

Nothing blocks it: plugin routes and the `search_results` slot are built ([Plugins](#plugins)). It is built as a plugin ([decision](decisions.md#seerr-is-a-plugin)).

- **New:** search also shows Seerr's results, to request a title. A title already in the library isn't listed twice.

### Host toolchain *(planned)*

The next piece of work. Nothing here is built; today every tool runs through `dev/truckbed` ([hard rule](../AGENTS.md#hard-rules)).

- **Pin what the image pins.** A `rust-toolchain.toml` (the Rust version, rustfmt, clippy, the `wasm32-wasip2` and Windows targets), and a Node version file. `package.json` already pins pnpm (`packageManager`) and names the Node range (`engines`).
- **Pinned tools.** `cargo-deny` and `cargo-about` are checksum-pinned binaries in the image; on a host they need a documented install at the same versions.
- **Scripts.** `dev/scripts/*.sh` assume the container's `/src` and `/state` paths and its environment (`CARGO_TARGET_DIR`, the pnpm store). They need paths relative to the repo.
- **System packages.** ffmpeg and ffprobe, the libraries headless Chromium needs, and the MinGW compiler for the Windows lint come from the developer's distribution; the README lists them.
- **To decide: the browser tests.** Pixel baselines depend on the machine's fonts and Chromium build, and the real-tool tests on its ffmpeg. Either they keep running in a container, or the baselines and those tests are made independent of the host.
- **To decide: CI.** Keep running the checks in the dev image, or install the same pinned toolchain on the runner.
- **To decide: `dev/android`.** Whether the Android SDK and emulator stay in their container.
- **Docs.** The sandboxed-toolchain rule in `AGENTS.md`, the README's developing section, `CONTRIBUTING.md` and the decision entry change with it.

## Open questions

- **Next: develop with a host toolchain.** Move day-to-day work from the `dev/truckbed` container to rustup, Node and pnpm on the developer's machine, as is usual for Rust projects. Not started; the steps are under [Host toolchain](#host-toolchain-planned).
- **Compatibility policy numbers.** Proposed: deprecations last two minor releases or six months, whichever is longer; the UI supports shells one major bridge version old; a header identifies the client's kind and version.
- **Hardware for the Android TV spike:** a low-end Android TV stick.
- **Android application ID.** A placeholder is in use ([decision](decisions.md#android-shell)). It can't change once a build is published, so pick it before the first release: a domain the project owns, or the GitHub-based form.
- **Where the planned features sit.** Whether [Planned features](#planned-features) come before, after or between the client apps (Android, desktop, Android TV) and QSV isn't decided.
- **Account JS budget class.** The budget script already reports it (40 KB: first-run setup, the signed-out pages besides sign-in, Security, the passkey helper). Decide with the other budgets before a release; budgets are [report-only](decisions.md#size-budgets-are-report-only) until then.

## Before going public

The pre-public checklist, from a review of the whole repository in December 2026. An ID such as RUST-001 is a handle for one finding of that review; the decided items are recorded in [Decisions for going public](decisions.md#decisions-for-going-public). What the review found beyond this checklist is under [Known issues](#known-issues).

**API contract.** Breaking changes cost little now and a lot once plugin authors and clients rely on the API.
- [x] **RUST-005 (decided: switch).** Server events (`crates/core/src/events.rs`) use camelCase keys, in the server, `docs/plugins.md`, `apps/ui/src/api/events.ts` and the example plugins.
- [x] **RUST-006.** Give `/setup` and `/auth/login` (`crates/api/src/routes/auth.rs`) an empty `security()`, so the OpenAPI contract doesn't say they need sign-in.
- [x] **RUST-004.** Check plugins' `minServerVersion` (`crates/plugin-host/src/manifest.rs`): an older server refuses the plugin.

**Server security and resource limits**
- [x] **RUST-001.** Stop compressing video, audio and HLS segment responses (`CompressionLayer` in `crates/server/src/lib.rs`).
- [x] **RUST-002.** Make the transcode cap atomic, and count every encoder, including the lower ABR qualities of a remuxed stream. Add a per-user cap ([Transcode slots](decisions.md#transcode-slots), `crates/transcode/src/slots.rs`).
- [x] **RUST-015.** Put subtitle-conversion ffmpeg runs (`crates/api/src/routes/playback.rs`) under the shared limit, and merge duplicate runs.
- [x] **RUST-010.** Give thumbnail temp files (`crates/api/src/routes/items.rs`) unique names.
- [x] **RUST-013.** Write `truckbed.toml` with mode 0600 (`crates/settings/src/lib.rs`), and keep the existing mode when replacing it.
- [x] **RUST-007.** Send security headers (`crates/server/src/lib.rs`): `X-Content-Type-Options`, `frame-ancestors`/`X-Frame-Options`, `Referrer-Policy` ([decision](decisions.md#response-headers-and-compression)).
- [x] **RUST-014.** Re-check the user on open SSE streams (`crates/api/src/routes/system.rs`) after sign-out, demotion or disabling.
- [x] **RUST-008 (decided).** Make the trusted-proxy default (`crates/server/src/config.rs`) loopback only (`127.0.0.0/8`, `::1`), and document how to add a reverse proxy.
- [x] **RUST-009.** Normalise the login-throttle key (`crates/api/src/routes/auth.rs`): trim it, and use the resolved account.
- [x] **RUST-003.** Make the plugin memory cap (`crates/plugin-host/src/runtime.rs`) cover all of a plugin's memories.

**UI bugs a first tester would hit**
- [x] **UI-001 and UI-002.** Visible focus on text fields, including invalid ones (`apps/ui/src/components/Field.module.css`), and on Select options (`Select.module.css`).
- [x] **UI-005.** The player's Back (`apps/ui/src/routes/Player.tsx`) must not leave TruckBed when a `/play` link was opened from outside.
- [x] **UI-006.** Fix "Unknown×" for the encoder speed in Playback info (`apps/ui/src/routes/Player.tsx`).
- [x] **UI-008 and UI-009.** Fix the silent Watched column in list view (`apps/ui/src/routes/Library.tsx`) and the log's live region that announces every line (`apps/ui/src/routes/settings/Logs.tsx`).

**Tests and CI**
- [x] **Test time: one audited screen per test.** The crowded-plugins test (`apps/ui/tests/plugins.spec.ts`) ran three audits in one test and came within 2 s of the 30 s limit on a CI runner; each screen is its own test.
- [x] **TB-019.** The UI tests wait for the page (`apps/ui/tests/wait.ts`: nothing loading, or drawn and idle) instead of for a fixed time; the two waits left are how long a key or a finger is held.
- [x] **TB-034.** The CI cache is saved when the check fails too, so the next run doesn't compile from nothing. It stays limited to the registry, the pnpm store and the build output: the browsers and the plugin build are quicker to fetch or build than to cache.
- [x] **TB-001 and TB-002.** Turn env-gated early-return tests (e.g. `crates/transcode/tests/ffmpeg.rs`) into `#[ignore]` tests run with `--include-ignored` in CI, and fix the instructions that don't work (e.g. `crates/library/src/probe.rs`).
- [x] **TB-017.** Remove `updateSnapshots: "missing"` from `apps/ui/playwright.config.ts`, so a missing baseline fails CI.
- [x] **TB-022.** Make the wait loops in `dev/scripts/ui-e2e.sh` fail on timeout.
- [x] **TB-030.** Windows (clippy, build, tests) runs on every push to `main` and every PR, and weekly (`.github/workflows/ci.yml`).
- [x] **TB-031 (actions pinned).** Actions in `.github/workflows/ci.yml` are pinned by commit SHA, and checkouts don't keep the token.
- [x] **TB-032 (licences).** cargo-deny with a licence allow-list (`deny.toml`) runs in `dev/truckbed check`; every dependency is GPL-3-compatible. CI looks up advisories weekly.
- [x] **TB-032 (Dependabot).** `.github/dependabot.yml` covers cargo (the workspace and `plugin-api`), npm, the pinned actions and the base images, weekly and grouped. Each of its PRs runs CI.
- [x] **Advisories.** The first lookup's findings are fixed: `quick-xml` 0.42, `sqlx` 0.9 with SQLite 3.54, and the yanked `pin-project-lite` and `sha2` versions replaced.
- [x] **TB-033.** Every push to `main` and every PR builds the release image (`docker/Dockerfile`, amd64, not published) and waits for its health check.
- [x] **TB-039.** Add `.env*` to `.dockerignore`.

**Repo contents and history**
- [x] **DOC-028.** Remove the private infrastructure details from the current files and from the git history ([decision](decisions.md#decisions-for-going-public)).
- [x] **TB-042 and DOC-051 (decided).** `spikes/c2-desktop` stays. The mobile and UI-stack spikes are in the git tag `archive/spikes` and off `main`.
- [x] **TMDB key (decided: stays committed).** TMDB's API terms have no confidentiality clause, and staff call it the publisher's choice.
- [x] **TMDB attribution.** Server → About shows the TMDB logo and the current required notice ("This product uses TMDB and the TMDB APIs but is not endorsed, certified, or otherwise approved by TMDB."), and the README uses the same wording.
- [x] Phase and track codes are out of the code comments and test names, per the rule in `AGENTS.md`. The applied database migrations keep theirs (file names and header comments): the server checks each applied file against a stored checksum, so they can't be edited.

**Community and legal files**
- [x] **DOC-001.** CONTRIBUTING.md, CODE_OF_CONDUCT.md, SUPPORT.md, and the issue forms and PR template in `.github/`.
- [x] **DOC-002.** SECURITY.md. Turning on private vulnerability reporting is in the GitHub settings list below.
- [x] **DOC-003.** The build collects the licence notices of the npm packages and crates that ship ([decision](decisions.md#dependency-licences-and-advisories)); the binary embeds them and Server → About links to them. *(The copyright line is in the README.)*
- [x] **DOC-005.** The AI disclosure in `README.md` says which tools are used and how output is checked, and points to the contribution policy.

**README**
- [x] **DOC-006.** `docker/compose.yaml` uses the `:dev` image the README builds, and the README's `docker run` mounts a tmpfs on `/cache`.
- [x] **DOC-008.** The README's layout table lists `crates/plugin-host` and `plugin-api/`.
- [x] **DOC-009.** Add the plugin docs (`docs/plugins.md`, `plugin-api/README.md`) to the README's docs table.
- [x] **DOC-010.** `README.md` says the example plugins are built from source, not bundled.
- [x] **DOC-012.** The README's roadmap table lists features, without internal phase and track codes.
- [x] **DOC-014.** The screenshots in `docs/screenshots/` are retaken: they show the plugins page, and no machine's driver or kernel versions.
- [x] **DOC-016.** `plugin-api/README.md` says the plugin SDK isn't on crates.io yet and shows the git dependency.

**Planning docs and DESIGN.md**
- [x] **DOC-029 (decided).** Split the planning log into `docs/architecture.md`, `docs/decisions.md` and `docs/roadmap.md`, with the full log in the archive tag `archive/plan-worklog`; update the README and `AGENTS.md`.
- [x] **DOC-022 to DOC-035.** Fix the planning log's stale or contradictory statements: the name question, the status line, "exists today", CI claims, the React Compiler opt-outs, the admin sidebar, the "Later" list.
- [x] **DOC-040 to DOC-043.** Fix the `DESIGN.md` errors: the fonts path, `polyfills.ts`, budget wording. The accessibility sweep runs axe's WCAG 2.2 rules, which found one undersized target (a table's resize handle), since fixed.
- [x] **DOC-019.** The `AGENTS.md` UI paragraph is one bullet per rule.

**GitHub settings at publish time (not in the repo)**
- [x] Branch protection on `main` with required CI, private vulnerability reporting (SECURITY.md and the code of conduct send reports there), Discussions (SUPPORT.md and the issue forms link to it), and a description and topics.
- [ ] **Maintainer:** a project logo (also the repository's social preview image), and better screenshots and media for the README.

## Known issues

Problems found by a review of the whole repository in December 2026 and still present, each checked against the code afterwards. They aren't blockers for going public. An ID is only a handle for commits and discussion; each entry says what's wrong and what to do. When one is fixed, delete its line in the same commit.

### Server (Rust crates and the plugin API)

**Smaller**
- **RUST-061** (`crates/server/src/startup.rs`). `start` awaits `state.sync_watcher()` before the server listens, and the watcher walks every library folder to set its watches. On a large library on a network share the server answers nothing for minutes after a start and its container reports unhealthy meanwhile. Listen first and set the watches up in the background.
- **RUST-016** (`crates/db/src/items.rs`). Filter values from the client are multiplied unchecked in `crates/db/src/items.rs`: `AddedDays` and `added_within_days` (`days * 86_400_000`) and `RuntimeMinutes` (`m * 60_000`), so a huge value overflows. Use `saturating_mul` or clamp in the DTO, and test with `i64::MAX`.
- **RUST-017** (`crates/auth/Cargo.toml`). `truckbed-auth` lists `serde` and `tracing` under `[dependencies]` but never uses them, and uses `serde_json` only in a test in `passkeys.rs`. Remove the first two and move `serde_json` to `[dev-dependencies]`.
- **RUST-018** (`crates/transcode/src/command.rs`). No ffmpeg or ffprobe run on library input passes `-protocol_whitelist`, so a library file that is really a playlist can make ffmpeg open other local files or URLs. Pass `-protocol_whitelist file,pipe` in `command.rs`, `library/src/probe.rs`, `subtitles.rs` and the VAAPI probe.
- **RUST-019** (`crates/library/src/scan.rs`). The scanner stores paths with `to_string_lossy` (`path_string`, sidecar subtitle paths) and `command.rs` passes the lossy string to ffmpeg, so a non-UTF-8 file name is stored with U+FFFD and can never be opened. Skip such paths in the walk with a clear warning, or keep paths as `OsString`.
- **RUST-021** (`crates/metadata/src/lib.rs`). `MetadataService` caches TMDB season details in `seasons` for the whole process with no eviction, so an explicit metadata refresh keeps serving stale season data until a restart and the map only grows. Scope the cache to one refresh batch or give entries a TTL.
- **RUST-022** (`crates/metadata/src/lib.rs`). Blocking file I/O still runs on async tasks: `count_videos` and `read_nfo`, the `std::fs` calls in `metadata/src/local.rs`, and the plugin `SettingsSource` closure in `server/src/startup.rs`. Use `spawn_blocking` or `tokio::fs`.
- **RUST-023** (`crates/transcode/src/session.rs`). `Rendition::collect` holds the rendition's state mutex while it reads every new segment file in full just to parse its start time, then renames it, so segment requests wait on that I/O. Read only the leading `moof`/`tfdt` bytes and do the file work outside the lock.
- **RUST-024** (`crates/transcode/src/session.rs`). In the session `create` path, a failed `first.start_job(...)` (e.g. ffmpeg missing) returns with `?` after the session folder was created, and the folder is never removed because the session is not in the map. Remove the session root on that error, as the burn-preparation error path does.
- **RUST-025** (`crates/api/src/accounts.rs`). `put_back` is documented as restoring a step's remaining time, but its only caller, `mfa_login` in `routes/account.rs`, passes the full `MFA_TTL`, so each wrong code extends the two-step challenge. Keep the original expiry from `take` and put the step back with it.
- **RUST-026** (`crates/api/src/routes/auth.rs`). `change_password` (PUT /auth/password) verifies the current password without any throttling, so a stolen session can brute-force the password through it. Count failures per user and answer 429, as `confirm_password` in `routes/security.rs` does.
- **RUST-027** (`crates/api/src/routes/account.rs`). Sign-up consumes the invite, creates the user and then calls `users::set_awaiting_email` in separate statements, and `verify_email` and the reset confirmation update the user and clear the flag apart. Write `awaiting_email` via `NewUser`/`UserUpdate` and do invite use plus create in one transaction.
- **RUST-028** (`crates/api/src/routes/users.rs`). The last-admin guard in `update_user` and `delete_user` counts admins and then writes in a second statement, and `setup` in `routes/auth.rs` checks `users::count` before creating, so concurrent requests can remove every admin or add two. Enforce each in one SQL statement or `IMMEDIATE` transaction.
- **RUST-029** (`crates/api/src/error.rs`). `From<DbError> for ApiError` returns the raw sqlx text of any UNIQUE violation as the 409 message, leaking table and column names. Return the message only for `DbError::Conflict`; for raw violations answer a generic "already exists" and log the detail.
- **RUST-030** (`crates/api/src/routes/items.rs`). Artwork `resize` decodes with the image crate's default limits, while `avatar_jpeg` in `routes/users.rs` caps dimensions at 12000 px and allocation at 256 MiB, so a decompression-bomb poster costs far more memory. Share one decode helper with explicit `image::Limits`.
- **RUST-031** (`crates/server/src/config.rs`). `TranscodingSettings::validate` does not check `abr_renditions`; `startup.rs` silently clamps it to 1-5 and `session.rs` applies `.max(1)` again, so an out-of-range value is accepted and quietly changed. Validate the range like `segment_seconds` and drop the clamps.
- **RUST-032** (`crates/library/src/scan.rs`). `scan::apply` writes each item, external id, file and subtitle set as its own autocommit statement, so a first scan of a large library pays one WAL commit per statement. Wrap each planned movie or series (or a batch of files) in one transaction.
- **RUST-033** (`crates/metadata/src/lib.rs`). `built_in_tmdb_key` returns `Option` but is always `Some`, so the "no TMDB API key" warning branch in `server/src/startup.rs` can never run. Return `&'static str` and delete the dead branch.
- **RUST-041** (`crates/plugin-host/src/manifest.rs`). `EVENT_KINDS` hand-copies the serde tags of `Event`, and the only test compares it with a hand-built list, so a new `Event` variant is silently unsubscribable by plugins. Derive the list from the enum, or make the test exhaustive with a `match` over every variant.
- **RUST-042** (`crates/api/src/routes/plugins.rs`). `put_plugin_settings` re-implements the env-override check, the `If-Match` version check and the audit diff with secret masking that `put_section` in `routes/settings.rs` and the settings registry already do, so the two can drift. Extract shared helpers and call them from both.
- **RUST-043** (`crates/metadata/src/lib.rs`). `movie`/`series` and `movie_id`/`tv_id` in `MetadataService` are near-identical copies (NFO read, TMDB id by tmdb id, IMDb id, then search with and without year), differing only in field names. Factor the shared flow into one helper parameterized by the TMDB calls.
- **RUST-044** (`crates/api/src/routes/items.rs`). `set_played` answers `played: data.played || played`, so the response is not what the database holds (series and seasons have no row of their own) and nothing explains why. Compute it from the same played condition the lists use, or document the OR.
- **RUST-051** (`crates/plugin-host/src/runtime.rs`). `PluginContext::new` builds a new `reqwest::Client` each time, and `PluginHost::download` creates a fresh context per artwork download, so every download pays TLS setup and drops keep-alive connections. Build one client per loaded plugin and reuse it.
- **RUST-058** (`crates/plugin-host/src/runtime.rs`). `Limits::extra_hosts` is a test-only escape hatch on a public production type: whatever fills it gives every plugin network access beyond what the admin approved. Gate it behind `#[cfg(test)]` or a test feature so production code can't set it.
- **RUST-060** (`crates/api/src/routes/items.rs`). `refresh_ids` walks the subtree with one `items::children` query per node and then one `clear_metadata_refreshed` UPDATE per id; the bulk refresh calls it for up to 1000 ids. Collect the subtree with one recursive query and clear the flag in a single UPDATE.

**Polish**
- **RUST-038** (`crates/server/src/config.rs`). The doc comment on `registry()` says a section shows up in `settings.schema.json` "and (later) the dashboard", but the dashboard already renders every registered section. Drop "(later)".
- **RUST-040** (`crates/db/src/audit.rs`). The settings audit `action` is a free string passed as a literal at three call sites (`routes/settings.rs` twice, `routes/plugins.rs`). Make it an enum in `truckbed_db::audit`, stored as text, with only the values the code writes (`save`, `import`).
- **RUST-045** (`crates/api/src/routes/items.rs`). The `progress` handler stores `req.position_ms.max(0)` but publishes the unclamped `req.position_ms` in `Event::PlaybackProgress`, so event subscribers can see negative positions the database never holds. Clamp once into a local and use it for both.
- **RUST-046** (`crates/api/src/routes/auth.rs`). `clear_cookie` hard-codes the cookie name `truckbed_session` and never adds `Secure`, unlike `session_cookie`, which uses `SESSION_COOKIE` and the `secure_cookies` setting. Build both from one shared helper.
- **RUST-048** (`crates/server/src/main.rs`). `main` returns early for `Openapi` and `SettingsSchema`, then matches them again in the `Serve` arm, and builds a tokio runtime even for the `settings` command. Match once with a return in every arm and create the runtime only for serve and healthcheck.
- **RUST-049** (`crates/api/src/lib.rs`). `truckbed_core::API_VERSION` exists but the router nests the literal `"/api/v1"`, and `state.rs`, `stream_tokens.rs`, `dto.rs` and `routes/playback.rs` repeat the literal. Define one `API_PREFIX` const next to `API_VERSION`, tie them with a test, and use it everywhere.
- **RUST-050** (`crates/plugin-host/src/runtime.rs`). `trap` reports a plugin as out of memory when the formatted wasmtime error merely contains the word "memory", which also matches guest bugs such as out-of-bounds access. Record the denial in the `ResourceLimiter` (`memory_growing`) and check that instead.
- **RUST-052** (`crates/api/src/state.rs`). Stream-token authentication builds a `CurrentUser` with `session_id: 0` as a sentinel, so any handler that later uses the session id would act on a session that does not exist. Make `session_id` an `Option<i64>` or use a separate extractor for stream routes.
- **RUST-053** (`crates/server/src/config.rs`). Folder settings differ in type: `transcoding.transcode_dir` is `Option<String>` while `plugins.directory` and `server.web_dir` are `Option<PathBuf>`, and each call site filters "empty means default" its own way. Use `Option<PathBuf>` for all with one shared helper.
- **RUST-054** (`crates/server/src/config.rs`). The `tests` module sits in the middle of `server/src/config.rs`, before `TranscodingSettings`, and `routes/playback.rs` has `mod subtitle_offset_tests` near the top of the file. Move both test modules to the end of their files.
- **RUST-055** (`crates/server/src/config.rs`). The `bind` doc comment contains `[::]:8420` and `public_url`'s a bare URL, which rustdoc flags (unresolved intra-doc link, bare URL); the text doubles as dashboard help so it can't just gain backticks. Allow the two rustdoc lints on `config.rs` with a comment, or strip Markdown for the schema.
- **RUST-056** (`plugin-api/wit/plugin.wit`). The header comment says a plugin targets the `plugin` world, but the world is named `truckbed-plugin`; `plugin` is an interface. Say "targets the `truckbed-plugin` world below".
- **RUST-057** (`plugin-api/sdk/src/lib.rs`). The WIT host interface has a `trace` log level and the host handles it, but the SDK's `log` module only offers `debug`, `info`, `warn` and `error`. Add `pub fn trace(message: &str)`.
- **RUST-059** (`crates/transcode/src/command.rs`). The doc comment on `MEDIA_TIME_OFFSET_MS` narrates how the bug showed up (renditions "then disagreed", hls.js and WebKit behaviour) instead of stating the invariant. Cut it to what the offset guarantees and why players tolerate it.

### Web UI logic (API hooks, player, platform, tooling)

**Smaller**
- **TS-007** (`apps/ui/src/api/connection.ts`). The `online` listener calls `probe()` even when a retry timer is pending; a failed probe then overwrites `timer` and the old chain keeps running, so each online/offline flap adds another `/health` polling loop. Clear the pending timer before probing.
- **TS-008** (`apps/ui/src/api/events.ts`). `debouncer` is a trailing debounce: each event resets the timer, so a long scan emitting `item_added` faster than 1.5 s never invalidates `["items"]` until it pauses, and its comment describes a throttle. Add a maximum wait and correct the comment.
- **TS-011** (`apps/ui/src/api/queries.ts`). Query keys are spread over `keys`, `accountKeys`, `pluginKeys`, `seriesPlaybackKeys` and inline literals, and some collide: `keys.search("quick")` equals the `quickSearch` prefix, `keys.audit` sits under `["settings"]`, disabled ids use `-1`. Use one factory, distinct segments and `skipToken`.
- **TS-012** (`apps/ui/src/api/queries.ts`). Binary uploads cast through `unknown` because the generated `BinaryBody` is `string` (`useSetAvatar`, and plugin install in `api/plugins.ts` with a different second cast), and `api/account.ts` passes WebAuthn credentials `as never`. Fix the schema types and share one binary-body helper.
- **TS-013** (`apps/ui/src/api/seriesPlayback.ts`). `useSaveSeriesTrackPreferences` takes `id: number | undefined` and asserts `id!`, so mutating while it is undefined PUTs to `/items/undefined/track-preferences`. Throw early or require a number; the `id!` + `enabled` queries here and in `useChildren`/`useInviteInfo` should use `skipToken`.
- **TS-014** (`apps/ui/src/player/hls.ts`). `attachHls` ends playback on every fatal hls.js error. Call `hls.recoverMediaError()` once (rate-limited) on a fatal media error, and retry a network error with `startLoad()`, before reporting the failure.
- **TS-015** (`apps/ui/src/player/web.ts`). `WebPlayer.destroy()` detaches listeners and hls.js but leaves `video.src` and the `<track>` elements in place, so a direct-play file can keep downloading. Remove the tracks, then `removeAttribute("src")` and `video.load()`; do the same in `load` when switching to hls.js.
- **TS-016** (`apps/ui/src/platform/capabilities.ts`). Media Source detection is written three times with different answers: `browserCapabilities`'s `MSE` ignores `ManagedMediaSource`, while `usesMse` and `prefersNativeHls` in `player/web.ts` include it, so probing and the engine can disagree. Export one helper from `platform/` and use it everywhere.
- **TS-017** (`apps/ui/src/lib/shortcuts.ts`). `isTyping` duplicates `isText` in `platform/index.ts` (same regex, same purpose). Implement `isTyping` as a null-safe wrapper over `isText`.
- **TS-018** (`apps/ui/src/lib/settingsSchema.ts`). The built-in Server pages are listed twice: `SERVER_PAGES` and the hard-coded array in `serverPages()` in `lib/settingsEntries.ts`. Derive `serverPages()` from `SERVER_PAGES`, and stop exporting the constant, which only its own file uses.
- **TS-020** (`apps/ui/src/lib/useBackToClose.ts`). `useBackToClose` and `useLeaveGuard` suppress `react-hooks/exhaustive-deps`, which makes React Compiler skip memoizing them. Read the location and state through `useEffectEvent` and remove the suppressions.
- **TS-021** (`apps/ui/src/api/events.ts`). `useLogStream` (`handlers` ref) and `useBackToClose` (`closeRef`) hand-roll the latest-callback-in-a-ref pattern with a dependency-less effect. Replace both with `useEffectEvent`, as `routes/Player.tsx` already does.
- **TS-022** (`apps/ui/src/lib/useBackToClose.ts`). Navigation guarding patches the router's navigator through `UNSAFE_NavigationContext` and reads React Router's private `history.state` shape (`usr.overlay` here, `idx` in `lib/spatialNav.ts`). Isolate these internals in one module that names the router version it was checked against.
- **TS-024** (`apps/ui/src/api/plugins.ts`). The exported type `PluginState` is never imported. Delete it, and consider an unused-export check in `dev/truckbed check`.
- **TS-026** (`apps/ui/src/i18n/en.ts`). Four i18n keys are never used: `palette.open` and `player.commentary` in `en.ts` (the UI uses `tech.commentary`), and `admin.plugins.installing` and `admin.plugins.newLabel` in `i18n/admin.ts`. Remove them and add an unused-key check.
- **TS-027** (`apps/ui/package.json`). `storybook` and `@storybook/react-vite` are installed, `tsconfig.json` includes `.storybook`, and `eslint.config.js` has stories and `storybook-static` entries, but there is no `.storybook` folder and no stories. Remove the dependencies and config until Storybook is set up.
- **TS-029** (`packages/api-client-ts/package.json`). The api-client package type-checks with `typescript` ^5.9 while `apps/ui` uses the TypeScript 6 alias (and the native 7 package), so two compiler majors check the same source. Use one TypeScript version for both, e.g. a pnpm catalog entry.
- **TS-030** (`apps/ui/eslint.config.js`). Only the non-type-aware `tseslint.configs.recommended` preset runs, so `no-floating-promises`, `no-misused-promises`, `no-unnecessary-condition` and similar never run. Enable `recommendedTypeChecked` with `projectService` for `src/**` and fix or disable what it reports.
- **TS-032** (`apps/ui/src/platform/bridge.ts`). The bridge docs say `MIN_BRIDGE_VERSION` stays one major behind `BRIDGE_VERSION`, but both are 1; `resolveBridge` accepts any newer major silently and checks only `version` and `name`, so a wrongly typed member fails at call time. Reword the docs and type-check optional members.
- **TS-033** (`apps/ui/src/api/client.ts`). `call()` turns every rejection of the request promise into a `network` `ApiError` and calls `reportUnreachable()`, so a malformed JSON body or a throwing middleware flips the app offline. Treat only fetch's `TypeError` as a network failure and rethrow or wrap the rest.
- **TS-034** (`apps/ui/src/api/queries.ts`). `useSetPlayed` is documented as optimistic but only patches the item-detail cache (through an ad-hoc inline type) with no rollback in `onError`; cards and grids change only after the refetch. Patch the list caches with typed `setQueriesData` and roll back, or narrow the comment.

**Polish**
- **TS-019** (`apps/ui/src/lib/settingsSchema.ts`). In `extraCategories`, `f.sectionTitle` is always a string, so the `?? humanize(f.category)` fallback is unreachable. Drop it, or decide which title is intended.
- **TS-025** (`packages/api-client-ts/src/index.ts`). `itemStreamUrl` and these aliases are unused (`Task`, `TaskPhase`, `ExternalSubtitle`, `PlaybackReason`, `PlayMode`, `Device`, `ServerInfo`, `ItemPage`, `ParentRef`, `DirectoryListing`, `CreateUserRequest`, `MediaFacts`, `FilterMatch`, `TruckBedClient`). Remove them or pick one alias convention.
- **TS-028** (`apps/ui/package.json`). `@types/babel__core` describes Babel 7, but the project installs `@babel/core` 8, which ships its own types, and nothing imports Babel types. Drop the dependency and confirm the type check still passes.
- **TS-035** (`apps/ui/src/api/playback.ts`). `sessionInfo` bypasses `call()` and turns both network and HTTP errors into `null`, unlike the rest of `src/api`, and never reports the server unreachable. Use `call()` and catch at the call site, or document why errors are ignored.
- **TS-036** (`apps/ui/src/api/live.ts`). `waitForRestart` throws a hard-coded English `Error`, and `useLogin` in `api/queries.ts` throws `new Error("unexpected sign-in answer")`; both bypass i18n and the `ApiError` shape. Throw `ApiError` with codes that `errorText` maps to translated strings.
- **TS-037** (`apps/ui/src/lib/format.ts`). `formatBytes`, `formatBitrate`, `formatNumber`, `formatDate` and `formatCalendarDate` build a new `Intl` formatter on every call, although grids call them per card. Cache formatters per locale and options, as `languageName` does for `Intl.DisplayNames`.
- **TS-038** (`apps/ui/src/lib/spatialNav.ts`). In `moveFocus`, the sort comparator for the entry pool calls `getBoundingClientRect` up to four times per comparison. Measure each element once, sort the measured pairs, then map back.
- **TS-039** (`apps/ui/src/lib/libraryView.ts`). `viewKey` serialises `v.sort`, `v.order` and `v.q` and then `libraryQueryParams(v)`, which already contains all three. Return `JSON.stringify(libraryQueryParams(v))`.
- **TS-040** (`apps/ui/src/lib/libraryView.ts`). `isGroup` casts `unknown` to `FilterGroup` and then uses `x!` non-null assertions after a `Boolean(x)` check. Narrow with a real guard (return false unless `typeof g === "object"` and `g !== null`) and a `Partial<FilterGroup>`, with no assertions.
- **TS-041** (`apps/ui/src/api/account.ts`). `useRefreshSecurity` is a one-line alias of the private `useSecurityChanged`: two names for one hook. Export a single hook under one name.
- **TS-042** (`apps/ui/src/App.tsx`). The query defaults restate `refetchOnWindowFocus: true`, which is TanStack's default, and `Boot` returns `null` while `me` loads, giving a blank screen. Drop the default and render `<Delayed><Centered /></Delayed>` while `me` is pending.

### Web UI screens (components, CSS, copy, accessibility)

**Fix first**
- **UI-063** (`apps/ui/src/lib/pressFeedback.ts`). Owner report from a phone: the touch ripple feels odd on the settings pages' buttons and rows. Not yet looked into: reproduce it on the settings lists first (the ripple's shape on full-width rows, its 80 ms wait, and whether it shows after the page has already changed are the places to start).

**Smaller**
- **UI-013** (`apps/ui/src/routes/Library.tsx`). User-facing text is hard-coded outside `src/i18n`: `resLabel` (twice in `Library`), `SDR`, `-bit`, `fps`, `kHz` in `TechDetails`, `-bit` in `ServerSettings`, `${levelHeight}p` in `Player`, `Browser` in `browserName()`, `@${u.username}` in `AdminUsers`, key names in `ShortcutSheet`. Add i18n keys.
- **UI-014** (`apps/ui/src/styles/base.css`). `base.css` calls `.visually-hidden` the one global utility class (citing DESIGN.md §15, though accessibility is §13), yet the `Button`, `Dialog`, `MediaCard` and `Home` CSS modules each define an identical `.srOnly`. Delete the copies, use `visually-hidden`, and fix the section reference.
- **UI-016** (`apps/ui/src/routes/Home.module.css`). The Home row skeleton `.skeletonCards` caps card width at a hard-coded `200px` where `Row.module.css` uses `var(--poster-max)`, so in 10-foot mode the skeleton cards are a different size from the real ones. Use `--poster-max`, ideally by reusing Row's class.
- **UI-017** (`apps/ui/src/routes/settings/Ops.module.css`). Many layout sizes are raw px rather than tokens, so they do not scale in 10-foot mode: `--measure-wide` (760px), `Item` poster/thumb widths, and widths in `FilterBuilder`, `ShortcutSheet`, `Security`, `ProblemsIndicator`, `Menu`, `Toast` and `CommandPalette`. Add tokens with TV overrides.
- **UI-018** (`apps/ui/src/routes/Library.tsx`). JS layout constants duplicate CSS values and can drift: `GAP`, `CAPTION` and `+ 8` in `Library.tsx`, `ROW_HEIGHT = 48` in `DataTable` (not scaled in TV mode), `ROW_WIDTH` in `Row.tsx` below the CSS maxima, and `width={200}` in `Search.tsx` even in TV mode. Measure the DOM or read tokens instead.
- **UI-019** (`apps/ui/src/routes/admin/Admin.module.css`). Unused CSS classes: `.panel` and `.fieldMeta` in `Admin.module.css`, `.libraries` in `Grid.module.css`, and `.empty` in `Settings.module.css`. Delete them and consider a check for unreferenced module classes.
- **UI-020** (`apps/ui/src/components/Menu.tsx`). Unused exports: `ContextMenu`, `ContextMenuItem` and `ContextMenuSeparator` in `Menu.tsx`, `NavTabs` in `Tabs.tsx`, the non-toggle branch of `Chip`, and the no-op `TooltipProvider` still wrapped around the app in `App.tsx`. Remove them.
- **UI-021** (`apps/ui/src/components/Tooltip.tsx`). `Tooltip`'s doc says `TooltipProvider` is mounted once in the app root, but that component is a no-op and `TooltipImpl` creates a Radix provider per tooltip, which makes `skipDelayDuration` useless. Delete `TooltipProvider`, fix the doc, and share one provider or drop the skip delay.
- **UI-023** (`apps/ui/src/routes/Player.tsx`). In `Player.tsx` the JSDoc for `PlayerSetup` ("Loads what the viewer chose for this series…") sits directly above `dpad`'s own JSDoc, so it documents nothing. Move it above `function PlayerSetup`.
- **UI-024** (`apps/ui/src/components/AppShell.tsx`). Component doc blocks sit above unrelated declarations: `AppShell`'s above `SIDEBAR_KEY`, and the same in `PlayerControls`, `SettingsForm`, `CommandPalette`, `States`, `DataTable`, `ProblemsIndicator`, `Logs` and `SettingsArea`. Move each directly above its function or make it a `//` file header.
- **UI-027** (`apps/ui/src/components/Dialog.tsx`). A `Dialog` without a `description` renders a hidden `D.Description` repeating the title, so screen readers announce the title twice. Render no description and pass `aria-describedby={undefined}` to the content instead.
- **UI-028** (`apps/ui/src/components/ChangePasswordDialog.tsx`). Dialog action rows are built three ways: the `footer` prop, `Dialog.module.css` `.actions` in the body (`PasswordConfirmDialog`, `Invites`, `TestEmail`), and `ProfileMenu.module.css` `.actions` borrowed by `ChangePasswordDialog`. Use `footer` everywhere and stop importing another component's CSS.
- **UI-029** (`apps/ui/src/components/SmartViewDialog.tsx`). `submit` in `SmartViewDialog` has no busy guard, so pressing Enter in the name field during a request submits again and can create duplicate smart views. Return early when `busy` is set.
- **UI-030** (`apps/ui/src/routes/Library.tsx`). `Library.tsx` returns `null` until libraries and preferences load, so the page is blank. The Playback, Subtitles and Display pages in `MySettings.tsx` show only a title while preferences load and never show a load error. Render a `Page` with a skeleton, and add `ErrorState` to the preference pages.
- **UI-031** (`apps/ui/src/routes/Item.tsx`). Error and not-found states returned without a `Page` (in `Item.tsx`, `Library.tsx` and `PageNotFound` in `App.tsx`) never set a page title, so the document title and top-bar crumbs keep the previous page's. Have `NotFound` and `ErrorState page` set a title, or wrap them in `Page`.
- **UI-032** (`apps/ui/src/routes/Player.tsx`). The player's failure overlay hand-rolls a Details toggle (`detailsToggle`) instead of using `Disclosure`, and the "can't play" message shows container and codec names in the main body rather than under Details. Use `Disclosure size="sm"` and move the codec line into it.
- **UI-033** (`apps/ui/src/routes/Player.tsx`). `Player.tsx` is about 1,000 lines and `PlayerView` holds session start, progress reports, stall watch, keys, subtitle timing and three menus in one component, with refs mirroring state. Split it into hooks and components and replace the mirrored refs with `useEffectEvent`.
- **UI-034** (`apps/ui/src/routes/settings/Settings.module.css`). The highlight flash on Settings `.setting` and Plugins `.row` transitions `background-color`, though DESIGN.md §4.7 allows animating only opacity and transform. Looping animations also use raw durations (0.8s, 0.9s, 1.6s, 2s). Fade a highlight layer's opacity and add duration tokens for loops.
- **UI-036** (`apps/ui/src/i18n/en.ts`). Copy uses different terms for one thing: "your server admin" vs "its owner"; "Converter speed" vs "Encoder speed"; "e.g." vs "For example"; "Loading" vs "Loading…". Pick one term per concept across `en.ts`, `account.ts` and `admin.ts`, and add a short glossary to DESIGN.md §14.
- **UI-037** (`apps/ui/src/i18n/en.ts`). DESIGN.md §14 says the app does not say "we" outside error messages, but `auth.emailNotVerified`, `me.notConfirmedHelp`, `signup.emailHelpRequired`, `signup.checkEmailBody` and `reset.forgotLead` do, and DESIGN.md §11 itself quotes "We sent a confirmation link…". Relax §14 or reword the copy.
- **UI-038** (`apps/ui/src/components/CommandPalette.tsx`). The command palette's "Refresh all metadata" action toasts `palette.scanQueued` ("Scan started"), while the same action elsewhere says `refresh.started`. Use `t("refresh.started")` for that action.
- **UI-039** (`apps/ui/src/i18n/en.ts`). The generic 5xx message `errors.server` tells every user to "check the server log", which only admins can read. Use a plain "Try again in a moment" message for everyone and keep the log hint for admins, chosen by role in `errorText`.
- **UI-040** (`apps/ui/src/routes/settings/MySettings.tsx`). Sign out is styled inconsistently: a ghost button on the Profile page, a plain item in `ProfileMenu` and the palette, and `danger` for per-device sign-out, while DESIGN.md §6.1 lists Sign out as a Danger action. Use `danger` everywhere, or amend §6.1 to cover only signing out other devices.
- **UI-041** (`apps/ui/src/components/Toggle.tsx`). `RadioGroup` option descriptions in `Toggle.tsx` are not linked to their radio, unlike `Switch` and `Checkbox`, so screen readers never read them with the option. Give the description an id and pass `aria-describedby` to `RG.Item`.
- **UI-042** (`apps/ui/src/components/Toast.tsx`). `toast()` keeps only the newest three toasts, silently dropping the oldest even when it carries an Undo action. Drop action-less toasts first, or queue the overflow until a slot frees.
- **UI-043** (`apps/ui/src/components/AppShell.tsx`). Some icon-only controls skip the `Tooltip` DESIGN.md §4.10 requires: `SessionsIndicator` and `ProblemsIndicator` use a native `title`, and Row's previous/next, Dialog's close and Toast's dismiss pass `tooltip={false}`. Wrap them in `Tooltip`, or write an exception into §4.10.
- **UI-044** (`apps/ui/src/routes/settings/Security.tsx`). Routes import from other routes: `Security`, `QuickConnect` and `Signup` take `browserName` from `routes/Login`, `ServerSettings` takes `TestEmailButton` from `routes/admin`, `ForcedSetup` takes Security's sections, `PluginDetail` uses `Settings.module.css`. Move these to `lib/` and `components/`.
- **UI-047** (`apps/ui/src/routes/settings/SettingsForm.tsx`). Enum settings in `SettingsForm` show the raw machine value as the option label (for example `vaapi`), and the generic form special-cases `f.key === "vaapi_device"`. Add option titles to the Rust settings schema and use them as labels; put the GPU picker behind a schema hint.
- **UI-048** (`apps/ui/src/routes/Search.tsx`). Some live regions mount together with their content, so screen readers may not announce them: the results count in `Search.tsx`, the "nothing matches" status in `CommandPalette`, and the partial-failure status in `BulkBar`. Keep each live container mounted and change only its text.
- **UI-049** (`apps/ui/src/components/DataTable.tsx`). `DataTable` uses `role="table"` although rows are focusable and carry `aria-selected`, which that role does not support. The column-resize slider declares `aria-valuemax={1200}` but nothing clamps to it. Use the grid pattern or drop `aria-selected`, and clamp the resize.
- **UI-050** (`apps/ui/src/components/PlayerControls.tsx`). In `handlePlayerKey`, M flips `player.muted` directly and Arrow Down lowers volume without muting, while the on-screen controls go through the `setMuted`/`setVolume` helpers. At volume 0, M unmutes but stays silent. Route the keys through the same helpers.
- **UI-052** (`apps/ui/src/routes/Login.tsx`). `Login.tsx` rebuilds the signed-out frame (main, card, logo, h1) that `AuthPage` gives every other signed-out page, so the two can drift. Render Login through `AuthPage`.
- **UI-053** (`apps/ui/src/routes/Libraries.tsx`). The phone Libraries tab's empty state always says "Ask your server admin to add a library", even to admins, and has no Add library button, unlike Home. Share one empty-libraries component between `Home` and `Libraries`.
- **UI-054** (`apps/ui/src/routes/Player.tsx`). The player screen has no heading: the title is a `<span className={s.title}>` and only the error and info overlays use `h2`. Make the title an `<h1>` with the same styling.
- **UI-055** (`apps/ui/src/styles/tokens.css`). `tokens.css` defines tokens DESIGN.md §4 does not list (`--tabbar-h`, `--avatar-lg`, `--page-gutter`, `--hairline`, `--focus-ring`, `--measure`, `--overlay-hover`, the scrims, `--fade-to-bg`, `--text-mono`, `--tracking-micro`), and `--z-behind: -1` contradicts §4.8. Add them to DESIGN.md.

**Polish**
- **UI-025** (`apps/ui/src/styles/tokens.css`). Comments cite wrong DESIGN.md sections: `tokens.css` says §4.11 for sizes (it is §4.9.1), `MediaCard` cites §10 for card keys, `PlayerControls` says "DESIGN.md loading rules" (§6.10), and `Login`, `AuthPage` and other signed-out pages cite §11 instead of §11.1. Fix the references.
- **UI-026** (`apps/ui/src/routes/settings/SettingsForm.tsx`). `SettingsForm.tsx` declares `isList` between import statements; `Dialog.tsx` imports from `./Button` twice and `Toggle.tsx` from `react` twice; parts of `PlayerControls.tsx` and `ServerSettings.tsx` are mis-indented. Tidy these and add a formatter plus a duplicate-import lint rule.
- **UI-035** (`apps/ui/src/components/DataTable.module.css`). `DataTable.module.css` uses `border-bottom: 1px solid var(--border)` on `.header` and `.bodyRow`, where the rest of the UI uses `var(--hairline)`. Use `border-bottom: var(--hairline) solid var(--border)`.
- **UI-045** (`apps/ui/src/routes/settings/ServerPage.tsx`). `ServerPage` and `MyPage` (in `MySettings.tsx`) are pass-through wrappers around `Page` that add nothing. Use `Page` directly and delete them.
- **UI-046** (`apps/ui/src/routes/settings/MySettings.tsx`). The display-name input in `MySettings.tsx` has `maxLength={128}`, but validation rejects more than 64 characters, so users can type a value that then fails. Set `maxLength={64}`.
- **UI-051** (`apps/ui/src/routes/Library.tsx`). The list view's Codec column in `Library.tsx` prints the raw codec id (`hevc`), while the filter chips and `TechDetails` show `codecName()` ("HEVC"). Render `codecName(r.media.videoCodec)`.
- **UI-057** (`apps/ui/src/components/PlayerControls.tsx`). Class names are joined with template strings instead of `cx()` in `PlayerControls`, `AuthPage`, `SettingsArea`, `Setup`, `ForcedSetup` and `PluginDetail`. Use `cx()` as the rest of the UI does.
- **UI-058** (`apps/ui/src/components/Button.module.css`). `.dangerSolid` in `Button.module.css` uses `--on-accent` for its text and has no hover state, unlike every other variant; the module also mixes kebab-case `icon-sm`/`icon-md`/`icon-lg` with camelCase names. Add an `--on-danger` token and a hover rule, and rename the icon classes.
- **UI-059** (`apps/ui/src/components/Badge.tsx`). Every `Chip` caller passes `onPressedChange`, so the non-interactive branch in `Badge.tsx` that returns a plain `<span>` is dead. Remove it and make `onPressedChange` required.
- **UI-060** (`apps/ui/src/components/Field.tsx`). The `Field` doc comment says errors are shown in `--danger`, but `Field.module.css` uses `--danger-text`, which is what DESIGN.md requires for text. Change the comment to `--danger-text`.

### Tests, build and CI

**Smaller**
- **TB-042** (`apps/ui/tests/pixels.spec.ts`). "pixels: player chrome, paused" masks the `<video>`, which fills the player, so every tier's `player-paused` baseline is one flat mask colour and the test can't fail on a change to the controls. Mask nothing behind the controls (a paused, blank picture is the same every run) or compare the top bar and the controls as element screenshots.
- **TB-006** (`crates/plugin-host/tests/examples.rs`). The same polling helper exists as `until` in `examples.rs` and `eventually` in `host.rs`, with inline copies in `crates/api/tests`; the `TRUCKBED_TEST_PLUGINS` loader is also written three times (`plugin`, `probe` twice). Keep one of each per test crate in a shared module.
- **TB-007** (`crates/plugin-host/tests/host.rs`). Two tests assert that nothing happened after a fixed 200 ms sleep: "nothing is delivered while disabled" in `host.rs` and the no-third-webhook check in `examples.rs`. Publish a later event the plugin does handle, wait for it, then assert the ignored one left no trace.
- **TB-008** (`crates/transcode/tests/ffmpeg.rs`). In `vaapi_transcodes_on_the_gpu` the comment "Segments start with a keyframe exactly on the boundary" sits above a line that only checks the init segment parses to a non-empty track list. Assert the keyframe property or reword the comment.
- **TB-010** (`crates/transcode/tests/ffmpeg.rs`). The real-ffmpeg tests hard-code the sample clip's timing (a seek to 12 s, captions up to 17 s), but `TRUCKBED_DEV_MEDIA_SECONDS` can shorten the clips, which then fail with an opaque segment error. Assert a minimum probed duration with a message naming `gen-media.sh`.
- **TB-016** (`crates/api/tests/flows.rs`). Several API flow tests are scenario scripts of 150 to 500 lines (`hls_playback_end_to_end`, `devices_logs_problems_bulk_and_live_events`, `libraries_browse_stream_and_watch_state`), so the first failed assertion hides everything after it. Split them into focused tests sharing a setup helper.
- **TB-018** (`apps/ui/playwright.config.ts`). The Playwright config has no `forbidOnly`, so a stray `test.only` silently narrows the CI run, and `eslint.config.js` has no `eslint-plugin-playwright` rules for `tests/**`. Add `forbidOnly: !!process.env.CI` and the plugin's recommended config.
- **TB-020** (`apps/ui/tests/ui.spec.ts`). `signIn` is written separately in ten spec files under `apps/ui/tests` (plus `signInFresh`, `signInAs`, `signInWithApi`), and `audit`/`trackErrors`, `setUp` and `openPlayer` are each written twice. Move them into a shared fixtures module, as `wait.ts` and `axe.ts` already do for their helpers.
- **TB-021** (`apps/ui/tests/player-logic.spec.ts`). Tier-specific specs run under all four Playwright projects and skip at runtime (`player`, `abr-switch`, `dpad`, `perf`, `touch` and others), and `player-logic.spec.ts` is pure unit testing inside the e2e harness. Route specs with per-project `testMatch`; run pure logic outside Playwright.
- **TB-023** (`dev/scripts/check.sh`). `check.sh` never runs `pnpm install`; its UI steps only work because `codegen.sh` installs first. The UI is also type-checked twice: `pnpm -r typecheck`, then the `build` script's `tsc --noEmit`. Install explicitly before the UI step and make `build` run `vite build` only.
- **TB-024** (`dev/scripts/check.sh`). Three scripts decide differently whether the sample media is current: `check.sh` looks for the subtitle clip and `many/`, `ui-e2e.sh` only `many/`, `dev/hwtest` only the subtitle clip. Have `gen-media.sh` write a version stamp that all three compare.
- **TB-026** (`apps/ui/scripts/check-budget.mjs`). `check-budget.mjs` builds the dist path from `new URL("../dist/", import.meta.url).pathname`, which is percent-encoded and wrong on Windows, so it fails for checkouts in paths with spaces. Use `fileURLToPath`.
- **TB-027** (`apps/ui/scripts/check-budget.mjs`). The header of `check-budget.mjs` still calls the account JS class "PROPOSED, pending a decision" although the script reports it like the others; settle the open question in `docs/roadmap.md` and drop the wording. The Chromium 85 guard comment also has one overlong first line.
- **TB-028** (`apps/ui/package.json`). `storybook` and `@storybook/react-vite` are dev dependencies of the UI, but there is no `.storybook` folder and no stories; `eslint.config.js` and `tsconfig.json` still name `.storybook`. Remove the two packages and those references until stories exist.
- **TB-035** (`.github/workflows/ci.yml`). CI's `concurrency` sets `cancel-in-progress: true` for every event, so a second push to `main` cancels the first commit's run and that commit is never checked. Cancel only for pull requests: `cancel-in-progress: ${{ github.event_name == 'pull_request' }}`.
- **TB-036** (`.github/workflows/ci.yml`). The `image` job builds its tags by hand from `github.ref_name` (a branch with `/` gives an invalid tag) and sets no version/revision labels, SBOM, provenance or signature; there is no release workflow. Use `docker/metadata-action`, turn on provenance and SBOM, and add a release workflow.
- **TB-037** (`docker/Dockerfile`). The server stage of `docker/Dockerfile` copies `crates` and then runs `cargo build` with no cache mounts, so any source change recompiles every dependency, under emulation for arm64. Add `--mount=type=cache` for the cargo registry and `target`, or cross-compile arm64.
- **TB-038** (`dev/truckbed`). Base images are pinned by version and updated by Dependabot, but `dev/truckbed` never checks that the local `truckbed-dev:latest` image matches `dev/Dockerfile`, so an old local image can drift from CI's. Label the image with the Dockerfile's hash and warn on a mismatch.

**Polish**
- **TB-009** (`crates/transcode/tests/ffmpeg.rs`). Three test functions in `ffmpeg.rs` start right after the previous function's closing brace with no blank line (the ABR-on-remux test, the one after the external-subtitle test, and the failing-GPU test). Add the blank lines.
- **TB-014** (`crates/auth/src/mail.rs`). The test `sends_over_real_smtp` talks to the in-process `fake_smtp()` listener, not a real server. Rename it, e.g. `sends_over_smtp_to_a_fake_server`.
- **TB-025** (`dev/hwtest`). `dev/hwtest` splices `$device` inside single quotes into a double-quoted `sh -c` program, so a device path containing a quote breaks the script. Pass it as a positional argument or environment variable instead.
- **TB-029** (`dev/scripts/make-pgs.py`). `display_set` in `make-pgs.py` unpacks `obj` twice, the first time into `w`, `h` and a discard it never uses there. Unpack once, or use `x, y = obj[:2]` in the first branch.
- **TB-040** (`docker/entrypoint.sh`). `entrypoint.sh` refuses `PUID=0` but accepts `PGID=0`, which gives the server the root group's file access. Refuse (or warn about) `PGID=0` the same way.
- **TB-041** (`Cargo.toml`). `[workspace.package]` in `Cargo.toml` has licence and repository but no homepage, readme or authors, and the root `package.json` has no description or repository. Add them (crates inherit from the workspace) for SBOM and registry tooling.

**Tooling to consider**
- An unused-code check in `dev/truckbed check` (knip for the UI, cargo-machete for crate dependencies), so dead exports and dependencies fail the check instead of waiting for a review.

### Documentation

**Smaller**
- **DOC-004** (`README.md`). README.md has no CI or licence badges under the tagline, and the repo has no CHANGELOG.md. Add the badges, and start a changelog (Keep a Changelog format) at the first tagged release.
- **DOC-007** (`README.md`). The README's `docker build` command uses `--network host` with no explanation; docker/Dockerfile's own header builds without it. Drop the flag, or add a note that it is only needed when apt downloads stall on Docker's build network.
- **DOC-015** (`docs/plugins.md`). The States table in docs/plugins.md lists Off, On, Needs approval and Needs settings, but the dashboard also shows "Stopped after crashing" (turned off after three crashes in a row). Add a row for it that says turning the plugin on again retries.
- **DOC-017** (`docs/settings.md`). docs/settings.md has no entry for several technical settings: transcoding.vaapi_device, transcode_dir and the transcode limits, and library.scan_interval_minutes and watch_files. Add short sections (multi-GPU hosts, cache sizing, NFS/SMB) and x-docs links in crates/server/src/config.rs.
- **DOC-020** (`AGENTS.md`). AGENTS.md, which the README presents as working rules for contributors, still has a "Dev server for owner checks" bullet under Conventions that only applies in the maintainer's environment. Move it to a clearly labelled maintainer-only section or reword it for any contributor.
- **DOC-044** (`DESIGN.md`). DESIGN.md §11 lists the settings pages twice and the lists disagree: the first bullet gives Server "plugins/integrations" but no General or Activity, and My settings without Security; the "Server pages" bullet omits Plugins. Keep one canonical page list and refer to it.
- **DOC-045** (`DESIGN.md`). Spelling is mixed across the docs: DESIGN.md uses both color/colour, behavior/behaviour and center/centre, and README.md says "licence" in the text under a "License" heading. Pick US or British English for docs and UI copy and enforce it with a spell checker.
- **DOC-046** (`DESIGN.md`). DESIGN.md addresses AI agents in §0, §17 and §20, cites internal stage codes in §12.4 and §20, and describes unbuilt features as present: thumbnail preview, skip intro, the Downloads tab, Add to collection and Delete. Address contributors, name features, and mark those planned.
- **DOC-049** (`apps/ui/public/licenses/OFL-atkinson-hyperlegible-next.txt`). The first line of both bundled font licence files (OFL-atkinson-hyperlegible-next.txt and OFL-jetbrains-mono.txt in apps/ui/public/licenses) runs two copyright notices and a font file name together. Replace each file with the upstream OFL.txt, which has one copyright line.
- **DOC-053** (`README.md`). README.md's Development section doesn't say `dev/truckbed ui` must run before `dev/truckbed server` has a UI to serve, or how to run one Playwright spec (E2E_PW_ARGS, set inside the container). The usage message printed by dev/truckbed also omits ui-e2e. Add all three.

**Polish**
- **DOC-047** (`DESIGN.md`). DESIGN.md §18 states "Styling via tokens only" in a later bullet although the Styling bullet above already says "using tokens only". Merge the lint rules (stylelint, ESLint) into the Styling bullet and delete the repeat.
- **DOC-048** (`DESIGN.md`). The first three rows of DESIGN.md's §20 decision log have no version number while every later row starts with one (v0.2 onwards), and one records a SvelteKit choice reversed the same day. Prefix them with their version (v0.1) or merge them into one row.
- **DOC-050** (`plugin-api/README.md`). plugin-api/README.md says the folder is MIT OR Apache-2.0 but not how contributions to it are licensed; CONTRIBUTING.md covers that only in general terms. Add the standard sentence that contributions to plugin-api/ are dual licensed as above, or link to CONTRIBUTING.md's Licence section.
- **DOC-052** (`IDEA.md`). IDEA.md, the original brief, still sits at the repo root beside README.md and still positions the project as "similar to Jellyfin". Move it under docs/ (updating the links in README.md, AGENTS.md and docs/architecture.md) so the root holds only the current entry-point files.

### Not reviewed yet

The review read some parts only in passing, or not at all:
- **Server:** the request and response types (`crates/api/src/dto.rs`), the security, invites, series, smart-view and email routes, the playback decision, ladder, HLS and MP4 code in `crates/transcode`, the TMDB, NFO and local-artwork code in `crates/metadata`, several `crates/db` modules, and `crates/plugin-host/src/settings.rs`.
- **Plugins:** the example plugins and the test plugin in `plugin-api/` weren't read.
- **Unit tests:** the test modules inside the crates were only sampled.
- **Web UI:** the admin libraries, invites, test email, folder picker, plugin and Activity pages, the sign-up, password and setup flows, Security, and the filter builder were read quickly, without running the app.
- **Windows:** the CI job that lints and tests on Windows hasn't run since it started covering every push.
