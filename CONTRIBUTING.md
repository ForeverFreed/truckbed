# Contributing to TruckBed

TruckBed welcomes contributions to its development, and we're always looking for more experienced developers to help build a better media server!

TruckBed is still in early development, so please open a pull request for anything you'd like to change: new features, bug fixes, documentation edits. Pull requests make it easy for us to follow what changed, and they run the automated checks.

For questions, use [Discussions](https://github.com/ForeverFreed/truckbed/discussions); [`SUPPORT.md`](SUPPORT.md) says what goes where. Security problems are reported privately: see [`SECURITY.md`](SECURITY.md). Everyone taking part follows the [code of conduct](CODE_OF_CONDUCT.md).

## Before you start

- **Just open a pull request.** You don't need an issue or a discussion first, for a fix or for a feature. It's too early in the project for that much process.
- **Worth a look first:** [`docs/decisions.md`](docs/decisions.md) lists what's already been decided, and [`docs/roadmap.md`](docs/roadmap.md) what's planned and in which order.
- **UI changes follow [`DESIGN.md`](DESIGN.md).** It is the source of truth for how the interface looks and behaves on every screen, from phones to TVs.

## Setting up

Linux is the main development platform. Install on your machine:

- **rustup.** It reads [`rust-toolchain.toml`](rust-toolchain.toml) and installs the pinned Rust, rustfmt, clippy and targets the first time you run `cargo`.
- **Node 24** ([`.node-version`](.node-version)) and **pnpm through corepack** (`corepack enable`). The pnpm version comes from `packageManager` in `package.json`.
- **The MinGW-w64 C compiler** (`x86_64-w64-mingw32-gcc`), optional: without it `dev/truckbed check quick` says it skipped the Windows-target lint, which CI still runs.
- **`cargo-deny`** at the version `ARG CARGO_DENY` pins in `dev/Dockerfile` (`cargo install --locked cargo-deny@<version>`).
- **bash**, and **Docker** for the dev container behind `dev/truckbed`. The container holds what depends on the machine: ffmpeg, headless Chromium and the browser tests. You don't install those. The quick check runs without Docker.

The host builds into `target/` and the container into `dev/state/target`, so don't point one at the other's folder.

```sh
dev/truckbed image       # build the dev container (once, and when dev/Dockerfile changes)
dev/truckbed gen-media   # make a small synthetic sample library
dev/truckbed ui          # build the web UI (the server serves it, so do this before the server)
dev/truckbed server      # run the server on http://127.0.0.1:8420
```

To run one crate's tests: `cargo test -p truckbed-db`. The README's [Development](README.md#development) section lists the other commands.

Make room for the first run. Measured on Linux x86_64, from empty build folders, with the crates and npm packages for the host already downloaded:

| First run of | Disk | Time |
|---|---|---|
| `dev/truckbed check quick` | 14 GB in `target/`, 0.4 GB in `node_modules` | 18 minutes with `CARGO_BUILD_JOBS=4` while other builds ran |
| `dev/truckbed image` | 4.3 GB | not measured |
| `dev/truckbed ui-e2e tests/settings.spec.ts`, after the two above | 2.7 GB in `dev/state/target`, 0.8 GB of crates, 0.7 GB of test browsers | 6 minutes |

The last two are for browser specs, so only for changes that need them. Build folders grow as the code changes.

## Making a change

1. Fork the repository and create a branch from `main`.
2. Make your change, with tests for what it fixes or adds.
3. Update the docs that describe what you changed, in the same pull request.
4. Run `dev/truckbed check quick`: formatting, lints, the license check, the Rust tests, codegen drift and the UI build, on your machine. It has to pass. If your change touches the UI, run the browser specs it affects too, after the quick check, which builds the UI they use: `dev/truckbed ui-e2e tests/<spec>.ts`. CI runs the quick check and the dev container's part (the tests that run the real ffmpeg, the license notices and every browser test) on your pull request, so you don't need the full `dev/truckbed check`.
5. Open a pull request that says what the change does and why. Keep it to one subject; two unrelated fixes are two pull requests.

## Rules

[`AGENTS.md`](AGENTS.md) has the full working rules, written for people and AI agents alike. The ones that matter most:

- **Clean room.** TruckBed is a ground-up design. Don't copy, translate or consult the source code of Jellyfin, Emby or Plex.
- **Generated files are never edited by hand.** `openapi.json`, `settings.schema.json` and `packages/api-client-ts/src/schema.d.ts` come from the Rust code: change that, run `dev/truckbed codegen`, and commit both.
- **Test media is synthetic.** Never commit real films, shows or music; `dev/truckbed gen-media` makes what the tests need.
- **Linux first, Windows too.** Linux (x86_64 and aarch64) is the main target, and the server must also build and pass its tests on Windows.
- **No personal details in the repository:** hostnames, addresses, hardware and the like stay out of code, docs, test data and screenshots.

## AI assistance

TruckBed is heavily built using AI assistance. With this in mind, we welcome AI-assisted contributions, and we ask three things of them:

- **Review and monitor the model's work while it runs.** You are the author of the pull request and answer for everything in it.
- **Keep the change narrow.** Confirm that the code being changed is limited to the feature or bug fix you're working on.
- **Say so.** Mention in the pull request that AI assistance was used. If your tool adds a `Co-authored-by` line to its commits, leave it in.

We also request (but do not require) that AI-assisted contributors use sufficiently capable coding models, with coding benchmark results in the range of modern Claude Sonnet models or better.

Point your agent at [`AGENTS.md`](AGENTS.md): it holds the rules above and the conventions for each part of the code.

## License

TruckBed is [GPL-3.0-or-later](LICENSE). The plugin interface and SDK in `plugin-api/` are MIT OR Apache-2.0, so that plugins can use any license.

By opening a pull request you agree that your contribution is licensed under the license of the part of the repository it changes. There is nothing to sign.
