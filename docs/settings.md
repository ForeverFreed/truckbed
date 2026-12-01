# Settings: the details

The dashboard (Server → each page) explains every setting in one line. This page has the
longer story for the technical ones; their "Learn more" links land here.

Every setting can also be set in `nitrate.toml` (in the config folder) or with an environment
variable, `NITRATE__<SECTION>__<KEY>`, e.g. `NITRATE__TRANSCODING__MAX_HEIGHT=1080`.
Environment variables win over the file, and the dashboard shows those settings read-only.
`settings.schema.json` in the repository lists every setting with its default.

## Graphics card

`transcoding.hardware_acceleration`: `auto` (default), `none` or `vaapi`.

Converting video ("transcoding") is needed when a device can't play a file as it is: an
unsupported codec, too high a bitrate for the connection, or subtitles that must be drawn
into the picture. A graphics card does this many times faster than the processor and uses
far less power.

- **auto** uses VAAPI (AMD and Intel graphics on Linux) when a test conversion at startup
  works, otherwise the processor.
- **vaapi** insists on it and logs an error when it doesn't work.
- **none** always uses the processor.

If the card fails on one file, that playback continues on the processor. Server → Transcoding
shows what was found and why a card isn't used.

In Docker, pass the card in: `--device /dev/dri` (plus the `render` group). NVIDIA (NVENC) and
Intel QSV support are planned.

## Processor encoding speed

`transcoding.software_preset`: an x264 preset, default `veryfast`.

When the processor converts video, faster presets use less CPU but give a larger, softer
picture at the same bitrate. `veryfast` keeps several 1080p streams realtime on a modern
desktop processor. Go slower only if the processor has headroom: a conversion that can't keep
up with playback stutters (the server then offers lower qualities first).

## Qualities per playback

`transcoding.abr_renditions`: 1–5, default 4.

Each playback that needs converting offers a ladder of qualities: the best one this device can
show on top, then 1080p, 720p, 480p and 360p below it. The player steps down when the
connection or the converter can't keep up, and back up when it can. Only the quality a player
is actually using gets converted, so a longer ladder costs nothing until it's used.
`1` turns switching off: one quality per playback.

## Index for fast seeking

`library.extract_keyframes`: default on.

After a scan, the server reads each video once in the background to note where its keyframes
are. With that index it can repackage a file without converting it and still let players seek
anywhere and switch quality cleanly. Turning it off saves that one read per file (useful on
very slow network shares); such files are converted instead when repackaging would be needed.

## Your TMDB API key

`metadata.tmdb_api_key`: empty by default.

Nitrate ships with its own key for The Movie Database. If you have your own (free at
themoviedb.org → Settings → API), set it here: either the v3 "API key" or the v4 "API read
access token" works. The key is never shown again or included in settings exports.

## Metadata settings and existing titles

Fetch details from TMDB, Metadata language and Download artwork are used whenever Nitrate looks
a title up. New titles get the new settings straight away; titles already in your libraries
keep the details they were given until their metadata is refreshed. After you change one of
these (and restart), the dashboard offers **Refresh all metadata**, which rescans every library
and looks every title up again. On a big library that takes a while: it runs in the background
and Activity shows its progress.

## Listen address

`server.bind`: default `0.0.0.0:8420`.

`0.0.0.0` listens on every IPv4 network the machine has; `[::]` listens on IPv6 (and IPv4 too
on most Linux systems); `127.0.0.1` only accepts connections from the same machine (useful
behind a reverse proxy on the same host). Changing it needs a restart, and after that the
dashboard is at the new address.

## HTTPS-only sign-in cookie

`auth.secure_cookies`: default off.

Browsers sign in with a cookie. Turn this on when Nitrate is reached over HTTPS, usually
through a reverse proxy (Caddy, nginx, Traefik) that handles the certificate: the browser
then never sends the cookie over plain HTTP. Leave it off if you also reach the server over
plain `http://` on your network, or sign-in won't stick there.

## Log detail

`logging.level`: default `info`.

One of `error`, `warn`, `info`, `debug` or `trace`, from quietest to noisiest. It can also
be set per part of the server, e.g. `info,nitrate_transcode=debug` logs the ffmpeg command
lines of each conversion. The `RUST_LOG` environment variable, when set, wins. Server → Logs
shows the recent log live.
