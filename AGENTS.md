# AGENTS.md

Notes for AI agents (and humans) working in this repo. Read [`docs/decisions.md`](docs/decisions.md) first: it lists decisions that are already made; don't relitigate them in code.

**Docs map:** `README.md` (what TruckBed is, running it, developing it), `docs/architecture.md` (how TruckBed is built and why), `docs/decisions.md` (decisions already made), `docs/roadmap.md` (status, what's next, open questions), `DESIGN.md` (UI source of truth), `docs/settings.md` (user-facing setting details), `docs/plugins.md` (plugin reference), `plugin-api/README.md` (writing plugins), `docs/IDEA.md` (the original brief, kept as written), `CONTRIBUTING.md` (how to contribute, for people), `SUPPORT.md`, `SECURITY.md` and `CODE_OF_CONDUCT.md` (community files). When work changes what a doc says, update the doc in the same commit: status in `docs/roadmap.md`, UI rules in `DESIGN.md` (bump its version, add a §20 row), and the README's feature list and screenshots when the user-visible app changes.

## Hard rules

- **Two toolchains.** Day-to-day work uses the host toolchain: rustup (`rust-toolchain.toml`), Node (`.node-version`) and pnpm (`packageManager`). The check, ffmpeg, the real-tool tests, the license notices and the browser tests run only in the dev image (`dev/truckbed <command>`). Don't install system packages or global tools without asking the owner.
- **Separate build folders.** The host builds into `target/`, the dev image into `dev/state/target`. Never point one side at the other's folder: a binary built on one side links that side's libc.
- **Clean room.** Never copy, translate or consult Jellyfin (or Emby/Plex) source code for implementation. TruckBed is a ground-up design. Jellyfin's *published API docs* may be used only for a future, separate compat layer.
- **Generated files are never hand-edited:** `openapi.json`, `settings.schema.json`, `packages/api-client-ts/src/schema.d.ts`. Change the Rust source, run `dev/truckbed codegen`, commit both.
- **`dev/truckbed check` must pass on the final tree of any work that changes code, scripts, tests or build files,** before it is merged into `main` or handed over. A commit that only touches prose docs (`*.md`) doesn't need it.
- **There is one check.** It runs every step once, in the dev image: toolchain pins, spelling, fmt, licenses, clippy (Linux and Windows targets), plugins, UI typecheck/lint (with knip)/build, Rust and real-tool tests, codegen drift, license notices, browser tests.
- **Several worktrees building at once** each run the tests and browser specs their change touches; the check runs once, on the merged tree.
- **A UI change also runs the specs it touches** before the commit: `dev/truckbed ui-e2e tests/<spec>.ts`.
- **`dev/truckbed check push` must pass before every push,** and is run only then. It is the same check with the browser tests in a hosted CI runner's shape (4 workers, held to 4 CPUs): what CI runs on Linux x86_64 (there the Windows job does the Windows lint). A pass on every CPU doesn't replace it ([decision](docs/decisions.md#one-check-and-its-runner-shape-before-a-push)).
- **Commits** carry `Co-authored-by: Claude <noreply@anthropic.com>` when a Claude model was used. Don't push or open PRs unless asked.

## Conventions

- **Settings:** every setting is a field on a `SettingsSection` (`#[serde(default, deny_unknown_fields)]`, doc comment = help text, `x-restart` if it needs a restart, `x-rescan` if existing titles only pick it up from a metadata refresh), registered in `crates/server/src/config.rs`. No ad-hoc env vars or config files; the env vars that do exist are listed under *Environment variables* below, and a new one gets added there. A technical setting's `x-docs` link points at a heading in `docs/settings.md`; renaming a heading breaks that link.
- **Settings startup reads:** a value that could stop the server from starting is checked when it is saved ([decision](docs/decisions.md#a-saved-setting-cant-stop-the-server-from-starting)).
- **API:** routes under `/api/v1`, `camelCase` JSON, errors as `ApiErrorBody { code, message }`. Handlers extract with `crate::extract`, not axum's own types. Every handler carries a `#[utoipa::path]`, so it appears in the contract. A route's request and answer types live beside it (as in `routes/history.rs`): new ones go there, and one in `dto.rs` moves when it is changed.
- **UI:** `DESIGN.md` is the source of truth for all UI work, and a living document: change it when the owner changes the design.
  - **Reading order.** Read `DESIGN.md` §0–3 first and finish with the §19 checklist.
  - **Building blocks.** Build from `@/components` (Radix wrappers), CSS Modules over `src/styles/tokens.css`, Lucide icons and React Router.
  - **Server access.** The TanStack Query hooks in `src/api/` are the only path to the server (through `@truckbed/api-client`).
  - **Player.** The player screen talks to its engine only through `Player` (`src/player/`).
  - **Platform.** Anything device-specific (TV detection, Back keys, full screen, media keys, capabilities) goes through `src/platform/`, which a native shell can override via its versioned bridge. New bridge members are optional and feature-detected.
  - **Strings.** Every string goes in `src/i18n/`: `en.ts`, or for strings only lazy pages use, a module those pages import (`account.ts`, `admin.ts`).
  - **URL-bound text fields** keep a draft with `useDraft` (`src/lib/useDraft.ts`). Bound straight to the URL, a field drops keystrokes on slow devices.
  - **Chromium 85** (2022 TVs) must run the UI: no logical shorthands or start/end offsets in CSS (`DESIGN.md` §18.1). Stylelint and the budget script enforce it.
  - **End-to-end tests.** `dev/truckbed ui-e2e` runs the Chromium 85 smoke and the Playwright axe/layout sweep.
  - **Long lists** are virtualized.
  - **Size budgets** (`apps/ui/scripts/check-budget.mjs`) are [report-only](docs/decisions.md#size-budgets-are-report-only): read the numbers, but don't trade features or React Compiler memoization for them. The script's Chromium 85 CSS guards still fail the build.
  - **Initial chunk.** `Home`, `ProfileMenu`, `Toaster` and the Radix tooltip implementation are deferred with `lazy()` + `Suspense`. Don't statically import them from the app entry or shell.
  - **Deferred pieces stay usable.** `Tooltip` and `AccountButton` render their control beside the deferred implementation, so the control stays one element when the code arrives, and the toast store retains early messages.
- **Platforms:** Linux first (x86_64 + aarch64), Windows must build and pass its tests. Wrap Unix-only code in `#[cfg(unix)]` with a Windows fallback.
- **Media in tests:** synthetic only (`dev/truckbed gen-media`). Never commit real media.

## Environment variables

These are the only env vars TruckBed reads. Anything else is a setting.

- **Bootstrap paths:** `TRUCKBED_{CONFIG,DATA,CACHE}_DIR`.
- **Setting overrides:** `TRUCKBED__<SECTION>__<KEY>` (e.g. `TRUCKBED__SERVER__BIND`), applied by the settings registry on top of `truckbed.toml`.
- **Runtime:** `RUST_LOG` overrides `logging.level` when it is set and not empty.
- **Build time:** `TRUCKBED_TMDB_API_KEY` (`option_env!`) replaces the bundled TMDB key.
- **Dev tooling:**
  - `TRUCKBED_DEV_VAAPI`, `TRUCKBED_DEV_VAAPI_DEVICE` and `TRUCKBED_DEV_HOSTNET` (`dev/truckbed`).
  - `TRUCKBED_DEV_MEDIA_SECONDS` (`gen-media.sh`).
  - `TRUCKBED_API_PROXY` (Vite).
  - `TRUCKBED_ENFORCE_BUDGETS` (`check-budget.mjs`).
- **Tests:**
  - `TRUCKBED_SAMPLE_MEDIA`, `TRUCKBED_TEST_PLUGINS`, `TRUCKBED_VAAPI_DEVICE` and `TRUCKBED_NVENC`.
  - The `E2E_*` variables in `dev/scripts/ui-e2e.sh` and `apps/ui/tests`.
  - `dev/truckbed` forwards none of these into the container; set them inside it with `dev/truckbed sh -c '...'`.

## Comments and docs

Comments are documentation, and the repo is public.

- **Describe the code as it is now.** Comments and docs don't cite plan phases or stage codes (Phase 4, D3, C0, 6d), commit hashes, dates or chat options, and don't narrate history ("now", "previously", "changed to"). Name the feature or link the doc section instead.
- **When a decision changes, update every place that states the old behavior.** Don't append a correction elsewhere.
- **Label what isn't built.** Anything not built yet is marked *(planned)*. Never describe it as existing.
- **Fixed means deleted.** A list of open work (known issues, a checklist, a plan's steps, audit findings) only shrinks: delete the entry in the commit that fixes it. Don't mark it fixed, tick it and keep it, or add a list of what was done. Git history is the record.
- **Every path or command a doc names must exist.** When you add a crate, a top-level folder or a doc file, update the README's layout and docs tables and the docs map above in the same commit.
- **Keep personal details out of tracked files.** That covers the maintainer's machines, hostnames, network, hardware and schedule, in docs, comments, fixtures and screenshots alike.
- **Keep bullets short.** One rule or fact per bullet, under about 300 characters. Link to the authoritative section instead of restating it.

## Code hygiene

- **Reuse before adding.** Search `src/lib`, `src/platform`, existing CSS modules, Rust sibling modules and test helpers before writing a helper, class or harness. If something needs a second copy, turn it into a shared component, token or module.
- **One source of truth.** Use the API types generated in `@truckbed/api-client`; never redeclare them or cast with `as unknown as`/`as never`. If a type is wrong, fix the Rust schema.
- **Derived lists.** Rust lists and names come from their enum or constant, or an exhaustive test ties them to it. Don't document values the code can't produce.
- **Dead code.** When you remove the last user of an export, dependency, CSS class, i18n key or config entry, delete it in the same commit. A crate goes under `[dependencies]` only if non-test code uses it.

## Server correctness

- **Atomic limits.** Enforce limits and invariants in one step: one SQL statement, an `IMMEDIATE` transaction, or a permit taken before the first `.await`. Never count, await, then insert (transcode slots, the last-admin guard, first-run setup).
- **ffmpeg runs.** Every ffmpeg/ffprobe run goes through a shared concurrency limit, and identical runs already in flight are merged. Temp files get unique names, never a fixed `<name>.tmp`.
- **Blocking I/O.** No `std::fs` or blocking `Path::exists`/`is_dir` calls inside async functions. Use `tokio::fs` or `spawn_blocking`.
- **Secret files.** A file that can hold secrets (`truckbed.toml`, tokens) is written with mode 0600 on Unix, and a rewrite keeps the existing file's mode.
- **Timeouts.** Every await on something the server doesn't control (a provider, a mail server, a plugin call, a child process) has a wall-clock limit.
- **Addresses in errors.** An HTTP client error loses its URL (`without_url()`) before it is logged or shown: addresses carry keys and tokens.
- **Second routes.** Another way to the same data (an import, a bulk form, a stream) runs the same checks as the first.

## Tests and CI

- **Fail, don't silently pass.** A test or script that can't do its job fails or shows as skipped; it never returns early as a pass. Gate real-tool tests with `#[ignore = "needs …"]` and run them with `--include-ignored` where the tool exists. Every wait loop ends with an explicit failure.
- **No fixed sleeps.** Wait for something observable (`expect.poll`, `waitForFunction`, a status endpoint). To assert that something did *not* happen, first wait for a later event that does.
- **Status before body.** Check the HTTP status before asserting on body fields, and never turn a failed JSON parse into `Null`.
- **Refusal tests.** A test of a refusal fails when the guard is removed: it aims at something the caller could otherwise reach, with a real object.
- **Limits under load.** Every cap and single-use counter has one test with overlapping requests, as in `crates/api/tests/api/limits.rs`.
- **One API test binary.** The API's integration tests are modules of `crates/api/tests/api/main.rs`: a new file goes in that folder and gets a `mod` line there. A file directly under `tests/` becomes a test binary of its own and links the whole server again.
- **Shared e2e server.** Every spec runs against one server, in parallel, except `*.firstrun.spec.ts`, which get a server of their own that isn't set up. A test that changes what other tests' pages show (a server setting, an installed plugin, a paused worker, a theme offered to everyone) goes in a `*.alone.spec.ts` file and restores the server in a `finally`; otherwise fake the answer with `page.route`.
- **A playback ends with its test.** Specs take `test` from `apps/ui/tests/test.ts` (the lint refuses Playwright's own), which ends what the test's pages played; a context a test makes itself and plays in goes through `playbacks.watch(...)`. A playback left on the shared server fails the phase by name.
- **Spec routing.** A spec runs at every tier unless `ROUTED` in `apps/ui/playwright.config.ts` names the tiers it depends on: one for behavior that is the same at every size. Pure logic with no page goes in `LOGIC`. A whole spec is never skipped at runtime. `tests/routing.spec.ts` checks the names.
- **Iterate narrow, finish wide.** While fixing a failing spec, rerun that spec (`dev/truckbed ui-e2e tests/<spec>.ts`), not the whole check. Run the check once, on the final tree, and `dev/truckbed check push` once before the push.
- **Pixel baselines** are updated with a narrowed run (`dev/truckbed ui-e2e tests/pixels.spec.ts --update-snapshots`), for every tier, and the PNGs are looked at before they are committed.
- **Pin build inputs.** Actions are pinned by commit SHA and base images by version or digest. Dependabot (`.github/dependabot.yml`) updates them.
- **Toolchain pins move together.** The Rust version in `rust-toolchain.toml` and the Node major in `.node-version` match the `FROM` lines of `dev/Dockerfile` and `docker/Dockerfile`; the check fails when they differ.

## UI rules

These add to the **UI** convention above.

- **Focus.** Never set `outline: none` without a replacement at least as visible as the 2px focus ring (DESIGN.md §12.3). That includes invalid, selected and highlighted states.
- **Screen edges.** Anything sticky or fixed to a screen edge adds the safe-area and overscan insets, not just `--topbar-h`/`--tabbar-h`.
- **i18n strings.** Every value is a complete phrase translators can reorder: no fragments glued together in JSX, no leading spaces or colons. A key from a lazy bundle (`admin.ts`, `account.ts`) is used only in a module that imports that bundle.
- **Lazy bundle check.** The UI lint runs `apps/ui/scripts/check-i18n-bundles.mjs`: a module naming a lazy-only key must import the bundle itself. A bundle reached through another module's imports doesn't count.
- **Live regions.** A live region stays mounted (only its text changes), and never sits on a value that changes more than about once a second.
- **Mutations.** Toasts, Undo and cache writes go in `useMutation`'s own callbacks (or after `mutateAsync`), not per-call `mutate` callbacks that die on unmount. Mutations that write the same resource share a `scope`, so they run in order.
- **Offline state.** Only a real network failure marks the server unreachable. A proxy's 502/503/504 is an HTTP error, not "offline".
- **Code that loads later.** Every `lazy()` and dynamic `import()` has a failure path the viewer can recover from: a boundary for a component (DESIGN.md §9, page stopped), a handled rejection for anything else.
- **Writes from queries.** Data that decides a write (a resume position, a chosen folder) never comes from a stale or placeholder query: wait for the fresh answer (`isPlaceholderData`).
- **Form dialogs** are mounted only while open (`{editing && <RoleDialog … />}`), so a reopened one starts clean.

## Maintainer only

These apply only in the maintainer's own environment.

- **Dev server for owner checks:** when asked to leave it running, use `TRUCKBED_DEV_VAAPI=1 dev/truckbed server` as a persistent background process and verify `http://127.0.0.1:8420/health`. `dev/truckbed check` can stop the container, so re-check health afterward and restart it if needed (unless the owner asks for it to stay down).
