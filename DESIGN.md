# DESIGN.md — TruckBed UI Source of Truth

> **Status:** Living document. Version 0.63.
> **Audience:** Human contributors *and* AI agents.
> **Rule zero:** If code and this document disagree, this document wins. Fix the code, or open a PR to change this document. Never silently diverge.

### Locked decisions (v1)

| Area | Decision |
|---|---|
| Project name | TruckBed |
| Frontend stack | React 19 + Vite + TypeScript (strict), built as a static SPA served by the Rust server. Styling with **CSS Modules** + CSS custom properties. |
| Component base | **Radix Primitives** (headless, unstyled) for menus, dialogs, popovers, tooltips, selects, tabs, toggles, sliders. All styling comes from this document. |
| Core libraries | React Router (routing, URL state), TanStack Query (data fetching, caching, stale-while-revalidate), TanStack Virtual (long lists/grids), react-i18next (strings) |
| Theme | **Eleven built-in themes**, dark, light and animated, plus custom ones a server makes. TruckBed Dark is the default (Section 4.2). |
| Accent | The logo's red `#D40000` in the default theme, as a fill only; text, icons and focus rings use `--accent-text`. Each theme has one accent |
| UI font | Atkinson Hyperlegible Next, self-hosted |
| Mono font | JetBrains Mono, self-hosted |
| Icons | Lucide (`lucide-react`), bundled |
| Supported clients (all **MUST** at v1) | Desktop browser, tablet, phone browser, TV / 10-foot (remote / D-pad) |
| Oldest engine | **Chromium 85** (Samsung Tizen 6.5, 2022 TVs; LG webOS 22 is Chromium 87). Everything below MUST work there; see Section 18.1. |
| Technical badges on cards | **Off** by default; per-user toggle to enable |

---

## 0. How to use this document (read first)

1. **Read Sections 1–3 before any UI work.** They are short and they decide most questions.
2. **Keywords:** **MUST** / **MUST NOT** are hard rules; violating one is a bug. **SHOULD** is the default; deviate only with a written reason in the PR. **MAY** is optional.
3. **Never invent values.** Every color, size, space, radius, shadow, duration and z-index comes from the tokens in Section 4. If a token is missing, stop and propose one in this file. Do not hard-code a one-off.
4. **Reuse before you create.** Before writing a new component, search the codebase for an existing one (Section 6). Two components that do the same thing is a bug.
5. **Every view ships with every state.** Loading, empty, error, partial, and offline (Section 9). A view with only a happy path is unfinished.
6. **Finish with the review checklist** (Section 19). Take a screenshot at each breakpoint and check it against this document before you call work done.
7. **When unsure, pick the quieter option.** Less color, less motion, fewer words, fewer borders.

---

## 1. Product principles (in priority order)

When principles conflict, the higher one wins.

1. **The media is the interface.** Posters, backdrops and stills carry the color and personality. The UI chrome is neutral and steps back. If a screenshot's most eye-catching thing is a button, gradient or badge rather than artwork, it's wrong.
2. **Fast beats fancy.** Perceived speed is a feature. Instant feedback, optimistic updates, no blocking spinners where a skeleton or cached data will do.
3. **Simple by default, powerful on demand.** The everyday user never *has* to see an advanced option. The power user can always *reach* one in at most two actions or one keystroke.
4. **Consistency over cleverness.** The same action looks and behaves the same everywhere. A pattern learned once works on every screen.
5. **Respect the user's machine and attention.** No external requests for fonts, icons or analytics. No nagging, no unsolicited popups, no autoplaying audio, no dark patterns.
6. **Every input method is first-class.** Desktop, tablet, phone and TV are all v1 targets. Mouse, touch, keyboard, and remote/D-pad all work fully (Section 12). No client is "later".

---

## 2. Two users, one interface

### 2.1 The everyday user ("Sam")
Wants to find something and press play. Doesn't know what a codec or a transcode is, and shouldn't need to.

### 2.2 The power user ("Riley")
Runs the server. Manages libraries, fixes metadata, reads logs, cares about bitrates, and lives on the keyboard.

### 2.3 Progressive disclosure rules
- **MUST:** Primary flows (browse → details → play → resume) contain zero technical jargon and zero advanced controls.
- **MUST:** Advanced information lives one layer down, in a consistent place:
  - **"More info" / ⓘ panels** for technical media details (codec, bitrate, container, file path, streams).
  - **"Advanced" disclosure sections** at the bottom of settings pages, collapsed by default.
  - **Context menus** (right-click, long-press, `.` key, or the ⋯ button) for secondary actions.
  - **Command palette** (`Ctrl/⌘+K`) that can reach *every* action and setting.
- **MUST NOT:** Hide a feature *only* behind a keyboard shortcut or right-click. Every action has a visible path somewhere.
- **MUST NOT:** Use a global "Simple mode / Expert mode" switch. Disclosure is per-feature, not a mode.
- **SHOULD:** Remember disclosure state per user (an expanded "Advanced" section stays expanded next time).
- **MUST:** Offer a per-user **"Show technical badges on cards"** toggle (4K, HDR, Dolby Vision, Atmos, etc.). **Default: off.** Technical details are always available on the details page regardless.
- **MAY:** Offer a per-user **Density** setting (Comfortable / Compact). Default: Comfortable.

### 2.4 Roles
- Every account has one role. A role says which libraries its users see, whether they see file details, how many streams from outside the local network each may run, and what they manage: users, libraries, plugins, and the server's settings, given out in twelve areas (Server, Sign-in, Email, Library, Metadata, Transcoding, Playback, Plugins, Metrics, Logs, Notifications, Appearance). The built-in Admin role manages everything; the built-in default role (new accounts get it) manages nothing until someone changes it.
- **MUST:** A control, a page and its data are shown by the permission or settings area the server checks for what they do, never by "is an admin": users, roles, invites, what everyone is playing and everyone's watch history and statistics need *manage users*; libraries, scans, the index and metadata refreshes need *manage libraries*; plugins and their own settings need *manage plugins*; each of the server's settings needs the area its section names in the schema (`x-area`; the UI keeps no copy of which section is in which area). The log needs *Logs*, the metrics graphs *Metrics*, notification destinations *Notifications*, themes and the logo *Appearance*, restarting *Server*. Server problems, the hardware report, the settings history, export and import need any one area.
- **MUST NOT:** Show UI for something the user's role doesn't manage. Don't show it grayed out; just leave it out, and don't ask the server for its data. That covers navigation, the command palette, settings search and the parts of a shared page (Activity, a page that manages things above its settings).
- The one exception is a thing the user manages in general but may not touch in this case, because it holds more than their own role (an account or a role with a permission or settings area they lack, a permission or area they can't give): it stays listed, its controls are disabled, and one line says why.
- A deep link to a Server page the role doesn't open says "You don't have access to this" (§9).
- Server-wide problems (failed scan, disk full) are shown only to users with a settings area, as a single unobtrusive indicator. Each links to where it's fixed when the user's role opens that place; otherwise it only says what's wrong. Everyone else never sees server errors.
- **Playlists off:** a role can go without playlists. For its users nothing about them shows: no Playlists in the sidebar, the Libraries tab or the command palette, no Add to playlist in a card's, the details page's or the selection's actions, and the player plays no queue. A deep link to a playlist says "You don't have access to this" (§9). Their playlists are kept; turned on again, everything is back without a reload.
- **File details off:** a role can hide file details (file names, sizes, bitrates, codecs, containers). For its users nothing about the files is shown or offered: no 4K/HDR badges and no option for them, no Technical details panel, no size/resolution/codec/HDR columns, sort or filters. A URL, remembered view or smart view that sorts or filters by one opens without those parts (the server would refuse it). Versions of a title are still picked, labeled by picture size and, when that doesn't tell them apart, by number ("1080p · Version 2"). Playback info stays, without the file's size.

---

## 3. Visual character

**Quiet, dark, cinematic, precise.** Think a well-lit screening room, not a marketing site.

- TruckBed Dark is the default theme, and the one this section describes. The other themes (Section 4.2) change the colors, and three of them move the background behind the page; everything else here holds in every theme.
- Neutral gray surfaces with a very slight cool tint. **One** accent color, used sparingly.
- Flat surfaces separated by **tone**, not borders and shadows. Borders are rare and hairline.
- A control one types in or picks from is not a surface: it has an edge that can be seen (Section 6.5). What is on, current or picked has a mark, never only another color (Section 4.1).
- Generous space around artwork; compact, aligned, tabular layout in admin and data views.
- Motion is short and functional: it explains where something came from or went. It never decorates.

### 3.1 Banned "vibe-coded" tells (MUST NOT)
- Purple/blue/pink gradients, gradient text, glows, neon, glassmorphism on everything. The one exception is the backdrop of an animated theme (Section 4.2), which a viewer or the server's owner picks: it sits behind the page and never on a control, a card or text.
- Emoji used as icons or in UI labels.
- Multiple accent colors competing on one screen.
- Card-inside-card-inside-card nesting, or a border *and* a shadow *and* a background on the same element.
- Giant hero sections with marketing copy inside the app.
- Default component-library styling left unmodified (stock shadcn/Bootstrap/Material look).
- Centered layouts with max-width 600px for data-heavy pages.
- Uniform `rounded-2xl` on everything; pill buttons everywhere.
- Spinners for anything that has a known layout (use skeletons).
- Toasts for things that didn't happen because of a user action.
- Placeholder copy ("Lorem ipsum", "Welcome to your dashboard!", "Something went wrong").
- Bouncy/springy animations, parallax, auto-rotating carousels.
- Icons from more than one icon set.

---

## 4. Design tokens

All tokens are CSS custom properties defined in `apps/ui/src/styles/tokens.css`, with the colors of the other themes in `themes.css` next to it (Section 4.2); both are imported once in `main.tsx`. Components reference tokens only. Change a value **here first**.

### 4.1 Color — TruckBed Dark (the default theme)

| Token | Value | Use |
|---|---|---|
| `--bg` | `#0E0F11` | App background |
| `--surface-1` | `#16181B` | Sidebar, cards, panels |
| `--surface-2` | `#1E2024` | Hover, raised panels, inputs |
| `--surface-3` | `#272A2F` | Menus, dialogs, popovers |
| `--border` | `#2E3137` | Hairline dividers (use rarely) |
| `--text-1` | `#ECEDEE` | Primary text |
| `--text-2` | `#A1A4AA` | Secondary text, metadata, the edge of a field, a checkbox and an off switch |
| `--text-3` | `#6B6F76` | Disabled, placeholder, *decorative only*; never a shortcut hint |
| `--accent` | `#D40000` | The accent as a fill: primary action, progress, switches, selection |
| `--accent-hover` | `#E01B1B` | Hover on accent |
| `--on-accent` | `#FFFFFF` | Text/icons on accent |
| `--accent-text` | `#ECEDEE` | The accent as text, icons and focus rings (`--accent` is only 3.2:1 on `--surface-1`) |
| `--success` | `#4CAF7A` | Completed, healthy |
| `--warning` | `#D9A441` | Degraded, needs attention |
| `--danger` | `#E05A4F` | Destructive, failed: fills, borders, icons |
| `--danger-text` | `#EC6E64` | Destructive or failed *text* (≥ 4.5:1 on `--bg` through `--surface-3`; `--danger` is only 3.9:1 on `--surface-3`) |
| `--info` | `#5B9BD5` | Neutral notices |
| `--scrim` | `rgba(0,0,0,0.6)` | Behind dialogs, over artwork for text |
| `--qr-ground` | `#FFFFFF` | Behind a QR code only: scanners need dark modules on a light ground |
| `--on-danger` | `#141414` dark, `#FFFFFF` light | Text on a `--danger` fill (the Danger button in a confirm dialog) |

The rows from `--bg` to `--info` are a theme's seventeen colors: every theme sets them (Section 4.2). `--scrim` and `--qr-ground` are the same in every theme; `--on-danger` follows the scheme, like `--press` and `--shadow-float`.

Derived from these, the same in every theme:
- `--scrim-bottom` (80% black), `--scrim-top` (70%): the black behind text over video. Each holds its full strength behind everything it carries and fades out over the last `--space-8` of its box, which the box keeps free as padding.
- `--scrim-start`: `--bg` fading out from the left edge, behind a details page's text over its backdrop.
- `--fade-to-bg`: artwork fading into `--bg` at its bottom edge.
- `--overlay-hover`: a translucent white hover fill for controls drawn over video or artwork.

A theme also sets `--bg-rgb` (the channels of `--bg`, for gradients that fade the background in or out) and, when it is animated, `--backdrop` and `--backdrop-far`.

Rules:
- **MUST:** `--accent` appears on at most **one** primary action per view, plus progress bars, switches, spinners, graph lines and selection state. It is not decoration.
- **MUST:** `--accent` is a fill or a filled shape, never text, an icon color or a focus ring: those use `--accent-text`. In TruckBed Dark that is the main text color, because no one red is readable on dark surfaces and carries a white label.
- **MUST:** Status colors (`--success`, etc.) are only for status. Never decorative.
- **MUST:** Status is never conveyed by color alone. Always pair with an icon or text.
- **MUST:** On and off, current and not, picked and not differ by more than a color: a fill, a bar, a ring or a dot that is there or isn't.
- **MUST:** Such a mark, and the edge of a control, is ≥ 3:1 against what it sits on, in every theme. A pair the rules don't hold yet goes into `src/lib/themeRules.json` with the control that needs it.
- **MUST:** `--text-3` is never used for information the user needs to read.
- **MUST:** Text over video or artwork sits on a scrim that keeps it ≥ 4.5:1 whatever the picture. Over video it is `--text-1`, never `--text-2`. `tests/look-video.spec.ts` measures it over a white picture.
- **MAY:** Derive a subtle ambient tint from a title's backdrop on the details page (low opacity, behind content only). It must never reduce text contrast and must fall back cleanly when there's no artwork.

### 4.2 Themes

A theme is a set of values for the seventeen colors of Section 4.1. Eleven are built in, and a server can add custom ones.

| Kind | Themes |
|---|---|
| Dark | **TruckBed Dark** (the default), **Graphite** (mid gray), **Midnight** (true black), **Fjord** (cool blue), **Forest** (green), **Amber** (TruckBed Dark with an amber accent) |
| Light | **Light**, **Paper** (warm) |
| Animated, dark | **Aurora** (slow drifting bands of color), **Ember** (a warm glow that breathes), **Starfield** (drifting points of light) |

**Rules for every theme**
- **MUST:** Components use only semantic tokens (`--surface-1`, `--text-2`), never raw values. A theme is a token block and nothing else: no component has theme-specific styles.
- **MUST NOT:** Bake dark assumptions into images or SVGs (e.g. white-filled icons as image files). Icons use `currentColor`.
- **MUST:** A theme sets every one of the seventeen colors and passes these contrast ratios: `--text-1`, `--text-2` and `--danger-text` ≥ 4.5:1 on `--bg` and every surface; `--text-3` ≥ 3:1 on `--bg`, `--surface-1` and `--surface-2`; `--accent` ≥ 3:1 on `--bg` and `--surface-1` (it is a fill); `--accent-text` ≥ 4.5:1 on `--bg`, `--surface-1` and `--surface-2`; `--on-accent` ≥ 4.5:1 on `--accent` and `--accent-hover`; the status colors ≥ 4.5:1 on `--bg` and `--surface-1`; `--accent-text` and the status colors ≥ 3:1 on `--surface-3`, for the marks there (a picked radio, a badge's dot).
- **Enforced:** the UI lint runs `apps/ui/scripts/check-themes.mjs`. It holds the built-in themes to the token list, the contrast ratios (`src/lib/themeRules.json`) and the server's list of themes.

**How a theme is worn**
- `tokens.css` holds TruckBed Dark. `themes.css` holds one block per other built-in theme, `[data-theme="<id>"]`. A custom theme has no block: its colors are set as custom properties on the element.
- `src/lib/theme.ts` puts `data-theme` and `data-scheme` (`dark` or `light`) on `<html>`. Any element can wear a theme the same way (`themeProps`): a theme's card in a picker is drawn in that theme's own colors.
- What follows from dark or light is set per `data-scheme`, not per theme: `color-scheme`, the press ink `--press` and `--shadow-float`.
- The last theme is kept in `localStorage` and worn before the first paint.

**Over video and artwork**
- Video and artwork are dark whatever the theme. The scrims stay black in every theme.
- **MUST:** What is drawn over video (the player and everything in it) carries `data-on-media`. In a light theme it gets TruckBed Dark's colors; in a dark theme it keeps the theme's.

**Animated themes**
- Two fixed layers behind the page (`--backdrop`, `--backdrop-far`) move slowly. Cards, panels, controls and text never move, and no control gets a gradient or a glow.
- They are the exception to Section 4.7: the layers run for as long as the page shows, and may animate more than opacity and transform.
- **MUST:** They stay still in 10-foot mode and with `prefers-reduced-motion`. The still picture is what a theme's card shows.
- **MUST:** `--text-1` and `--text-2` keep 4.5:1 on the backdrop's lightest spot (every glow at full strength on one spot).

**Who wears what**
- The server has a theme (Server → Appearance). Signed-out pages wear it, and so does everyone who hasn't chosen their own.
- A user chooses their own in My settings → Display when their role lets them, from the themes the role allows (Section 11).
- **Match this device:** the server's theme, and a user's, is one theme or a pair, one dark and one light, that follows the device's light or dark setting (`platform.colorScheme`).

**Theme pickers** (`ThemePicker`, `ThemeChooser`)
- A card per theme: a small picture of the app in the theme's colors, its name, and "Animated" or "Custom" under it. The whole card is the radio; the picked one has an accent border and a tick.
- Above the cards, the switch **Match this device**. On, there are two rows of cards: "While the device is set to dark" and "While the device is set to light". It is off, with a reason, when there isn't both a dark and a light theme to pick from.
- A pick is worn at once, ahead of the save.

**Custom themes** (Server → Appearance, the *Appearance* area)
- Colors only: type, shapes, spacing and motion are the app's. A custom theme is dark or light by its background.
- The configurator: a name, **Start from** (copies another theme's colors), and the seventeen colors in four groups (Background and surfaces, Text, Accent, Status). The Accent group has the accent, its hover, the text on it, and the accent as text, which says what it is for. Each color is a well that opens the browser's color picker, next to a field for `#rrggbb`.
- A **Preview** beside the fields shows the app in the colors being edited and follows every change. Under it, each color that falls short of the ratios above is listed with its ratio, as text, as a fill or as a mark.
- A theme with such warnings can be saved. One whose main text has less than 3:1 on the background or a surface can't: the app couldn't be read well enough to change it back.

**Tests:** pixel baselines are kept for TruckBed Dark only. The other themes are covered by the lint above and by the accessibility sweep in a light and an animated theme. The `look-*` specs measure the edges and marks in TruckBed Dark, Light, Midnight and Aurora.

### 4.3 Typography

- **UI font:** Atkinson Hyperlegible Next. **Self-hosted:** `woff2` subsets bundled from the `@fontsource` packages through `src/styles/fonts.css`; the license texts are in `apps/ui/public/licenses/`. No Google Fonts or CDN requests.
- **Mono font:** JetBrains Mono. Only for technical values: file paths, codecs, bitrates, logs, IDs, keyboard shortcut hints.
- **Numbers** in tables, durations and timers use `font-variant-numeric: tabular-nums`.

| Token | Size / Line height | Weight | Use |
|---|---|---|---|
| `--text-display` | 40 / 48 | 700 | Title on details page only |
| `--text-h1` | 28 / 36 | 700 | Page titles |
| `--text-h2` | 20 / 28 | 600 | Section headings, row titles |
| `--text-h3` | 16 / 24 | 600 | Card titles, dialog titles |
| `--text-body` | 15 / 22 | 400 | Default text |
| `--text-small` | 13 / 18 | 400 | Metadata, captions, table cells (compact) |
| `--text-micro` | 11 / 14 | 600 | Badges, overline labels (uppercase, +4% tracking) |
| `--text-mono` | 13 / 18 mono | 400 | Technical values (the mono font's uses above) |
| `--text-code-display` | 40 / 48 mono | 600 | A code read across a room (quick connect) |

`--tracking-micro` (0.04em) is the +4% tracking of `--text-micro`. Subtitles have their own: `--text-cue` (scales with the viewport) and the per-user sizes `--text-cue-small` and `--text-cue-large`, the edge styles `--cue-outline`, `--cue-shadow`, `--cue-raised` and `--cue-depressed`, and the colors `--cue-yellow`, `--cue-cyan` and `--cue-green` (Section 13).

Rules:
- **MUST:** Maximum 3 type sizes visible in any single component.
- **MUST:** Body text never below 13px. TV/10-foot mode scales all text by 1.5×.
- **MUST NOT:** Use font-weight to create more than two levels of hierarchy in one block; use size or color.
- **SHOULD:** Overviews/synopses cap at ~70ch line length.

### 4.4 Spacing
4px base. Only these values: `--space-0` 0, `--space-1` 4, `--space-2` 8, `--space-3` 12, `--space-4` 16, `--space-5` 24, `--space-6` 32, `--space-7` 48, `--space-8` 64, `--space-9` 96.

- Inside a component: 4–16. Between components: 16–32. Between page sections: 32–64.
- **Compact density** steps internal padding down one level. It never changes section spacing.

### 4.5 Radius
`--radius-sm` 4 (badges, inputs, small buttons), `--radius-md` 8 (buttons, cards, artwork), `--radius-lg` 12 (dialogs, sheets), `--radius-full` (avatars, toggles only).
- **MUST:** Artwork uses `--radius-md` everywhere, consistently.

### 4.6 Elevation
Elevation shows through the **surface** tones, not shadows: in a dark theme each level is lighter than the one below.
- Level 0: `--bg`. Level 1: `--surface-1`. Level 2: `--surface-2`. Level 3 (floating): `--surface-3` + `--shadow-float` (`0 8px 24px rgba(0,0,0,0.45)` in a dark theme, `0.18` in a light one).
- **MUST:** Shadows only on floating layers (menus, popovers, dialogs, toasts).

### 4.7 Motion
| Token | Value | Use |
|---|---|---|
| `--dur-instant` | 80ms | Hover, press |
| `--dur-fast` | 150ms | Menus, tooltips, toggles |
| `--dur-base` | 220ms | Dialogs, panels, page transitions |
| `--dur-slow` | 320ms | Player controls fade, large layout shifts |
| `--ease-out` | `cubic-bezier(0.2, 0, 0, 1)` | Things entering |
| `--ease-in` | `cubic-bezier(0.4, 0, 1, 1)` | Things leaving |
| `--loop-spin` | 0.8s | One turn of a spinner |
| `--loop-spin-slow` | 0.9s | One turn of the player's buffering spinner |
| `--loop-pulse` | 1.6s | One pulse of a skeleton |
| `--loop-sweep` | 2s | One sweep of an indeterminate progress bar |

- **MUST:** Respect `prefers-reduced-motion`: replace movement with opacity fades, or nothing.
- **MUST:** Only animate `opacity` and `transform`.
- **MUST NOT:** Animate anything over 320ms, use springs/bounce, or animate on page load for decoration. The loops above repeat while something loads; each turn is one loop, not one long animation.
- **Exception:** the backdrop of an animated theme (Section 4.2). Nothing else.

### 4.8 Z-index
`--z-behind` -1 (only inside an `isolation: isolate` box, or on the page's own backdrop layers: a hero's backdrop, a highlighted row's mark, an animated theme's layers), `--z-base` 0, `--z-sticky` 100, `--z-sidebar` 200, `--z-dropdown` 300, `--z-overlay` 400, `--z-dialog` 500, `--z-toast` 600, `--z-player` 700, `--z-tooltip` 800. No other values.

### 4.9 Breakpoints
| Name | Min width | Layout |
|---|---|---|
| `xs` | 0 | Phone: bottom tab bar, single column |
| `sm` | 600 | Large phone / small tablet |
| `md` | 900 | Tablet: collapsible sidebar |
| `lg` | 1200 | Desktop: persistent sidebar |
| `xl` | 1600 | Wide: more grid columns, never wider content blocks |
| `tv` | via mode, not width | 10-foot UI (Section 12.4): `data-tv` on `<html>` |

Grids are fluid: posters have a **min width** (e.g. 140px phone, 160px desktop) and fill columns; never fixed column counts.

### 4.9.1 Layout and 10-foot tokens
Sizes that aren't type live in `tokens.css` too: controls (`--control-sm/md/lg` 32/40/48), `--hit-min` 44, icons (`--icon-sm/md/lg` 16/20/24), `--avatar-lg` 80 (a profile picture on its own page), `--hairline` 1 (every divider and border), `--focus-ring` 2 (the focus ring's width, §12.3), `--selection-ring` 3, `--progress-h` 3, `--mark-h` 3 (the bar under a button that is on over video, §6.1, and over the phone's current tab, §5.1), `--tone-edge` none (the border of what is set apart only by its tone, drawn in the contrast modes, §13), `--sidebar-w` 240 / `--sidebar-w-collapsed` 72, `--topbar-h` 56, `--tabbar-h` 64 (the phone tab bar; 0 when a shell draws its own), `--page-gutter` (a page's side padding: `--space-4` below 900px, `--space-6` from 900px, `--space-7` from 1600px), card widths (`--poster-min`/`--poster-max` 140–160/200, `--landscape-min`/`--landscape-max` 240–280/360), `--card-scale` 1.03 (a hovered or focused card's artwork), `--row-pad-top` 8 (room above row cards for that growth and the focus ring), `--overscan-x`/`--overscan-y` 0 (overscan margins around the shell, TV), `--safe-top/right/bottom/left` (safe-area insets: notch, status and gesture bars; a native shell's own values from `--shell-safe-*` on `<html>`, set by the UI from `ShellBridge.safeArea`, else `env(safe-area-inset-*)`; anything placed at a screen edge adds the inset of that edge: the top bar grows by `--safe-top`, the sidebar, tab bar, bottom sheets and the player's top bar, controls and panels keep clear of them), `--sticky-top` (where content sticks under the top bar: `--topbar-h` plus `--safe-top`, `--overscan-y` and `--banner-h`; sticky headers, sticky sub-navs and scroll margins use it, never `--topbar-h` alone), `--banner-h` (the offline banner's height: `--control-sm` while it shows, 0 otherwise), `--edge-bottom` (what a layer at the bottom screen edge stays above: `--overscan-y` plus `--safe-bottom`, and below 900px the tab bar's `--tabbar-h` plus `--safe-bottom`; the save bar, toasts and the selection bar sit on it), `--dialog-w` 480 / `--dialog-w-wide` 720, floating layers (`--menu-min-w` 200, `--popover-w` 360, `--toast-w` 400, `--palette-w` 640, `--tooltip-w` 280, and `--menu-note-w` 320 for a line of text in a menu), layers over the picture (`--player-panel-w` 420 for Playback info and messages, `--player-failure-w` 560, `--volume-w` 128; the next-episode prompt is a `--popover-w`), the details page's artwork (`--detail-poster-w` 240, 160 below 900px; `--detail-thumb-w` 360; `--episode-thumb-w` 220, 128 below 600px), `--column-min` 260 (the narrowest column of a layout that wraps into columns), what a part of a wrapping row gets before the next one wraps (`--field-min` 220, `--text-beside-min` 200, `--code-field-min` 140), set-width controls (`--select-w` 168, `--select-w-sm` 160, `--value-max-w` 320, `--keys-min-w` 112, `--code-field-w` 200), `--qr-size` 200, a theme card (`--theme-card-min` 168, `--theme-swatch-h` 96), `--pull-distance` 64 (pull-to-refresh, §12.2), `--graph-h` 7.5rem (a graph's drawing, §6; in rem so 10-foot mode scales it), `--measure` 70ch (running text, §4.3) and `--measure-wide` 760 (the widest a column of settings, panels or details gets).

**10-foot mode** (`html[data-tv]`, §12.4) overrides them in one block: the root font size is 150% (every rem-based type token scales ×1.5), and the px tokens scale to match: icons 24/30/36, controls 48/60/72, `--hit-min` 66, `--progress-h` and `--mark-h` 5, sidebar 360/108, top bar 84, posters 240–300, landscape cards 420–540, `--card-scale` 1.08, `--row-pad-top` 24, `--overscan-x` 5vw, `--overscan-y` 5vh, dialogs 720/1080, and every width above ×1.5 (`--measure-wide` 1140, menus, popovers, toasts, tooltips, the palette, the player's panels and volume slider, the details page's artwork, columns, wrap points, set-width controls, the QR code, theme cards). Components don't test for 10-foot mode in CSS beyond these tokens, except to place things inside the overscan margin.

### 4.10 Iconography
- **One** icon set: Lucide via `lucide-react`, imported per icon (tree-shaken), bundled locally.
- Sizes: 16 (inline/dense), 20 (default), 24 (primary nav, player).
- Stroke width consistent across the app (1.75).
- **MUST:** Icon-only buttons have an `aria-label` and a tooltip.
- **Exceptions** (`tooltip={false}`), three controls whose tooltip would get in the way:
  - A dialog's and a sheet's close (×): the dialog can put focus on it as it opens, and a tooltip would pop up every time.
  - A toast's dismiss (×): a tooltip would cover the toast it belongs to, or the one under it.
  - A row's previous and next arrows: they're for the pointer only (out of the Tab order; the keys move along the row), and a tooltip would cover the cards they scroll to.
- **MUST NOT:** Use emoji, mixed icon sets, or filled + outlined variants of the same set side by side.

---

## 5. Layout & navigation

### 5.1 App shell
- **Brand:** the sidebar's top (and a phone's top bar on the tabs' own pages) shows the server's mark and its name (`server.name`) as one link home: the owner's logo (Server → Appearance) where there is one, else TruckBed's mark. TruckBed's mark is a fox curled up in a truck bed; where it is drawn small (here, the browser tab, the app icon) it is the fox alone on a dark square (`public/favicon.svg`), because the truck doesn't read below about 48px. A logo is as tall as the mark, keeps its shape (never stretched) and stays inside the collapsed sidebar's width. The browser tab reads "‹page› · ‹server name›". The last name and logo are remembered, so a visit doesn't show TruckBed's first and swap; on a first visit the mark's box stays empty until the server answers. The About page keeps TruckBed's own name and notices.
- **Desktop (`lg`+):** Left sidebar (Home, Search, each library, then Playlists for a role that has them, then your smart views, then the pages plugins add) + content area. Sidebar collapsible to icons; state remembered. It's for watching only: settings and admin pages are reached from the profile menu, never the sidebar.
- **Tablet (`md`):** Sidebar collapsed to icons by default.
- **Phone (`xs`/`sm`):** Bottom tab bar with max 5 items (Home, Search, Libraries, Profile, and Downloads/Queue *(planned)*). Overflow goes in Profile. The current tab has a bar in `--accent` at the tab bar's top edge (`--mark-h`, centered over the tab), and its icon and label are `--text-1`; the others are `--text-2`. A tab stays marked as current on the pages reached through it: Libraries on a library, on Playlists, on a playlist and on a plugin's page (the Libraries page lists Playlists after the libraries, then your smart views, then the pages plugins add), Profile in both settings areas. Tapping a tab opens its first page; tapping it there scrolls that page to the top. A shell may draw the bar itself (`ShellBridge.tabBar`): the UI then shows none, tells the shell the tabs and the current one, and follows its taps, so the rules here hold in both.
- **Top bar:** page title / breadcrumb, search trigger, server-problems indicator (users with a settings area, only while there are problems, §2.4), active-sessions indicator (users who manage users; links to Activity), profile menu. Nothing else. The settings areas show no breadcrumb: their sub-nav already says where you are. On phones the top bar starts with the logo on the tabs' own pages (Home, Search, Libraries, My settings) and with a **back link** on every page below them: a chevron and the name of the page it leads to ("‹ Libraries" on a library, on Playlists and on a plugin's page, "‹ Playlists" on a playlist, "‹ My settings" on a My settings page and on the Server list, "‹ Server settings" on a Server page, "‹ Plugins" on a plugin's page, the last breadcrumb on a season or episode), or "‹ Back" on a title that has no one page above it (a movie, a series). It is the only way up a phone shows, it stays in view while the page scrolls, and when the page it names is the one the viewer just came from it goes back to it, so that page returns at its scroll position (§5.2). The breadcrumb itself isn't shown on phones. The profile menu (showing your picture or initial) holds My settings, Server settings for a role that manages anything, Activity for a role that manages users or libraries, then Switch server inside a native shell that can pick another server (never in a browser), then Sign out; nothing that's already a setting (no Change password). On phones the Profile tab opens My settings, whose page list ends with a "Server" group: the Server area for a role that manages anything, and Switch server inside such a shell.
- **Plugin pages** (`/plugin/<plugin>/<page>`, [`docs/plugins.md`](docs/plugins.md#pages)): a page a plugin adds is a destination like Playlists, for the accounts that may use it. Its entry is its title (plugin text, shown as text) with one icon for every plugin page (Lucide `Puzzle`): last in the sidebar, in their own group named "Plugin pages"; on phones a "Plugin pages" section at the end of the Libraries tab's page, each row with "From ‹plugin›" under the title; in the command palette's Go to group with the plugin's name beside it. Without plugin pages none of this shows. The page has the app's title header, then the plugin's document in a frame that fills the rest of the screen above the bottom edge (tab bar, safe area, overscan) and scrolls inside itself. Loading, failing (with the server's message for a plugin that failed or is unavailable) and leaving its frame use the states of §9.

### 5.2 URLs & state
- **MUST:** Every view, filter, sort, tab and opened item has a URL. Reload, share and back/forward all restore exact state.
- **MUST:** Browser back closes the topmost overlay (dialog, panel, player) before navigating pages.
- **MUST:** Scroll position is restored when returning to a list.
- **SHOULD:** Filter/sort selections persist per library per user.

### 5.3 Page anatomy
Header (title + primary action + view controls) → optional toolbar (filters/sort/density) → content → nothing else. No footers inside the app.

---

## 6. Components

**Single source:** all shared components live in `apps/ui/src/components/` and are imported via the `@/components` alias. Each has a short doc comment linking to its section here. Before building UI, check this list.

**Headless base:** Interactive primitives (menu, context menu, dialog, popover, tooltip, select, tabs, toggle, slider) wrap **Radix Primitives**. Radix supplies keyboard handling, focus management and ARIA; our wrapper supplies all visuals from tokens via CSS Modules.
- **MUST:** Never import `@radix-ui/*` directly in a route or feature component. Always go through our wrapper in `@/components` so styling stays in one place.
- **MUST NOT:** Add a second component or UI-kit library (no shadcn/ui styles, MUI, Chakra, Mantine, Ant Design, DaisyUI, Tailwind UI kits).
- **MUST NOT:** Re-implement focus trapping, roving focus or menu keyboard logic by hand when Radix provides it.
- **MUST:** In-page `Tabs` wrap the selected tab's content in a `TabPanel`, so each tab's `aria-controls` names a real panel. The panel is not a focus stop of its own.

**Shared patterns:** a pattern that more than one page needs is a component or a shared class, never a rule copied into each route's CSS module.
- `Facts`: label and value pairs in two aligned columns (`mono` for technical values, `stack` to put labels above values on phones).
- `Notice`: a neutral note on a raised panel; with an icon it tells a state of the server and can carry the action that settles it.
- `SpokenLabel`: a control's short visible label with a longer name for screen readers ("Remove" seen, "Remove Laptop key" read).
- `Graph`: one measurement over time, the UI's own SVG (no chart library: size budget, Chromium 85). Rules:
  - a `--surface-1` block: title and the current figure ("Now 12%") on one line, one quiet line on what the scale is, the drawing (`--graph-h` tall), "1 hour ago" and "Now" under it, then "Average · Peak" as text;
  - one line in `--accent` with a faint fill of it underneath, hairline scale lines in `--border`, the scale's top as a figure in the corner; no legend, no second color: two measurements are two graphs;
  - the line breaks where nothing was measured (points further apart than two and a half steps), never drawn down to zero;
  - it is a horizontal slider in ARIA terms (one tab stop): its name is the title, its value text is "Now 50%. Average 20% and peak 99% over the last hour.", and Left/Right/Home/End move through the points (each read as "14:05: 23%"), Escape goes back; hovering does the same with a marker line. It is no live region, so new figures every few seconds are never announced.
- `apps/ui/src/styles/shared.module.css`: classes for patterns that are a declaration or two on another component's element: `muted` and `mutedSmall` (secondary text), `highlight` (a row a link points at, marked through `data-highlight`), `spin` (a spinner's turn), `edge` (the edge of a control one types in or picks from, §6.5), `fingertip` (a control that is at least `--hit-min` both ways on touch, §12.2). A component adds the class next to its own.

### 6.1 Buttons
| Variant | Look | Use |
|---|---|---|
| Primary | `--accent` fill, `--on-accent` text | The single most important action (Play, Save). Max one per view. |
| Secondary | `--surface-2` fill, `--text-1` | Other actions |
| Ghost | No fill, `--text-2`, fills `--surface-2` on hover | Toolbars, low-emphasis actions |
| Danger | `--danger-text` on `--surface-2`; `--danger` fill with `--on-danger` text only inside confirm dialogs | Destructive (Delete, Stop, signing out *other* devices) |

- **Overlay** is the variant over video or artwork: no fill, `--text-1`, `--overlay-hover` under the pointer.
- **An icon button that is on** (`aria-pressed="true"`) shows it with a mark:
  - over video or artwork (Overlay: Subtitles, Playback info) a short bar under the icon in `--accent-text`;
  - on a page (Secondary and Ghost: Watched, a library's grid and list) a fill in `--text-1` with the icon in `--bg`; under the pointer the fill is `--text-2`.
  - The focus ring shows on top of either, and neither changes the button's size. A filter chip that is on keeps its inset ring.
- Your own **Sign out** is not Danger: it is a plain button or menu item, and looks the same on the Profile page, in the profile menu and in the palette.

- Heights: 32 (compact), 40 (default), 48 (TV / large touch).
- **MUST:** Hit area ≥ 44×44 on touch, even if the visual is smaller.
- **MUST:** Labels are verbs: "Play", "Add library", "Delete user". Never "OK", "Submit", "Yes".
- **MUST:** Show a loading state *inside* the button for async actions; disable double-submit; keep button width stable. The label stays the button's name for assistive tech, and the page's announcer (§13) says "Working…" when it starts.

### 6.2 Media cards
| Type | Aspect | Use |
|---|---|---|
| Poster | 2:3 | Movies, shows, collections |
| Landscape | 16:9 | Episodes, continue watching, chapters |
| Square | 1:1 | Music albums, artists, podcasts |

- Title below artwork (1 line, truncated with ellipsis, full title in tooltip and `title` attr). Secondary line: year or "S2 · E5". Nothing else by default.
- **Overlays on artwork** (only these): watched check (top-right), progress bar (bottom edge, 3px, `--accent`), unplayed-count badge for series (top-right, replaces check). Optional technical badges (4K/HDR) only when the user enables them.
- **Hover/focus:** slight scale (1.03) + play button appears center + ⋯ menu appears top-right (it takes the watched check's place while shown). On touch, no hover affordances, also not from the focus a tap leaves on the card (the last input being a finger is marked on `<html>` as `data-touch`): a tap anywhere on the artwork opens details, never the Play button. Tap opens details; long-press (500 ms) opens the menu.
- **Keys on a focused card:** `W` toggles watched (toast with Undo); `.`, the context-menu key or `Shift+F10` open the ⋯ menu; in 10-foot mode holding OK (Enter) for 600 ms opens it too (a press opens the card, on release). A card is one tab stop; arrow keys move between cards. When the menu closes, focus goes back to the card.
- **Menu:** Play/Resume, From the beginning (when resumable), Mark watched/unwatched, Add to playlist… (a role with playlists, §6.6), Go to details, Go to season (episodes); users who manage libraries also get Refresh metadata.
- **MUST:** All cards in a row share one aspect ratio. Never mix poster and landscape in one row.
- **MUST:** Reserve the artwork box before the image loads (no layout shift).

### 6.3 Rows (horizontal shelves)
- Header: title (`--text-h2`) + "See all →" link. Arrows on hover (desktop), swipe (touch), D-pad (TV).
- **MUST:** Hide a row entirely if it's empty. Never render an empty shelf.
- **MUST NOT:** Auto-scroll or auto-rotate.

### 6.4 Lists & tables (power-user views)
- Used for: admin pages, file/metadata views, and an optional **List view** for any library.
- Sticky header, sortable columns (click header; arrow shows direction), resizable and toggleable columns (remembered), row hover `--surface-2`.
- Numbers right-aligned, tabular. Paths and codecs in mono, middle-truncated (`/media/mov…/file.mkv`) with full value on hover and click-to-copy.
- Virtualize anything that can exceed ~200 rows.
- The first column (the name) takes the spare width; the others have fixed, draggable widths (also arrow keys on the focused edge handle). **Column widths…** in the columns menu does the same by clicks alone: a dialog with a narrower and a wider button per shown column, 40px a press. It is the way for touch and a remote too. Widths are remembered per device (screens differ); the visible-column set is remembered per user, with the view.
- Wide tables scroll sideways inside the page, never the page itself. The header stays outside that scroller so it can stick under the top bar.
- Rows can be grouped (a library grouped by genre, §10): a group's heading is a row across the table, never focused; Up/Down step over it.
- A header's sort button is at least 24px tall, and a column's resize handle straddles its edge (half in each column's padding; the last column's stays inside it, clear of the columns menu), so neither covers the other and both stay 24px targets (§13).
- Rows are one tab stop each: `↑`/`↓` move, `Enter` opens. A row that opens a page holds a real link to it in its first cell, for assistive tech and for opening it in a new tab; the link is no tab stop of its own. A row that opens nothing and can't be selected is no tab stop and has no hover or pointer.
- **Selecting rows** (a library's list view, §10) never needs a letter key or a precise tap:
  - The leading cell is a checkbox named after the title ("Select Alien"). The whole cell is its target, at least `--hit-min` wide on touch; the box drawn in it only shows the state.
  - `←` from a row goes to its checkbox and `→` back (mirrored in right-to-left layouts), `↑`/`↓` go on to the next row's checkbox. `Enter` or `Space` checks it, so a remote's arrows and OK are enough.
  - `Space` on the row itself selects it too, with anything selected or not.
- **Reordering** (playlists; collections *(planned)* the same way), one shared component (`VirtualList`): every row has a drag handle at its start, for mouse, pen and touch alike (pointer events, so Chromium 85 works and the browser's drag-and-drop isn't used). The other rows slide out of the dragged one's way; it rides above them on `--surface-3` with `--shadow-float`; dragging near the window's top or bottom scrolls it. The handle takes no focus: keyboards and remotes move a row with **Move up** and **Move down** in the row's ⋯ menu, or `Alt+↑`/`Alt+↓` on any of the row's controls, and focus stays on that control. A polite live region (always mounted) says where it went: "Alien moved to place 2 of 4". A move shows at once and goes back if the server refuses it.

### 6.5 Inputs & forms
- Label above field, always visible. No placeholder-as-label.
- Helper text below in `--text-2`; error text replaces it in `--danger-text` with an icon.
- **A field at rest has a hairline edge** in `--text-2`, on the page and in a dialog; under the pointer it is `--text-1`. That is every control one types in or picks from: text, number and search fields, text areas, selects, color wells. All of them take it from one class (`shared.edge`). The command palette's field spans the palette, so its edge is the line under it.
- A focused field shows the focus ring (§12.3) and no border of its own, the same with or without the pointer on it. An invalid field keeps its `--danger` border in every state. A disabled field, one set by an environment variable included, keeps the edge at its disabled opacity.
- **A switch** that is off is a ring in `--text-2` with a thumb of that color; on, it is filled in `--accent`. **A radio** that is picked has its ring and dot in `--accent-text`. A checkbox's box is `--text-2`.
- A search field has one clear button while there is something to clear: the app's ✕ over the field's end ("Clear search"), which the keyboard and a remote reach and which puts focus back in the field. The browser's own is hidden.
- Validate on blur and on submit, not on every keystroke (except for format hints).
- **MUST:** A submit that finds a field wrong, in the form or on the server, moves focus to the first such field, where its error is read with it. When focus is there already, the error is announced instead (§13). Someone who has moved on to another control meanwhile stays there. The shared `Form` does all of it.
- **MUST:** When the server refuses what was entered, say its reason ("The server didn't accept this: …"), at the field it is about, else as the form's error; "That didn't work" is only for failures nobody explains. A rule the form can check (a username's characters) is its helper text and is checked before sending.
- **MUST:** Preserve user input on any error. Never clear a form on failure.
- **MUST:** Settings save explicitly ("Save changes" sticky bar appears when dirty) **or** auto-save with a visible "Saved" confirmation. Choose one per page type and be consistent: *user preferences auto-save; server settings use explicit save.*
- Unsaved changes + navigation away → confirm dialog ("Leave without saving?" · "Keep editing" / "Leave page"). It covers in-app links, browser Back (a same-URL guard entry, like overlays in §5.2) and closing or reloading the tab (`beforeunload`).
- **Sticky save bar** (server settings): appears only while the page has unsaved changes, pinned to the bottom of the viewport (above the phone tab bar). Contents: "N unsaved changes", "Some of these apply after a restart." when any changed field needs one, "N values need fixing before you can save." while a value isn't valid, any save error, then **Discard** (ghost) and **Save changes** (the page's one primary action). Saving keeps the input on any error. Saving with a value that isn't valid moves focus to the first such field on the page, and opens the Advanced section when it is in there.
- **Someone else saved meanwhile** (§17, last-write warning): a dialog "Someone else changed these settings" naming the sections, with **Load their changes** (drops your edits on the page and shows theirs) and **Save mine anyway** (overwrites).

### 6.6 Menus, popovers, tooltips
- Context menus: max ~8 items, grouped with dividers, destructive items last and in `--danger-text`. Each item shows its keyboard shortcut right-aligned in mono `--text-2`, as the command palette does.
- Tooltips: appear after 500ms hover or immediately on focus; plain text; never contain interactive content.
- A select opened inside a dialog lists its options above the dialog (at `--z-dialog`, added to the page after it), not at the dropdown level under the scrim.
- An option that can't be picked here (a role the user may not give, a choice the picked role rules out) stays in its select or radio group, disabled, with a description saying why.
- **Add to…** (playlists; collections *(planned)* the same way): one shared picker (`AddToDialog`), opened by "Add to playlist…" in a card's or the details page's menu and by **Add to playlist** in the selection bar. A dialog, not a submenu, so remotes, phones (a sheet) and keyboards reach every list: it says what is being added ("Add "Alien" to a playlist, or make a new one." or "Add 12 titles…"), lists your playlists as buttons (name, then "12 titles · 8h 20m"), and ends with a **New playlist** field and **Create and add** (its one primary action). Picking one adds and closes; a toast says what happened: "Added 3 titles to "Saturday"", "Added 2 of 3 titles to "Saturday". The others were in it already." or "Those titles are in "Saturday" already". A full playlist or the playlist limit is said in the dialog, which keeps what was typed.

### 6.7 Dialogs & sheets
- Use dialogs only for: confirming destructive actions, short focused forms, and blocking decisions. Everything else is a page or a side panel.
- Phone: dialogs become bottom sheets, and so do menus (§12.2): one sheet component, the Dialog's.
- **MUST:** Trap focus, close on `Esc`, return focus on close, title + description announced to screen readers.
- **Focus on close** goes to what opened the dialog, however it was closed (`Esc`, a button, Back, a click outside) and whichever field took focus as it opened. For one opened from a menu item that is the menu's trigger (a card's menu: the card); when the opener is gone, its nearest neighbor; when nothing on the page had focus, the page (`lib/returnFocus.ts`).
- **Destructive confirmations** name the thing and the consequence: "Delete library "Movies"? Files on disk won't be touched; watch history for this library will be lost." Typed confirmation only for irreversible server-wide actions.
- Prefer **undo** over confirm for per-item, reversible actions (remove from list, mark watched).

### 6.8 Toasts / notifications
- Bottom-left (desktop), bottom-center above tab bar (phone). Max 3 stacked.
- Only for results of a user's own action, or events they explicitly subscribed to.
- Auto-dismiss after 5s unless it has an action (Undo) or is an error, then 8s or manual. Pause timer on hover/focus.
- **MUST NOT:** Toast for things already visible on screen.

### 6.9 Badges, chips, tags
- Badges: `--text-micro` in `--text-1`, `--surface-3` background, `--radius-sm`. Neutral unless they show status.
- A status badge has its status color on a dot before the words, or on its icon when it has one. The words stay `--text-1` and say the status too.
- Filter chips: toggleable, show count when relevant, "Clear all" when ≥ 2 active.

### 6.10 Progress & loading
- Determinate progress whenever the total is known (scans, downloads, transcodes).
- Skeletons match the real layout's shapes exactly.
- Show nothing for the first 300ms of a load; then the skeleton. Avoids flicker on fast responses.

### 6.11 Plugin results in search
A plugin can add a section of results to Search (`search_results`, [docs/plugins.md](docs/plugins.md#slots)). The app draws it with its own components from the JSON the plugin answers (`PluginSlotSection`).
- **Place:** under the library's own results, one section per plugin slot in the order `GET /ui/extensions` lists them, each headed by the slot's title (`--text-h2`, an `<h2>` after the page's `<h1>`).
- **Independent:** each section loads, fails and retries on its own; the library's results never wait for it or make way for it. It asks with the page's own debounced query, only from 2 characters.
- **States:** loading is the section's heading over three skeleton rows (after 300 ms, §6.10); a failure is one quiet `--text-2` line under the heading (the plugin's message, else “Couldn't load these results.”) with **Try again**; a section with no results isn't shown, not even its heading (§6.3).
- **Titles already in the library are left out:** a result that says which title it is (`match`) and that the viewer's libraries have isn't shown, so a title isn't listed twice. The section stays in its loading state until the server has said which they are, so rows never appear and then vanish; a section whose results are all left out isn't shown. If the server can't say, every result shows, with no error line or toast.
- **No results:** the page's “No results for …” shows only when the libraries have none and no section has results (after leaving out library titles) or is still loading. While a plugin has some, the library part says “Nothing in your libraries matches …” instead.
- **Layout: rows, not cards.** A result isn't a library title: no link to a details page, no card menu, no watched state, no Play. Each is a `--surface-1` row (`--radius-md`): a small poster (2:3, half of `--poster-min` wide, the `Artwork` box and its placeholder icon), then the title (`--text-h3`, two lines at most, the whole of it in the tooltip), the subtitle (`--text-small`, `--text-2`, two lines), the status as a neutral badge, and the actions as buttons. Rows fill fluid columns (at least two and a half `--poster-min` wide), one column on phones. Chosen over poster cards because actions with the plugin's labels don't fit under a 140 px poster, and a poster card promises a title that opens.
- **Actions** are Secondary `sm` buttons (the view's one Primary stays the page's own, §6.1). Their labels may wrap inside the row, never past it. A button's spoken name adds the result's title (“Request: Dune”). While an action runs, its button shows the spinner and the item's other actions are disabled; a success toasts the plugin's message and shows the item it sends back in place; a failure toasts the plugin's message, or “Couldn't do that. Try again in a moment.” When the pressed button goes away with the change, focus moves to the item's next action, else the section's next one, else the item; never to `<body>`.
- **Plugin text is data:** titles, subtitles, statuses, labels and messages are shown as plain text (never markup, never a URL or class name), cut to fixed lengths and not translated. Pictures come only from the plugin's own routes or its approved hosts, without a referrer; anything else shows the placeholder.
- **Keys and remotes:** the rows are a `data-nav-group="grid"` (§12.4), so arrows move between the actions and a remote reaches them from the library's grid; Tab reaches every action.

---

## 7. Media presentation rules

### 7.1 Artwork
- Fallback when artwork is missing: `--surface-2` box with the title set in `--text-h3`, `--text-2`, centered, plus a small type icon. **Never** a broken-image icon or blank box.
- Artwork that fails to load mid-session falls back the same way. No retry loops.
- Use the server's resized/thumbnailed images sized to the rendered box ×DPR. Never load full-size originals into grids.
- Lazy-load offscreen images; blur-up from a tiny placeholder or dominant-color fill.
- Logos (clear-art title logos) replace the text title on details pages only if present and legible; otherwise text.

### 7.2 Titles & metadata
- Original title shown under the localized title only when they differ, in `--text-2`.
- Year, runtime, rating, genres on one metadata line separated by " · ". Omit missing fields; never show "N/A", "Unknown", "0 min" or empty separators.
- Runtime formats: `1h 52m`, `48m`, `2h`. Time remaining: `32m left`.
- Long synopses clamp to 3 lines with "More" to expand in place.
- Episode naming: "S1 · E4 · Title". Specials: "Special · Title". Absolute/anime numbering supported as a per-series option; display follows it.
- Multi-version items (e.g. 1080p + 4K): one card. Version picker on details page and in "Play ▾" split button. Default to the best playable version for the current client.

### 7.3 Watch state
- Unwatched: no overlay. In progress: progress bar. Watched: check icon.
- Series: unplayed count badge; check when all watched.
- "Mark watched/unwatched" always available from ⋯ menu and with the `W` key.
- Progress ≥ 90% (or into credits marker if known) counts as watched. < 2 min counts as not started.

### 7.4 Details page
Order: backdrop (with scrim) → title/logo → metadata line → **Play / Resume** (primary) + secondary actions (Trailer, Watched, ⋯) → synopsis → (series: season selector + episodes) → cast row → similar row → **ⓘ Technical details** (collapsed: file, size, container, video/audio/subtitle streams, bitrate, path; users who manage libraries also see "Refresh metadata", "Identify", "Open file location"). The panel is absent for a role without file details (§2.4).

---

## 8. Player

- Controls overlay fades in on mouse move / tap / any key; fades out after 3s of inactivity while playing; always visible when paused. Faded out, the controls and the top bar take no taps or clicks; the keyboard and a remote still reach them, and focus inside shows them.
- **On the picture:** a finger's tap shows the controls when they are hidden and hides them when they are shown, and does nothing else: it never plays, pauses or seeks, and two quick taps aren't full screen. Playing and pausing by touch is the button's. A mouse or pen click plays and pauses, a double click switches full screen. What stays over the picture when the controls fade (a message, the next-episode prompt, Playback info, an open menu) takes its own taps.
- **Top:** back, title (+ "S1 · E4"), cast/output. **Bottom:** scrub bar with chapter ticks and thumbnail preview *(planned)*, play/pause, ±10s, time `12:04 / 48:31` (tabular), volume, subtitles, audio, quality, fullscreen. Below 600 px the buttons don't fit one row, so there are two: play/pause, ±10s and Next episode, then the time with volume, subtitles, audio, quality and fullscreen at the far end. No control may ever sit outside the screen. All text here is `--text-1`, on a scrim that holds its strength behind every row (§4.1).
- **Simple by default:** Subtitle and audio menus list human names ("English", "English (SDH)", "Commentary"). Quality menu offers "Auto" + resolutions. Auto adapts to the connection without interrupting, and names what it plays: "Auto (720p)", or "Source" while it plays the original picture with nothing to switch to; if that keeps stalling (one long wait or two close together), it moves once, at the same position, to a stream it can switch down from. Resolutions are labeled by height alone ("720p", no bitrates; those go in Playback info). With an adaptive stream (two renditions or more) the resolutions are its renditions and picking one switches in place; otherwise they are the fixed steps 1080p/720p/480p/360p clearly below the source's height (Auto already plays the source's size), and picking one restarts the stream at that size. A picked resolution is held, never adapted around: when a restart at a picked size (or "Try a lower quality") brings renditions, the best one at or under it is selected, and Auto then starts an unrestricted stream.
- **Power user layer:** a "Playback info" overlay (`I` key or the info button in the player's top bar) shows direct play vs transcode and why, codecs, the player (the engine, and the shell's name inside one), the video decoder where the engine reports it ("c2.vendor.avc.decoder (hardware)"), bitrate, buffer, dropped frames. A subtitle-offset control lives inside the subtitle menu under "Advanced".
- **Scrub bar under the mouse:** before any click, the bar shows where a click would land: a lighter fill from the start to the pointer (over the buffered part, under the played part), a bubble above the pointer with that time and its chapter ("12:04, Chapter 3") kept inside the bar's ends, and a slightly larger thumb. It follows the pointer while dragging too. Mouse and pen only; touch and remotes have no hover, and the bubble is not read out (the thumb's own value text is).
- Skip intro / skip credits *(planned)*, and next episode: a single button bottom-right, appears only when markers exist, auto-dismisses. "Next episode" countdown is cancelable and respects a per-user autoplay setting.
- **Playing a playlist:** Play on a playlist starts its first entry, an entry's picture starts there (`?playlist=` on the player's URL), and the player holds the playlist as its queue. When a title ends, what comes next is the queue's next entry, never the series' next episode: the same prompt, labeled with the entry ("Test Pattern One", or "Show · S1 · E2 · Title") and **Play next**, the same autoplay setting, and **Next** in the controls and `N`. The queue's last entry has nothing after it. Moving on replaces the player's history entry, so leaving goes back to the playlist.
- Errors during playback: keep the last frame, show a plain message in the middle of the screen ("This video can't play on this device.") with one action ("Try a lower quality"; "Retry" for connection or server errors; "Reload" when the player's own code couldn't be loaded, §9) and "Details" (a disclosure, §2.3) holding the technical reason: for a video this device can't play, its container and codecs, then the error. A start the server refuses because the account already runs as many remote streams as its role allows says so in words ("You're already watching as many videos from outside the local network as your account allows." and "Stop one of them, then try again."), not the generic "Couldn't start playback.".
- **Lost connection:** nothing is shown while the buffer still plays; the player keeps trying to load quietly. Once the buffer is empty, or the picture stands still although it should play, the spinner changes (plain ring, "Lost connection to the server", "Retrying, 1 of 3…") and the stream is started again where it stopped, three times. Only after the third failure does the error message appear, with "Retry".
- **Volume:** the speaker icon never moves. On hover or focus the slider fades in over about 200 ms in the space kept for it to the left of the icon, so the pointer moves straight onto it. Phones show the icon only.
- Cast/output: the top-bar slot is empty unless the browser reports a device that can take this stream (Remote Playback API). Never show a cast button that can't work.
- Subtitle timing (Advanced): "Earlier"/"Later" in 0.25 s steps plus Reset; the menu stays open while stepping and shows the current offset. Burned-in subtitles apply after the user stops stepping, because each change restarts the stream.
- **MUST:** Remember position, subtitle and audio choice per series (and per user).
- **Before it plays:** while the title or the series' remembered tracks are still being asked for, when that failed, and when the title is gone, the screen has the top bar with Back (and the title once it's known). Loading shows the spinner after 300 ms, or "Can't reach the server. Retrying…" while there is no connection; a failure shows the error with Retry; a deleted title shows Not found (§9). `Esc` and a remote's Back leave, also from a player opened by a link: to the title's page.
- **MUST:** Start from the position the server has as the player opens, asked for on every visit, never from one the app remembers; an address with `?t=` says its own. When it can't be asked for, the player shows the error with Retry instead of starting.
- **Tracks at the start:** a choice remembered for the series wins; otherwise the default languages that apply to the viewer (their own, else their role's; §11) pick the audio and subtitles, by the rules in [the decision](docs/decisions.md#default-audio-and-subtitle-languages); with none set, the file's default audio track plays and no subtitles show. Subtitles picked this way are remembered for the series only when the viewer changes its audio track, so they don't turn into Off there.
- **Reports and sessions:** every playback is a session the server knows, direct play included. The player tells the server its position and whether it is playing, paused or buffering every 10 s, paused or not, and at once on play and pause; nothing is sent before the stream has a position. When the server answers that someone stopped the session (Activity's Stop), playback stops with "Playback was stopped by someone who manages this server.", the message the stop came with under it ("Message from Sam" and the text), and **Try again**. A session the server ended because it was paused longer than `playback.paused_timeout_minutes` stops the same way with "Playback stopped because it was paused for a long time." When it answers that the session ended by itself (it went quiet in a sleeping tab, the server restarted), playback carries on in a new session at the same position without a message: at once while playing, at the next play while paused or finished, so nothing reloads under a viewer who paused. Leaving the player or the page ends the session.
- **Messages over the picture:** a message from someone who manages users shows at the top start, under the top bar and inside the overscan margin and safe-area insets: "Message from Sam", the text, and **Dismiss**, with "1 more message" while others wait behind it, oldest first. Playback carries on, the controls fade as usual and the message stays until dismissed; Back or `Esc` dismisses it before doing anything else. It takes no focus (on a TV the D-pad reaches Dismiss like any control). One polite live region, always mounted, reads out the message showing. The player reports at once when its live feed says a message is waiting, so it arrives within a second or two, in full screen too.
- **Server stopping:** when the server says it is stopping or restarting, the same place shows the owner's text (`playback.shutdown_message`, under "From the server") or "The server is restarting. Playback carries on when it's back." / "The server is shutting down. Playback carries on when it's running again." It stays, without Dismiss, until the server answers again, then goes; playback carries on as after any lost connection (above). Outside the player nothing is shown.
- **Native players (shells):** a native engine that draws below a transparent page (`Player.surface: "under-page"`) gets a transparent player screen: no background on the player, `<html>` or `<body>` (`html[data-player-surface="under-page"]`), and an invisible `<video>` that still takes taps; the controls and menus look the same. Full screen in a shell is the shell's (`ShellBridge.fullscreen`), and on a phone it follows how the phone is held: the player held sideways is always full screen (there is no sideways player with system bars), turning the phone enters and leaves it, and the button turns the screen instead (upright to sideways, sideways back to upright). A tablet's button switches full screen in place. The picture fills the whole screen, under a camera cutout too, and the controls keep clear of the insets the shell reports (`ShellBridge.safeArea`, §4.9.1). An engine that draws ASS/PGS itself shows those tracks instead of the server burning them in; "original styling" stays on offer for styled text. Without engine timing support the subtitle-timing items hide for engine-drawn tracks.

### 8.1 Keyboard (player)
`Space`/`K` play-pause · `←/→` ±10s · `Shift+←/→` previous/next chapter (±60s without chapters) · `↑/↓` volume · `M` mute · `F` fullscreen · `C` subtitles cycle · `A` audio cycle · `N` next · `I` playback info · `0–9` jump to 0–90% · `Esc` dismiss a message, then exit fullscreen, then exit player.

On the scrub bar the arrows do the same: `←/→` ±10s, `Shift+←/→` chapters, `↑/↓` volume (on a TV they leave the bar, §12.4). Only the pointer seeks to the second. `Home`, `End` and `Page Up`/`Page Down` are the slider's own.

The letters and digits follow the single-key shortcuts preference (§10); the other keys always work.

---

## 9. States (every view MUST handle all of these)

| State | Rule |
|---|---|
| **Loading** | Skeleton after 300ms. Keep previous data visible while refetching (stale-while-revalidate), also when the refetch fails: an error takes the content's place only when there is no content. Show a subtle top progress line, inside the overscan margin and below the top safe-area inset. |
| **Empty – first run** | Explain and guide: "No libraries yet. Add a folder of movies or shows to get started." + **Add library** button (users who manage libraries). Everyone else: "Ask your server admin to add a library." |
| **Empty – nothing yet** | Libraries that hold no titles yet: Home says "Nothing here yet" once every row has answered, never before and never in place of a row that failed. Users who manage libraries read that a scan may still be running and get **Go to Activity**; everyone else reads that nothing has been added yet. |
| **Empty – no results** | Name the query and offer a way out: "No results for "dune 1984"." + "Clear filters" if filters are active. |
| **Empty – nothing left** | Positive and brief: "You're all caught up." |
| **Error – recoverable** | Inline, where the content would be: what happened in plain words + Retry. Technical detail behind "Details". |
| **Error – page-level** | Same, full content area. Never a blank screen; the shell (nav) stays usable. |
| **Error – page stopped** | A page that stops with an error, or whose code couldn't be loaded, shows the page-level error with **Reload** as its action, focused as it appears so a remote's OK works. When code couldn't be loaded (the server was updated while the app was open, and the old files are gone) it says so: "TruckBed needs a reload". It never reloads by itself, which could loop. Going to another page tries again. |
| **Error – part of the shell missing** | A piece of the shell that loads after the page and whose code couldn't be loaded never takes the page away. Tooltips, toasts, live updates and the problems indicator are left out without a message; the account menu becomes a **Profile** link to My settings. The command palette and the shortcut sheet, which the viewer asked for, say "TruckBed needs a reload" in a toast with **Reload**. |
| **Partial** | Show what loaded; mark what failed inline. One failing row never breaks the page. Titles further down a long list that fail to load say so where the viewer is: a message with Retry, pinned to the bottom edge (above the bulk bar) while such rows are on screen. A remote reaches it from the last title that loaded. |
| **Offline / server unreachable** | Persistent slim banner: "Can't reach the server. Retrying…", in `--text-1` with its icon in `--warning`. It sticks right under the top bar, one line high (`--banner-h`), and everything that sticks under the bar moves down by its height. Cached content stays browsable. Whatever starts playback (cards, the details and series pages, playlists; `PlayLink`) is disabled, keeps its place and focus, and says why: "Can't play while the server can't be reached." is its title, and a line over the disabled items in a menu. Auto-recover silently. Only a request that got no answer counts: a proxy's 502, 503 or 504, a plugin's failed request and a closed live-event stream don't show it. |
| **Permission denied** | "You don't have access to this." + link home. Never a raw 403. A Server page the user's role doesn't open shows it instead of the page, and asks the server for nothing (§2.4). |
| **Long-running work** | Scans, imports, transcodes: progress somewhere persistent (admin activity panel), not a blocking modal. User can navigate away. |
| **Not found** | "This item no longer exists. It may have been removed from the library." + back/home. |

---

## 10. Power-user features

- **Command palette (`Ctrl/⌘+K`):** search titles, people, settings, and actions ("Scan Movies library", "Refresh all metadata", "Go to Logs"). Shows shortcuts beside results. Recent commands first. It lists only the Server pages, settings and actions the user's role opens (§2.4), under Recent too: a remembered page or action the role doesn't open is left out.
- **Global shortcuts:** `/` focus search · `G then H` Home · `G then L` libraries · `G then S` settings · `?` shortcut cheat-sheet overlay · `.` open context menu on focused item · `W` toggle watched · `X` select (enter multi-select).
- **Single-key shortcuts** can be turned off in My settings → Display (WCAG 2.1.4). Then no letter, digit or symbol pressed by itself does anything, on pages and in the player, and the cheat sheet lists only the keys that still work.
- **Multi-select:** `X` or long-press or checkbox-on-hover enters selection mode. `Shift+click` ranges, `Ctrl/⌘+A` all. A bottom action bar shows count + bulk actions (Mark watched, Add to playlist for a role with playlists, Add to collection *(planned)*, Refresh metadata, Delete *(planned)*). `Esc` exits.
- **Filters & sort:** filters as chips; advanced filter builder (AND/OR, fields like resolution, codec, added date, file size, missing metadata) behind "More filters". Saveable as **Smart views** that appear in the sidebar. A role without file details gets no resolution, codec, HDR or size filters, sort or columns (§2.4).
- **Sorts:** title, date added, release date, rating, runtime, size and resolution, each with its own default direction (title ascending, the rest descending). Titles without a release date, rating, runtime or resolution go last either way. An old `?sort=year` link opens sorted by release date.
- **Group by:** a select beside the sort ("No grouping", "Group by genre"), in the URL (`group=genre`), remembered with the view and kept by a smart view. Grouped, the grid and the list show a heading per genre (alphabetical, "No genre" last): the genre in `--text-h2` (`--text-h3` in the list) and its count in `--text-small` `--text-2`. Inside each group, the chosen sort and filters; a title appears under each of its genres; each group's titles load as it scrolls into view. Headings are not focus stops: arrows and Up/Down go from one group's titles to the next group's. They scroll with the page.
- **View modes:** Grid / List per library, remembered. List view exposes sortable technical columns.
- **Copyable everything:** IDs, paths, stream info, and log lines click-to-copy with brief "Copied" feedback.
- **Logs & activity (Server area):** live tail, level filter, search, pause, download. Mono, virtualized.
  - Logs: the level filter ("Everything", "Debug and above" … "Errors only") and text search live in the URL. New lines follow only while you're at the bottom; scrolling up stays put. **Pause** keeps collecting and says "Paused. N new lines waiting" until **Resume**. **Download** saves the lines shown as `truckbed.log`. Click a line to copy it. At most ~5,000 lines are kept. Error lines are bold with a `--danger` edge (as text, `--danger` is under 4.5:1 on our surfaces).
  - Activity shows the sections the user's role covers: scans and the index for *manage libraries*, what's playing for *manage users*. The running scan with a determinate bar and its phase in plain words, the queue, **Scan all**; the **Full library index** (the server reading every file, which runs beside scans and takes far longer): its state in a sentence (also why it stopped: ffprobe can't be started, or the files left can't be read for now; the next scan goes on), a bar each for "Files analyzed" and "Indexed for fast seeking" with "N of M", one **Pause** / **Resume** button (a pause holds until resumed, restarts included), and a line saying everything is watchable meanwhile; a table of what's playing, direct play included. Its columns by default: title "Show · S1 · E4 · Title", user, state as a badge (Playing / Paused / Buffering) and how (Direct / Repackaged / Converting (GPU or CPU)); a phone starts with title and user. The rest is in the column chooser: device "Name · client app", network: a "Remote" badge for a stream from outside the local networks (it counts toward its account's remote stream limit), else a quiet "Local", quality, converter speed flagged "Slow" when it can't keep up, progress, the address the player connects from, and when the playback started ("5 minutes ago", the full time on hover). **Message** and **Stop** are in a ⋯ menu right after the title, on screen at every size whatever columns are shown; Right from a row reaches it and Left goes back, for a remote. Message opens a dialog ("Message Sam": one text field, up to 500 characters, **Send**); Stop's confirmation names the user and title and takes an optional message the viewer sees with the stopped notice (§8). **Message everyone watching** sits on the section's heading, disabled with "Nobody is watching right now." beside it when nothing plays. A direct play has no rendition and no converter, and its cells say so ("Original", "Not converting") rather than stay empty.
- **Shortcuts MUST NOT fire** while typing in an input, and single-letter shortcuts must be disable-able (accessibility).
- **Palette details:** the palette is a combobox over one list grouped as Recent, Titles, Go to, Actions, Settings (at most 6 per group while searching). Enter or click chooses; choosing replaces the palette's history entry, so Back returns to where it was opened. Actions that interrupt others (restart) open their page's confirmation instead of running. `/` focuses the page's own search field (library filter, settings search) and otherwise opens Search. The `?` sheet is also a button in My settings > Display.
- **Multi-select details:** selected cards get a `--selection-ring` accent ring and a filled checkbox top-left (shown on hover/focus, and on every card while selecting); list view gets a checkbox column (§6.4) and an accent edge on selected rows. While selecting, a click, Enter or Space selects (Shift: a range) and the center Play hint hides. The bulk bar floats at the bottom (above the phone tab bar): count, "Select all N", actions (icon-only below `md`). Over 1000 items run in batches with "Working… N of M"; items that fail stay selected: "Done for 497 of 500. 3 failed and stay selected." + "View details".
- **More filters and Smart views:** "More filters" is a chip (with the rule count) that opens a panel under the chips: "Show titles matching All rules / Any rule", rules as field · condition · value (+ unit), one level of nested groups (a hairline in `--border` around each, no fill of its own), "Clear rules". A rule without a value doesn't filter. Rules live in the URL. "Save view" (page header) names the view; a smart view's page is titled with its name (crumb: its library), offers "Save changes to view" when the view was changed, and a ⋯ menu (Rename, Save as a new view, Delete view with Undo). Smart views are listed under the libraries in the sidebar and on the phone Libraries tab.

---

## 11. Settings architecture

- Two clearly separate areas, with these pages in the sub-nav's order (the canonical list). **My settings** (any user): Profile, Security, Playback, Subtitles, Display, Devices, History. **Server** (a role that manages something): General, Appearance, Libraries, Users, Roles, Transcoding, Playback, Networking, Plugins, Notifications, Activity, Statistics, Metrics, Logs, About. The Server area lists only the pages the role opens (§2.4): a settings page for the area of any setting on it; Appearance, Notifications, Metrics and Logs for the area of that name; About for any area; Libraries for *manage libraries*; Users, Roles and Statistics for *manage users*; Plugins for *manage plugins*; Activity for *manage libraries* or *manage users*. While the settings load, the list waits and then appears whole. If they can't be loaded, a page that depends on them says so with **Try again**, never "You don't have access to this".
- Left sub-nav, one page per category. Search field at the top of settings that filters to matching options.
- Each page: common options first; an **Advanced** collapsible section at the bottom.
- Every option has a one-line plain-language description. Technical options add a "Learn more" link to docs.
- Show the effective default ("Default: Auto") and a per-field "Reset to default".
- Changes that require restart/rescan say so before saving, and offer to do it.
- **Layout:** the sub-nav (area name, search field, page list) sits left of the page from `md` up; the area's bare URL opens its first page. On phones the area's URL *is* the page list (with search), and the top bar's back link (§5.1) leads from each page to that list, and from the Server list to My settings.
- **Server pages** are generated from the settings schema: one page per `x-category` (the Server pages listed above; a category the UI doesn't know gets its own page). A page that also manages things (libraries, users, plugins, the transcoding hardware, the metrics graphs, the live log) shows them first and its settings below. Libraries, Users and Plugins open for either: someone who only manages what's listed gets the list without the settings, someone who only holds a settings area gets the settings without the list. A page whose settings belong to two areas (Users: Sign-in and Email; Networking: Server and Sign-in; Libraries: Library and Metadata) shows the ones the role holds and nothing of the others; a page that puts controls on its sections' headings keeps a heading on the one that is left.
- **Server → Appearance** (after General) has three sections. **Server theme**: the theme chooser of §4.2 over every theme; a pick is saved at once, with a visible "Saved". Someone who wears a theme of their own is told the page keeps its look. **Logo**: what it's for and what it takes (PNG, JPEG or WebP up to 1 MiB; a transparent background suits every theme), a preview of the brand (logo and server name) on a dark and on a light built-in theme, **Upload a logo** / **Change logo** in the section's heading and **Remove logo** behind a confirmation; a file over 1 MiB is refused before it's sent, one the server can't read says so in place. Open apps show a new or removed logo without a reload (`appearance_changed`). **Custom themes**: each with its picture, name, "Dark" or "Light", **Edit** and **Delete** (confirmation: who wore it goes back to the server's theme); **New theme** in the section's heading. `/admin/appearance/new` and `/admin/appearance/<id>` are the configurator (§4.2), with the leave guard of §6.5.
- **About** shows what's running, Restart (the *Server* area), settings export and import (below), then **Credits and licenses**: the TMDB logo (bundled, small, linked to TMDB) beside TMDB's required notice, the license line, and links to the source code and to the license files the build writes (the web UI's packages, the server's packages, the two fonts). The settings history comes last.
- **Export and import** (About): someone who doesn't manage every setting is told that the exported file holds only their part ("Your role manages part of the settings: the file holds only that part, and says so at the top."). An import is all or nothing. A refused one says so in its dialog, in words for each reason (settings the role can't change, settings the server doesn't know, a plugin's settings while plugins are off, something it can't use, a saved password sent somewhere else), each followed by the server's message, which names the section.
- **Field anatomy:** label (the schema title), one-line description, then a quiet line: "Default: X", "Applies after a restart", "Learn more" (new tab) and "Reset to default" when the value differs. A setting fixed by an environment variable is read-only and says "Set by TRUCKBED__…". Secrets are password fields that never show the saved value ("A value is saved; it isn't shown."). A saved secret goes only where it was entered for: when a setting its `x-secret-for` names is edited (the mail server, its port or its security), the secret's field says so in place of its description ("You changed where this is sent (Mail server). Enter it again, or remove it.") and offers **Remove**. **Save changes** sends nothing until one of the two is done, and leads to the field (§6.5). A refusal of this kind from the server lands on the same field. A secret an environment variable sets is the one read-only field that opens for this: it is typed as it is set there to confirm ("An environment variable sets it: enter it as it is set there to confirm."), has no **Remove**, says "That isn't what the environment variable sets." when the server refuses it, and closes again when the edit is taken back.
- **Advanced** options of a page sit in one collapsed section at the bottom, its open state remembered per page and user; a search hit inside it opens it.
- **Search** covers every page of the area (titles, descriptions, keys, environment names) and lives in the URL (`?q=`). Results are grouped by page; picking one opens the page with the field scrolled into view, focused and outlined for a few seconds. No match: "No settings match "x"". Unsaved edits survive a search.
- **Metadata refresh:** settings marked `x-rescan` (metadata language, TMDB, artwork downloads) add "Existing titles change after a metadata refresh" to their quiet line. Once one is saved (and libraries exist), every Server page shows an info notice: "Titles already in your libraries keep their old details until their metadata is refreshed." with **Refresh all metadata**. While a restart is still pending the notice only says to refresh after it (a refresh before the restart would use the old settings). The server remembers the suggestion until every library's metadata is refreshed.
- **Restart:** while saved settings wait for one, every Server page shows a notice with **Restart now** (confirmation: "Playback in progress pauses for a few seconds while the server restarts; players reconnect on their own."). The button says "Restarting…" until the server answers again, then everything refetches. A server that can't restart itself says to restart its container or service. Someone without the *Server* area gets no button; when a setting they manage can need a restart, the notice says who can: "Someone whose role has the Server settings can restart it."
- **My settings** auto-save (§6.5) with a visible "Saved". Pages: Profile (profile picture: chosen from a file, shrunk in the browser, cropped to a square by the server, removable; display name, saved with an explicit "Save name" since it's typed text; email, the same way with "Save email", empty removes it, changing or removing it asks for the current password in a field that appears once the address differs, and a "Not confirmed" badge until its link is opened, with "A confirmation link was sent…" or, when the server can't send email, "your server admin needs to confirm this address"; then the account: username, the role's name, change password, sign out), Security (below), Playback (play the next episode automatically; then the default languages: **Audio language** and **Subtitle language**, each a select of common languages by name, and **Show subtitles**: Off, Always, or only when the audio isn't in the subtitle language; each also offers "My role's default (German)", naming what the role sets, and "Only when…" without a subtitle language asks for one), Subtitles (size, background, color and letter edges, with a live sample; applied to captions in the player, §13), Display (theme: "The server's theme (name)" or "My own", which opens the theme chooser of §4.2 over the themes the role allows; a role that fixes the theme gets one sentence naming the server's theme instead; then TV layout, technical badges, single-key shortcuts), Devices ("Approve a device" first: the code another device shows, case, spaces and dashes ignored, answered inline with "Living room TV is now signed in as you."; then each signed-in device with when it was last used, "This device" marked, Sign out per device, and "Sign out all other devices" behind a confirmation), History (below).
- **History** (My settings): **Your statistics** for a period (a select in the section's heading: Last 7, 30 or 90 days, All time; kept in the URL as `?days=`): plays, time watched, times it stopped to load and, for a role with file details, the average bitrate, as figures on `--surface-1` blocks; then **How it played** (Direct play, Repackaged, Converted) and **Devices**, a row per value with a neutral bar and the plays and time beside it (no chart library). Below, **Watch history**: a table (title, when, time watched, device, how; phones start with the title and Remove), newest first, loading more as it scrolls; a row opens its title while it's in a library the user sees. **Remove** per row (confirmation: that title's watched mark and resume position are reset too) and **Clear history** (Danger, on the section's heading; confirmation: every watched mark and resume position is reset, Continue watching and Next up start over).
- **Server → Statistics** (after Activity, *manage users*): the period select in the page header, **Most played** (the 10 movies and the 10 series with the most plays, side by side when there's room: rank, the title linked while it's in a library the viewer sees, a bar and "8 plays"), then **Users**: a table of every account (plays, time watched, last played). A row opens `/admin/statistics/<id>`: that user's statistics and history with the same Remove and Clear, disabled with "Their role can do more than yours, so you can't change this account." for an account beyond the viewer's own role (§2.4).
- **Server → Metrics** (after Statistics, the *Metrics* area): the time range in the page header (a select: Last hour, Last 24 hours, Last 7 days, Last 30 days; kept in the URL as `?range=`), then a `Graph` (§6) each for the processor, memory (of the machine, or "of the 8 GB the server's container may use" under a container limit), the graphics card and its memory, data sent and data received, two side by side where there's room; then the metrics settings. The page fetches again at the server's sample interval while it's open. A graph the server can't measure is left out, with one quiet line saying why ("Intel graphics cards aren't measured yet…", "The server sees no graphics card…"), never drawn as zeros. Recording turned off is an info notice over the graphs; nothing measured yet is an empty state ("The first figures appear within 10 seconds.").
- **Server → Notifications** (after Plugins, the *Notifications* area): one line saying what the page is for, then the destinations as a list (icon of the kind, name, "Off" and "Not getting through" badges, the kind with its topic, chat or address and the number of events, the last failure's message without the secret), each with **Send test**, **Edit** and **Delete** (a confirmation). Send test's answer stays in the row as a status line: "Test sent to …. Check that it arrived." or "The test didn't arrive: …" with the service's answer. Editing an ntfy destination's server asks for its access token again, or to remove it. No destinations is an empty state with **Add destination**; otherwise it's in the page header.
  - **The destination dialog** (wide): name, the kind as radio cards with one line each (fixed once added: an edit says so), the kind's fields, a **Send notifications** switch, then the events as checkboxes grouped by Playback, Libraries, Accounts and Problems, each with one line saying what it sends. Email is disabled, with "Email isn't set up on this server." and, for someone with the *Email* area, a **Set up email** link, until the server's SMTP is.
  - **Secrets** (a webhook URL, a bot token, an access token) are password inputs that never show a saved value: an edit says "A value is saved; it isn't shown. Leave this empty to keep it.", and ntfy's optional token gets a **Remove the saved access token** checkbox. What the server refuses is said in the dialog with its reason.
  - The webhook's field links to the documented body ([`docs/settings.md`](docs/settings.md#notification-webhooks)). A destination that isn't getting through is also a server problem, on the problems indicator, that links here.
- **Security** (My settings): every change to how you sign in asks for your current password first, in one reusable dialog (a wrong password stays in it, input kept).
  - *Two-step sign-in:* the authenticator app's status ("On" badge, recovery codes left). Setting it up happens in place: the QR code (an image on a `--qr-ground` box with a quiet zone, alt text), the key for typing in (click to copy), a 6-digit code field and **Turn on**. Then the recovery codes, shown once: mono, two columns, **Copy all** and **Download**, and **Done** stays disabled until "I saved these codes" is ticked. "Get new recovery codes" (same codes view) and **Turn off** (Danger, its confirmation says the codes stop working).
  - *Passkeys:* a list (name, "Works on host", added, last used) with Rename and Remove (confirmation: "You won't be able to sign in with it any more…"), and **Add passkey** (name, prefilled with the device, plus the password; then the browser's own prompt). Canceling the browser's prompt is not an error: the dialog just stays. Without WebAuthn the section says why instead ("Passkeys need a secure connection (HTTPS)…").
- **Two-step setup required:** when the server requires a second step the user hasn't set up, nothing else of the app renders (the server refuses it anyway): a full-page "Set up two-step sign-in" with the same two sections and Sign out. Once one is set up the app opens the page that was asked for.
- **Server → Users** also manages accounts' email and two-step state and invites: each user shows their role (a badge), their address, "Email not confirmed" / "Waiting for email confirmation" badges, and "Two-step" (badge, and which methods in the meta line); the ⋯ menu adds "Confirm email address" and "Reset two-step sign-in" (confirmation naming the consequence: they sign in with just their password until they set up a new one). Each user's meta line ends with when the account was last active ("Last active 3 days ago", or "Never active"); a **Show** select in the page toolbar narrows the list to accounts inactive for 3, 6 or 12 months or more (kept in the URL as `?inactive=6`; an account never used counts from when it was made), with an empty state that says so when none is. Pruning uses the per-account Disable and Delete: no bulk delete. The user dialog edits the email (an entry made here counts as confirmed), the role and the library access (below). Beside the password field, **Send reset email** emails the reset link to the account's saved address, with a line saying where it goes; it is disabled with the reason instead when email links can't be sent (no mail server or public address), the account has no address, its address isn't confirmed, or it's disabled. A toast says it was sent. An account whose role holds a permission or settings area the signed-in user lacks is listed with its controls disabled and "Their role can do more than yours, so you can't change this account." **Invite** opens a dialog (email it to, note, role and library access, accounts it can create 1–100, days it works 1–90) and then shows the link once, with copy, and "Emailed to x" or why it couldn't be. The invites list shows note or address, "Used x of y", when it expires (relative), "Role: x", a status badge (Usable / Used up / Expired) and Revoke behind a confirmation. "Send test email" sits on the Email section's heading: a dialog with an optional "Send to" (default: your own address) that shows the mail server's answer when it fails.
- **Role and library access** (the user and invite dialogs): **Role** is a select of every role; one that holds a permission or settings area the signed-in user lacks is listed but can't be picked ("This role can do more than yours, so you can't give it."), and outside the Admin role your own role can't be changed ("You can't change your own role."). **Library access** is three choices: "The role's libraries", "The role's libraries, plus these", "Only these", the last two with a checkbox per library, then one line saying what that adds up to ("Sees: Movies, Shows.", "Sees every library, including ones added later.", "Sees no libraries."). A role that sees every library by itself (Admin, or one that manages libraries) takes no list: the last two choices are off and the line says "This role always sees every library, including ones added later." The account's own list is kept while it isn't used.
- **Server → Roles** (after Users) lists the roles like the users: name, a badge on the built-in ones ("Built in" on Admin, "Default for new users" on the default role), then one line: its libraries ("All libraries", up to three names, or a count), "File details shown/hidden", "No playlists" for a role without them, "2 remote streams per user" for a role with that limit, "Manages users, libraries" or "Manages nothing", "Settings: 3 of 12 areas" for a role with some settings areas (with all of them, "settings" is in the list of what it manages), and how many users have it. **Edit** and **Delete** per role, **Add role** in the header.
  - *The role dialog:* name; **Libraries** (all, including ones added later, or only the chosen ones); the switch **Show file details (size, bitrate, codecs)** with a sentence on what turning it off hides; the switch **Playlists** with a sentence saying their playlists are kept while it's off; **Remote streams per user**, a number from 0 (no limit, the default) to 100, checked in the form ("Enter a whole number from 0 to 100."); the switch **Users choose their own theme** and, while it is on, **Which themes** (any, including ones added later, or only the ticked ones); **Default languages**: the same three fields as My settings → Playback, each with "No default"; **What this role manages**: three checkboxes (Manage users, Manage libraries, Manage plugins), each with one line on what it opens, then the group **Settings** (below). Managing libraries means every library, so ticking it turns the library list off and says so.
  - *Settings areas:* one checkbox per area in the contract's order, each with one line on what it covers. Four reach further than their own settings and say so on a second line with a warning icon, always on screen and part of the checkbox's description: Sign-in and Email ("Reaches further: whoever has this can get a password reset link for any account."), Server (the public address and the trusted proxies) and Transcoding (the program run as ffmpeg). There is no "all" switch: each area is a decision.
  - *The Admin role* takes a new name and nothing else: its dialog says "This role always has full access…" and lists what it has as plain facts (remote streams per user: no limit; default languages: none), with every settings area ticked and disabled.
  - *Delete* is behind a confirmation. It is disabled, with a line saying why, on a built-in role ("Built-in roles can't be deleted.") and on a role that still has users ("2 users have this role. Give them another role before deleting it."); a role only invites still use is refused by the server, and the dialog says so.
  - *Reach:* a permission or settings area the signed-in user's own role lacks can't be ticked ("Your own role doesn't have this, so you can't give it."), and a role that holds one can't be edited or deleted ("This role can do more than yours, so you can't change it.").
  - *Live:* when a role changes, the accounts in it follow without a reload: their libraries, navigation and pages are refetched, and a Server page they lost is replaced by "You don't have access to this".
- **List settings** (an array of strings, e.g. trusted proxies) are a mono text area, one entry per line ("One per line." after the description); blank lines are dropped.
- **Codec switches** (Server → Transcoding): the transcoding hardware panel says which card converts video, its driver and where HDR is tone-mapped; the settings below it have **Decode on the graphics card** and **Encode on the graphics card**, each a group of switches, one per codec ("HEVC", with "Up to 10-bit" under a decoder), in columns where there's room. The settings store the codecs turned off, so the quiet line says "Default: every codec on". A codec the card can't do is a disabled switch with "This graphics card can't decode it."; with no card in use every switch is disabled with "No graphics card is in use." While H.264 encoding on the card is off (as edited), the decode group says the processor decodes every codec. The switches go through the page's save bar like any field, and a codec the setting names that this card doesn't list is kept.

### 11.1 Signed-out pages
- One frame for all of them: the server's brand (its logo on its own, the server's name as its text alternative; without a logo, TruckBed's whole mark, truck and fox (`public/logo.svg`), with the server's name beside it), a title, one short form or a result, on the page background (no card). Sign-in stays small because every signed-out device, TVs included, downloads it; the others are lazy.
- **Sign in:** "Username or email" and password, **Sign in**, then "Forgot password?" (when the server can send reset links). Below: **Sign in with a passkey** (only where WebAuthn works: a secure context), **Sign in with a code** (quick connect, when on), "New here? Create account" (open sign-up). On TVs (`data-tv`, or 1600 px and wider) "Sign in with a code" comes first, above the form, with one line saying why. Errors say what to do: wrong password, too many attempts ("Try again in N minutes"), "Confirm your email address first. A new link is on its way."
- **Second step:** "Two-step sign-in", a 6-digit field (numeric keyboard, one-time-code autofill), **Verify**, "Use a recovery code instead" (and back), **Use a passkey** when the account has one and the browser can, "Start over". An expired challenge returns to the password with "That took too long. Enter your password again."
- **Sign in with a code:** the code in `--text-code-display`, grouped 3 + 3 (read out letter by letter to screen readers), three numbered steps ("…open My settings, then Devices", "Choose Approve a device", "Enter this code"), "Waiting for approval…". It checks every 2 s while the page is visible and signs in by itself; an expired code offers **Get a new code**.
- **Create account** (`/signup`, `?invite=` to use an invite: "You're invited to {server}", email prefilled; when the confirmation link couldn't be sent, "Your account was created" with what to do next), **Reset your password** (always the same answer: "If that account has a confirmed email address, a link is on its way."), **Set a new password** (from the link), **Confirm your email address** (sent once on open; signs in an account that was waiting for it). A used or expired link says "This link doesn't work any more" and offers the way on (get a new link, back to sign in). "This server doesn't take sign-ups" when there's no invite and sign-up is closed. Passwords: at least 8 characters, said in the helper text.


### 11.2 Plugins
- **Server → Plugins** (after Networking) manages the installed plugins (for *manage plugins*) and keeps the server's own plugin settings (`Run plugins`, `Allow plugin scripts`, the folder under Advanced; for the *Plugins* area) below them. Header: **Rescan folder** and **Install plugin** (primary only while nothing is installed; it opens the browser's file picker from our button, the `<input type=file>` stays hidden). An install that fails says why in place (the server's reason), never only in a toast; one that works toasts and scrolls to the new row, focuses its name and outlines it for a few seconds. The plugins folder is a click-to-copy path. Plugins turned off: an empty state that points at **Run plugins** (it needs a restart), or says who can turn it on when the user can't. Nothing installed: an empty state saying how (upload, or copy into the folder and rescan) with "Learn more".
- **A row per plugin** (a `--surface-1` block, like libraries): its name (the link to its page), version (mono), a state badge in words with an icon (On, Off, Needs approval, Needs settings, Stopped after crashing: off with an error means the server turned it off), the description (2 lines), "Provides: …" in words, and when something's wrong one plain sentence with the server's text under **Details**. Controls: **Turn on** / **Turn off** / **Review and approve**, and ⋯ (open its page, Turn off while it waits for approval, **Remove plugin** behind a confirmation naming what's deleted and that its settings stay). Files that couldn't be loaded are a separate section, each with its error.
- **Approval:** turning a plugin on always shows the dialog of what it asks for, in plain words and nothing else: "Contact these sites:" (hosts in mono) or "Contact any site", "Keep its own data on this server", "Find out when:" with each event as a phrase ("New titles are added", "Someone finishes watching something"), and "Answer requests from people signed in to this server, at these addresses:" with each route's methods and path in mono and who may call it under it ("Anyone signed in", "Only roles that can “Manage users”", or "Only roles that have every part of the server's settings"), "Add to the app, for people signed in to this server:" with each slot and page in words ("Results in search, under “Seerr”", "A page, “Requests”") above the route that serves it, and "Run its own scripts inside the app, from these addresses:". A plugin with scripts also carries a warning `Notice` below the list, before it can be approved: its scripts run inside the app for everyone who signs in with that person's full access, nothing sandboxes them, approve only if you trust the author completely; while `plugins.allow_scripts` is off it adds that they won't be loaded until it's turned on, with **Open Plugin settings** (for the *Plugins* area; it closes the dialog and points at the setting). For an update waiting for approval the title says "Approve", and what wasn't approved before is marked **New** (an info badge). The confirm sends exactly the list shown; if the plugin changed meanwhile the dialog says so and shows the new list.
- **A plugin's page** (`/admin/plugins/:id`) starts with a "‹ Plugins" link from `md` up (phones have it as the top bar's back link, §5.1): name, state, version and author, description, the problem line, then **What it can do** (the same list, and the same scripts warning), **Tasks** (title, "Every hour"/"Only when started here", "Last started 2 minutes ago", **Run now** with a "Started" toast; it runs in the background, so its outcome shows later as the plugin's error), **Plugin settings** and **About** (author, website, file, size, installed and updated dates).
- **Plugin settings** use the server settings form (`SchemaForm`): the same field anatomy, Advanced section, sticky save bar, leave guard and conflict dialog; fields without a saved value show their default; saving restarts the plugin ("Saved. The plugin restarted with them."). Saved settings the plugin can't use are shown above the form as an error with the server's text.

---

## 12. Input methods

### 12.1 Mouse
Hover reveals secondary affordances, but nothing is *only* reachable by hover.

### 12.2 Touch
44×44 minimum targets. Swipe for rows, pull-to-refresh on lists, long-press for context menu. No hover-dependent UI.
- **Press feedback:** a finger on anything tappable (links, buttons, rows, cards, menu items, switches) shows a ripple over that control at once, growing from where the finger landed in `--press` and fading when it lifts; with reduced motion the control is tinted without growing. It waits 80 ms, so the start of a scroll doesn't flash the row under the finger, and a tap shorter than that shows it on release. One layer does it for every control (`lib/pressFeedback.ts`); components add nothing, and the browser's own tap flash is off. Mouse and keyboard keep hover and focus.
- **The page doesn't stretch** or bounce when pulled past its top or bottom (`overscroll-behavior-y: none`): bars fixed to the screen would stretch with it.
- **Targets:** on a coarse pointer every control is at least `--hit-min` both ways: buttons, chips, text fields, selects, menu items, disclosure triggers, table header buttons, a row's "See all", the phone brand link, tabs, sliders (the seek bar and the volume), the problems indicator, a toast's action, palette options, the profile button, click-to-copy values, the settings areas' page links, episode titles; a switch, checkbox or radio's label is its target and is that tall. Column-resize handles are for mouse and keyboard, so touch screens hide them. A control whose own size is smaller adds `shared.fingertip`. `tests/targets.ts` measures every interactive element on the main screens, in the player and its menus, a toast, the palette and the problems panel, on a phone and on a tablet (`touch.spec.ts`, `touch-tablet.spec.ts`).
- **Rows** scroll with the finger (native overflow, snapping to cards); the arrow buttons only appear for a fine pointer.
- **Pull-to-refresh** on Home, a library and Search: pull down at the top of the page past `--pull-distance` and let go to refetch the page's data. A round indicator slides from under the top bar (turns `--accent-text` once far enough, spins while refreshing; with reduced motion it doesn't move or spin). Touch only, never a mouse or pen. The browser's own pull-to-reload is off (`overscroll-behavior-y` in `base.css`).
- **Long-press** (500 ms) on a card opens its menu.
- **Bottom sheets:** on phones (< 600 px) menus open as bottom sheets (the Dialog's sheet, §6.7) with full-width, fingertip-tall items. Choosing an item closes the sheet first, then acts, so Back history stays clean.

### 12.3 Keyboard
- **MUST:** Everything reachable and operable by keyboard in a logical order.
- **MUST:** Visible focus ring on every focusable element: 2px `--accent-text` outline, 2px offset. Never `outline: none` without a replacement.
- Skip-to-content link. Arrow keys move between the cards of a row or grid (by position, see §12.4); Tab moves between sections.

### 12.4 TV / D-pad / gamepad (10-foot mode)
- Auto-enabled for TV clients or by setting. Scales type ×1.5, larger cards, larger focus state (scale 1.08 + ring).
- Spatial navigation with arrow keys; focus never lost or trapped; Back always goes back.
- No text-heavy UIs; no hover; no tiny targets; no right-click-only actions (menu button opens context menu).
- Overscan-safe margins (5%).

**How it works:**
- **Mode, per device.** It belongs to the screen, not the account (one person uses a phone and a TV), so it's kept in the browser (`localStorage`), never in server preferences. My settings → Display → **TV layout**: Automatic (on when the browser is a TV: webOS/Web0S, Tizen, SMART-TV, Android/Google TV, Fire TV `AFT…`, BRAVIA, HbbTV), On, Off. `?tv=1`, `?tv=0`, `?tv=auto` in any URL set it too (for testing; remembered). Applied as `data-tv` on `<html>` before the first paint, which switches the token block in §4.9.1.
- **Look.** Type ×1.5 through the root size; controls, icons and cards scale with it (switches, checkboxes and radios are sized in rem, so they grow with their labels; table columns' default widths scale too). A focused card grows to 1.08 with the 2px `--accent-text` ring (transform only; with reduced motion it changes size without animating). The shell (sidebar, top bar, content, player chrome) keeps 5% in from every edge; the top bar paints the band above it, so rows don't scroll through the overscan area.
- **Sidebar.** The full sidebar (labels help at 10 feet), as on desktop: expanded by default at ≥ 1200 px, collapsible and remembered. Left from the leftmost element of the page reaches it; Right returns into the page.
- **Spatial navigation** (`lib/spatialNav.ts`, in-house, ~2 KB): arrows move focus to the nearest focusable element in that direction (overlapping elements first, then the smallest gap; the center offset breaks ties). With nothing focused (a new page focuses `<main>`), the first press enters the page at its main thing: its first card, or an element marked as the way in (the details page's Play). Moves stay inside the topmost open dialog. They never happen while typing (a text field keeps Left/Right until its caret reaches the end), inside menus and listboxes (Radix moves those), or on keys a control already used. Up/Down leave a horizontal slider or a select instead of changing it. Up/Down inside a grid stay in it while the grid goes on that way: when a virtualized grid hasn't rendered the next row yet (presses outrunning rendering: a held key, a slow TV), the move waits for that row, up to a second, and absorbs presses meanwhile, instead of jumping out to the toolbar. Where nothing lies further up or down, the page scrolls instead, so text-only stretches and loading rows come into view. The focused element scrolls into view (rows sideways; vertical moves center it), smoothly unless reduced motion. Outside 10-foot mode arrows only move between the cards of a row (`data-nav-group="row"`, sideways) or a grid (`"grid"`), and Tab moves between sections. OK (Enter) ticks a checkbox, as Space does on a keyboard.
- **Focus is never lost.** When the focused element leaves the page (a list re-rendered or virtualized it away), its nearest neighbor gets focus, or `<main>`; never `<body>`. Dialogs return focus to what opened them; menus to the card. Back to a list puts focus back on the card or link you left from, as well as the scroll position.
- **Back.** webOS Back (461 `GoBack`), Tizen Back (10009 `XF86Back`), `BrowserBack`, and Backspace when not typing all act as browser Back: an open menu, popover or dialog closes first; on the app's first page nothing happens (never leave the app by accident). Tizen's media keys are registered by the packaged Tizen app *(planned, on hold)*; the player already accepts them.
- **Plugin pages.** The page's frame is one stop for spatial navigation (the page's way in, so the first press on a new page enters it) and for Tab, which goes from the app into the page's own controls. Inside, every key is the page's: arrows don't leave the frame, and Back (or Escape) that the page doesn't use itself leaves the page.
- **Player.** Any key shows the controls. With no control focused, Left/Right seek and OK plays/pauses; Up/Down focus Play/Pause (on a TV; keyboards keep Up/Down for volume). On a control, arrows move between controls and rows (the scrub bar and volume keep Left/Right). When the controls hide, focus returns to the player, so Left/Right seek again. Back closes a menu, then leaves the player.

---

## 13. Accessibility (WCAG 2.2 AA minimum)

- Contrast: text ≥ 4.5:1, large text and UI components ≥ 3:1, in every theme (§4.2).
- Semantic HTML first (`button`, `nav`, `main`, `dialog`, lists, headings in order); ARIA only to fill gaps.
- All images: meaningful `alt` (title name for posters) or `alt=""` if decorative.
- Live regions for toasts, async results, and player state changes.
  - A region is mounted before it has something to say, and only its text changes.
  - What is said about a control that has no region of its own goes through the page's one announcer (`lib/announce.ts`).
- **More contrast** (`prefers-contrast: more`): `--border` and `--text-2` become `--text-1`, so edges and secondary text are as strong as the main text. Cards, panels and floating layers set apart only by tone get a hairline (`--tone-edge`), and so does the current page in the sidebar and in the settings list.
- **Forced colors** (`forced-colors: active`, Windows' contrast themes): the color tokens become system colors and `--tone-edge` is drawn. What only a fill or a shadow showed is an edge or a fill in system colors:
  - filled in `Highlight`: a switch that is on, the played part of sliders and progress bars, a chip that is on, the highlighted menu item, the current page in a list, the phone tab's bar;
  - drawn as an edge: switch, slider and progress tracks, buttons, chips, badges, the palette's highlighted option, a selected card's ring, a selected row's edge;
  - in `CanvasText`: the marks of a button that is on, the active tab's bar, a picked radio;
  - scrims are the system's background; pictures of a theme, logo previews and QR codes keep their own colors.
- **MUST:** A new mark drawn by a fill, a shadow or a gradient gets its forced-colors form in the same change, and a new panel set apart by tone gets `border: var(--tone-edge)`. The values are at the end of `tokens.css`; `tests/look-contrast-modes.spec.ts` checks both modes. Chromium 85 ignores both queries.
- Respect `prefers-reduced-motion` and OS font scaling. Layout survives 200% zoom without horizontal scrolling (except tables).
- Captions/subtitles styling user-adjustable (size, color, background, edge), in My settings → Subtitles and styled through `::cue`:
  - size: small/medium/large (`--text-cue-small`, `--text-cue`, `--text-cue-large`);
  - background: the `--scrim` box, on by default;
  - color: white (`--text-1`, default), yellow, cyan, green (`--cue-yellow`, `--cue-cyan`, `--cue-green`, all about as light as white);
  - letter edges: outline (`--cue-outline`, default), drop shadow (`--cue-shadow`), raised (`--cue-raised`), depressed (`--cue-depressed`), none. Edges apply with or without the box.
  Burned-in subtitles (image formats, "original styling" ASS) keep the file's own look.
- Every interactive custom control has the right role, name, and state.
- **Tested:** the end-to-end sweep runs axe's WCAG 2.0, 2.1 and 2.2 A/AA rules on every main screen at every tier (`apps/ui/tests/axe.ts`). Criteria axe can't judge (focus not hidden by sticky bars, sign-in without a memory test) have no automated test.

---

## 14. Writing & voice

- **Plain, calm, short.** Sentence case everywhere ("Add library", not "Add Library").
- Talk to the user as "you". The app doesn't say "I" or "we" except in error messages if needed ("We couldn't reach the server" → prefer "Can't reach the server").
- Error messages: what happened + what to do. No blame, no jokes, no "Oops!", no exclamation marks.
- No jargon in everyday flows. Use "Quality", not "Bitrate"; "Couldn't play this video", not "Transcode failed (ffmpeg exit 1)". The jargon goes in "Details".
- Numbers: use digits. Units with a space: `4.2 GB`, `12 Mbps`. Relative dates for recent (`2 hours ago`, `Yesterday`), absolute after 7 days (`Mar 3`, add year if not current).
- Pluralize correctly ("1 episode", "2 episodes"). Never "1 episode(s)".

**Glossary.** One term per concept:

| Say | Not | Meaning |
|---|---|---|
| server admin | owner, administrator, an admin | The person who runs the server |
| admin account | administrator account | The first account, made during setup |
| converting, converted, converter | encoding, encoder, transcoding | What the server does to a file so a device can play it. "Transcoding" stays only as the name of the Server settings page and its hardware panel |
| for example | e.g. | |
| Loading… | Loading | A loading label, always with the ellipsis |

---

## 15. Internationalization

- **MUST:** No hard-coded strings in components; all copy in locale files.
- **MUST:** Every value is a whole phrase a translator can reorder, with its variables interpolated. No fragments that only read right glued onto other text, no leading or trailing spaces, no leading colon. A control whose name needs more words than fit on screen uses `SpokenLabel` with two whole phrases.
- Layouts tolerate +40% string length (German, Finnish). Buttons and tabs grow; they never truncate their label.
- Dates, times, numbers, file sizes via `Intl` formatting with user locale.
- RTL supported via logical CSS properties (`margin-inline-start`, not `margin-left`). Icons with direction (back arrows, progress) mirror; media controls and timelines do **not**.
- Sorting uses locale-aware collation; ignore leading articles ("The", "A") by user setting.
- CJK, Arabic, Cyrillic and emoji in *titles* (user data) render correctly with font fallbacks.

---

## 16. Performance budgets

**Report-only for now (owner, 2026-12-02):** until the app is more finished, `check-budget.mjs` prints the size classes below without failing the build (`over` instead of `FAIL`; `TRUCKBED_ENFORCE_BUDGETS=1` enforces them). Don't cut features or opt out of React Compiler to fit them; they'll be revisited before a release. The Chromium 85 CSS guards in the same script still fail the build, and the runtime targets further down (LCP, INP, CLS, local re-renders) still apply.

- Initial JS (gzipped) for the shell: ≤ 200 KB hard ceiling; the CI budget (`apps/ui/scripts/check-budget.mjs`) is stricter (report-only for now, see above). Route-level code splitting. The HLS engine is lazy and budgeted separately, and so are admin-only screens (the Server area, the problems indicator): everyday clients and TVs never download them, so they mustn't hide growth in what everyone loads.
- The power-user layer (§10: palette, shortcut sheet, More filters, bulk bar, smart-view dialog) loads only when opened and has its own on-demand budget, for the same reason.
- Account pages a device opens once in a while (first-run setup, the signed-out pages besides sign-in, My settings → Security, the passkey helper) are lazy and budgeted as account JS (a class the CI budget script reports, still awaiting a decision: [open questions](docs/roadmap.md#open-questions)). Sign-in itself stays in the initial bundle and must stay small.
- Prefer a small hand-rolled hook over a library mode that costs initial JS: the unsaved-changes guard uses the router's navigator and a guard history entry instead of a data router (`useBlocker` would add ~18 KB gzip to the initial bundle).
- Largest Contentful Paint on home (LAN, mid-range laptop): ≤ 1.5s. Interaction to Next Paint: ≤ 200ms.
- No layout shift from images, fonts or late-loading rows (CLS ≈ 0).
- Moving focus or hovering one card MUST NOT re-render the whole grid or row (matters on weak TV hardware). Keep focus/hover state local to the card; use `React.memo` on cards and rows where profiling shows a need. Check with the React DevTools profiler in TV mode; `tests/perf.spec.ts` checks it on every run (renders counted through the React DevTools hook on the production build, nothing added to the bundle).
- Grids/lists virtualized past ~200 items. Libraries of 50,000+ items must stay smooth.
- Fonts: `font-display: swap`, preloaded, subset.
- No external network requests from the client except to the user's own server. The one exception is pictures of a plugin's results from the hosts an admin approved for that plugin (§6.11).

---

## 17. Edge-case catalog

When building or reviewing a view, walk this list.

**Content**
- Title is 1 character / 200 characters / all caps / RTL / contains emoji or symbols.
- No artwork; artwork fails mid-session; extreme aspect ratio artwork; very bright artwork behind white text.
- Missing year, runtime, rating, synopsis, cast — any combination.
- Series with 0 seasons, 1 episode, 1,000+ episodes, missing episodes, specials, season 0, multi-episode files (E01-E02).
- Movie with multiple versions/editions; item with dozens of audio/subtitle tracks; tracks with no language tag.
- Library with 0 items / 1 item / 100,000 items.
- Duplicate titles (two "Dune"s); collections containing one item.
- Music: compilations, various artists, missing track numbers, multi-disc.
- Very long cast lists; person with no photo.

**Users & state**
- New user with no history (no Continue Watching: hide the row, don't show it empty).
- Item finished on another device while this page is open (update state on focus/reconnect).
- Item deleted while user is on its details page or playing it.
- Two admins editing the same setting simultaneously (last-write warning).
- Non-admin who deep-links to an admin URL.
- Session expires mid-action (preserve the action, re-auth, resume).
- Parental controls hide an item that appears in a "Similar" row (filter server-side; never show then hide).

**Environment**
- Phone portrait/landscape, foldables, 4K monitor at 100% scaling, ultra-wide, TV.
- 200% zoom, large OS font, reduced motion.
- More contrast (edges and secondary text as strong as the main text) and forced colors (no fills or shadows but the system's): what is on, current, picked and highlighted still shows (§13).
- Slow server (2s+ responses), server unreachable, flapping connection.
- Browser without the needed codec (show a clear message, offer transcode).
- Keyboard-only, screen reader, remote-only.

**Actions**
- Double-click / double-submit any button.
- Destructive action on 1 item vs 500 items (bulk progress + partial failure report: "Deleted 497 of 500. 3 failed. View details").
- Undo after navigating away (undo still works from the toast for its lifetime).
- Search with no query, whitespace only, special characters, very long query.

---

## 18. Implementation conventions

- **Stack:** React 19 + Vite, TypeScript strict mode, function components and hooks only. No class components, with one exception: the error boundary (`apps/ui/src/components/Boundary.tsx`), because React catches a render's error only in a class. With the reload message (`ErrorBoundary`) it wraps the pages inside the shell, and the app as a whole for what is outside it (sign-in, the player); as `Optional` it wraps each piece the shell loads after the page. Its code and strings stay in the initial bundle. Static SPA build (`vite build`) served by the Rust server; no Node at runtime.
- **Styling:** one `Component.module.css` next to each component, using tokens only; lint rules: stylelint (no raw hex/rgb, px font sizes, or magic z-index outside `tokens.css`), ESLint with `jsx-a11y` and `react-hooks`. **MUST NOT:** Tailwind or other utility-CSS, CSS-in-JS (styled-components, Emotion), or inline `style={{}}` except for truly dynamic values (e.g. progress width, artwork aspect).
- **Data:** all server calls go through TanStack Query hooks in `apps/ui/src/api/`, which wrap the generated client `@truckbed/api-client`. No `fetch` inside components. This gives the cached, stale-while-revalidate behavior Section 9 requires.
- **Routing:** React Router. Filters, sort, tabs and open panels live in the URL (search params), per Section 5.2.
- **Structure:**
  - `apps/ui/src/styles/tokens.css` — all tokens (Section 4)
  - `apps/ui/src/styles/base.css` — resets, font-face, focus ring, reduced-motion rules
  - `apps/ui/src/styles/shared.module.css` — the few classes several components share (Section 6)
  - `apps/ui/src/components/` — shared components (Section 6), Radix wrappers included
  - `apps/ui/src/api/` — TanStack Query hooks over `@truckbed/api-client`
  - `apps/ui/src/player/` — the `Player` interface and the browser's engine (video element + hls.js); the player screen and its controls use only the interface, never an engine or the element's playback API
  - `apps/ui/src/plugins/` — what plugins add to the app: a page's frame (its `srcdoc`, policy and the bridge, both sides of it) and the script loader
  - `apps/ui/src/platform/` — everything device-specific (TV detection, remote Back keys, full screen, media keys, playback capabilities) and the bridge a native shell injects (`window.truckbedShell`, versioned)
  - `apps/ui/src/i18n/` — locale files (Section 15)
  - `apps/ui/src/routes/` — pages only; no one-off styled components here
- **State:** server state in TanStack Query, URL state in the router, small UI state in component state or context. No global state library unless this document is updated first.
- One component per concern; variants via props, not copy-paste.
- Visual regression screenshots (Playwright) for each shared component in every state at `xs`, `md`, `lg`, and TV mode. Today: pixel baselines of the main screens (home, library grid and list, details, search, a settings page, the paused player) at all four tiers, `tests/pixels.spec.ts`, kept in `tests/__screenshots__`.
- Storybook (React) page per component showing all variants and states. This is the living gallery contributors compare against. **Not built yet** ([roadmap](docs/roadmap.md#web-ui-tv-mode-and-touch)); until it is, compare against the page-level pixel baselines above.
- Accessibility checks (axe via Playwright) run in CI on every route.

### 18.1 The Chromium 85 floor
Smart TVs don't update their browser engine, so the oldest supported TV sets the CSS and JS floor. JS is compiled down to `chrome85` by Vite; CSS goes through Lightning CSS with the same target. In practice:
- **Write** logical longhands (`margin-inline-start`, `padding-block-end`, `inline-size`), `inset`, and nesting freely: Chromium 85 has the longhands, and the build lowers the rest.
- **MUST NOT** use the logical shorthands (`padding-inline`, `margin-block`, `inset-inline`, `scroll-padding-inline`…): they need Chromium 87, and the build can only lower them when the values are literals, never tokens. Write both longhands.
- **MUST NOT** use direction-dependent offsets and radii (`inset-inline-start`/`-end`, `border-start-start-radius`…): the build lowers them to `:lang()` selectors Chromium 85 drops, so the rule silently does nothing. Write `left`/`right` (or the physical radius) with a `[dir="rtl"] &` override.
- **MUST NOT** use the `lh`/`rlh` units (Chromium 109) or viewport/container units newer than `vh`/`vw`.
- **MUST NOT** use `aspect-ratio` (Chromium 88; use the padding-box technique for reserved artwork boxes), `:is()`/`:where()`/`:has()`, container queries, or `:focus-visible` on its own. Focus styles go on `:focus`, and `:focus:not(:focus-visible)` removes them for mouse users on newer engines (on Chromium 85 that rule is dropped, so every focus shows, which is right for a remote).
- **MUST NOT** rely on JS APIs newer than Chromium 85 without a polyfill (e.g. `Array.prototype.at`, `Object.hasOwn`, `structuredClone`). None is needed yet; the first one creates `apps/ui/src/polyfills.ts`, imported first in `main.tsx`.
- Stylelint enforces the CSS bans, the budget script rejects built CSS that still contains a Chromium 87 shorthand or a `:lang()` fallback, and a Chromium 85 smoke test (layout, sign-in, menus, navigation) catches the rest.

---

## 19. Review checklist (run before marking any UI work done)

**Tokens & consistency**
- [ ] No hard-coded colors, sizes, spacing, radii, shadows, durations or z-indexes.
- [ ] Reused existing components; no near-duplicates created.
- [ ] Only one primary (accent) action on the screen.
- [ ] `--accent` only as a fill; accent text, icons and focus rings use `--accent-text` (§4.1).
- [ ] One icon set, consistent sizes and strokes; no emoji in UI.

**States**
- [ ] Loading (skeleton), empty (every variant), error, partial, offline, permission handled.
- [ ] Missing artwork and missing metadata render cleanly.
- [ ] Long and short strings tested; nothing overflows or overlaps.

**Interaction**
- [ ] Works with mouse, touch, keyboard, and D-pad. Visible focus everywhere.
- [ ] URL reflects state; back/forward and reload work; scroll restored.
- [ ] Async buttons show loading and block double-submit.
- [ ] Destructive actions: undo or specific confirmation.

**Disclosure**
- [ ] Everyday flow has no jargon or advanced controls.
- [ ] Advanced options reachable via ⓘ / Advanced section / context menu / command palette.
- [ ] UI for what the user's role doesn't manage is absent, and its data isn't asked for; nothing about files shows for a role without file details (§2.4).

**Quality**
- [ ] Contrast passes: text 4.5:1, a control's edge and its mark for on or current 3:1; reduced motion respected.
- [ ] Looked at with more contrast and with forced colors (§13): nothing that only a fill or a shadow drew is gone.
- [ ] Looked at in a light theme and an animated one (§4.2): nothing assumes a dark page, and what sits over video carries `data-on-media`.
- [ ] Interactive primitives go through `@/components` Radix wrappers; no second UI library, no Tailwind or CSS-in-JS.
- [ ] Copy follows Section 14 (sentence case, verbs, no "Oops").
- [ ] Strings externalized for i18n; logical CSS longhands, or physical left/right with a `[dir="rtl"]` override (Section 18.1).
- [ ] No banned patterns from Section 3.1.
- [ ] Screenshots taken at `xs`, `md`, `lg`, and TV mode, and compared against this document.
- [ ] Works on Chromium 85 (Section 18.1).

---

## 20. Decision log

Record every change to this document: date, what changed, why. Read it to understand the intent behind rules.

| Date | Change | Reason |
|---|---|---|
| 2026-11-30 | v0.1: Initial version with the locked v1 decisions: React + Vite + Radix Primitives, CSS Modules, dark only, amber accent, Atkinson Hyperlegible Next, Lucide, all four client types required, technical badges off by default | Owner decisions before the frontend rework; a larger contributor pool; TV performance protected by the Section 16 budgets |
| 2026-11-30 | v0.2: paths point at the real repo layout (`apps/ui/src`); added the Chromium 85 floor (locked decisions, Section 18.1, checklist); Section 16 defers to the stricter CI budget | Aligning with the [Chromium 85 decision](docs/decisions.md#chromium-85-is-the-oldest-engine) (2022 TVs are the minimum) before the UI rework |
| 2026-11-30 | v0.3: Section 18.1 bans logical shorthands and direction-dependent offsets/radii; build-output guard and Chromium 85 layout checks added | The first real-app Chromium 85 run showed the sidebar off-screen and every gutter missing: Lightning CSS can't lower token-valued shorthands and lowers start/end offsets to selectors Chromium 85 rejects |
| 2026-12-01 | v0.4: Section 6.2 spells out card keys (`W`, `.`/`Shift+F10`) and the card menu; Section 6.4 says how column widths, scrolling and row keys work; Section 18.1 bans `lh` units | Written down while building browse and details, so the TV, keyboard and table behavior stays the same across screens |
| 2026-12-01 | v0.5: Section 8 says when the cast slot shows, how subtitle timing steps, and that connection errors offer Retry; Section 8.1 makes chapters the first meaning of `Shift+←/→` | Written down while finishing the player |
| 2026-12-01 | v0.6: Sections 5.1, 6.5, 10, 11, 13 and 16 describe the settings areas (sub-nav, phone page list, search, field anatomy, sticky save bar, leave guard, conflict dialog, restart flow), the logs and activity views, the problems indicator, subtitle size/background tokens, and a separate admin JS budget | Written down while building settings and admin; the admin dashboard would otherwise have eaten the everyday clients' total JS budget |
| 2026-12-01 | v0.7: Sections 5.1 and 11: the sidebar is for watching only (Server settings and Activity moved to the profile menu); no breadcrumb in the settings areas (phones get a back link); Change password left the profile menu; Profile page gains picture and display name | Owner review of settings and admin: the admin links and the "Server ›" crumb were confusing, and users couldn't change their own name or picture |
| 2026-12-01 | v0.8: `--danger-text` token (Section 4.1) for destructive/failed text, used by the Danger button, menu items, badges, field errors and error toasts; Sections 11 and 13: metadata-refresh notice for `x-rescan` settings, subtitle color and letter-edge choices with their tokens | Settings and admin cleanup: `--danger` text was 3.9:1 on `--surface-3` (under AA); the §13 caption options and §11 "say so and offer to do it" for rescans were still open |
| 2026-12-01 | v0.9: Section 10 spells out the command palette, `/`, multi-select (selection ring token `--selection-ring`, checkbox, bulk bar, batches and partial failures), More filters and Smart views; Section 16 adds the on-demand JS budget | Written down while building D6 (power-user layer) |
| 2026-12-01 | v0.10: Section 11 adds My settings → Security (two-step sign-in, recovery codes, passkeys, one password-confirm dialog), the forced two-step setup screen, email on Profile, "Approve a device" on Devices, Server → Users invites, email and two-step state, test email, list settings; new §11.1 for the signed-out pages (sign-in with second step, passkey and code, sign-up, reset, confirm); tokens `--qr-ground` and `--text-code-display`; Section 16 notes the proposed account JS budget | Written down while building Phase 4b (account UI) |
| 2026-12-01 | v0.11: Section 4.9.1 lists the layout tokens and the 10-foot override block (new: `--card-scale`, `--row-pad-top`, `--overscan-x/y`, `--poster-max`, `--landscape-max`, `--dialog-w(-wide)`, `--pull-distance`); Section 12.4 specifies 10-foot mode (per device, detection, `?tv=`), spatial navigation, focus recovery, remote Back keys and the player's D-pad; Section 6.2 adds holding OK for the card menu; Section 12.2 spells out touch targets, pull-to-refresh and menus as bottom sheets on phones (§6.7); Sections 16 and 18 name the render-count check and the pixel baselines | Written down while building TV mode and touch |
| 2026-12-02 | v0.12: Section 8 puts the playback-info overlay behind the player's top-bar info button (not a ⋯ menu); Section 10's palette example drops "Toggle theme" (dark only in v1, §4.2); Section 16 says the account JS class is in use but awaiting a decision; Section 18 marks Storybook as not built yet | Documentation pass: the document now matches what was built |
| 2026-12-02 | v0.13: Section 18's structure adds `src/player/` (the `Player` interface; screens never use an engine directly) and `src/platform/` (device-specific behavior and the shell bridge) | Native players (Media3, AVPlayer, Tizen AVPlay, webOS) must plug in behind the same player screen |
| 2026-12-02 | v0.14: new §11.2 for Server → Plugins: install (our button, hidden file input, errors in place), the plugin rows and state words, the approval dialog (capabilities in plain words, New for an update's additions, exactly the list shown is approved), a plugin's page with tasks and its settings through the server settings form, and the compiler opt-out for these admin pages | Written down while building Phase 6d (plugins UI) |
| 2026-12-02 | v0.15: §16 size budgets are report-only until the app is more finished; the plugins pages are compiled by React Compiler again | Owner decision: budgets were starting to drive design choices (the compiler opt-out) this early |
| 2026-12-02 | v0.16: §12.4 spatial navigation: Up/Down stay inside a grid that goes on that way, waiting for a virtualized grid to render the next row instead of leaving it | Found by debugging the intermittent `dpad.spec.ts` failure: presses that outran the virtualizer (busy machine, held key, slow TV) jumped from the grid to the toolbar |
| 2026-12-02 | v0.17: §5.1 adds Switch server (account menu and the phone Profile page, only inside a shell that offers it); §4.9.1 adds the `--safe-*` safe-area tokens and where edges use them; §8 describes the transparent player surface for native engines and native subtitle drawing | Shell bridge v1 additions ([decision](docs/decisions.md#player-and-platform-interfaces)): native shells need these without overriding the UI's CSS |
| 2026-12-03 | v0.18: §8 quality menu: resolutions only (no bitrates), the same labels with or without renditions, fixed steps only below the source's height, and a picked resolution stays picked until Auto | The two menu forms labeled the same choice differently ("720p · 4 Mbps" vs "Up to 720p"), offered sizes above the source, and Auto under a lowered quality silently stayed capped |
| 2026-12-03 | v0.19: §8 Auto names the original picture "Source" when there's nothing to switch to, and moves once to a stream it can switch down from when that keeps stalling; a single rendition no longer counts as an adaptive stream in the menu | Owner decision: quality switching like YouTube's, also on direct play ([decision](docs/decisions.md#quality-switching-works-like-youtubes)) |
| 2026-12-03 | v0.20: the project name is TruckBed (locked decisions, wordmark, file names the UI offers, the `window.truckbedShell` bridge) | Owner decision after a trademark search ([decision](docs/decisions.md#project-name)) |
| 2026-12-03 | v0.21: §13 says what the accessibility tests cover (axe with the WCAG 2.2 rules; a table's resize handle is a 24px target); §4.3 and §18.1 name where the fonts and a first polyfill live; §16 no longer calls the report-only budget enforced | The document named files that don't exist and promised WCAG 2.2 while the tests ran the 2.1 rules |
| 2026-12-03 | v0.22: §11 Server → About gets Credits and licenses (TMDB logo and notice, license line, links to the third-party license files) | TMDB's API terms ask for the logo and notice inside the app, and the bundled packages' licenses ask for their notices to ship with it |
| 2026-12-04 | v0.23: §10 Activity gets the Full library index: two progress bars, a state sentence, Pause / Resume | Owner decision: a scan only finds files and fetches metadata, so a new library fills in quickly; reading the files is a separate, pausable job ([decision](docs/decisions.md#scans-are-quick-the-index-is-separate)) |
| 2026-12-04 | v0.24: §8 the scrub bar previews a seek under the mouse (lighter fill, time bubble, larger thumb) | Owner report: hovering the bar only changed the cursor, which didn't say that or where a click would seek |
| 2026-12-04 | v0.25: §8 a lost connection stays silent while the buffer plays, then shows three numbered retries before the error message; the message sits mid-screen; the volume slider is uncovered by the icon sliding left | Owner reports: the error appeared at once and in a bottom corner; the volume control jumped open |
| 2026-12-04 | v0.26: §8 the volume icon stays in place and the slider fades in to its left; §6.5 a focused text field shows one ring that hovering doesn't change | Owner reports: the icon moved away from the pointer; a focused field showed two borders until hovered |
| 2026-12-04 | v0.27: §4.9.1 adds `--sticky-top` and `--edge-bottom` (the offsets for anything stuck under the top bar or above the bottom screen edge) and `--measure-wide`; §6 says tabs have a `TabPanel` and names the shared patterns (`Facts`, `Notice`, `SpokenLabel`, `shared.module.css`); §15 requires whole phrases; §18 lists the shared module | Review findings: sticky headers, toasts, the selection bar and the save bar each added up their own offset and left out the overscan margin or a safe-area inset; the season tabs controlled no panel; some strings were fragments glued together in JSX; route CSS modules repeated the same rules |
| 2026-12-06 | v0.28: §5.1 phones get a back link in the top bar on every page below a tab (named after the page it leads to; "Back" on a movie or series), replacing the small in-page link of the settings pages; §8 the player's buttons take two rows below 600 px, Playback info names the video decoder, and a shell's full screen fills the screen with the controls clear of the reported insets; §11 and §11.2 follow | Owner report from the Android app on a phone: no visible way back from the Server list or a library, the settings pages' back link was too small, and Full screen couldn't be reached or didn't fill the screen |
| 2026-12-06 | v0.29: §5.1 the Libraries tab stays current inside a library; §8 in a phone shell the player held sideways is always full screen and the button turns the screen | Owner report from the Android app: no tab was marked inside a library, and a sideways player with the system bars still showing should never be possible |
| 2026-12-06 | v0.30: §12.2 press feedback on touch (one ripple layer for every control, `--press`), no overscroll stretch, and a tap on a card never lands on the Play button its focus brings up; §5.1 a tab's own tap goes to its first page and then to the top, and a shell may draw the tab bar (`ShellBridge.tabBar`) | Owner report from the Android app: pulling a list down dragged the tab bar off the screen, and links and buttons gave no sign of being pressed until the page changed ("web links", not an app). Found while testing: the first tap on the middle of a poster did nothing |
| 2026-12-06 | v0.31: §9 the offline banner sticks under the top bar and the top progress line sits inside the overscan margin and below the safe-area inset; §4.9.1 adds `--banner-h`, which `--sticky-top` includes | Review finding: both sat at the very top edge, under a status bar or in a TV's overscan, and the banner covered the top bar once the page scrolled |
| 2026-12-06 | v0.32: §8 the player reports its session and state every 10 s, paused or not, carries on in a new session when the server says the old one ended by itself (at the next play while paused), and stops with a message when someone stopped it; §10 Activity lists direct play too and gains State and Device columns, with Address and Started in the column chooser | Every playback is a session the server knows ([decision](docs/decisions.md#every-playback-is-a-session)): a direct play was invisible to the admin, and a paused player sent nothing |
| 2026-12-06 | v0.33: §2.4 roles are named and hold four permissions, UI follows the permission the server checks (absent when the role lacks it, disabled with a reason when a thing is beyond the user's own role), and a role can hide file details; §11 adds Server → Roles and the role and three-way library access fields of the user and invite dialogs, and says which permission opens which Server page; §5.1, §6.2, §7.4, §9, §10, §11.2 and §19 follow; §6.6 a select inside a dialog opens above it, and options that can't be picked say why | Roles are configurable ([decision](docs/decisions.md#roles-and-permissions)): one admin switch no longer says what a user may do, and a manager with one permission would otherwise get pages full of refused requests |
| 2026-12-06 | v0.34: §4.2 is Themes: ten built-in themes (dark, light, animated), custom themes that change colors only, how a theme is worn (`data-theme`, `data-scheme`, `data-on-media`), Match this device, theme pickers and the configurator; §3, §3.1, §4.1, §4.6, §4.7 and §13 follow; §11 adds Server → Appearance, the theme setting on Display and the theme fields of the role dialog; §19 adds a theme check | Owner decision: themes replace the single light theme that was planned ([decision](docs/decisions.md#themes)) |
| 2026-12-07 | v0.35: §11 adds My settings → History (statistics for a period, the watch history with Remove and Clear history), Server → Statistics (most played, every user's totals, one user's page) and the Server → Playback settings page; §2.4 puts everyone's watch history and statistics under *manage users* | Watch history and statistics are built ([decision](docs/decisions.md#watch-history-and-statistics)) |
| 2026-12-07 | v0.36: §8 says how the player picks the tracks a title starts with; §11 adds the default languages to My settings → Playback (with "My role's default (…)") and to the role dialog ("No default") | Default audio and subtitle languages ([decision](docs/decisions.md#default-audio-and-subtitle-languages)): a viewer who always wants another language than the file's default had to change it on every title |
| 2026-12-07 | v0.37: §11 adds the codec switches on Server → Transcoding (decode and encode groups, one switch per codec, disabled with the reason when the card can't or no card is in use); the hardware panel drops its decode and encode lists | Hardware codec switches ([decision](docs/decisions.md#hardware-codec-switches)): a codec the card mishandles could only be avoided by turning the card off altogether |
| 2026-12-07 | v0.38: §8 messages over the picture (Dismiss, Back/`Esc` first, a queue, a live region), the stop's message and "paused for a long time" in the stopped notice, and the server's stopping notice until it answers again; §8.1 `Esc` dismisses a message first; §10 Activity gets Message per row, Message everyone watching, and a message field in Stop's confirmation | Session control and messages ([decision](docs/decisions.md#messages-to-players)): Stop told the viewer nothing, and there was no way to reach someone watching |
| 2026-12-07 | v0.39: §5.1 Playlists in the sidebar and under the phone Libraries tab, with their back links; §6.2 and §10 Add to playlist in the card menu and the selection bar; §6.4 reordering (drag handle, Move up/down, `Alt+↑/↓`, a live region); §6.6 the add-to picker; §8 the player plays a playlist as its queue; §2.4 and §11 a role's Playlists switch | Playlists ([decision](docs/decisions.md#playlists)): the first lists a viewer orders and plays through; collections will reuse the picker and the reordering |
| 2026-12-07 | v0.40: §11 adds Server → Metrics (a range select, one graph per measurement, the reason a graph is missing, then the metrics settings); §6 adds `Graph` and its rules (one accent line, gaps where nothing was measured, a slider for keyboards and screen readers, no live region); §4.9.1 adds `--graph-h` | System metrics ([decision](docs/decisions.md#system-metrics)): the owner judges whether the server keeps up with transcoding |
| 2026-12-07 | v0.41: §11 adds Server → Notifications (destinations with Send test, Edit and Delete; the destination dialog with the kind's fields, grouped event checkboxes and write-only secrets; email disabled with the way to set it up) and its place in the Server area | Notifications ([decision](docs/decisions.md#notifications-are-built-in)): the owner is told in Discord, ntfy, Telegram, by email or through a webhook when something happens on the server |
| 2026-12-07 | v0.42: §10 lists the library sorts (release date replaces year; resolution added) and adds Group by genre (a select beside the sort, headings with counts in the grid and the list, headings never focused); §6.4 grouped rows, 24px sort buttons and resize handles on the column's edge | Library sorting and grouping ([decision](docs/decisions.md#library-sorting-grouping-and-continue-watching)): the full release date was stored but only the year sorted, and a big library had no way to browse by genre. Found by the new axe check of the list: a right-aligned sortable header ("Year") was under 24px and half covered by its resize handle |
| 2026-12-07 | v0.43: §8 a start refused for the remote stream limit says so in words; §10 Activity gets a Network column ("Remote" badge, quiet "Local"); §11 the role dialog gets **Remote streams per user** (0–100, 0 for no limit), the role list names a limit, and the Admin role's facts say it has none | Stream limits ([decision](docs/decisions.md#local-and-remote-networks)): the owner caps streams from outside the local network per role, and sees which streams count |
| 2026-12-07 | v0.44: §11.2 the approval dialog and a plugin's What it can do list a plugin's routes (methods and path in mono, who may call each), marked New like the other capabilities | Plugins can answer HTTP requests ([decision](docs/decisions.md#plugin-routes)); approving that is a capability the admin sees with its addresses |
| 2026-12-07 | v0.45: §11 Server → Users shows when each account was last active, filters to accounts inactive for 3, 6 or 12 months (a select in the page toolbar, kept in the URL), and the user dialog gets Send reset email beside the password field, disabled with the reason where it can't be sent | User administration ([decision](docs/decisions.md#inactive-accounts-and-reset-emails)): the owner prunes accounts nobody uses, and can send a reset link without turning on resets for everyone |
| 2026-12-07 | v0.46: §5.1 the brand is the server's name with its logo or TruckBed's mark (sizes, no stretching, remembered so nothing swaps), and the tab title names the server; §11 Server → Appearance gets a Logo section; §11.1 the signed-out pages show the server's brand | Branding ([decision](docs/decisions.md#branding)): a server shared with family or friends shows its own name and logo, not the software's |
| 2026-12-08 | v0.47: §11.2 the approval dialog and a plugin's What it can do list what it adds to the app (each slot and page in words, with its route) and its scripts, marked New like the other capabilities; a plugin with scripts carries a warning before it's approved, which says too when `plugins.allow_scripts` is off and leads to it | Plugin UI extensions ([decision](docs/decisions.md#plugin-ui-extensions)): adding to the app and scripts are capabilities the admin approves, and scripts run with the viewer's full access |
| 2026-12-08 | v0.48: §6.11 plugin results in search: a section per plugin slot under the library's results, rows with a small poster rather than cards, Secondary action buttons with a spoken title, quiet error line with Try again, no section without results, the page's empty state waiting for every section, plugin text shown as text, pictures only from the plugin's routes or approved hosts; §16 allows those pictures | Plugin UI extensions ([decision](docs/decisions.md#plugin-ui-extensions)): the first slot, `search_results`, is drawn by the app's own components from untrusted JSON |
| 2026-12-08 | v0.49: §5.1 plugin pages: an entry per page (its title, the `Puzzle` icon) last in the sidebar, in a "Plugin pages" section of the phone Libraries tab and in the palette's Go to group, the Libraries tab and its back link on a plugin's page, the page as a frame filling the content area; §12.4 the frame as one stop for the D-pad and Tab, its keys its own, Back leaving it; §18 `src/plugins/` | Plugin pages in the app ([decision](docs/decisions.md#plugin-ui-extensions)): a plugin's page needs a place in every tier's navigation, and a remote can't move focus out of a frame |
| 2026-12-09 | v0.50: documentation cleanup: §11 keeps one canonical list of the My settings and Server pages; thumbnail preview, skip intro and skip credits, the Downloads tab, Add to collection and Delete are marked *(planned)*; the document speaks to contributors and names features instead of stage codes; §18 states the styling rule once; the first three log rows are one v0.1 row | Review findings: the lists disagreed, unbuilt features read as built, and the log's first rows carried no version and a reversed choice |
| 2026-12-09 | v0.51: §8 playback errors: "Details" is the shared disclosure (§2.3) and holds the technical reason; for a video the device can't play, its container and codecs sit under it, above the error. | Review finding: the failure message drew its own Details toggle and showed the codec line outside it |
| 2026-12-09 | v0.52: §4.1 `--on-danger`, the derived scrims, `--fade-to-bg` and `--overlay-hover`; §4.3 `--text-mono`, `--tracking-micro` and the subtitle tokens; §4.7 the loop durations; §4.8 `--z-behind` and where it may be used; §4.9.1 the sizes not listed before and the widths that scale in 10-foot mode; §4.10 the close, dismiss and row-arrow exceptions to tooltips; §6.1 Danger only for signing out *other* devices, your own Sign out plain everywhere; §11 the quoted copy doesn't say "we"; §14 a glossary of one term per concept | Review findings: tokens in `tokens.css` that this document didn't list (`--z-behind` contradicted §4.8), fixed widths that didn't scale on TVs, icon buttons without tooltips and no stated reason, Sign out styled differently in different places, and copy mixing "owner", "an admin" and "administrator" |
| 2026-12-11 | v0.53: §6.11 plugin results the viewer's libraries have are left out; the section keeps loading until the server has said which, a section left with none isn't shown, and a failed lookup shows every result | [Slot results name the title they are](docs/decisions.md#slot-results-name-the-title-they-are): a title in the library mustn't be listed a second time, and rows mustn't flash |
| 2026-12-22 | v0.54: §5.1 TruckBed's mark is the project's logo: the fox alone on a dark square where it is small; §11.1 the signed-out pages and first-run setup draw the whole mark | The project has a logo, and the truck isn't legible at the sidebar's and the browser tab's sizes |
| 2026-12-22 | v0.55: §4.1 the default theme's accent is the logo's red `#D40000`, a fill only, and the new `--accent-text` carries the accent as text, icons and focus rings; §4.2 seventeen colors, the Amber theme, `--accent` ≥ 3:1 and `--accent-text` ≥ 4.5:1; §12.2 pull-to-refresh, §12.3 the focus ring, §12.4 a focused card and §19 follow | [The accent is a fill and a text color](docs/decisions.md#the-accent-is-a-fill-and-a-text-color): the default theme matches the logo, and one red can't both be read on dark surfaces and carry a white label |
| 2026-12-24 | v0.56: §6.5 a form says why the server refused its input, at the field; §9 a failed refetch never replaces content, and a page that stopped or whose code is gone shows Reload; §8 the player offers Reload when its own code is gone, and always asks the server where to start; faded-out player controls take no taps, and a tap on the picture only shows or hides them; §18 the error boundary is the one class component | Audit findings: one failed background request took the whole app away, and after a server update an open client went blank on the first page it hadn't loaded yet, with no way back on a TV; a title opened twice within ten minutes started at the first visit's position and saved it over the right one; a tap to bring the player's controls up paused the film, or seeked on the invisible bar (owner decision: play and pause stay on the button); the first forms a new owner meets answered every refusal with "That didn't work. Try again." |
| 2026-12-24 | v0.57: §8 a picture that stands still at a lost connection counts as an empty buffer; §9 a missing piece of the shell leaves the page usable, and only a request without an answer shows the offline banner; §18 the boundary also wraps the shell's deferred pieces | Audit findings: a missing tooltip or toast file replaced the whole app with the reload message, a plugin page's own bad request showed the server as unreachable, and a directly played file could freeze after a network error with nothing on screen |
| 2026-12-24 | v0.58: §11 changing or removing your email address asks for the current password; editing an ntfy destination's server asks for its access token again; §11.1 a sign-up whose confirmation link couldn't be sent says the account was created | Audit findings: a stolen session could move an account's email address, a saved token could be sent to another server, and a failed email looked like a failed sign-up |
| 2026-12-24 | v0.59: §6.1 a loading button keeps its name; §6.4 the list view's checkboxes, rows that open a page hold a link to it, and column widths without a drag; §6.5 a form that can't be sent moves focus to the first field that is wrong; §6.7 where focus goes when a dialog or the command palette closes; §8.1 the arrow keys on the scrub bar; §8.1 and §10 the player's letters and digits follow the single-key preference; §9 how play actions are off while the server can't be reached; §13 the page's announcer | Audit findings: focus was lost after every dialog whose field takes focus as it opens, and after the palette; a field's error was never read out; in the list view a selection could only start with the X key or a 20px box |
| 2026-12-24 | v0.60: §6.5 a search field has one clear button, the app's, and the save bar says that a value needs fixing, and Save leads to it inside a closed Advanced section; §8 the player before it plays has Back and a loading, error or Not found state; §10 Activity starts with four columns, and Message and Stop are in a menu next to the title, and the index says why it stopped; §9 Home with empty libraries says so, and titles that fail to load further down a list are reported on screen | Audit findings: two search fields showed two clear buttons and two had only the browser's, Message and Stop were off the right edge of most screens, Save could do nothing without a word, a player whose title loaded slowly or was deleted was a black screen without a way out, a new server's Home was a blank page, and the error for a later page of a library was thousands of rows below the viewer |
| 2026-12-24 | v0.61: §2.4 the server's settings are given out in twelve areas, and each page, entry, notice and problem link asks for its own; §11 the role dialog has a checkbox per area and marks the four that reach further, the Server area waits for the settings and says when they can't be loaded, export and import say what they cover and why an import was refused, a saved secret is asked for again when where it's sent changes, and who can restart; §10 the palette leaves out remembered pages the role doesn't open; §12.4 OK ticks a checkbox | Settings are granted per area ([decision](docs/decisions.md#roles-and-permissions)): the UI knew one switch, so a role with some areas saw no settings at all and lost them when it was saved |
| 2026-12-24 | v0.62: §11 a secret an environment variable sets is typed to confirm a change to where it is sent, and can't be removed there | A mail password set only by the environment went to a new mail server without being asked for ([decision](docs/decisions.md#notifications-are-built-in)) |
| 2026-12-24 | v0.63: §3, §4.1 and §6.5 fields, off switches and picked radios have an edge of 3:1; §6.1 a mark on an icon button that is on, §5.1 on the current phone tab, §6.9 and §9 on a status; §4.1 and §8 text over video; §6.6 shortcut hints are `--text-2`; §10 a group in the filter builder; §12.2 more controls reach the touch minimum, measured on a tablet too; §13 what more contrast and forced colors change; §4.2 the theme rules cover marks in a dialog; §4.9.1 more widths are tokens | Audit findings: controls were told apart by a faint fill or a shade, down to 1.1:1, and the two contrast modes this document promised were not built. The owner chose each mark from previews ([decision](docs/decisions.md#controls-show-their-edge-and-their-state)) |
