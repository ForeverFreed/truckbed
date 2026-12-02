# AGENTS.md

Notes for AI agents (and humans) working in this repo. Read `PLAN.md` first. §0 lists decisions that are already made; don't relitigate them in code.

**Docs map:** `README.md` (what Nitrate is, running it, developing it), `PLAN.md` (decisions, architecture, phase status, open questions), `DESIGN.md` (UI source of truth), `docs/settings.md` (user-facing setting details), `IDEA.md` (the original brief, kept as written), `spikes/*/README.md` (spike verdicts, historical). When work changes what a doc says, update the doc in the same commit: phase status in `PLAN.md` §5, UI rules in `DESIGN.md` (bump its version, add a §20 row), and the README's feature list and screenshots when the user-visible app changes.

## Hard rules

- **Sandboxed toolchain.** Run cargo/pnpm/node/ffmpeg only through `dev/nitrate` (Docker). Don't install toolchains or packages on the host, and don't use the host's `cargo`/`node`.
- **Clean room.** Never copy, translate or consult Jellyfin (or Emby/Plex) source code for implementation. Nitrate is a ground-up design. Jellyfin's *published API docs* may be used only for a future, separate compat layer.
- **Generated files are never hand-edited:** `openapi.json`, `settings.schema.json`, `packages/api-client-ts/src/schema.d.ts`. Change the Rust source, run `dev/nitrate codegen`, commit both.
- **`dev/nitrate check` must pass before every commit.** It is exactly what CI runs.
- **Commits** carry `Co-authored-by: Claude <noreply@anthropic.com>` when AI-written. Don't push or open PRs unless asked.

## Conventions

- **Settings:** every setting is a field on a `SettingsSection` (`#[serde(default, deny_unknown_fields)]`, doc comment = help text, `x-restart` if it needs a restart, `x-rescan` if existing titles only pick it up from a metadata refresh), registered in `crates/server/src/config.rs`. No ad-hoc env vars or config files. The only exceptions are the bootstrap paths `NITRATE_{CONFIG,DATA,CACHE}_DIR`. A technical setting's `x-docs` link points at a heading in `docs/settings.md`; renaming a heading breaks that link.
- **API:** routes under `/api/v1`, `camelCase` JSON, errors as `ApiErrorBody { code, message }`. Every handler carries a `#[utoipa::path]`, so it appears in the contract.
- **UI:** `DESIGN.md` is the source of truth for all UI work (read §0–3 first, finish with the §19 checklist); it's a living document, so change it when the owner changes the design. Build from `@/components` (Radix wrappers), CSS Modules over `src/styles/tokens.css`, Lucide icons, React Router, and the TanStack Query hooks in `src/api/`, which are the only path to the server (through `@nitrate/api-client`). Every string goes in `src/i18n/` (`en.ts`, or for strings only lazy pages use, a module those pages import, like `account.ts` and `admin.ts`). A text field whose value lives in the URL keeps a draft with `useDraft` (`src/lib/useDraft.ts`): bound straight to the URL, it drops keystrokes on slow devices. Must run on Chromium 85 (2022 TVs): no logical shorthands or start/end offsets in CSS (DESIGN.md §18.1; stylelint and the budget script enforce it). `dev/nitrate ui-e2e` runs the Chromium 85 smoke and the Playwright axe/layout sweep. Virtualize long lists and keep the budgets (`apps/ui/scripts/check-budget.mjs`) green. Keep the initial chunk small: `Home`, `ProfileMenu`, `Toaster` and the Radix tooltip implementation are deliberately deferred with `lazy()` + `Suspense`. Don't statically import them from the app entry or shell; `Tooltip` renders its children while its implementation loads, and the toast store retains early messages.
- **Dev server for owner checks:** when asked to leave it running, use `NITRATE_DEV_VAAPI=1 dev/nitrate server` as a persistent background process and verify `http://127.0.0.1:8420/health`. `dev/nitrate check` can stop the container, so re-check health afterward and restart it if needed (unless the owner asks for it to stay down).
- **Platforms:** Linux first (x86_64 + aarch64), Windows must build and pass its tests. Wrap Unix-only code in `#[cfg(unix)]` with a Windows fallback.
- **Media in tests:** synthetic only (`dev/nitrate gen-media`). Never commit real media.