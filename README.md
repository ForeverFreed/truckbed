# MyFlix

An open-source media server for movies and TV, written in Rust and built for Linux and Docker first. Status: **Phase 0** (walking skeleton). Nothing to see as a user yet. See [`IDEA.md`](IDEA.md) for the vision and [`PLAN.md`](PLAN.md) for the architecture, decisions and roadmap.

> "MyFlix" is a working name. See PLAN.md §6 before using it anywhere public.

## Layout

| Path | What |
|---|---|
| `crates/core` | Domain types shared by server and clients |
| `crates/settings` | Settings registry: typed sections, file/env layering, JSON Schema |
| `crates/api` | axum routes + the OpenAPI contract |
| `crates/server` | The `myflix-server` binary: CLI, UI serving, lifecycle |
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
dev/mf cargo test -p myflix-settings   # any command
```

## Running

```sh
docker build --network host -f docker/Dockerfile -t ghcr.io/foreverfreed/myflix:dev .
docker run --rm -p 8420:8420 -v ./config:/config -v ./data:/data ghcr.io/foreverfreed/myflix:dev
```

See `docker/compose.yaml` (plus `compose.nvidia.yaml` for NVIDIA). The container drops to `PUID`/`PGID` (default 1000), keeps state in `/config`, `/data` and `/cache`, and has a built-in `HEALTHCHECK`.

### Configuration

Settings come from built-in defaults, then `<config dir>/myflix.toml`, then environment variables `MYFLIX__<SECTION>__<KEY>`:

```toml
[server]
name = "Living Room"
bind = "0.0.0.0:8420"

[logging]
level = "info"
format = "json"
```

`settings.schema.json` documents every setting. `myflix-server settings` prints the effective values. Unknown keys are errors, so typos don't fail silently.

## License

GPL-3.0-or-later. See [`LICENSE`](LICENSE).
