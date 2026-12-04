# D0: Does the DESIGN.md stack run on Chromium 85 within budget?

> **Historical record.** This spike was done on 2026-11-30 and its verdict was adopted
> ([`docs/decisions.md`](../../docs/decisions.md#size-budgets-are-report-only)). The real UI lives in `apps/ui`; figures below describe the app as it was
> then, not today. Current budgets are in `apps/ui/scripts/check-budget.mjs`.

Throwaway spike for the UI stack decision. A minimal app using exactly the stack `DESIGN.md` locks in:
React 19, React Router 8, TanStack Query 5, i18next/react-i18next, Radix (`radix-ui`: dropdown
menu, dialog, slider, tooltip), lucide-react, CSS Modules through Lightning CSS, and self-hosted
fonts from `@fontsource`. Built with `target: chrome85` and run in a real Chromium 85 build.

Run (from the repo root):

```sh
dev/truckbed sh -c 'cd spikes/d0-stack && pnpm install --ignore-workspace && npx vite build && node smoke.cjs'
```

`smoke.cjs` serves `dist/` and drives Chromium 85.0.4183.0 (snapshot r782797, unpacked in
`dev/state/chromium85` by `dev/scripts/chromium85.sh`) with puppeteer-core 5.2.1, the release
built for Chromium 85, so the DevTools protocol matches.

## Results (2026-11-30)

**Runs on Chromium 85.** No errors, no console errors. Checked:
- i18n plurals ("2 episodes")
- a TanStack Query fetch
- search params through the router (`?sort=year`), then a route change, and Back restoring the
  param
- Radix: the dropdown menu opens and takes arrow-key focus; Enter opens a dialog; Esc closes it;
  the slider moves with arrow keys; a tooltip shows on focus
- the self-hosted font loads, and logical padding computes correctly

**APIs newer than Chromium 85 in the bundle:** none. Grepping the output for `.at(`, `toSorted`
and `toReversed` finds only Radix's own `OrderedDict` class methods, not the built-ins. No polyfills
needed today; `apps/ui/src/polyfills.ts` only becomes necessary when a dependency starts needing
one, and the Chromium 85 smoke test in CI is what will tell us.

**CSS (Lightning CSS, `targets: chrome 85`):**
- Logical longhands (`margin-inline-start`, `inline-size`, `block-size`…) pass through unchanged;
  Chromium has had them since 69.
- Shorthands that arrived in Chromium 87 (`padding-inline`, `margin-block`) are expanded to
  longhands. `inset` and `inset-inline` are lowered to physical properties, and nesting is
  flattened.
- Logical **border radii** (`border-start-start-radius`) become a bulky `:lang()` RTL fallback
  (several rules per declaration). Use physical radii; they're symmetric in practice anyway.
- `aspect-ratio`, `:is()/:where()/:has()`, container queries and a bare `:focus-visible` have no
  fallback, so stylelint must ban them (DESIGN.md §18.1).

**Bundle cost**, gzip -9, each library in its own chunk:

| Library | KB |
|---|---|
| react + react-dom | 62.3 |
| radix-ui (menu, dialog, slider, tooltip) | 27.2 |
| @floating-ui (used by Radix menus/tooltips) | 12.0 |
| i18next + react-i18next | 15.7 + 2.6 |
| react-router | 13.6 |
| @tanstack/react-query | 10.8 |
| lucide-react (2 icons) | 1.9 |
| **Total, before app code** | **~146** |

The current app ships 81.5 KB initial, of which ~62 KB is React, so the app code is ~20 KB. The
same app on the new stack lands around **150–170 KB initial**. The 100 KB CI budget can't hold the
stack DESIGN.md locks in.

**Fonts:** Atkinson Hyperlegible Next, latin subset, ~12.5 KB per weight (400/600/700 used: ~37
KB). JetBrains Mono latin 400: 21 KB, only fetched when mono text renders. `latin-ext` faces are
declared with `unicode-range`, so they download only for titles that need them.

## Verdict: VALIDATED, with a budget change

### What worked
- The whole locked stack runs on Chromium 85 unmodified, with keyboard handling intact.
- Lightning CSS lowers what DESIGN.md asks for (logical properties, `inset`, nesting).

### What didn't
- The 100 KB initial-JS budget. New budget, logged in the decisions log: **180 KB** initial JS (DESIGN.md
  ceiling 200 KB), 300 KB total JS, 130 KB for the HLS engine (unchanged), 30 KB CSS, 80 KB fonts.

### Surprises
- Logical border radii compile to a `:lang()` list; avoid them.
- React Router is now at v8; `BrowserRouter` declarative mode is enough (no data router needed:
  TanStack Query does the data loading).

### Recommendation for the real build
- Adopt the stack as locked. Keep Radix components that only open on demand (dialog, slider,
  select) out of the entry chunk; the shell needs only menu and tooltip.
- Bundle the fonts from `@fontsource` through Vite (hashed, self-hosted, cacheable forever), and
  preload the 400 weight.
- Turn `smoke.cjs` into a Chromium 85 smoke test run by `dev/truckbed check`, against the real UI.
  (Done: `apps/ui/tests/chromium85.cjs`, run from `dev/scripts/ui-e2e.sh`.)
