# Decisions

Decisions that are already made, so code and reviews don't relitigate them. Each entry gives the current state: where a later decision amended an earlier one, they're merged. Decisions that no longer hold are listed under [Superseded](#superseded).

Entries are grouped by topic. The date is when the decision was made or last amended. To change a decision, edit its entry (and every doc that states the old behavior) in the same commit as the code.

For how the pieces fit together, see [`architecture.md`](architecture.md); for status and what's next, [`roadmap.md`](roadmap.md).

## Project and license

### License

*2026-11-29, amended 2026-12-02*

- **Decision:** the server and UI are GPL-3.0-or-later. The plugin interface and SDK (`plugin-api/`) are MIT OR Apache-2.0.
- **Why:** plugins can then use any license. They are separate WebAssembly components that talk to the server only through the WIT interface, never linked into it.

### Ground-up design and clean room

*2026-11-29*

- **Decision:** the native API is designed fresh. Jellyfin compatibility, if it happens, is a separate, optional translation layer *(planned, late)*, off by default; the core never bends to fit it.
- **Clean-room rules:** no Jellyfin (or Emby/Plex) source is copied, translated or consulted for implementation. A compat layer would be written only from Jellyfin's published API spec and observed client traffic.
- **Naming:** "Jellyfin" is used only descriptively ("works with Jellyfin clients"), never in product names or branding.

### Project name

*2026-11-30, amended 2026-12-03*

- **Decision:** the project is called **TruckBed**. Identifiers follow it: `truckbed-*` crates, `@truckbed/*` packages, `TRUCKBED_*`/`TRUCKBED__*` env vars, the `truckbed_session` cookie, `dev/truckbed`.
- **Why:** a search of the US, EU and UK trademark registers, app stores, package registries and domains found no mark or project using the name for media software. The two earlier names both failed that search: other film and media software already used them, some of it registered.
- **Limits:** the search was a screening, not a legal clearance. An unrelated construction app uses the same word.

### Scope: movies and TV first

*2026-11-29*

- **Decision:** v1 covers movies and TV. Music and books come after v1, but the design leaves room for them.
- **Consequences:** the schema uses a generic `items` table (`kind`, `parent_id`) plus kind-specific detail tables, so new kinds need no migration of existing data. Provider, scanner and UI interfaces take a media kind rather than assuming video. Nothing music- or book-specific is built before v1.

### Repository boundaries

*2026-12-02*

- **Decision:** this repo holds the server, `apps/ui`, the generated clients and the thin shells (Tauri, webOS, Tizen, Android TV, mobile): everything that shares the UI or builds against the same contract.
- **Consequences:** clients that share only the HTTP API (tvOS, Roku, a fully native phone app if ever needed) live in their own repos and consume the published `openapi.json` like any third-party client. Their toolchains stay out of `dev/truckbed`.

### Decisions for going public

*2026-12-03*

- **Git history** holds no private details either: before the repository went public, the old planning notes, commit messages and screenshots that named the maintainer's machines, hardware or schedule were reworded or replaced. The code in every commit is unchanged.
- **Spikes:** none is on `main`. The mobile and UI-stack spikes are in the git tag `archive/spikes`, the desktop playback spike in `archive/desktop-spike`; their verdicts are recorded here. The desktop one is checked out from its tag when a WebKitGTK re-check is due.
- **The planning log** was split into [`architecture.md`](architecture.md), this file and [`roadmap.md`](roadmap.md). The full work log is kept in the git tag `archive/plan-worklog`, not on `main`.
- **Bundled TMDB key**, **trusted proxies** and **server event keys:** see their own entries below.
- **Contributions** need nothing signed: opening a pull request licenses the change under the license of the part it touches (GPL-3.0-or-later; MIT OR Apache-2.0 in `plugin-api/`). A pull request needs no issue or discussion first, for fixes and features alike: the project is too young for that much process. AI-assisted contributions are welcome when reviewed by their author and disclosed ([`CONTRIBUTING.md`](../CONTRIBUTING.md)).
- **Community:** the Contributor Covenant 2.1 is the code of conduct. Questions go to GitHub Discussions, bugs and feature requests to Issues. Security and conduct reports go through GitHub's private report form, so no email address is published.

## Server

### Linux and Docker first

*2026-11-29*

- **Decision:** Linux (x86_64 and aarch64) and the OCI image are the primary targets. Windows x86_64 is secondary but supported: it must build and pass its tests, with no Windows-only features.
- **Consequences:** Unix-only code is wrapped in `#[cfg(unix)]` with a Windows fallback.

### Default port 8420

*2026-11-29*

- **Decision:** the server listens on 8420 by default.
- **Why:** Jellyfin uses 8096, so both can run side by side while people compare them.

### Bundled TMDB key

*2026-11-29, amended 2026-12-02 and 2026-12-03*

- **Decision:** TMDB is the default metadata source, using a project API key committed in `crates/metadata/src/lib.rs`, so every build works out of the box. Local NFO and sidecar files always win over it.
- **Why committed:** TMDB's API terms have no confidentiality clause, and TMDB staff call it the publisher's choice (<https://www.themoviedb.org/talk/58ff62be925141080b0094f9>). Any shipped binary contains the key anyway.
- **Consequences:** abuse could get the key blocked. `TRUCKBED_TMDB_API_KEY` at build time replaces it (forks), and an owner's own key in settings wins over both. TMDB's terms require its logo and notice in the app (About), not only in the README. The e2e harness runs with `metadata.tmdb_enabled = false`, so CI never calls TMDB.

### Trusted proxies default to loopback

*2026-12-03*

- **Decision:** `server.trusted_proxies` defaults to loopback only (`127.0.0.0/8`, `::1`). `docs/settings.md` explains how to add a reverse proxy's address.
- **Why:** trusting every private network let any LAN client spoof its IP past the per-IP sign-in throttle.

### Server event keys are camelCase

*2026-12-03*

- **Decision:** server events use camelCase keys, like the rest of the API.
- **Why:** plugins depend on them, so the change has to land before anyone builds on the current keys. Server, UI (`apps/ui/src/api/events.ts`), `docs/plugins.md`, the example plugins and the test probe change in one commit.
- **Scope:** an event's `type` (`item_added`) stays `snake_case`, like other enum values in the API. The `item`, `user` and `library` objects in a plugin's event payload use camelCase keys too.

### Response headers and compression

*2026-12-03*

- **Decision:** every response carries `X-Content-Type-Options: nosniff`, `Content-Security-Policy: frame-ancestors 'self'` with `X-Frame-Options: SAMEORIGIN`, and `Referrer-Policy: same-origin`. Only text-like responses are compressed (an allow-list of types in `crates/server/src/lib.rs`).
- **Why:** other sites can't frame the dashboard or the quick-connect approval, and uploaded or scanned files are never sniffed into something else. Compressing video burned CPU and removed `Content-Length` and range support.
- **Embedding:** dashboards that frame their apps are allowed per site with `server.frame_ancestors` (default none). `X-Frame-Options` is left out when sites are listed, because it can't name them. The sign-in cookie stays `SameSite=Lax`, so sign-in inside a frame works only on the same site.
- A full Content-Security-Policy for the UI *(planned)*.

### Sign-in throttling

*2026-12-03*

- **Decision:** failed sign-ins are counted per typed name, per client address and per account. Past the limit for a name or an address the answer is 429. Past the limit for an account (its username and email address count together) every attempt gets the same 401 as a wrong password, the right password included.
- **Why:** a 429 for the account would tell an attacker which email address belongs to which username.
- **Consequences:** someone whose account is being guessed at sees "wrong password" for up to a minute.
- **An attempt is counted before the password is checked,** and given back when the password was right. Attempts sent at the same moment can't all pass the check first. One that the attempts still being checked could push past the limit waits for them, so people who sign in at the same moment with the right password all get in.
- **Password hashing runs a few at a time:** as many as the machine has processor cores, and the rest wait their turn. Each hash takes 19 MiB, and sign-in needs no account.

### A saved setting can't stop the server from starting

*2026-12-24*

- **Decision:** the conversion folder and the log level are checked when they are saved: the folder can be created and written, the log filter parses and a word on its own in it is a level. A save must also leave a file that loads without the environment variables set at the time. If one of them is still wrong at startup (the file was edited by hand, a disk is gone), startup doesn't end: the server starts with that setting's default, and the dashboard's problems list names the setting.
- **Why:** a mistyped conversion folder or log level ended startup. In a container that is a restart loop which only a hand edit of `truckbed.toml` ends.
- **Not covered:** the address to listen on, the folders given on the command line or by environment variable, and `RUST_LOG` (a filter that doesn't parse falls back to `info` with a warning in the log only). Whoever sets those reads the log. A value in `truckbed.toml` that fails its setting's own validation still ends startup with a message that names it; the dashboard can't save one.
- **A key the server doesn't know doesn't stop it**: a key in `truckbed.toml`, or a `TRUCKBED__SECTION__KEY` variable, that names no setting of its section is left out, with a warning in the log and an entry in the dashboard's problems list that name the key and where it is set. The next save of that section drops it from the file. A setting removed in a later version so can't stop a server that still has it saved; a mistyped key no longer stops startup either, and shows up in the same two places. An API request or an imported settings file with an unknown key is still refused.

### Notifications are built in

*2026-12-06, destinations and events 2026-12-07*

- **Decision:** notifications are part of the server, with their own page (Server → Notifications, the `notifications` settings area). They need no plugin.
- **Rejected:** shipping them as bundled plugins on the event hooks, and a core system that plugins add destinations to.
- **A saved secret goes only where it was entered for:** changing an ntfy destination's server asks for its access token again. The same for the email settings' password when the mail server's address, port or connection security changes. A password an environment variable sets has to be typed as it is set there; it is compared and never saved.
- **Destinations:** up to 50 named destinations, each with its own list of events and an on/off switch. Kinds: Discord (webhook), ntfy, Telegram (bot), email (the server's SMTP setup) and a generic webhook (JSON `POST`). Each has a Send test button.
- **Rejected:** one destination per kind with one shared list of events. Playback to one place and problems to another needs a list per destination.
- **Events that can notify:** playback started, playback stopped, titles added to a library (one notification per scan, not one per file), a sign-up, an invite used, a sign-in lockout, a failed scan, a failed transcode, and a plugin stopped after crashing.
- **Storage:** destinations are rows in the database, not settings. A destination's secret (webhook URL, bot token, ntfy token) is write-only in the API, like a secret setting.
- **Delivery** never holds up what caused it: notifications go through a bounded queue with a few retries, and a destination that keeps failing shows as a problem. A notification's text is made before it is queued, with the names looked up then.
- **Consequences:** the webhook plugin stays as an example. Every event a notification needs is a server event, so plugins get it too. The texts are server English, like the setting descriptions.

### Local and remote networks

*2026-12-06, limits 2026-12-07*

- **Decision:** `server.local_networks`, a list of address ranges, decides which streams are remote. Default: the private IPv4 ranges, loopback, link-local and IPv6 unique-local. It applies when saved.
- **Not in the default:** `100.64.0.0/10`. Carriers use it as well as overlay VPNs, so an owner whose VPN uses it adds it.
- **A playback is local or remote for its whole life**, by the address it started from. A playback whose address isn't known is remote. A change of quality, audio or subtitles keeps what the playback was.
- **Remote stream count:** a role says how many remote playbacks one of its accounts may run at once (0 for no limit; the Admin role has none). One more is refused with 429 `remote_stream_limit`. A stream that replaces the caller's own (`replacesSession`) doesn't count twice.
- **Remote bitrate limit:** `playback.remote_max_bitrate_mbps`, 0 for none. It caps what a remote client may be sent, like the client's own limit: a file above it is converted, and an adaptive stream offers no rendition above it.
- **Total rate:** `playback.remote_total_bitrate_mbps` holds what all remote playbacks are sent together *(planned, [decision](#a-total-rate-for-remote-streams))*.
- **Rejected:** fixed private ranges (a VPN or a routed network couldn't be counted as local), limits on every stream alike, and a bitrate limit per role.
- **Consequences:** the client's address comes from the same trusted-proxy handling as the sign-in throttle. The count is checked and taken in one step, like the transcode slots.

### A total rate for remote streams

*2026-12-25*

- **Decision** *(planned)*: `playback.remote_total_bitrate_mbps` is the most video the server sends to all [remote](#local-and-remote-networks) playbacks together, a rate the owner sets. 0 is no limit. It applies when saved.
- **A meter holds it** *(planned)*: the bytes of video segments, and of files played as they are, pass one meter at that rate on their way to remote playbacks. Playlists, subtitles, artwork, the API and local playbacks don't.
- **Each playback has a meter of its own** *(planned)* at twice its bitrate, with ten seconds' worth let through at once. A start or a seek isn't slowed, and one client can't take the whole total by fetching a file as fast as the line allows.
- **Viewers meet a slower connection, not a message** *(planned)*: every remote stream slows alike. Auto steps down, a fixed quality buffers, and a file played as it is moves to a stream with lower qualities, [as on any slow link](#quality-switching-works-like-youtubes).
- **A start is refused when one more stream wouldn't get a watchable share** *(planned)*: the total gives one place per 2.5 Mbit/s (enough for 480p). With none left the answer is 503 `remote_rate_limit` with `Retry-After`, and the player says so and offers Try again.
- **Counted and taken in one step** *(planned)*, together with the account's own remote place. A stream that replaces the caller's own doesn't count twice, and a paused playback keeps its place.
- **Why:** the limit per stream and the count per account don't bound what a server sends in all. An owner with a small uplink, or a line shared with other services, needs the sum held.
- **Rejected:** adding up declared bitrates without a meter (a client that fetches files directly isn't held); a lower ceiling for each later stream (latecomers keep it after the server empties); a queue; shaping outside the server (the API slows too, and nobody is told).
- **Consequences** *(planned)*: the 2.5 Mbit/s per place is a constant, not a setting. With the setting at 0 nothing is metered and no place is counted.

### Branding

*2026-12-07*

- **Decision:** the app shell, the signed-out pages and the browser tab show `server.name`. An uploaded logo replaces TruckBed's mark in the same places. The About page keeps TruckBed's name and notices, and first-run setup keeps TruckBed's name.
- **The logo** is a PNG, JPEG or WebP file of at most 1 MiB, uploaded on Server → Appearance (the `appearance` settings area). It is checked by its content and kept in the data folder as a PNG of at most 1024 × 256. Anyone can fetch it, since the sign-in page shows it.
- **Not offered:** SVG logos (a file anyone can fetch from the server's own address must not be able to carry scripts), a logo per theme, and replacing the favicon or the installed app's icon.
- **Consequences:** `GET /system/info` says whether there is a logo. Open signed-in clients pick up a new one without a reload; the sign-in page shows it at its next load. A new `server.name` needs a restart.

### Watch history and statistics

*2026-12-06*

- **Who sees it:** accounts with `manage_users` see every user's history and statistics, on Server → Statistics. A user sees their own in My settings → History.
- **Clearing a user's watch history** removes the history and resets watched marks and resume positions. The user can do it for themselves, an account with `manage_users` for anyone whose role holds no permission theirs lacks.
- **Rejected:** clearing only the history log, and asking each time which of the two to clear.
- **What becomes an entry:** a playback with at least `playback.history_min_seconds` (default 60) of playing time. A change of quality, audio or subtitles stays one entry. It is written once the playing time reaches the threshold, again at most once a minute while the playback runs, and when the playback ends, a graceful shutdown included.
- **Kept until cleared.** There is no retention setting. An entry outlives its title: it keeps the title's name when the title leaves the library.
- **Removing one entry** also resets that title's watched mark and resume position, like clearing everything does for every title. Open clients hear of it as `item_played`.
- **Most played:** the top 10 movies and the top 10 series, ranked by number of entries, over 7, 30 or 90 days or all time. A series counts its episodes' entries. Only accounts with `manage_users` see it, on Server → Statistics.
- **Rejected:** ranking by different viewers or by time watched; a "Most played" row on Home; a retention period.

### Messages to players

*2026-12-07*

- **Decision:** an account with `manage_users` sends a text message (1 to 500 characters) to one playback (from its Activity row) or to everyone watching. The player shows it over the picture and keeps playing.
- **Who may:** the rule Stop follows: `manage_users` reaches anyone's playback, whatever their role holds.
- **Messages reach the player in its progress answer.** They are kept with the playback (the newest five), so a change of stream doesn't lose one; an event to the viewer (`playback_message`, without the text) makes the player report at once.
- **Stop takes an optional message.** The viewer of a stopped playback sees it with the "stopped" notice.
- **Paused too long:** `playback.paused_timeout_minutes` (default 0, off) ends a playback paused for longer, and the player says why.
- **Only that setting ends a paused playback** whose player is still open. A paused converted stream stops its encoder when nothing asks for segments, but keeps its place in Activity and its conversion slot. Playing again starts an encoder where the viewer is.
- **The shutdown text** is the setting `playback.shutdown_message`; empty, players get a standard sentence.
- **Shutdown message:** when the server stops or restarts it tells every player, with the owner's text if one is set. The server doesn't wait for it to be read; the message stays on the player until the server answers again.
- **Rejected:** messages to accounts that aren't playing anything; a wait before shutdown, configurable or fixed.

### Playlists

*2026-12-07*

- **Decision:** a playlist is private to the account that made it. It holds movies and episodes in an order the owner sets; adding a series or a season adds its episodes in order. A title is in a playlist once.
- **Rejected for now:** a per-playlist "visible to everyone" switch, sharing with chosen users, shuffle and repeat.
- **Playing** a playlist starts at the chosen entry and carries on down the list: the player holds the queue, and the queue's next entry wins over a series' next episode.
- **A role's Playlists switch** (on by default, existing roles included) hides them and makes the routes answer 403. Turning it off deletes nothing.
- **Consequences:** an entry goes when its title leaves the library. An entry whose title is [missing from disk](#a-scan-never-deletes-at-once), or in a library the account can't see, is hidden, not removed. An account keeps at most 500 playlists and a playlist at most 5000 entries, each cap enforced in one statement or one transaction.
- The add-to menu and the reordering are shared components, for collections *(planned)* to use.

### System metrics

*2026-12-07*

- **Decision:** the server samples CPU, memory, GPU and bandwidth use every 10 seconds and keeps them `metrics.retention_days` (default 30). Server → Metrics (the `metrics` settings area) graphs them over the last hour, day, week or 30 days.
- **The graphs move to Activity** *(planned)*: Server → Activity shows them as a section beside the playbacks that explain them, with the `[metrics]` settings under them. The Metrics page goes.
- **Who sees them** *(planned)*: who holds the `metrics` area. Activity opens for who manages libraries or users or holds that area, and each section shows for its own permission.
- **What is measured:** CPU and memory as the server's environment reports them (in a container, the container's view and its memory limit). Bandwidth is the bytes the server itself sent and received over HTTP, counted as they flow, not a network interface's counters.
- **GPU:** AMD from the kernel's sysfs files, NVIDIA through NVML when the container runtime provides it. Intel *(planned)*. With no readable card the GPU graphs aren't shown.
- **Storage:** samples are rows in the database, written in batches. Samples older than a day are averaged into 5-minute points, so the full retention stays small. `GET /system/metrics` answers with at most about 360 points for a range.
- **Consequences:** the `[metrics]` settings (`enabled`, `retention_days` 1–365) apply after a restart. NVML is loaded with `nvml-wrapper` when the server starts, so the server builds and runs without NVIDIA's libraries. Processor and memory come from Linux's files only; other systems report them as not measured.
- **Rejected:** 7 days of retention, 30-second samples, and a charting library (the graphs are the UI's own SVG, for the size budget and Chromium 85).

### Library sorting, grouping and Continue watching

*2026-12-07*

- **Sort by resolution** is a file detail, refused for roles that hide those, like sort by size. A title sorts by the largest picture among its files (its best version): the class (SD, 720p, 1080p, 4K, as the resolution filter counts them), then the width, then the height.
- A series sorts by its highest-resolution episode. A title with no file, or none read yet, sorts last in both directions (sort by size still counts it as 0 bytes).
- **Sort by release date** replaces sort by year: `release_date` for `year` in the API, where an old client's `sort=year` gets the usual 400. Stored smart views and remembered library views are converted (migration 0020).
- A title with only a year sorts as that year's 1 January; one with neither sorts last.
- **Group by genre**: a section per genre in alphabetical order, the chosen sort and filters inside each, a title under each of its genres, and titles without a genre in a last "No genre" section. Smart views and remembered library views keep the grouping.
- Genres that differ only in the case of ASCII letters are one section, spelled as the variant that sorts first byte by byte (capitals first: "Sci-Fi" over "sci-fi").
- The server pages the sections: `GET /libraries/{id}/items/genres` gives the headings and counts, and the items list takes `genre` or `noGenre` for one section's titles, so a client never loads a whole library to group it.
- **Continue watching** is set for the whole server: `playback.continue_watching_count` (1–100, default 20) and `playback.continue_watching_weeks` (0–520, default 0, no limit), applied without a restart. A client's `limit` can ask for fewer titles, never more.
- **Rejected:** per-account Continue watching settings, and a default that hides older titles.

## Streaming

### Transcode slots

*2026-12-03*

- **Decision:** the server counts videos being converted, not ffmpeg processes, against two caps: `transcoding.max_cpu_transcodes` for videos the software encoder converts and `transcoding.max_gpu_transcodes` for videos the graphics card encodes. A transcode holds a slot from start to end; a remux holds one while a lower quality of its ladder is played. A session runs at most two encoders (the quality playing and the one being switched to); a third stops the one asked for least recently.
- **Per user:** `transcoding.max_transcodes_per_user` (default 3, 0 for none) is how many of those slots one account may hold, so one person can't take them all.
- **Why:** a count of sessions let remuxes encode for free, and a check followed by an await let simultaneous starts all pass. Slots are taken in one step (`crates/transcode/src/slots.rs`).
- **Rejected:** one slot per ffmpeg process. A quality switch briefly needs two encoders, so a full server couldn't switch quality at all.
- **Refused, not queued:** a start over either limit gets 503 with `Retry-After`.
- **Replacing a session:** a playback request can name the caller's session it replaces (`replacesSession`). That one ends first, so changing quality, audio or burned-in subtitles needs no second slot.
- **A repackaged file's lower quality keeps its slot while it is played:** once the player has switched to a lower quality, the playback holds that slot through a pause and after the quality's encoder has finished, as a conversion does. It gives the slot back when the player is on the repackaged quality again (it has asked for segments of that one, and for nothing of a converted one for 30 seconds), or the playback ends. A paused viewer holds it like any paused conversion; `playback.paused_timeout_minutes` is what ends that. Rejected: giving it back whenever the encoder stops (going on after a pause was refused on a full server), holding it until the playback ends (a viewer back on the original would keep others out for the rest of a film), and letting a playback that had a slot go over the cap.
- **A video counts by the encoder it starts with.** The per-user cap counts both kinds. A video whose encoder falls back to software keeps the slot it holds.
- **A full kind is refused:** with every graphics-card slot taken the next such transcode gets 503, even when a software slot is free. Rejected: running it on the software encoder, and a setting to choose.
- **A cap of 0 turns that kind off** *(planned)*: a ladder leaves its qualities out, and a playback whose own video needs it gets 422 `conversion_off` before the stream it replaces ends, so the player keeps what it was playing. Repackaging a copied video isn't conversion and goes on.
- **A finished title gives its slot back:** when a title has played to its end, the player ends the playback instead of reporting it as paused, so a page left open on the end of a film holds no conversion. Playing it again, or going back from the end, starts a new playback. A playback paused at its very start reports like any other paused one, so it is held and ended by the same rules, without a resume point being stored for it.

### Every playback is a session

*2026-12-06*

- **Decision:** starting playback always opens a session, direct play included. The server knows who is watching what, since when, on which signed-in device, from which address and by which play method, and can list, stop and report on it.
- **Why:** a file played as-is had no session, so it couldn't be counted, limited, stopped or put in a history.
- **A change of quality, audio or burned-in subtitles** (`replacesSession`) carries the same playback on under a new session id. It isn't a stop and a start.
- **Player reports** say playing, paused or buffering along with the position, every 10 s whether paused or not. A change to or from paused is an event.
- **How a session ends:** the player ends it (as it closes, or once the title has played to its end), an admin stops it, it stays paused longer than `playback.paused_timeout_minutes` (when set), or its player has gone. Direct play: 90 seconds without a report or a request for the file. Converted: no request for the idle time and, while paused, no report for 90 seconds.
- **A direct-play URL** carries its session and stops answering when the session ends.
- **The original file is served only to a live direct playback** of the same account. A request without a session, or with the session of a converted playback, is refused, so the remote stream limit and the bitrate limit can't be skipped.
- **A conversion's playlists and segments are served only to the playback's own account,** and only while that account sees the title: once it doesn't, the next request is answered as for the title itself and the playback ends. Whoever manages users sees a playback's state and can stop it, not fetch what it plays.
- **Rejected:** the converted streams' idle time (5 minutes) for direct play too: a stream that vanished would have counted as watching for that long.
- **Events:** `playback_started`, `playback_paused`, `playback_resumed` and `playback_stopped`, for plugins and for notifications. Sessions live in memory, like HLS sessions; a stored [watch history](#watch-history-and-statistics) is written from the playbacks themselves, which know what the events don't say (time spent playing, buffering).
- **A paused direct-play tab the browser has put to sleep** stops reporting and its session ends. The next report is told so (`sessionEnded`) and the player starts a session again at the same position.
- **A session someone else stopped stays stopped.** The player's next report is told so (`sessionStopped`), and it shows a message with Try again instead of carrying on.

### GPU backends and test hardware

*2026-11-29*

- **Decision:** backend order is software (libx264, the reference) → VAAPI (AMD and Intel on Linux) → NVENC → QSV as an Intel-specific optimization. AMF and VideoToolbox are community-supported until the project has hardware for them.
- **Consequences:** CI encodes in software only, so every hardware backend has a scripted manual test in `dev/hwtest`.
- **VAAPI on another machine** is tested the way NVENC is: `dev/hwtest vaapi <ssh host>` builds the tests in the dev container and runs them on the machine with the card, in a container with the release image's ffmpeg and Mesa, so the result says what the image does on that card.
- **NVENC floor:** Pascal (6th-generation NVENC): H.264 and 8/10-bit HEVC encode, no HEVC B-frames, no AV1. Ladders target H.264 or HEVC, and AV1 sources decode on the CPU. Segment alignment is tested there with a fixed GOP and forced IDR frames.

### Hardware codec switches

*2026-12-07*

- **Decision:** the Transcoding page has a switch per codec for hardware decoding and one for hardware encoding. Every codec the startup probe found is on by default.
- **Stored as what is off:** the settings list the codecs turned off, so a new GPU or a new codec starts on and a config file moves between machines.
- **A codec the GPU can't do** is listed grayed out with the reason, not hidden.
- **Decoding off** for a codec decodes it on the CPU and still encodes on the GPU.
- **Encoding** has a switch for each codec the server encodes to, which is H.264 only. Off, video is converted by the software encoder, which also decodes on the CPU.
- **Encoding has no switch:** with one codec to encode to, turning it off is what "Processor only" already does. A switch comes with a second codec the server encodes; the decoding switches stay, since they work around driver faults.
- **Consequences:** the settings take codec names from one list (`VideoCodec`) that the backends' tables are written in, and refuse any other name. The hardware report lists every codec in it with what the card can do, so the page draws the switches without knowing the backends. With encoding off, the report still describes the card and says HDR is tone-mapped on the processor.

### Scans are quick; the index is separate

*2026-12-04*

- **Decision:** a library scan only walks the folders, stores titles and fetches metadata and artwork. Reading the files (ffprobe, then the keyframe index) is the *full library index*: a second worker that runs at the same time, for as long as it takes.
- **Why:** on a real library the scan used to analyze every file before fetching any metadata, so a new library stayed a wall of bare file names for hours. Titles and posters need nothing from inside the files.
- **The owner controls the index:** Pause and Resume on the Activity page. A pause kills the read in flight (that file is read again later), holds across restarts, and doesn't stop scans, metadata or playback. Pause and stop are one control, because progress is kept per file.
- **Playback doesn't wait for it:** a file that hasn't been analyzed is analyzed when someone plays it. Until its keyframes are indexed it plays as before the index existed (converted where repackaging would need them).
- **Order:** files waiting to be analyzed always go before the next keyframe read, so a scan's new files show their tracks soon even while the slow pass is running.
- **Consequences:** `library_scan_finished` fires before the files are read. Files that can't be analyzed are counted with the library's scan problems from their stored error, not by the scan.

### A scan never deletes at once

*2026-12-24*

- **Decision:** a file a scan no longer finds is marked missing, not deleted. A title with no file left is hidden everywhere (lists, search, Home, playlists, its own page) and keeps every account's watch state. A file that is still missing 30 days later is deleted, and then the titles left without files. A file that comes back clears the mark.
- **Why:** a share that wasn't mounted, a disk that dropped out of a pool or a renamed folder made the next scan delete the titles, and with them watched marks, resume positions and playlist entries.
- **A folder that can't be trusted is left alone.** A library folder that is gone, can't be read, or is empty while the library has files under it counts as unavailable: nothing under it is marked or deleted, and the dashboard reports the folder.
- **30 days is fixed,** not a setting. Only a scan that looked for a file and didn't find it marks or deletes it, so the days a folder was unavailable don't delete anything. The same holds for a folder or file below a library folder that the scan couldn't read.
- **History and statistics** keep a missing title's entries and list them by name, without a link, as they do for a title that left the library.
- **The owner is told:** the dashboard's problems list says how many titles of a library are missing.
- **A title keeps its identity when its file changes.** An episode is its series, season and episode number, so a better copy under another name is the same episode. It is its path when the name has no number, or when two files in a season claim the same number: those stay two titles. When a scan would give a title another identity (a movie folder that gains a second file), the title follows its file.
- **Library folders don't overlap.** Saving a library refuses a folder that equals, contains or lies inside a folder of any library: a file belongs to one library, and overlapping libraries took each other's files at every scan. An overlap that exists already is listed as a problem until it is changed.
- **A folder taken out of a library** is treated like files that vanished: its titles are hidden at the next scan and deleted 30 days later, and putting the folder back in time brings them back with their watch state.
- **Rejected:** deleting at once behind stricter checks only (a pool that lost a disk still looks like a folder with fewer files), and a setting for the period.

### Fixing a wrong match

*2026-12-25*

- **Decision:** on a movie's or a series' page, someone who manages libraries can search the metadata provider, pick the entry the title really is, and have the title take that entry's metadata and artwork at once.
- **The pick is kept**: a title matched by hand is never searched for by name again. Scans and refreshes fetch the picked entry, until someone picks another or gives the title back to automatic matching.
- **Which id wins**: a pick by hand, then an NFO file's ids, then an id in the folder or file name, then the entry the title already has, then a search by the name on disk. Within one source a TMDB id counts first, then an IMDb id, then for a series a TVDB id.
- **An NFO file's texts** still win over the provider's, [as before](#bundled-tmdb-key), with one exception: an NFO file whose ids name another entry than the pick is left out for that title, since it describes a different one. Its ids agree when every id both have is the same; a file whose ids can't be compared with the picked entry's at all counts as naming another. An NFO file without ids keeps its say, and the search says that it sets the name.
- **Another entry replaces the old one whole**: when a title's entry changes, by a pick or any other source, what the old entry gave goes: texts, ids, plugin details, downloaded artwork, and for a series those of its seasons and episodes. Local artwork, files, watch state, playlists and history stay.
- **A pick doesn't wait for a scan**: the new texts show at once. Artwork, seasons and episodes follow on a worker of their own beside scans, which "Refresh metadata" on a title uses too.
- **The search** starts from the title and year read from the folder or file name: the stored title is the wrong entry's once a match went wrong. It takes any text, or an id as a folder name carries one (`tmdbid-603`). Results show title, year, poster and the start of the overview.
- **Seasons and episodes follow their series**: they are matched by number under the series' entry and have no pick of their own.
- **File details say where a match came from:** by hand, an NFO file, the folder or file name, or a search. Only who manages libraries sees it. A series' page has no file details: there the dialog says it.
- **Providers**: the built-in provider is searched. A metadata plugin is asked about the picked ids as for any title; searching a plugin's own catalog needs an addition to the plugin interface and comes with it.
- **Consequence**: a title whose NFO file or name carries an id that disagrees with its stored match changes to that id's entry at the next full refresh.
- **Why:** a wrong match could only be fixed by renaming folders or writing an NFO file on the server's disk, which the people who notice it often can't reach.
- **Rejected:** editing every field by hand (a second source of metadata, which each refresh must then be kept from undoing); an NFO file's id winning over a pick (a pick made in the UI would undo itself at the next refresh).

### Only ffprobe's verdict marks a file unreadable

*2026-12-24*

- **Decision:** a file is stored as "can't be analyzed" only when ffprobe ran and refused it. When ffprobe can't be started, takes too long, or the file can't be opened, nothing is stored and the file is tried again later.
- **Why:** one start with a wrong ffprobe path, or a disk that went away while the index ran, made every file unplayable until it changed on disk.
- **A way to try again:** refreshing all of a library's metadata also analyzes its failed files again. Errors stored before this rule are cleared once (migration 0025).
- **Consequences:** a file that keeps failing for a passing reason is tried once per scan of its library. When ffprobe can't be started the index stops until the next scan, and playing a file that isn't analyzed yet answers 503 (`analysis_unavailable`) instead of calling the file unreadable.

### Segments are kept near the playhead

*2026-12-24*

- **Decision:** while a playback runs, the server keeps its segments from 3 minutes behind the player's position to as far ahead as the encoder ran (it pauses 90 seconds ahead), in every quality, and deletes the rest. A request for a segment that was deleted makes it again, as a seek does.
- **Why:** a playback kept every segment until it ended, so the conversion folder grew with the time played (about 3.6 GB per hour at 1080p), and the compose file's 4 GB RAM disk filled during one film.
- **Consequences:** the folder needs space per playback, not per hour watched. Players keep their own buffer behind the position (the web player 30 seconds), so a short skip back needs no request. Where the encoder can't be paused (Windows) it runs to the end of the video, and a playback there keeps everything ahead of the player.
- **Rejected:** a disk folder or a larger RAM disk as the compose default. Either only moves the limit.

### Qualities made ahead of time

*2026-12-25*

- **Decision** *(planned)*: a server can be given a folder of finished qualities, `transcoding.prepared_dir`. A playback serves a quality it finds there from the folder: no encoder runs for it, it takes no conversion slot, and nothing in it is deleted.
- **Off by default** *(planned)*: without the folder the server converts while it plays, as [requirement R3](architecture.md#requirements) asks. The folder is for a machine that can't convert in time.
- **A folder is named for how it is made** *(planned)*: the rendition's id plus a fingerprint of the ffmpeg arguments and of where the segments are cut. A server that would make it differently looks for another name, so an out-of-date folder is never served.
- **`truckbed-server prepare <library folder>…`** *(planned)* makes the folders with the server's own session and ffmpeg code, for the requests the web player can send: each quality pick and screen size, each audio track, each embedded image subtitle.
- **It reads the files, not the database** *(planned)*, with the analysis the library index uses. It runs beside a running server or on another machine, and its output can be copied over.
- **Three ways to ask** *(planned)*: `--check` says what is missing, `--dry-run` what would be made and how big, `--prune` deletes folders no request leads to. A folder gets its name only when it is complete.
- **A file's facts travel with it** *(planned)*: its folder holds the duration and the time of the last video frame, so starting a prepared playback runs neither ffmpeg nor ffprobe.
- **What can't be prepared** *(planned)*: a timing change on a burned-in subtitle, a text subtitle burned in for its styling, and a request no listed shape covers. They are converted live, or refused where [conversion is off](#transcode-slots).
- **Activity** *(planned)* names such a quality's encoder "prepared", beside the processor and the graphics card.
- **Why:** playlists, the ladder, seeking and quality switching are one code path whether a segment was made a second or a month ago. A machine with no graphics card then streams like one that has one.
- **Rejected:** pre-encoded files as versions of a title (a version change is another playback, not adaptive); static HLS beside the server (Activity can't see it); a version number per folder (someone has to bump it); keeping what live playback encoded (the first viewer pays).
- **Consequences** *(planned)*: an hour of 1080p video takes up to about 16 GB with every quality. A change to the ladder, the encoder's arguments or the segment length means running `prepare` again; until then that server converts live or refuses.

### NVENC through ffmpeg's CUDA support

*2026-12-04*

- **Decision:** the NVENC backend uses stock ffmpeg: NVDEC through `-hwaccel cuda`, `scale_cuda`, `h264_nvenc`. No patched ffmpeg and no NVIDIA SDK at build time: Debian's ffmpeg, which the release image ships, runs it.
- **What a card decodes is found by trying.** The driver has no list ffmpeg can read, and ffmpeg silently decodes on the CPU when the card can't, which breaks a GPU filter graph. At startup a short clip of each codec is encoded in software and decoded on the card.
- **Keyframes:** `h264_nvenc` honors forced keyframes, including `-force_key_frames source`, once `-forced-idr 1` makes them IDR frames. The segment-alignment tests pass on a fixed grid and under a remux, so NVENC needs no fixed-GOP special case.
- **The driver's compiled-code cache is the server's job.** The driver compiles the CUDA filters for the card when a job starts (about 4 s on the test card) unless it can keep the result. Every ffmpeg run gets `CUDA_CACHE_PATH` pointing into the cache directory, and the startup tests fill it, so jobs start in under a second.
- **Tone mapping runs on the card through OpenCL** (`tonemap_opencl`, an OpenCL device picked by vendor so another GPU's isn't used). Stock ffmpeg has no CUDA tone-mapping filter and can't map CUDA frames to OpenCL, so frames are scaled on the card, downloaded, tone-mapped and handed to the encoder from system memory: about 3× the CPU chain's speed at 1080p. Where the startup test of it fails, the CPU chain is used and capped as on AMD.
- **Judging tone mapping needs real HDR levels.** The filter adapts to each scene's brightness, so an SDR pattern merely tagged as PQ (10,000-nit color bars) came out nearly black. The sample clip is converted to PQ with white at 203 nits, and the GPU test checks the tone-mapped brightness.
- **A file the GPU refuses is decoded on the CPU, not converted in software.** A job that fails before its first segment is retried with the same backend decoding on the CPU (VAAPI too), and only then in software: 4:2:2 video in a codec the card otherwise decodes is the usual case.
- **`auto` prefers NVENC** when the NVIDIA driver's device is visible, then VAAPI: VAAPI doesn't work on NVIDIA's driver.
- **Tested on a Quadro P1000** with `dev/hwtest nvenc <ssh host>`: the tests are built in the dev container and run on the machine with the card in a small container with no network and a read-only root.

### Quality switching works like YouTube's

*2026-12-03*

- **Decision:** Auto adapts quietly and shows what it plays; a picked quality stays fixed even if it buffers. A stream with nothing to switch down to (direct play, or a copy with no renditions below it) keeps its benefits until it keeps running out of buffer under Auto. Then the player asks once per playback for `adaptive: true` and continues at the same position on a stream with lower renditions.
- **Rejected:** always sending a ladder (loses direct play's zero cost and casting) and a per-user setting for it.
- **Consequences:** while Auto plays the original picture with nothing to switch to, the quality menu calls it "Source".

## Accounts

### Roles and permissions

*2026-12-06*

- **Decision:** roles are named and configurable. Every account has exactly one. Two are built in: **Admin** (full access; only its name can change) and a **default role** (new accounts get it; editable). Neither can be deleted. Any other role is one somebody made, a restricted (kids) role included.
- **A role holds** what takes effect today: its library access (every library, or a list), whether its accounts see file details, and its permissions. Settings for features that don't exist yet join it when the feature is built.
- **Three permissions** split the admin's power; any role can hold any of them. `manage_users`: accounts, roles, invites, other people's devices and playbacks. `manage_libraries`: libraries, scans, the index, metadata refreshes, server paths.
- `manage_plugins`: every plugin route. The settings are no permission: they are granted per area (below), in a list of their own.
- **Library access** comes from the role. Per account, a mode says where the libraries come from: the role's (`role`), the role's plus the account's own list (`role_plus`), or only that list (`own`).
- **Full library access:** the Admin role and every role with `manage_libraries` see every library, and their accounts take no list of their own. Managing libraries you can't see would make scans and the activity feed name things you can't open.
- **No reaching past yourself:** nobody creates, edits, deletes or hands out (to an account or an invite) a role with a permission or settings area they don't hold, or changes, deletes, signs out or resets an account whose role has one. Nobody outside the Admin role changes their own role.
- **The last admin:** at least one enabled account stays in the Admin role. The check and the write are one database transaction, as are the role checks above.
- **A role in use stays:** a role with accounts or invites can't be deleted; move them first.
- **Settings are granted per area.** The server gives control to its owner, so a role holds a list of settings areas instead of one switch: Server (with restart), Sign-in, Email, Library, Metadata, Transcoding, Playback, Plugins, Metrics, Logs, Notifications and Appearance (themes and branding). A role holds each area or not; the Admin role holds all of them.
- **What follows from an area:** each settings route, page and menu entry asks for its own area. Import and export of the settings file cover only the areas the caller holds, and a file's plugin tables need `manage_plugins`, are checked against the plugin's schema and go into the settings log. The problems list and the hardware report are open to anyone with an area.
- **Areas that reach further are marked** in the role editor: Email and Sign-in (a reset link for any account), Server (the public address and trusted proxies) and Transcoding (the program run as ffmpeg).
- **Nobody grants an area they don't hold.** A role that had the one settings switch when areas arrived got every area.
- **Rejected:** keeping one switch and documenting it as full control, and a fixed list of fields only the Admin role may change.
- **File details off is enforced by the server.** Such a caller gets no file name, path, size, container, bitrate or probe error, no codec, HDR or channel details, and no technical facts on cards. Filter menus list no such values.
- **Sorting or filtering by a file detail** (size, resolution, codec, HDR) answers 403 for them: the order and the matches would tell what the fields don't.
- **What the player needs stays:** file ids, durations, chapters, each stream's index, language, title and flags, a video stream's picture size (it labels versions and bounds the quality menu) and a subtitle's format. The playback answer is the same for everyone and names no file.
- **Required two-step sign-in** set to `admins` covers every role that holds a permission or a settings area. [Demo visitors](#demo-visitors) are never asked *(planned)*.
- **Open sign-up** gives the default role. `auth.signup_all_libraries` still decides whether such an account starts with the role's libraries or with none (mode `own`, empty list), so turning sign-up on never opens libraries by itself.
- **Upgrade:** old admins join the Admin role and everyone else the default role, which starts with every library, file details and no permission. An account that saw every library follows the role; a restricted one keeps its list as mode `own`. Invites are mapped the same way.
- **Live streams** end when what their account may see changes, also when that comes from an edit to its role. Roles publish `role_created`, `role_updated` and `role_deleted` events.
- **Rejected:** roles with no per-user override; roles for feature switches only with library access left per user; a built-in kids role; one event per member when a role changes.
- **Remote streams:** a role holds how many [remote playbacks](#local-and-remote-networks) one of its accounts may run at once.
- **Offline downloads** are one of the permissions *(planned)*. There is no "download the original file" button in the browser; the permission covers only downloads in the apps *(planned)*.

### Inactive accounts and reset emails

*2026-12-07*

- **Decision:** an account records when it was last active (a sign-in, or a signed-in request at most once a minute), and keeps that when its devices are signed out. The Users page filters to accounts inactive for 3, 6 or 12 months.
- **Never active** counts from when the account was made. On upgrade the time comes from the account's remaining devices.
- **Reset email:** someone with `manage_users` sends the password-reset email to an account's confirmed address, whether or not the sign-in page offers resets. A disabled account gets none, and an account gets one every few minutes at most. It follows the rules for setting that account's password, and is offered only where email links can be sent.
- **Rejected:** deleting inactive accounts automatically, and working activity out from devices alone (signing a device out would make the account look unused).

### Account settings apply when saved

*2026-12-01*

- **Decision:** sign-up, email, two-step sign-in, quick connect, the public address and trusted proxies carry no `x-restart`. Saving them swaps the live sign-in policy.
- **Consequences:** "restart required" compares only `x-restart` fields, so other settings can apply live the same way. Email links are built only from `server.public_url`, never from the request's `Host` (a forged header would send reset links elsewhere).

### Default audio and subtitle languages

*2026-12-07*

- **Decision:** an account picks a default audio language, a default subtitle language and when subtitles show: never, always, or only when the audio isn't in the subtitle language. A role sets the same three for its accounts; each may be unset.
- **Order:** a choice remembered for a series wins, then the account's own defaults, then its role's, then the file's default track (for subtitles: none until picked). Each of the three falls back on its own.
- **Forced subtitles** in the audio's language show in every mode where no full subtitle track is picked. With no mode set anywhere, subtitles stay off until picked, as before the setting existed.
- **Languages** are stored as ISO 639-2/B (`ger`), and every form of a code (`de`, `deu`, `de-AT`) counts as that language, on the server and in the player.
- **The built-in Admin role** keeps taking only a new name, so it has no default languages; its accounts set their own.
- **Not offered:** "original language" for audio. The library doesn't store a title's original language; adding it needs a metadata refresh of every existing title.
- **Rejected:** a plain on/off for subtitles; a role that locks its accounts' languages.

### Preferences are saved field by field

*2026-12-26*

- **Decision:** `PATCH /me/preferences` takes only what changed and is the one way to save preferences. A field in the request replaces the stored one, `null` puts it back to its default, and a field left out stays as it is. In the per-library views and the panels' open states, each library or panel is a field of its own. A theme is checked against what the role allows whenever a request names one.
- **Why:** preferences follow an account to every device, and a screen's copy can be days old. A client that sends the whole document overwrites what another device saved in between; reading the server's copy first only narrows the gap.
- **One write:** the server reads the stored document, applies the request and saves it in one transaction, so two devices saving different fields at the same moment both land. The answer is the whole document, checked by the rules a whole document was.
- **Rejected:** a whole-document `PUT` beside it. Two ways to the same data need the same checks twice, and nothing needs one before a first release.

### Passkeys, TOTP and email libraries

*2026-12-01*

- **Decision:** passkeys through `webauthn-rs` 0.6 (MPL-2.0, no OpenSSL), TOTP through `totp-rs`, mail through `lettre` with rustls.
- **Consequences:** short-lived sign-in state (second-step challenges, passkey ceremonies, quick-connect codes) stays in memory. A restart only means starting that step again.

### Changing how you sign in asks for the password

*2026-12-25*

- **Decision:** adding or turning off a way to sign in, new recovery codes, a new password and a new email address ask for the current password first.
- **Removing a passkey asks too**: `POST /me/passkeys/{id}/remove` with the password takes the place of `DELETE /me/passkeys/{id}`.
- **Your own address and password are changed in your profile:** `PATCH /me` and `PUT /auth/password`, which ask for the password. `PATCH /users/{id}` refuses them for the caller's own account, and the Users page sends you to your profile for them.
- **A reset link ends with what it was sent for**: a new password or a new address ends every reset link of the account, whoever made the change, and a link sent to an address the account no longer has is refused.
- **Why:** for an account whose only second step is a passkey, one request from an open session turned two-step sign-in off.
- **Rejected:** asking only when it is the last second step (a rule nobody can predict from the page), and a `DELETE` with a body (not every proxy passes one on).

### No sign-in tokens in URLs

*2026-12-02*

- **Decision:** there is no `?token=<sign-in token>` fallback. Media elements use the session cookie; players that can't send it (native engines) use a scoped stream token (`?st=`).
- **Why:** a full account credential in URLs ends up in logs and history.
- **Stream tokens:** per playback session and only when the client asks (`streamToken: true`). They cover that playback's own URLs, end with its session and live 24 hours at most.

## Plugins

### Plugin model

*2026-12-02*

- **Install:** upload a `.wasm` file in the dashboard, or drop it into the plugins folder. Installing from repository URLs waits for a signing and trust model *(planned)*.
- **Capabilities:** the manifest declares them (network hosts, storage, the events it sees). An admin approves that list when turning the plugin on; an update that asks for more stops the plugin until it's approved again.
- **Interface:** one WIT world, `truckbed:plugin@1.0.0`, with every export; the SDK fills in what a plugin doesn't provide. 1.x versions only add interfaces and functions. Events cross as kind + JSON, so new events and fields never change the WIT types.
- **Sandbox:** network access is a host function (`http-fetch`) checked against the approved hosts, redirects included; WASI sockets, files and environment stay off. Each plugin runs in its own store with a memory cap (all of its memories and tables together) and a time budget per call; three crashes in a row turn it off.
- **Ids** are `snake_case`, because they name the settings table (`[plugin.<id>]`) and env vars (`TRUCKBED__PLUGIN__<ID>__<KEY>`).
- **Managing plugins reaches what plugins hold:** a plugin's saved settings, its keys included, are given to whatever is installed under its id, and a key stays when another of the plugin's settings changes, the address beside it included. `manage_plugins` is therefore also access to every key a plugin was given. Rejected: a manifest marker that ties a secret to an address, and asking for every secret again when any setting changes. Neither closes anything while the same permission can replace the plugin's code.
- **Examples:** a webhook notifier, Wikidata metadata, and TheTVDB metadata with the owner's own key (a plugin setting). There is no project TVDB key.

### Plugin routes

*2026-12-07*

- **Decision:** the interface has an HTTP export, `routes`. A plugin that provides `routes` lists them in its manifest (path, methods, an optional permission) and answers them under `/api/v1/plugins/{id}/http/…`.
- **Who may call:** signed-in accounts only. A route can also require one of the three permissions. A path the manifest doesn't list is a 404 the plugin never sees.
- **Rejected:** unauthenticated routes (also as an approved capability), and admin-only by default.
- **The plugin is told who calls** (account id, username, display name, permissions) and gets the method, path, query, a short list of headers and the body. It never sees cookies or tokens.
- **Answers can't run in the app's origin:** every answer carries `Content-Security-Policy: sandbox` and `X-Content-Type-Options: nosniff`, so a plugin's HTML opened in a tab has no access to the viewer's session.
- **Approval:** answering requests is one capability, shown with the list of routes. A plugin that starts to provide `routes` waits for approval again; an approved one that changes its list doesn't.
- **One interface before the first release:** `routes` is part of `truckbed:plugin@1.0.0`, the only version there is, and the host requires every export. From the first tag on, 1.x versions only add, and how an added export may be missing is decided with the first one.

### Plugin UI extensions

*2026-12-07, contract 2026-12-08*

- **Decision:** a plugin adds to the UI in three ways, each named under `ui` in its manifest (`provides: ["ui"]`) and each built on its [routes](#plugin-routes). The plugin interface itself doesn't change.
- **Slots:** the plugin names a slot and a route; TruckBed's own components draw what the route returns as JSON. No plugin code runs in the browser. The first slot, `search_results`, is a section of results in search, with actions on each result.
- **Pages:** a route returns one HTML document, shown in a sandboxed frame without the app's origin, under its own entry in the navigation. It reaches only its own plugin's routes, through a message bridge that also hands it the theme.
- **A page can't reach the network itself:** the app fetches the document and frames it with a policy that allows inline scripts and styles only. Pictures come from the plugin's approved hosts or its routes. A page that navigates its frame elsewhere is replaced by an error.
- **Scripts:** a route returns JavaScript the app loads for every signed-in account that may call the route. It runs with that account's full access and nothing sandboxes it. It is for plugins the server's owner trusts completely.
- **Scripts are off twice over:** `plugins.allow_scripts` (default off) and a capability of its own, approved per plugin behind a warning that says what it can do. Without both nothing is loaded.
- **No promised script API:** a script gets the page and the HTTP API. The app's components and DOM are not a stable interface, and the docs say so.
- **Who sees an extension:** whoever may call its route. The app asks `GET /ui/extensions`, which lists what the caller's running plugins add.
- **Approval:** adding to the UI is a capability, and scripts are another. A plugin that starts to use either waits for approval again.
- **Text from plugins** (titles, labels, messages) is shown as text, never as markup, and isn't translated by the app. A plugin gets `Accept-Language`.
- **Rejected:** slots only (whole pages need more than fixed shapes), scripts as an ordinary capability beside network and storage, framing a page straight from its URL (it would need a looser policy on every plugin answer), and a new WIT interface (the manifest and routes carry everything).
- **Scripts can't be unloaded:** when one that ran is no longer listed (the setting turned off, the plugin removed, a sign-out), the app reloads.
- **Consequences:** slots work on TVs and follow the theme by construction; pages must style themselves from the tokens the bridge hands over, and a TV remote's arrows can't leave a page (Back does). Other open clients see a plugin's new extensions at their next load or return to the app.

### Seerr is a plugin

*2026-12-06*

- **Decision:** Seerr requests in search are built as a plugin, on its routes and the `search_results` slot ([the Seerr plugin](#the-seerr-plugin)).
- **Rejected:** a built-in integration, and building it in the core first to move it out later.

### Slot results name the title they are

*2026-12-11*

- **Decision:** a `search_results` item may say which title it is (`match`: movie or series, with ids such as TMDB's). The app asks the server (`POST /items/match`) which of them are in libraries the viewer can see and leaves those out of the section, so a title in the library isn't listed twice.
- **Why in the app:** a plugin can't see the library, and Seerr only knows what its own media server has. The server's answer follows the viewer's library access.
- **Fails open:** when the lookup fails, the section shows every result.
- **Rejected:** a host function for plugins to ask about the library (it grows the plugin interface and can't follow the viewer's library access), and trusting Seerr's own availability.

### The Seerr plugin

*2026-12-11*

- **Decision:** `plugin-api/examples/seerr` adds Seerr's results to search with a Request action, and a Requests page with the viewer's own requests and their status.
- **Whose request:** the Seerr user whose name or email address matches the TruckBed account's username, so that user's quotas and approval rules apply. With no match, or more than one, the request is refused with a message that says so.
- **How:** the plugin sends the admin API key with Seerr's `X-API-User` header. Naming the user in the request's body instead counts against their quota but approves the request as the key's admin.
- **Names are trusted:** whoever can pick a TruckBed username can request as the Seerr user of that name. A plugin isn't told an account's email address.
- **Rejected:** filing unmatched accounts' requests under the API key's owner, and filing every request under it (Seerr approves an admin's requests by itself).
- **Series:** Request asks for all seasons; for a partially available series, Seerr files the missing ones.
- **One admin API key** and the Seerr address are the plugin's settings; the address is the admin's, so the plugin asks for any host.
- **Testing:** `dev/seerr-test` runs a throwaway Seerr with no download services attached, so a request there can't fetch anything.
- **Its place** *(planned)*: the plugin and `dev/seerr-test` move to a repository of their own when the plugin interface is frozen at the first release, which also shows the SDK working from outside this tree. Until then nothing is added to the plugin.

## UI

### Web-first TypeScript UI

*2026-11-29*

- **Decision:** one web UI in TypeScript, shared by every client. It must be snappy and must not break between clients.
- **Consequences:** platform differences live only behind the `Player` and `Platform` interfaces. Playwright tests run against the web runtimes, including a Chromium 85 profile.

### React as the UI framework

*2026-11-29*

- **Decision:** React 19 with the React Compiler, built with Vite.
- **Why:** it runs fine on 2022-era TVs with discipline (virtualized rows and grids, no runtime CSS-in-JS, CSS transforms for focus animation, lazy routes), and it keeps React Native (including `react-native-tvos`) open for targets with no WebView.
- **Escape hatch:** if a TV profile misses its budget, alias `react` → `preact/compat` for that build only.

### Chromium 85 is the oldest engine

*2026-11-29*

- **Decision:** the minimum smart TVs are 2022 models: LG webOS 22 (Chromium 87) and Samsung Tizen 6.5 (Chromium 85). The JS build target is `chrome85`.
- **Consequences:** everything relied on (ES2020, MSE, fMP4 HLS through hls.js, IntersectionObserver) exists there. CSS rules for this floor are in `DESIGN.md` §18.1; CI runs a real Chromium 85 build.

### DESIGN.md is the UI source of truth

*2026-11-30*

- **Decision:** [`DESIGN.md`](../DESIGN.md) decides the UI. Where another doc disagrees, it wins.
- **Look:** [the logo's red](#the-accent-is-a-fill-and-a-text-color) as the accent, Atkinson Hyperlegible Next and JetBrains Mono (self-hosted), Lucide icons, and [built-in and custom themes](#themes), dark and light.
- **What it holds:** principles, tokens, component contracts and rules that span more than one screen. One screen's copy and layout live in the components, the strings files and the tests, not in prose that repeats them. What isn't built is on the roadmap, not in `DESIGN.md`.
- **Stack:** React Router, TanStack Query, react-i18next, Radix Primitives behind our own wrappers, and CSS Modules over one global token file.
- **Scope:** desktop, tablet, phone and TV (10-foot) are all v1 requirements.

### Themes

*2026-12-06, amended 2026-12-22*

- **Decision:** the UI has four built-in themes, three dark (one of them animated) and one light, plus a configurator for custom themes. The admin sets the server's theme and, per role, whether users choose their own.
- **Four built-in themes:** TruckBed Dark (`dark`, the default), Light and Midnight (true black) are still; Aurora is animated.
- **A stored name that is no theme falls back:** the server's theme to the default (Light for a pair's light half), an account to the server's theme with its other preferences kept, and a role's list loses the name. Migration 0030 rewrites what a database has stored under such names.
- **Motion:** an animated theme moves the background behind the page and nothing else: cards, panels and text stay still. It may animate more than opacity and transform. On TVs and with reduced motion it falls back to a still variant.
- **Custom themes** change colors only (background, surfaces, text, accent, status). The configurator previews them live and warns about low contrast. Only someone with the `appearance` settings area makes them; they are server-wide and can be offered to roles like built-in ones.
- **Match device:** the server's theme, and a user's, is either one theme or a pair, one dark and one light, that follows the device's light or dark setting.
- **Per role:** whether its users choose their own theme, and which themes they may pick. The server's theme is what everyone else sees, signed-out pages included.
- **Stored in the database, not `truckbed.toml`:** the server's theme names custom themes, which are database rows, and changes without a restart. Open clients pick up a change to the server's theme, a custom theme or a role's rule without a reload.
- **Rejected:** requiring animated themes to run on Chromium 85 TVs; themes limited to colors, fonts and shapes; users making private themes; radius and font choices in the configurator; animation on controls or page transitions.
- **Consequences:** `DESIGN.md` §4.2 describes themes and §4.7 names the animated backdrop as its one exception. Pixel baselines are kept for the default theme; `apps/ui/scripts/check-themes.mjs` holds every built-in theme to the contrast rules.

### The accent is a fill and a text color

*2026-12-22*

- **Decision:** the default theme's accent is the logo's red (`#D40000`). `--accent` is a fill only (buttons, progress, switches, selection); `--accent-text` is the accent as text, icons and focus rings, near-white in TruckBed Dark and Midnight.
- **Why:** one red can't be read as text on dark surfaces and also carry a white label, both at 4.5:1. `--danger` and `--danger-text` are split the same way.
- **Other themes:** `--accent-text` equals `--accent` only in Light and Aurora. Custom themes stored without it take their accent.
- **Rejected:** a lighter red tint as the accent text (nearly the same color as error text); one lighter coral accent with a dark label (no longer the logo's color, and nearly the danger color); keeping amber as the default.
- **Consequences:** a theme has seventeen colors, and `--accent` needs 3:1 on `--bg` and `--surface-1` instead of 4.5:1. `apps/ui/src/lib/themeRules.json` lists every contrast pair.

### Controls show their edge and their state

Several controls were told apart only by a faint fill or by color, under the contrast `DESIGN.md` asks for. The owner chose each mark from previews in the four built-in themes.

- **Fields have an edge**: a text field and a select at rest carry a hairline in `--text-2`, the color of a checkbox's box, so where to type is at least 3:1 on the page and in a dialog. Surfaces are still set apart by tone.
- **An off switch** is a ring in `--text-2` with a thumb of that color. **A picked radio** has its ring and dot in `--accent-text`.
- **An icon button that is on** shows it with more than its color: over video or artwork a short bar under the icon, on a page a fill in the main text color with the icon in the page's color.
- **The current tab on a phone** has an accent bar at the tab bar's top edge, and its icon and label are in the main text color.
- **A status badge** has its text in the main text color and its status as a colored dot before it. The offline banner follows.
- **A group in the filter builder** has a hairline around it and no fill of its own.
- **Text over video** is `--text-1`, and the scrim keeps its full strength behind the control rows. **Shortcut hints** are `--text-2`.
- **More contrast and forced colors are built.** `prefers-contrast: more` strengthens edges and makes secondary text main text. `forced-colors` gives what only a fill draws (switch, slider, progress, selection, highlight) an edge in system colors.
- **The theme rules cover the pairs these marks rely on**, so a custom theme is checked for them too.

### A setting is an owner's choice

*2026-12-25*

- **Decision:** a value is a setting when a server's owner has a reason to change it for their hardware, network or household. A value only the developer would tune is a constant in the code.
- **Four values are constants:** the streaming segment length (6 seconds), how far conversion runs ahead of the player (90 seconds), how long a converted stream lasts without a request before its player counts as gone (5 minutes), and the time between two system measurements (10 seconds).
- **Kept as settings,** because owners differ on them: the shutdown grace period, files analyzed at once, how long a playback must run to count as watched, how far Continue watching looks back, and the web app folder.
- **Why:** every setting is a combination nobody tests, and two of these constrained each other. "Change every setting in one interface" doesn't make every constant a setting.

### Size budgets are report-only

*2026-11-30, amended 2026-12-01 and 2026-12-02*

- **Decision:** `apps/ui/scripts/check-budget.mjs` reports JS and CSS sizes per class, but going over doesn't fail `dev/truckbed check` until the app is more finished. `TRUCKBED_ENFORCE_BUDGETS=1` brings enforcement back. Its Chromium 85 CSS guards always fail the build.
- **Classes:** initial JS 180 KB (under `DESIGN.md`'s 200 KB ceiling), total JS 300 KB, admin-only JS 60 KB, on-demand JS 30 KB, HLS engine 130 KB, CSS 30 KB, fonts 80 KB. Admin and on-demand chunks are counted apart because TVs and everyday clients never download them.
- **Why:** the locked libraries alone are ~146 KB gzip. TV smoothness comes from lazy routes, virtualization, the React Compiler, the Chromium 85 smoke test and real-TV profiling, not from a tighter byte cap.
- **Consequences:** don't trade features or React Compiler memoization for bytes. Revisit before a release, together with the proposed account JS class ([roadmap](roadmap.md#open-questions)).

## Clients

### TV and mobile apps load the UI from the server

*2026-12-02*

- **Decision:** the webOS, Tizen, Android TV, Android, iOS and desktop shells don't bundle `apps/ui`. A shell is a server picker, the native `Player`/`Platform` bridge, and what a store requires; after a server is picked, it opens that server's UI.
- **Why:** the UI always matches the server, and UI fixes ship with a server update instead of store re-approval on five platforms.
- **Consequences:** the first load needs the server, and version skew moves to the UI–shell boundary, so the bridge is versioned and feature-detected. Offline downloads *(planned)* will need shells to cache a UI build; that's designed with downloads.

### API and bridge compatibility policy

*2026-12-02. The principle is decided; the numbers are proposed ([open question](roadmap.md#open-questions)).*

- **In force from the first tagged release:** until then a breaking change is free, and nothing has to be kept for clients that never existed. The migrations stay as they are, so a database made by any commit still opens.
- **A request body names only what its route knows:** a field the route doesn't define is refused with 400 `bad_request` that names it, not ignored (a setting that doesn't exist: `invalid_settings`). A field a client believes in must not silently do nothing: an account meant to be limited was created unlimited that way. A body that belongs to a plugin is passed on as it is.
- **So a client asks before it sends something newer:** a new optional field is an addition for answers, and for requests only towards a server that knows it. Clients check what the server can do (Discovery, below, *planned*) instead of sending a field and hoping.
- **HTTP API:** `/api/v1` changes are additive only (new endpoints, optional fields, enum values clients must tolerate). Removing or changing meaning needs a deprecation of at least two minor releases or six months, whichever is longer, ending in `/api/v2`.
- **Discovery** *(planned)*: the public `GET /system/info` reports the supported API version range and feature flags, so clients check features instead of versions.
- **Client identification** *(planned)*: clients send their kind and version in a header; the server can refuse one below a minimum version with a clear error code.
- **Shell bridge:** the server-hosted UI keeps working with shells at least one major bridge version old.
- **CI** *(planned)*: a check compares `openapi.json` against the last release and fails on breaking changes without a deprecation.

### Player and Platform interfaces

*2026-12-02*

- **Decision:** the player screen talks to its engine only through `Player` (`apps/ui/src/player/`), and device-specific behavior goes through `Platform` (`apps/ui/src/platform/`). hls.js is the first `Player`; native engines (Media3, AVPlayer, AVPlay, webOS video, possibly mpv) plug in through the shell.
- **Bridge:** a shell injects `window.truckbedShell` before the UI loads. `version` is the bridge's major; the UI ignores a bridge older than `MIN_BRIDGE_VERSION` with a console warning rather than half-using it, and accepts the current major and newer ones (what a newer major should get is still open). An optional member is used only when it has the documented type; one that doesn't is left out with a warning, and the browser's behavior is used instead.
- **Optional members:** every other member is optional and detected one by one (a missing one falls back to the browser), so additions keep the major version. `apps/ui/src/platform/bridge.ts` documents them.
- **Shape:** `Player` is media-element-shaped with methods for every action (no setters), so bridges forward calls naturally and React Compiler can treat state objects as immutable.

### Mobile shell: Capacitor

*2026-12-02*

- **Decision:** the Android and iOS shell uses Capacitor, with Media3 (Android) or AVPlayer (iOS) under a transparent WebView.
- **Why:** both Capacitor and Tauri 2 passed everything an Android emulator could show. Capacitor won narrowly: a smaller APK (2.5 vs 10.9 MB per ABI), less memory, no Rust in the Android build, and no per-origin capability list for servers chosen at run time.
- **Consequences:** the Android app *(planned)* is to be built on it ([Android shell](#android-shell)); a first version is kept at the tag `archive/android-shell`. Real-phone behavior and all of iOS are untested ([roadmap](roadmap.md#desktop-and-mobile-apps)).

### Android shell

*2026-12-04*

- **Out of the tree until after the first release:** the shell, its dev entry point and its image are kept at the tag `archive/android-shell`. The web UI's platform bridge (`apps/ui/src/platform/`) and `Player` interface stay. What follows guides the Android app *(planned)*.
- **Plain http:// is allowed** to any server, because most self-hosted servers have nothing else on a home network. The server picker warns, and asks again, before connecting over http:// to an address that isn't private (private and link-local ranges, 100.64.0.0/10, names without a dot, home-network suffixes).
- **Rejected:** HTTPS only (most home servers couldn't be reached), and http:// everywhere without a warning (a password sent in the clear across the internet with nothing said).
- **Builds are debug builds for sideloading** at first. Nothing proprietary goes in (no Google-only libraries such as the Cast SDK), so F-Droid stays possible. Which stores to publish to is decided later.
- **Sign-in:** the WebView holds the session cookie; the native player gets a stream token per playback, never the cookie.
- **What is native:** the player and the phone tab bar are the app's own views; every screen stays the server's UI, which answers touch like an app (press feedback, no overscroll stretch: DESIGN.md §12.2). Rejected: building the screens natively, a second UI to keep in step with every server version.
- **Only pages of the chosen server's origin get the bridge.**
- **The application ID is undecided** ([open question](roadmap.md#open-questions)).

### Desktop shell: Tauri with the web player

*2026-12-02*

- **Decision:** the desktop app is Tauri 2 with the web player by default, loading the UI from the server. libmpv may come later as an optional engine for a "play the original" mode.
- **Why:** on Linux, WebKitGTK with GStreamer decoded H.264, HEVC 8/10-bit, AV1, VP9 and 4K on VA-API with no extra dependencies, and the server covers its gaps (HDR tone mapping, stereo downmix). libmpv plays everything direct but costs ~50 MB and has no ABR.
- **Details:** the spike's README, at the git tag `archive/desktop-spike`.

### Native TV players are shelved

*2026-12-02*

- **Decision:** without a webOS 22 or Tizen 6.5 TV to test on, those TVs use hls.js in the server UI, and the server tone-maps or transcodes what MSE can't carry. Their shells and real-TV passes are on hold.
- **Consequences:** the Chromium 85 floor and the 10-foot UI stay, since Android TV and TV browsers use them too.

## Build, CI and container

### Debian 13 base

*2026-11-30*

- **Decision:** the dev, build and release images use Debian 13 "trixie".
- **Why:** it ships ffmpeg 7.1 and Mesa 25, so current AMD and Intel GPUs work without backports. A pinned ffmpeg build with every hardware backend remains the long-term plan *(planned)*.

### CI scope

*2026-12-02, amended 2026-12-03*

- **Every push to `main` and every PR** (except docs-only changes) runs the check on Linux x86_64 (`dev/truckbed check push`, in the dev image), clippy and the Rust tests on Linux aarch64, the Windows job (clippy, build, tests, with the toolchain from `rust-toolchain.toml`) and a test build of the release image for amd64, which is started once and must report healthy.
- **Weekly:** the Windows job and the advisory lookup, which also runs on version tags and on demand.
- **Publishing:** the release image (amd64 + arm64) is pushed for `v*` tags and on demand. A push to `main` publishes no release; an `:edge` image for amd64 follows each one that passes *(planned, [the demo follows `main`](#the-demo-follows-main))*.
- **Every push to `main` gets a result:** up to 100 pushes wait their turn behind the run in progress. Only a pull request's newer push cancels its older run.
- **Docs-only changes** run one small job with the two checks that read docs. **Publishing** waits for every other job.
- **Why:** Windows is a supported platform and the check on Linux only lints its `cfg(windows)` code, and only locally (clippy for `x86_64-pc-windows-gnu`), without building or running it; `dev/truckbed check` doesn't build the release image. Hosted runners are free for public repos.
- **Updates:** Dependabot (`.github/dependabot.yml`) opens weekly pull requests for crates, npm packages, the pinned actions and the base images.

### One check, and its runner shape before a push

- **Decision:** `dev/truckbed check` runs every step once in the dev image: lints, licenses, plugins, the UI, the Rust tests with the ones that run the real ffmpeg, codegen drift, license notices and the browser tests. It must pass on the final tree of a piece of work, before it is merged into `main` or handed over.
- **Before a push** it is `dev/truckbed check push`: the same steps with the browser tests in a hosted CI runner's shape (4 workers, held to 4 CPUs), so load and order match CI. It takes longer and runs once, right before a push. A pass on every CPU doesn't stand in for it: tests that only fail under a runner's load have reached CI that way.
- **There is no faster second check.** One was added when the check was slow, and regressions only the browser or real-tool tests see then sat in local commits until the push. The check is kept short instead: every step runs once, and a browser spec runs only on the tiers it depends on.
- **No check gates a single commit.** Commits on the way run the tests and browser specs they touch. Several worktrees building at once do the same, and the check runs once on the merged tree.
- **CI runs that check:** one Linux x86_64 job runs `dev/truckbed check push`. Linux aarch64 and Windows lint and test with the runner's pinned toolchain, as plain cargo steps. The project is written mostly with AI assistance and has no outside contributors yet, so nothing is kept for a machine without Docker.
- **The Windows lint** (clippy for `x86_64-pc-windows-gnu`) is part of the local check. CI's Linux job leaves it to the Windows job, which lints on Windows.
- **Browser specs run on the tiers they depend on:** a spec that asserts layout, overflow, accessibility, touch targets, focus or remote navigation, or pixels, or drives a control that differs between tiers, runs on every tier it differs on. A spec of behavior that is the same at every size runs on one. `apps/ui/playwright.config.ts` holds the routing, and a test checks it against the files.
- **Docs-only changes get a small CI job:** spelling, and the test that every setting's help link names a heading that exists (`dev/truckbed check docs`, on the host).
- **The pixel comparison has an explicit per-pixel threshold** (0.01), low enough that a background, accent or text color a few steps off fails, shown by tests that change one. At most ten pixels may differ, so one icon in another color fails too.

### Host toolchain

*2026-12-09*

- **Decision:** day-to-day work uses rustup, Node and pnpm on the developer's machine, pinned by `rust-toolchain.toml`, a Node version file and `packageManager`. The check runs in the dev image.
- **The dev image holds what depends on the machine:** the browser tests (pixel baselines, the Chromium 85 smoke) and the tests that run the real ffmpeg and ffprobe. It has the same pinned toolchains, so the [check](#one-check-and-its-runner-shape-before-a-push) runs there whole.
- **CI** runs the check in the dev image on x86_64, and clippy and the Rust tests on the runner's own pinned toolchain on aarch64 and Windows, which is where the host path is exercised.
- **Why:** a host toolchain is what Rust contributors expect, and editors and incremental builds work without a container in between. Text rendering follows the machine's FreeType, fontconfig and fonts, so pixel baselines taken on one machine fail on another; the real-tool tests should run the ffmpeg the release image ships ([Debian 13](#debian-13-base)).
- **Rejected:** making the baselines and real-tool tests independent of the host (a fight with every distribution's font stack and ffmpeg version).
- **Consequences:** the check and the browser specs need Docker. Host and image build into separate folders, since a host-built binary links the host's libc. The Rust version is stated in `rust-toolchain.toml` and in the `FROM rust:` lines of the two Dockerfiles, and the check fails when they differ, so a Dependabot bump of the base images needs the pin file bumped in the same pull request. The same holds for Node and `.node-version`.

### Dependency licenses and advisories

*2026-12-03*

- **Decision:** `dev/truckbed check` runs cargo-deny's license, source and wildcard checks (`deny.toml`) on the server workspace and on `plugin-api`. A crate with a license that isn't on the allow-list fails the check until someone reads the license and adds it. Known vulnerabilities (RustSec) are looked up by a separate CI job: weekly, on version tags and on demand.
- **Why:** the license answer depends only on `Cargo.lock`, so it belongs in the check. The advisory answer changes without the repo changing and needs the network, so in the check it would fail commits that touched nothing.
- **Current state:** every license in the tree is GPL-3.0-or-later compatible (the list is in `deny.toml`). The npm packages shipped in the UI are MIT, ISC, 0BSD or Apache-2.0, plus the two fonts under the SIL Open Font License; an allow-list check for those *(planned)*.
- **Notices:** the license texts of what ships are collected at build time, not committed: the UI build writes the npm packages' (`apps/ui/scripts/third-party-notices.ts`, which stops the build on a package with no license), and `dev/scripts/notices.sh` writes the crates' with cargo-about (`about.toml`). Both land in the UI build, so the binary embeds them, and Server → About links to them. A committed copy would go stale with every dependency update.

### Image name

*2026-11-29*

- **Decision:** the image is `ghcr.io/foreverfreed/truckbed`, from the repo `ForeverFreed/truckbed`.

### The container keeps all state in /config

*2026-12-03*

- **Decision:** settings, `setup-token`, `truckbed.db` (with the copies an upgrade makes of it, `truckbed.db.schema-<n>`), `truckbed.lock`, `metadata/` and `plugins/` all live in one volume, `/config` (the image sets `TRUCKBED_CONFIG_DIR` and `TRUCKBED_DATA_DIR` to it). `/cache` (transcodes) stays separate and isn't a declared volume; mount a tmpfs there.
- **Why:** one folder to mount and back up, and no anonymous cache volumes piling up.
- **Consequences:** native installs keep the platform's separate config and data folders; the server code doesn't care.

## Demo server and screenshots

### Demo visitors

*2026-12-25*

- **Decision** *(planned)*: `server.demo` lets anyone in without an account. "Try the demo" on the sign-in page makes a visitor: a throwaway account with one cookie and no password. It is off by default and applies when saved.
- **A visitor is an account** *(planned)*: watch state, resume points, playlists, history, devices and preferences are its own, by the rules every account follows. Two visitors share nothing.
- **Visitors have a role of their own** *(planned)*, "Demo visitor", made with the first visitor and edited like any role. It starts with file details, the library and plugin permissions, every settings area except Logs, and two remote streams.
- **A visitor lasts 24 hours after their last request** *(planned)*; then the account goes with everything it owns. Nothing else on the server resets. The 24 hours are fixed.
- **At most 500 visitors** *(planned)*: one more replaces the visitor idle longest, if that is over 15 minutes; else entering answers 503 `demo_full`. Entering is counted per address like sign-up, and the count and the insert are one transaction.
- **The server says it is a demo** *(planned)*: `GET /auth/options` and the account carry it. The UI shows a "Demo" badge and a notice that says what is kept: the address and the browser's name, until the visitor goes.
- **Switching it off** *(planned)* refuses every visitor's cookie at once. Their accounts go when their 24 hours are up.
- **Not for visitors** *(planned)*: required two-step sign-in doesn't ask them, and a visitor entering is no sign-up: no event and no notification.
- **Why:** a demo is for looking around without signing up, and accounts already keep each person's playback, history and settings apart.
- **Rejected:** one shared account with Activity filtered by cookie (everyone shares resume points); open sign-up (a form, a password hash per visitor, passwords to keep); entering on the first page load (crawlers would make accounts); a build feature (a second binary to test).

### What a demo visitor may read and change

*2026-12-25*

- **Decision** *(planned)*: a visitor reads every dashboard page except Logs and changes only their own data. The server enforces both; the UI follows it.
- **One gate for changes** *(planned)*: where a request's account is resolved, a visitor's request that isn't a read must be on a list of own-data routes (progress, playlists, views, preferences, devices, history, playbacks, signing out), or it gets 403 `demo_read_only`.
- **The list is closed** *(planned)*: a route added later is refused for visitors until it is put on the list. A test walks the whole API contract as a visitor.
- **Reads follow the role** *(planned)*: the visitor role holds the library and plugin permissions and the settings areas, so the routes every account uses serve the pages' data, with secrets masked as for anyone.
- **Three reads are refused whatever the role holds** *(planned)*, with 403 `demo_hidden`: the server log, the folder picker (it lists the machine's folders) and plugins' own routes (they run plugin code).
- **User pages are narrowed, not opened** *(planned)*: the role doesn't hold `manage_users`. Users, Statistics, Roles, Invites and Activity's playbacks answer a visitor with themselves and the accounts that aren't visitors, and with no email address.
- **A visitor's own profile is fixed** *(planned)*: name, picture, password, two-step sign-in and passkeys can't be set.
- **The controls stay** *(planned)*: a visitor sees the buttons an admin sees, and using one says the demo doesn't save changes. `DESIGN.md` §2.4 leaves out what a role doesn't manage; this role manages them and is stopped one step later.
- **Why:** showing the dashboard is the point of a demo. One closed list is easier to keep right than a rule in every handler.
- **Rejected:** hiding pages in the UI only; a role with no permissions plus view grants on every route; giving the role `manage_users` and narrowing every check; a read-only switch for roles in general (it wouldn't narrow user pages to oneself).
- **Consequences** *(planned)*: visitors can read setting values, folder paths as the server sees them and the machine's load graphs. An owner who minds takes that area out of the visitor role.

### The demo library

*2026-12-25*

- **Decision** *(planned)*: the demo and the README show freely licensed films only: Blender Studio's open movies (Caminandes as a series) and Netflix Open Content's Meridian and HDR Cosmos Laundromat. All are CC BY.
- **Only text is committed** *(planned)*: a list gives each file's address, checksum, license, the page that states it and its credit line, and the NFO files sit beside it. A script fetches films and artwork into a folder git ignores.
- **Stand-ins by default** *(planned)*: without `--films` the script makes a black clip of each film's real length, so screenshots and tests need the artwork only.
- **Credit where the film is shown** *(planned)*: each title's description ends with who made it and its license. A credits file made from the list is linked from the README.
- **Titles and artwork come from the NFO files and the studios** *(planned)*. The demo and the screenshot server run with TMDB off.
- **Left out:** Agent 327 (CC BY-ND: re-encoding it may count as a changed copy), share-alike works (a screenshot may count as an adaptation) and public domain features (free in the United States, not everywhere a server can be reached from).
- **Netflix's two files are taken from the folders that hold the CC BY text** *(planned)*. An older copy of Meridian in the same store carries a non-commercial, no-derivatives license; the list never points there.
- **Why:** CC BY asks for credit, a link to the license and a note of changes, which the credits give. Text the project wrote and files fetched by checksum keep media out of the repository and make every run the same.
- **Rejected:** TMDB for the demo's metadata (a network dependency, and terms that limit how long its data may be kept); committing the artwork.

### README screenshots are made by a script

*2026-12-25*

- **Decision** *(planned)*: `dev/truckbed screenshots` makes the README's images. It builds the [demo library](#the-demo-library) with stand-ins, starts a throwaway server, fills it through the API in a fixed order and captures each page in the dev image.
- **They are committed** *(planned)* in `docs/screenshots/`, so the README shows them without a build.
- **A weekly CI job remakes them** *(planned)*, and on demand. When an image differs from the committed one by more than half a percent of its pixels, the job opens a pull request with the files; the maintainer looks and merges.
- **Not part of the check** *(planned)*: a UI change doesn't fail for a stale README image, and the check needs no artwork from the network.
- **Why:** screenshots taken by hand on someone's own library go stale with every change to the look, and nobody else can remake them.
- **Rejected:** the README's images as pixel baselines (every UI change would fail until they are remade); a branch CI overwrites on every push (nobody looks before they are public); remaking on every UI commit (about 1.5 MB of images each time).

### The demo follows `main`

*2026-12-25*

- **Decision** *(planned)*: a demo server updates itself every night to the latest `main` that passed CI, with no command. One command does it at once.
- **CI publishes `:edge`** *(planned)*: every push to `main` that isn't docs-only and passes every job pushes `ghcr.io/foreverfreed/truckbed:edge` for amd64, labeled with its commit. Version tags publish the release image for both architectures.
- **The machine pulls, every night** *(planned)*: a systemd timer runs the update script from a clone of the repository. Nothing outside the machine holds a key to it.
- **The scripts match the image** *(planned)*: the update checks out the image's commit, so the compose file, the demo's settings and the library list are that commit's.
- **Qualities are made before the swap** *(planned)*: the update runs `prepare` from the incoming image at low priority while the running server keeps serving. Both images' folders sit side by side; the ones nothing leads to are deleted after the swap.
- **Proved by a visit** *(planned)*: after the swap the script enters as a visitor, starts a playback and fetches a segment. If that fails, the image before goes back with the database copy made before its migration, and updates stop until the owner clears a `hold` file.
- **The database is kept** *(planned)*: an update migrates it as any upgrade does. Visitors keep their cookie, watch state and playlists; a stream in progress ends with the container and the player starts it again where it was.
- **The demo's settings are in the repository** *(planned)*, beside its compose file. What belongs to one machine (its name, public address, proxies, the rate it may send) is in a file beside them that isn't tracked.
- **Why:** a demo behind `main` shows bugs that are fixed. Pulling keeps credentials off CI, and preparing with the incoming image means a visitor never meets a quality that isn't there.
- **Rejected:** CI signing in to the machine to deploy; a third-party updater with access to the Docker socket; preparing in CI (hours of runner time and tens of gigabytes of storage per change); resetting the database on every update.
- **Consequences** *(planned)*: a change to the encoder's arguments costs the demo machine hours of processor time before that commit is served. Running `prepare` on a faster machine and copying the folder over gives the same names.

## Superseded

- **MyFlix** (2026-11-29): the first working name, replaced by [TruckBed](#project-name).
- **"Midnight" purple theme and Light/OLED/High-contrast themes** (2026-11-29): replaced by [`DESIGN.md`](#designmd-is-the-ui-source-of-truth)'s dark amber look.
- **Warm amber as the default accent** (2026-11-30): replaced by [the logo's red](#the-accent-is-a-fill-and-a-text-color).
- **wouter, hand-rolled fetching and four global stylesheets** (2026-11-29): replaced by React Router, TanStack Query and CSS Modules over `tokens.css`.
- **Size budgets enforced in CI** (2026-11-30): now [report-only](#size-budgets-are-report-only).
- **Plugin pages opted out of the React Compiler** to fit the admin budget (2026-12-02): reverted when budgets became report-only.
- **Capacitor only as a fallback for mobile** (2026-12-02): both were built and compared; see [Mobile shell: Capacitor](#mobile-shell-capacitor).
- **`/config` plus `/data` volumes:** replaced by [one `/config` volume](#the-container-keeps-all-state-in-config).
- **Debian 12 "bookworm"** (the first base, never a decision): replaced by [Debian 13](#debian-13-base).
