# Nitrate

An open-source media server for movies and TV, written in Rust and built for Linux and Docker first. Status: **Phase 0** (walking skeleton). Nothing to see as a user yet. See [`IDEA.md`](IDEA.md) for the vision and [`PLAN.md`](PLAN.md) for the architecture, decisions and roadmap.

> "Nitrate" is a working name. See PLAN.md §6 before using it anywhere public.

## Layout

| Path | What |
|---|---|
| `crates/core` | Domain types shared by server and clients |
| `crates/settings` | Settings registry: typed sections, file/env layering, JSON Schema |
| `crates/api` | axum routes + the OpenAPI contract |
| `crates/server` | The `nitrate-server` binary: CLI, UI serving, lifecycle |
| `apps/ui` | React UI shared by every client (web, TV, desktop, mobile) |
| `packages/api-client-ts` | Typed TS client, **generated** from `openapi.json` |
| `openapi.json`, `settings.schema.json` | **Generated**, committed, checked in CI |
| `docker/` | Container image, entrypoint, compose examples |
| `dev/` | Sandboxed dev toolchain and scripts |

## Development

Everything runs in a Docker dev container (`dev/Dockerfile`). Nothing is installed on the host; caches and build output go to `dev/state/`.

```sh
dev/mf image        # build the dev image (once, and when dev/Dockerfile changes)
dev/mf check        # everything CI runs
dev/mf codegen      # regenerate openapi.json, settings.schema.json, TS client
dev/mf ui           # build the web UI into apps/ui/dist
dev/mf server       # run the server on http://127.0.0.1:8420 (serves apps/ui/dist)
dev/mf ui-dev       # Vite dev server on http://127.0.0.1:5173 (with dev/mf server running)
dev/mf gen-media    # synthetic sample library in dev/state/media
dev/mf cargo test -p nitrate-settings   # any command
```

## Running

```sh
docker build --network host -f docker/Dockerfile -t ghcr.io/foreverfreed/nitrate:dev .
docker run --rm -p 8420:8420 -v ./config:/config -v ./data:/data \
    -v /path/to/media:/media:ro ghcr.io/foreverfreed/nitrate:dev
```

**First run:** open `http://<host>:8420`. You'll be asked for a one-time setup token, which proves you're the server owner. It's printed in the server log and saved in the config folder (`docker exec <container> cat /config/setup-token`). Then add libraries using the paths *inside the container* (e.g. `/media/movies`).

See `docker/compose.yaml` (plus `compose.nvidia.yaml` for NVIDIA). The container drops to `PUID`/`PGID` (default 1000), keeps state in `/config`, `/data` and `/cache`, and has a built-in `HEALTHCHECK`.

### Configuration

Settings come from built-in defaults, then `<config dir>/nitrate.toml`, then environment variables `NITRATE__<SECTION>__<KEY>`:

```toml
[server]
name = "Living Room"
bind = "0.0.0.0:8420"

[logging]
level = "info"
format = "json"

[library]
scan_interval_minutes = 360   # periodic rescan; NFS/SMB shares don't report changes
probe_concurrency = 2

[metadata]
tmdb_api_key = "..."          # your TMDB key (v3 key or v4 token); empty = local NFO/art only
language = "en-US"
```

**Metadata:** local `.nfo` files and artwork (`poster.jpg`, `fanart.jpg`, `<name>-poster.jpg`, ...) always win. TMDB fills in the rest when a key is available: set your own as above, or build with `NITRATE_TMDB_API_KEY=<key>` to bake in a project key. A key is free from themoviedb.org → Settings → API.

`settings.schema.json` documents every setting. `nitrate-server settings` prints the effective values. Unknown keys are errors, so typos don't fail silently.

## License

GPL-3.0-or-later. See [`LICENSE`](LICENSE).