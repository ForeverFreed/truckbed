# DESIGN.md — TruckBed UI Source of Truth

> **Status:** Living document. Version 0.69.
> **Audience:** Human contributors *and* AI agents.
> **Rule zero:** If code and this document disagree, this document wins. Fix the code, or open a PR to change this document. Never silently diverge.

### Locked decisions (v1)

- **Stack:** React 19 + Vite + TypeScript (strict), a static SPA served by the Rust server. CSS Modules + CSS custom properties. React Router, TanStack Query, TanStack Virtual, react-i18next.
- **Component base:** Radix Primitives (headless, unstyled). All styling comes from this document.
- **Look:** four built-in themes plus custom ones, TruckBed Dark by default; Atkinson Hyperlegible Next and JetBrains Mono; Lucide icons.
- **Supported clients** (all **MUST** at v1): desktop browser, tablet, phone browser, TV / 10-foot (remote / D-pad).
- **Oldest engine:** Chromium 85 (2022 TVs; Section 18.1).

---

## 0. How to use this document (read first)

1. **Read Sections 1–3 before any UI work.** They are short and they decide most questions.
2. **What it holds:** principles, tokens, component contracts and rules that more than one screen follows. One screen's copy and layout live in its components, `src/i18n/` and `apps/ui/tests`. What isn't built is on the [roadmap](docs/roadmap.md).
3. **Keywords:** **MUST** / **MUST NOT** are hard rules; violating one is a bug. **SHOULD** is the default; deviate only with a written reason in the PR. **MAY** is optional.
4. **Never invent values.** Every color, size, space, radius, shadow, duration and z-index comes from the tokens in Section 4. If a token is missing, stop and propose one in this file. Do not hard-code a one-off.
5. **Reuse before you create.** Search the codebase for an existing component first (Section 6). Two components that do the same thing is a bug.
6. **Every view ships with every state** (Section 9). A view with only a happy path is unfinished.
7. **Finish with the review checklist** (Section 19), with a screenshot at each breakpoint.
8. **When unsure, pick the quieter option.** Less color, less motion, fewer words, fewer borders.

---

## 1. Product principles (in priority order)

When principles conflict, the higher one wins.

1. **The media is the interface.** Posters, backdrops and stills carry the color and personality; the UI chrome is neutral and steps back. If a screenshot's most eye-catching thing is a button, gradient or badge rather than artwork, it's wrong.
2. **Fast beats fancy.** Perceived speed is a feature. Instant feedback, optimistic updates, no blocking spinners where a skeleton or cached data will do.
3. **Simple by default, powerful on demand.** The everyday user never *has* to see an advanced option. The power user can always *reach* one in at most two actions or one keystroke.
4. **Consistency over cleverness.** The same action looks and behaves the same everywhere.
5. **Respect the user's machine and attention.** No external requests for fonts, icons or analytics. No nagging, no unsolicited popups, no autoplaying audio, no dark patterns.
6. **Every input method is first-class.** Mouse, touch, keyboard and remote/D-pad all work fully (Section 12), on desktop, tablet, phone and TV. No client is "later".

---

## 2. Two users, one interface

### 2.1 The everyday user ("Sam")
Wants to find something and press play. Doesn't know what a codec or a transcode is, and shouldn't need to.

### 2.2 The power user ("Riley")
Runs the server. Manages libraries, fixes metadata, reads logs, cares about bitrates, and lives on the keyboard.

### 2.3 Progressive disclosure rules
- **MUST:** Primary flows (browse → details → play → resume) contain zero technical jargon and zero advanced controls.
- **MUST:** Advanced information lives one layer down, in a consistent place:
  - a collapsed **details panel** (`Disclosure`) for technical media details and the technical reason of an error;
  - an **"Advanced"** section at the bottom of a settings page or menu, collapsed by default on pages;
  - a **context menu** (right-click, long-press, `.` key, or the ⋯ button) for secondary actions;
  - the **command palette** (`Ctrl/⌘+K`), which can reach *every* action and setting.
- **MUST NOT:** Hide a feature *only* behind a keyboard shortcut or right-click. Every action has a visible path somewhere.
- **MUST NOT:** Use a global "Simple mode / Expert mode" switch. Disclosure is per-feature, not a mode.
- **SHOULD:** Remember disclosure state per user (an expanded "Advanced" section stays expanded next time).
- **MUST:** Technical badges on cards (4K, HDR) are a per-user toggle, **off by default**. Technical details stay on the details page either way.

### 2.4 Roles
- Every account has one role. It says which libraries its users see, whether they see file details and have playlists, and what they manage: users, libraries, plugins, and the server's settings, given out per area ([decision](docs/decisions.md#roles-and-permissions)).
- **MUST:** A control, a page and its data are shown by the permission or settings area the server checks for them, never by "is an admin". A setting's area comes from the schema (`x-area`); the UI keeps no copy.
- **MUST NOT:** Show UI for something the user's role doesn't manage. Leave it out instead of graying it out, and don't ask the server for its data. That covers navigation, the command palette, settings search and the parts of a shared page.
- **The one exception** is a thing the user manages in general but may not touch in this case, because it holds more than their own role (an account, a role, a permission to give). It stays listed, its controls are disabled, and one line says why.
- A deep link to a page the role doesn't open says "You don't have access to this" (§9).
- **What a viewer may not see** is left out by the server, never shown and then hidden.
- **Server-wide problems** are shown only to users with a settings area, as a single unobtrusive indicator. Each links to where it's fixed when the role opens that place; otherwise it only says what's wrong.
- **Playlists off:** nothing about playlists shows: no navigation entry, no Add to playlist, no queue in the player. The playlists are kept and come back with the switch.
- **File details off:** nothing about the files is shown or offered: no badges, no Technical details, no size, resolution, codec or HDR columns, sorts or filters. A URL or saved view that uses one opens without those parts. Versions are told apart by picture size or number.

---

## 3. Visual character

**Quiet, dark, cinematic, precise.** Think a well-lit screening room, not a marketing site.

- This section describes TruckBed Dark, the default. Other themes (Section 4.2) change the colors, and an animated one moves the background; everything else holds in every theme.
- Neutral gray surfaces with a very slight cool tint. **One** accent color, used sparingly.
- Flat surfaces separated by **tone**, not borders and shadows. Borders are rare and hairline.
- A control one types in or picks from is not a surface: it has an edge that can be seen (Section 6.5). What is on, current or picked has a mark, never only another color (Section 4.1).
- Generous space around artwork; compact, aligned, tabular layout in admin and data views.
- Motion is short and functional: it explains where something came from or went. It never decorates.

### 3.1 Banned "vibe-coded" tells (MUST NOT)
- Purple/blue/pink gradients, gradient text, glows, neon, glassmorphism on everything. The one exception is the backdrop of an animated theme (Section 4.2), never on a control, a card or text.
- Emoji used as icons or in UI labels, or icons from more than one icon set.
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

---

## 4. Design tokens

All tokens are CSS custom properties in `apps/ui/src/styles/tokens.css`, with the colors of the other themes in `themes.css` next to it. Components reference tokens only. Change a value **here first**.

### 4.1 Color — TruckBed Dark (the default theme)

| Token | Value | Use |
|---|---|---|
| `--bg` | `#0E0F11` | App background |
| `--surface-1` | `#16181B` | Sidebar, cards, panels |
| `--surface-2` | `#1E2024` | Hover, raised panels, inputs |
| `--surface-3` | `#272A2F` | Menus, dialogs, popovers |
| `--border` | `#2E3137` | Hairline dividers (use rarely) |
| `--text-1` | `#ECEDEE` | Primary text |
| `--text-2` | `#A1A4AA` | Secondary text, metadata, shortcut hints; the edge of a field, a checkbox and an off switch |
| `--text-3` | `#6B6F76` | Disabled, placeholder, *decorative only* |
| `--accent` | `#D40000` | The accent as a fill: primary action, progress, switches, selection |
| `--accent-hover` | `#E01B1B` | Hover on accent |
| `--on-accent` | `#FFFFFF` | Text/icons on accent |
| `--accent-text` | `#ECEDEE` | The accent as text, icons and focus rings |
| `--success` | `#4CAF7A` | Completed, healthy |
| `--warning` | `#D9A441` | Degraded, needs attention |
| `--danger` | `#E05A4F` | Destructive, failed: fills, borders, icons |
| `--danger-text` | `#EC6E64` | Destructive or failed *text* (`--danger` is only 3.9:1 on `--surface-3`) |
| `--info` | `#5B9BD5` | Neutral notices |

These seventeen are a theme's colors: every theme sets them. A theme also sets `--bg-rgb` (the channels of `--bg`, for gradients) and, when animated, `--backdrop` and `--backdrop-far`.

The same in every theme, or following from dark or light:
- `--scrim` (60% black) behind dialogs and over artwork. `--scrim-top` (70%) and `--scrim-bottom` (80%) behind text over video: full strength behind everything they carry, fading out over the last `--space-8`, which the box keeps free as padding.
- `--scrim-start` and `--fade-to-bg`: `--bg` fading out from the left edge behind text over a backdrop, and artwork fading into `--bg` at its bottom.
- `--overlay-hover`: a translucent white hover fill for controls over video or artwork. `--press`: the ink of touch feedback (§12.2).
- `--qr-ground`: white, behind a QR code only.
- `--on-danger`: text on a `--danger` fill, `#141414` in a dark theme, `#FFFFFF` in a light one.

Rules:
- **MUST:** `--accent` appears on at most **one** primary action per view, plus progress bars, switches, spinners, graph lines and selection state. It is not decoration.
- **MUST:** `--accent` is a fill or a filled shape, never text, an icon color or a focus ring: those use `--accent-text` ([why](docs/decisions.md#the-accent-is-a-fill-and-a-text-color)).
- **MUST:** Status colors are only for status, and status is never conveyed by color alone: pair it with an icon or text.
- **MUST:** On and off, current and not, picked and not differ by more than a color: a fill, a bar, a ring or a dot that is there or isn't.
- **MUST:** Such a mark, and the edge of a control, is ≥ 3:1 against what it sits on, in every theme. A pair the rules don't hold yet goes into `src/lib/themeRules.json` with the control that needs it.
- **MUST:** `--text-3` is never used for information the user needs to read.
- **MUST:** Text over video or artwork sits on a scrim that keeps it ≥ 4.5:1 whatever the picture. Over video it is `--text-1`, never `--text-2`.

### 4.2 Themes

A theme is a set of values for the seventeen colors. Four are built in: **TruckBed Dark** (the default), **Light**, **Midnight** (true black) and **Aurora** (dark, animated: slow drifting bands of color). A server can add custom ones ([decision](docs/decisions.md#themes)).

**Rules for every theme**
- **MUST:** Components use only semantic tokens. A theme is a token block and nothing else: no component has theme-specific styles.
- **MUST NOT:** Bake dark assumptions into images or SVGs. Icons use `currentColor`.
- **MUST:** Text colors are ≥ 4.5:1 on the background and every surface they are used on; `--accent` as a fill, `--text-3` and marks are ≥ 3:1. `src/lib/themeRules.json` lists every pair, and the UI lint (`apps/ui/scripts/check-themes.mjs`) holds the built-in themes to it.

**How a theme is worn**
- `src/lib/theme.ts` puts `data-theme` and `data-scheme` (`dark` or `light`) on `<html>`. Any element can wear a theme the same way (`themeProps`), as a theme's card does. A custom theme's colors are custom properties on the element.
- What follows from dark or light is set per `data-scheme`, not per theme. The last theme is remembered in the browser and worn before the first paint.
- **MUST:** What is drawn over video carries `data-on-media`: in a light theme it gets TruckBed Dark's colors. The scrims are black in every theme.

**Animated themes**
- Two fixed layers behind the page (`--backdrop`, `--backdrop-far`) move slowly. Cards, panels, controls and text never move, and no control gets a gradient or a glow.
- They are the exception to Section 4.7: they run for as long as the page shows, and may animate more than opacity and transform.
- **MUST:** They stay still in 10-foot mode and with `prefers-reduced-motion`.
- **MUST:** `--text-1` and `--text-2` keep 4.5:1 on the backdrop's lightest spot.

**Who wears what**
- Signed-out pages wear the server's theme, and so does everyone who hasn't chosen their own. A role says whether its users may choose, and from which themes.
- **Match this device:** the server's theme, and a user's, is one theme or a dark and light pair that follows the device's setting.

**Choosing and making themes**
- `ThemeChooser` is the one way to pick a theme: a card per theme, drawn in its own colors. A pick is worn at once, ahead of the save.
- **Custom themes** change colors only: type, shapes, spacing and motion are the app's.
- A custom theme that falls short of the ratios gets a warning per color and can be saved, except with main text under 3:1 on the background or a surface: the app couldn't be read well enough to change it back.

### 4.3 Typography

- **UI font:** Atkinson Hyperlegible Next, self-hosted `woff2` subsets bundled through `src/styles/fonts.css`; license texts are in `apps/ui/public/licenses/`. No Google Fonts or CDN requests.
- **Mono font:** JetBrains Mono, only for technical values: file paths, codecs, bitrates, logs, IDs, keyboard shortcut hints.
- **Numbers** in tables, durations and timers use `font-variant-numeric: tabular-nums`.

| Token | Size / Line height | Weight | Use |
|---|---|---|---|
| `--text-display` | 40 / 48 | 700 | Title on details page only |
| `--text-h1` | 28 / 36 | 700 | Page titles |
| `--text-h2` | 20 / 28 | 600 | Section headings, row titles |
| `--text-h3` | 16 / 24 | 600 | Card titles, dialog titles |
| `--text-body` | 15 / 22 | 400 | Default text |
| `--text-small` | 13 / 18 | 400 | Metadata, captions, table cells |
| `--text-micro` | 11 / 14 | 600 | Badges, overline labels (uppercase, `--tracking-micro` +4%) |
| `--text-mono` | 13 / 18 mono | 400 | Technical values |
| `--text-code-display` | 40 / 48 mono | 600 | A code read across a room (quick connect) |

Subtitles have their own tokens (`--text-cue*`, `--cue-*`; Section 13).

- **MUST:** Maximum 3 type sizes visible in any single component.
- **MUST:** Body text never below 13px. 10-foot mode scales all text by 1.5×.
- **MUST NOT:** Use font-weight to create more than two levels of hierarchy in one block; use size or color.
- **SHOULD:** Running text caps at `--measure` (70ch).

### 4.4 Spacing
4px base. Only these values: `--space-0` 0, `--space-1` 4, `--space-2` 8, `--space-3` 12, `--space-4` 16, `--space-5` 24, `--space-6` 32, `--space-7` 48, `--space-8` 64, `--space-9` 96.

Inside a component: 4–16. Between components: 16–32. Between page sections: 32–64.

### 4.5 Radius
`--radius-sm` 4 (badges, inputs, small buttons), `--radius-md` 8 (buttons, cards), `--radius-lg` 12 (dialogs, sheets), `--radius-full` (avatars, toggles only).
- **MUST:** Artwork uses `--radius-md` everywhere.

### 4.6 Elevation
Elevation shows through the **surface** tones, not shadows: in a dark theme each level is lighter than the one below.
- Level 0: `--bg`. Level 1: `--surface-1`. Level 2: `--surface-2`. Level 3 (floating): `--surface-3` + `--shadow-float` (`0 8px 24px`, black at 45% in a dark theme, 18% in a light one).
- **MUST:** Shadows only on floating layers (menus, popovers, dialogs, toasts, the selection bar, a dragged row).

### 4.7 Motion
| Token | Value | Use |
|---|---|---|
| `--dur-instant` | 80ms | Hover, press |
| `--dur-fast` | 150ms | Menus, tooltips, toggles |
| `--dur-base` | 220ms | Dialogs, panels, page transitions |
| `--dur-slow` | 320ms | Player controls fade, large layout shifts |
| `--ease-out` | `cubic-bezier(0.2, 0, 0, 1)` | Things entering |
| `--ease-in` | `cubic-bezier(0.4, 0, 1, 1)` | Things leaving |
| `--loop-spin`, `--loop-spin-slow` | 0.8s, 0.9s | One turn of a spinner; of the player's buffering spinner |
| `--loop-pulse` | 1.6s | One pulse of a skeleton |
| `--loop-sweep` | 2s | One sweep of an indeterminate progress bar |

- **MUST:** Respect `prefers-reduced-motion`: replace movement with opacity fades, or nothing.
- **MUST:** Only animate `opacity` and `transform`.
- **MUST NOT:** Animate anything over 320ms, use springs/bounce, or animate on page load for decoration. The loops repeat while something loads.
- **Exception:** the backdrop of an animated theme (Section 4.2). Nothing else.

### 4.8 Z-index
`--z-behind` -1 (only inside an `isolation: isolate` box, or on the page's own backdrop layers), `--z-base` 0, `--z-sticky` 100, `--z-sidebar` 200, `--z-dropdown` 300, `--z-overlay` 400, `--z-dialog` 500, `--z-toast` 600, `--z-player` 700, `--z-tooltip` 800. No other values.

### 4.9 Breakpoints
| Name | Min width | Layout |
|---|---|---|
| `xs` | 0 | Phone: bottom tab bar, single column |
| `sm` | 600 | Large phone / small tablet |
| `md` | 900 | Tablet: collapsible sidebar |
| `lg` | 1200 | Desktop: persistent sidebar |
| `xl` | 1600 | Wide: more grid columns, never wider content blocks |
| `tv` | via mode, not width | 10-foot UI (Section 12.4): `data-tv` on `<html>` |

Grids are fluid: cards have a **min width** and fill columns; never fixed column counts.

### 4.9.1 Layout and 10-foot tokens
Sizes in px; `tokens.css` says what each is for.
- **Controls:** `--control-sm/md/lg` 32/40/48, `--hit-min` 44 (the smallest touch target), `--icon-sm/md/lg` 16/20/24, `--avatar-lg` 80.
- **Lines:** `--hairline` 1 (every divider and border), `--focus-ring` 2 (§12.3), `--selection-ring` 3, `--progress-h` 3, `--mark-h` 3 (the bar that marks what is on or current), `--tone-edge` none (the border of what is set apart only by its tone, drawn in the contrast modes, §13).
- **Shell:** `--sidebar-w` 240, `--sidebar-w-collapsed` 72, `--topbar-h` 56, `--tabbar-h` 64 (0 when a shell draws the bar), `--banner-h` (`--control-sm` while the offline banner shows, else 0), `--page-gutter` 16, 32 from 900, 48 from 1600.
- **Cards:** `--poster-min`/`-max` 140 (160 from 900)/200, `--landscape-min`/`-max` 240 (280 from 900)/360, `--card-scale` 1.03, `--row-pad-top` 8 (room for that growth and the focus ring).
- **Widths:** `--dialog-w` 480, `--dialog-w-wide` 720, `--measure` 70ch (running text), `--measure-wide` 760 (a column of settings, panels or details). Every other set width has a token too.
- **Screen edges:** `--overscan-x`/`-y` 0, and `--safe-top/right/bottom/left` (notch, status and gesture bars: a shell's own values from `ShellBridge.safeArea`, else `env(safe-area-inset-*)`).
- **MUST:** Anything placed at a screen edge adds that edge's safe-area inset and overscan margin.
- **MUST:** What sticks under the top bar uses `--sticky-top` (bar, inset, overscan, banner), never `--topbar-h` alone. Save bars, toasts and selection bars sit on `--edge-bottom` (overscan, inset, tab bar).
- **10-foot mode** (`html[data-tv]`, §12.4) overrides the tokens in one block: the root font size is 150% and px sizes scale ×1.5 with it. A new width token gets its 10-foot value there.
- Not ×1.5: `--card-scale` 1.08, `--row-pad-top` 24, `--page-gutter` 32, overscan 5vw/5vh; hairline and rings stay.
- Components don't test for 10-foot mode in CSS beyond these tokens, except to place things inside the overscan margin.

### 4.10 Iconography
- **One** icon set: Lucide via `lucide-react`, imported per icon, bundled locally. Stroke width 1.75.
- Sizes: 16 (inline/dense), 20 (default), 24 (primary nav, player).
- **MUST:** Icon-only buttons have an `aria-label` and a tooltip.
- **Exceptions** (`tooltip={false}`), three controls whose tooltip would get in the way:
  - the close (×) of a dialog or sheet, which can take focus as it opens;
  - a toast's dismiss (×): the tooltip would cover a toast;
  - a row's previous and next arrows, which are for the pointer only: the tooltip would cover the cards.
- **MUST NOT:** Mix filled and outlined variants side by side.

---

## 5. Layout & navigation

### 5.1 App shell
- **Brand:** the shell, the signed-out pages and the browser tab show the server's name with the owner's logo, or TruckBed's mark without one. It links home. A logo is as tall as the mark and never stretched.
- **TruckBed's mark** is a fox curled up in a truck bed. Below about 48px it is the fox alone on a dark square, because the truck doesn't read.
- The last name and logo are remembered, so a visit doesn't show TruckBed's first and swap.
- **Sidebar** (`md`+): Home, Search, each library, Playlists, your smart views, then the pages plugins add. Collapsible to icons, remembered; collapsed by default at `md`. It's for watching only: settings and admin pages are reached from the profile menu.
- **Phone tab bar** (`xs`/`sm`): max 5 items: Home, Search, Libraries, Profile. Overflow goes in Profile, which covers both settings areas; playlists, smart views and plugin pages are reached through Libraries.
- **The current tab** has a bar in `--accent` at the tab bar's top edge (`--mark-h`), and its icon and label are `--text-1`; the others are `--text-2`. It stays current on every page reached through it.
- Tapping a tab opens its first page; again, it scrolls to the top.
- **A shell may draw the tab bar** (`ShellBridge.tabBar`): the UI then shows none and follows the shell's. The rules here hold in both.
- **Top bar:** breadcrumb, server problems (§2.4, only while there are any), active streams (for who manages users), search, profile menu. Nothing else. The settings areas show no breadcrumb.
- **MUST:** Nothing in the top bar or the tab bar moves when a deferred piece arrives, or turns out to be missing. Its place is held from the first paint, or it grows toward the breadcrumb.
- **MUST:** The account button is there from the first paint. A press before its menu's code has loaded opens the menu once it has, unless the viewer has moved on.
- **Phone back link:** on every page below a tab's own, the top bar starts with a chevron and the name of the page it leads to, or "Back" on a title with no one page above it. It replaces the logo and the breadcrumb, stays in view, and returns to a page just left at its scroll position.
- **Profile menu:** My settings, Server settings and Activity for a role that opens them, Switch server only inside a shell that can, then Sign out. Nothing that's already a setting. On phones the Profile tab's page list ends with Server settings and Switch server.
- **A plugin's page** (`/plugin/<plugin>/<page>`, [`docs/plugins.md`](docs/plugins.md#pages)) is a destination like Playlists, named by its title and with one icon for all of them (Lucide `Puzzle`), last in every navigation. Its frame fills the screen under the title and scrolls inside itself.

### 5.2 URLs & state
- **MUST:** Every view, filter, sort, tab and opened item has a URL. Reload, share and back/forward all restore exact state.
- **MUST:** Browser back closes the topmost overlay (dialog, panel, player) before navigating pages.
- **MUST:** Scroll position is restored when returning to a list.
- **SHOULD:** Filter/sort selections persist per library per user.

### 5.3 Page anatomy
Header (title + primary action + view controls) → optional toolbar (filters, sort) → content → nothing else. No footers inside the app.

---

## 6. Components

**Single source:** all shared components live in `apps/ui/src/components/` and are imported through the `@/components` alias, one file each. Each has a short doc comment linking to its section here.

**Headless base:** interactive primitives (menu, dialog, popover, tooltip, select, tabs, toggle, slider) wrap **Radix Primitives**. Radix supplies keyboard handling, focus management and ARIA; our wrapper supplies all visuals from tokens.
- **MUST:** Never import Radix directly in a route or feature component. Go through our wrapper, so styling stays in one place.
- **MUST NOT:** Add a second component or UI-kit library (shadcn/ui styles, MUI, Chakra, Mantine, Ant Design, DaisyUI, Tailwind UI kits).
- **MUST NOT:** Re-implement focus trapping, roving focus or menu keyboard logic by hand when Radix provides it.
- **MUST:** In-page `Tabs` wrap the selected tab's content in a `TabPanel`, so each tab's `aria-controls` names a real panel. The panel is not a focus stop.

**Shared patterns:** a pattern that more than one page needs is a component or a shared class, (`styles/shared.module.css`), never a rule copied into each route's CSS module.
- `Facts`: label and value pairs in two aligned columns.
- `Notice`: a neutral note on a raised panel; with an icon it tells a state of the server and can carry the action that settles it.
- `SpokenLabel`: a control's short visible label with a longer name for screen readers ("Remove" seen, "Remove Laptop key" read).
- `Graph`: one measurement over time, the UI's own SVG (no chart library). One line in `--accent`, no legend and no second color: two measurements are two graphs. Its current figure, average and peak are text.
- A graph's line breaks where nothing was measured, never drawn down to zero; a measurement that isn't available is left out with a line saying why. It is a horizontal slider in ARIA terms, so the arrow keys read out its points, and no live region.

### 6.1 Buttons
| Variant | Look | Use |
|---|---|---|
| Primary | `--accent` fill, `--on-accent` text | The single most important action (Play, Save). Max one per view |
| Secondary | `--surface-2` fill, `--text-1` | Other actions |
| Ghost | No fill, `--text-2`, fills `--surface-2` on hover | Toolbars, low-emphasis actions |
| Danger | `--danger-text` on `--surface-2`; `--danger` fill with `--on-danger` text only inside confirm dialogs | Destructive (Delete, Stop, signing out *other* devices) |
| Overlay | No fill, `--text-1`, `--overlay-hover` under the pointer | Over video or artwork |

- **An icon button that is on** (`aria-pressed="true"`) shows it with a mark: over video or artwork a short bar under the icon in `--accent-text`; on a page a fill in `--text-1` with the icon in `--bg`. Neither changes its size. A filter chip that is on has an inset ring.
- Your own **Sign out** is not Danger.
- Heights: 32 (compact), 40 (default), 48 (TV / large touch).
- **MUST:** Hit area ≥ 44×44 on touch, even if the visual is smaller.
- **MUST:** Labels are verbs: "Play", "Add library", "Delete user". Never "OK", "Submit", "Yes".
- **MUST:** Async actions show a loading state *inside* the button, block double-submit and keep the width stable. The label stays the button's name for assistive tech, and the announcer (§13) says that it's working.
- **An action the user manages but can't run at the moment** (the server is away, no graphics card, a role still in use) stays in place, disabled, with the reason in words beside it.

### 6.2 Media cards
| Type | Aspect | Use |
|---|---|---|
| Poster | 2:3 | Movies, shows |
| Landscape | 16:9 | Episodes, continue watching |

- Title below artwork (1 line, ellipsis, full title in the tooltip), then a secondary line: year or "S2 · E5". Nothing else by default.
- **Overlays on artwork** (only these): watched check or a series' unplayed count (top right), progress bar (bottom edge), and technical badges when the user enables them.
- **Hover/focus:** slight scale (`--card-scale`), Play in the center, ⋯ at the top right in place of the check.
- **Touch:** no hover affordances, also not from the focus a tap leaves (`data-touch` on `<html>`): a tap anywhere on the artwork opens details, never Play. Long-press opens the menu.
- **Keys on a focused card:** `W` toggles watched; `.`, the context-menu key or `Shift+F10` open the menu, and so does holding OK on a remote. A card is one tab stop; arrow keys move between cards. When the menu closes, focus goes back to the card.
- **MUST:** All cards in a row share one aspect ratio.
- **MUST:** Reserve the artwork box before the image loads (no layout shift).

### 6.3 Rows (horizontal shelves)
- Header: title (`--text-h2`) and a "See all" link. Arrow buttons on hover, only where the row can scroll; swipe on touch; D-pad on TV.
- **MUST:** Hide a row entirely if it's empty. Never render an empty shelf.
- **MUST NOT:** Auto-scroll or auto-rotate.

### 6.4 Lists & tables (power-user views)
`DataTable` is the one table: admin lists, history, and any library's List view.
- Sticky header, sortable columns with an arrow for the direction, resizable and toggleable columns, row hover `--surface-2`. A view's columns are remembered per user, widths per device.
- Numbers right-aligned, tabular. Paths and codecs in mono; a long path is middle-truncated, with the full value on hover and click-to-copy (`CopyValue`).
- A table starts with the columns that fit, fewest on a phone; the rest are a choice in the columns menu, where widths can also be set by clicks alone, for touch and a remote.
- A row's actions are on screen at every size, without scrolling sideways: beside the name (a column's `actions`), or in a column phones start with.
- Wide tables scroll sideways inside the page, never the page itself. The header stays outside that scroller so it can stick.
- Rows are one tab stop each: `↑`/`↓` move, `Enter` opens. A row that opens a page holds a real link to it, which is no tab stop of its own. A row that does nothing is no tab stop and has no hover or pointer.
- **Selecting rows** never needs a letter key or a precise tap: the whole leading cell is a checkbox named after the title, reached with `←`, and `Space` on the row selects it too.
- **Virtualize** anything that can exceed ~200 rows (`DataTable`, and `VirtualList` for rows that aren't a table).
- **Reordering** (`VirtualList`): every row has a drag handle at its start, for mouse, pen and touch (pointer events; the browser's drag-and-drop has no touch). It takes no focus: keyboards and remotes use **Move up** and **Move down** in the row's menu, or `Alt+↑`/`Alt+↓`.
- A move shows at once and goes back if the server refuses it. Focus stays where it was, and a live region says the new place.

### 6.5 Inputs & forms
- Label above field, always visible. No placeholder-as-label. Helper text below in `--text-2`; error text replaces it in `--danger-text` with an icon.
- **A field at rest has a hairline edge** in `--text-2`, `--text-1` under the pointer. That is every control one types in or picks from, from one class (`shared.edge`).
- A focused field shows the focus ring (§12.3) and no border of its own. An invalid field keeps its `--danger` border in every state. A disabled field keeps the edge at its disabled opacity.
- **A switch** that is off is a ring with a thumb in `--text-2`; on, it is filled in `--accent`. A picked **radio** has its ring and dot in `--accent-text`. A **checkbox**'s box is `--text-2`.
- A search field has one clear button, the app's own: the keyboard and a remote reach it, and it puts focus back in the field.
- Validate on blur and on submit, not on every keystroke (except for format hints).
- **MUST:** Nothing moves under a press. What a field shows or clears because it lost the focus shows at once when keys or a remote moved the focus. When a press did, it waits until the press has ended and its click has been delivered (`lib/afterPress.ts`).
- **MUST:** A submit that finds a field wrong, in the form or on the server, moves focus to the first such field. When focus is there already, the error is announced (§13). `Form` does all of it.
- **MUST:** When the server refuses what was entered, say its reason, at the field it is about, else as the form's error. A generic "didn't work" is only for failures nobody explains. A rule the form can check is its helper text and is checked before sending.
- **MUST:** Preserve user input on any error. Never clear a form on failure.
- **MUST:** *User preferences auto-save* with a visible "Saved"; *server settings use explicit save*. Text a user types about themselves (a name, an address) has its own save button.
- **Sticky save bar** (`SchemaForm`): there only while the page has unsaved changes, on `--edge-bottom`, with what is unsaved, Discard and Save changes (the page's one primary action). Saving a value that isn't valid leads to its field, inside a closed Advanced section too. The bar never covers the control that has the focus (§13).
- **Leaving with unsaved changes** asks first: in-app links, browser Back, and closing or reloading the tab.
- **Someone else saved meanwhile:** a dialog names what changed and offers their version or saving over it.
- **Secrets** (passwords, tokens, webhook URLs) are password inputs that never show the saved value, only that there is one.
- **A saved secret goes only where it was entered for** ([decision](docs/decisions.md#notifications-are-built-in)): when the place it is sent to is edited, nothing is saved until it is typed again or removed.
- **A value shown only once** (recovery codes, an invite link) says so and can be copied with one press.
- **Uploads** use our own button; the browser's file input stays hidden. A file over the limit is refused or shrunk before it's sent, and one the server can't use says why in place, not only in a toast.

### 6.6 Menus, popovers, tooltips
- Menus: max ~8 items, grouped with dividers, destructive items last and in `--danger-text`. Each item shows its keyboard shortcut right-aligned in mono `--text-2`.
- Tooltips: after 500ms hover or immediately on keyboard focus; plain text; never interactive content.
- A select opened inside a dialog lists its options above the dialog, at `--z-dialog`.
- An option that can't be picked here stays in its select or radio group, disabled, with a description saying why.
- **Add to…** (`AddToDialog`): the one picker that puts titles in a list. A dialog, not a submenu, so remotes, phones and keyboards reach every list. It offers the lists and a new one, adds and closes on a pick, and a toast says what was added.

### 6.7 Dialogs & sheets
- Use dialogs only for confirming destructive actions, short focused forms, and blocking decisions. Everything else is a page or a side panel.
- Phone: dialogs become bottom sheets, and so do menus (§12.2): one sheet component, the Dialog's.
- **MUST:** Trap focus, close on `Esc`, return focus on close, title + description announced to screen readers.
- **Focus on close** goes to what opened the dialog, however it was closed and whichever field took focus as it opened. For one opened from a menu that is the menu's trigger; when the opener is gone, its nearest neighbor; when nothing had focus, the page (`lib/returnFocus.ts`).
- **Destructive confirmations** name the thing and the consequence: "Delete library "Movies"? Files on disk won't be touched; watch history for this library will be lost." Typed confirmation only for irreversible server-wide actions.
- Prefer **undo** over confirm for per-item, reversible actions (remove from list, mark watched).

### 6.8 Toasts / notifications
- Bottom-left (desktop), bottom-center above the tab bar (phone). Max 3 stacked; one with an Undo is never pushed out.
- Only for results of a user's own action, events they explicitly subscribed to, or plugin scripts that can't be loaded (§9).
- Auto-dismiss after 5s; 8s with an action (Undo) or for an error. Pause the timer on hover/focus.
- **MUST NOT:** Toast for things already visible on screen.

### 6.9 Badges, chips, tags
- Badges: `--text-micro` in `--text-1`, `--surface-3` background, `--radius-sm`. Neutral unless they show status.
- A status badge has its status color on a dot before the words, or on its icon when it has one. The words stay `--text-1` and say the status too.
- Filter chips: toggleable, show count when relevant, "Clear all" when ≥ 2 active.

### 6.10 Progress & loading
- Determinate progress whenever the total is known.
- Show nothing for the first 300ms of a load, so fast responses don't flicker; then a skeleton in the real layout's shapes.

### 6.11 Plugin results in search
A plugin can add a section of results to Search (`search_results`, [docs/plugins.md](docs/plugins.md#slots)). `PluginSlotSection` draws it with the app's own components from the plugin's JSON.
- **Independent:** one section per slot under the library's own results, headed by the slot's title. Each loads, fails (one quiet line with Try again) and retries on its own, and the library's results never wait for it. One with no results isn't shown, not even its heading.
- **Titles already in the library are left out** ([decision](docs/decisions.md#slot-results-name-the-title-they-are)). The section keeps loading until the server has said which they are, so rows never appear and then vanish.
- **Rows, not cards:** a result isn't a library title, and a poster card promises one that opens. No details page, card menu, watched state or Play.
- **Plugin text is data:** titles, labels and messages are shown as plain text (never markup, a URL or a class name), cut to fixed lengths, wrapped inside their box, and not translated. This holds wherever a plugin's text shows.
- **Pictures** come only from the plugin's own routes or its approved hosts, without a referrer; anything else shows the placeholder.

---

## 7. Media presentation rules

### 7.1 Artwork
- Fallback when artwork is missing or fails to load: a `--surface-2` box with the title in `--text-2` and a small type icon. **Never** a broken-image icon or blank box. No retry loops.
- Use the server's resized images sized to the rendered box ×DPR. Never load full-size originals into grids.
- Lazy-load offscreen images; the image's average color fills the box until it loads.
- A title's clear-art logo replaces the text title on its details page when there is one; the title stays its text alternative.

### 7.2 Titles & metadata
- Original title shown under the localized title only when they differ, in `--text-2`.
- Year, runtime, rating, genres on one metadata line separated by " · ". Omit missing fields; never show "N/A", "Unknown", "0 min" or empty separators.
- Runtime formats: `1h 52m`, `48m`, `2h`. Time remaining: `32m left`.
- Long synopses clamp to 3 lines with "More" to expand in place.
- Episode naming: "S1 · E4 · Title".
- Multi-version items (e.g. 1080p + 4K): one card. The version is picked in the "Play ▾" split button. Default to the best playable version for the current client.

### 7.3 Watch state
- Unwatched: no overlay. In progress: progress bar. Watched: check icon. Series: unplayed count badge; check when all watched.
- "Mark watched/unwatched" is always available from the title's page or menu and with the `W` key. It shows at once and offers Undo.
- Progress ≥ 90% counts as watched. < 2 min counts as not started.

### 7.4 Details page
Order: backdrop (with scrim) → title/logo → metadata line → **Play / Resume** (primary) + secondary actions → synopsis → (series: seasons + episodes) → "More like this" → **Technical details** (collapsed: file, container, streams, bitrate, path, and for who manages libraries Refresh metadata and, for a movie, where its match came from and Fix match). A part with nothing to show is left out; Technical details also for a role without file details (§2.4).

**Fix match** ([decision](docs/decisions.md#fixing-a-wrong-match)) is a dialog from a movie's or a series' more actions menu, and from a movie's technical details. Only who manages libraries has it; a season, an episode and a card's menu don't.
- Under its heading: the title as the page shows it, and where its match came from (by hand, an NFO file, the id in its folder or file name, a search).
- It opens with the entries found for the name on disk, and its fields say what that search went by. A later search runs when it is submitted, never while typing: each one is a request to the metadata provider.
- An entry is a row that is one button: poster, title with its year, original title when it differs, three lines of the overview, and a "Current" badge on the entry the title has. Pressing it picks it, without a second question: another pick undoes it.
- While a pick runs its row says so and no other can be pressed. A pick that fails is said under its row, with the way on.
- An NFO file that sets the title's name is said above the entries, since no pick changes that name.
- Back to automatic matching is there only for a title matched by hand, and works with the provider off.
- After a pick the page shows the new texts at once; a toast says that the artwork, and a series' seasons and episodes, follow.

---

## 8. Player

- **Controls** fade in on mouse move, tap or any key, and out after 3s of inactivity while playing; always visible when paused. Faded out, they take no taps or clicks; focus inside shows them.
- **The 3s** count from the last mouse move, press or key, and start again when playing starts or goes on and when a menu closes. Over an error the top bar stays.
- **On the picture:** a finger's tap only shows or hides the controls: it never plays, pauses or seeks. A mouse or pen click plays and pauses, a double click switches full screen.
- **MUST:** No control ever sits outside the screen: below 600px the buttons take two rows. Text is `--text-1` on a scrim behind every row (§4.1).
- **Simple by default:** menus list human names ("English (SDH)"). Quality offers "Auto" and resolutions by height alone, the same whether or not the stream has renditions. Technical values are in Playback info (`I`).
- **A picked quality is held,** never adapted around. Auto adapts without interrupting and names what it plays ([decision](docs/decisions.md#quality-switching-works-like-youtubes)).
- **Scrub bar:** ticks at the chapters. Under the mouse it shows where a click would land, with the time and chapter, before any click.
- **What comes next** is a single prompt at the bottom right: its countdown can be canceled and follows the user's autoplay setting. In a playlist it is the queue's next entry, never the series' next episode, and leaving goes back to the playlist.
- **Errors:** keep the last frame, show a plain message mid-screen with one action that can help, Back, and the technical reason behind "Details" (§2.3).
- **Lost connection:** nothing is shown while the buffer still plays. Once it's empty, or the picture stands still although it should play, numbered retries show, and only after the last the error.
- **Cast/output** shows only when a device can take this stream.
- **MUST:** Remember subtitle and audio choice per series and user. A remembered choice wins over the default languages ([decision](docs/decisions.md#default-audio-and-subtitle-languages)).
- **MUST:** Start from the position the server has as the player opens, never from one the app remembers. When it can't be asked for, show the error with Retry instead of starting.
- **Before it plays** the screen has Back and a state of §9.
- **Reports:** every playback is a session the server knows ([decision](docs/decisions.md#every-playback-is-a-session)). One that someone stopped, or that was paused too long, stops and says so. One that ended by itself carries on in a new session without a message, at the next play while paused.
- **A finished title** ends its playback once the server has its last report. Playing it again, or going back from the end, starts a new one.
- **Messages and server notices** show at the top start, inside the insets, while playback carries on. They take no focus, stay when the controls fade, and are read out once. Back or `Esc` dismisses a message before doing anything else.
- **Native engines** (`Player`, [decision](docs/decisions.md#player-and-platform-interfaces)) get the same controls. One that draws below the page (`surface: "under-page"`) gets a transparent player screen. What an engine can't do isn't offered, and subtitles it draws itself aren't burned in.
- **Full screen in a shell** is the shell's (`ShellBridge.fullscreen`). The picture fills the whole screen and the controls keep clear of `ShellBridge.safeArea`. A phone held sideways is always in full screen, and its button turns the screen.

### 8.1 Keyboard (player)
`Space`/`K` play-pause · `←/→` ±10s · `Shift+←/→` previous/next chapter (±60s without chapters) · `↑/↓` volume · `M` mute · `F` fullscreen · `C` subtitles cycle · `A` audio cycle · `N` next · `I` playback info · `0–9` jump to 0–90% · `Esc` dismiss a message, then exit fullscreen, then exit player.

The arrows do the same on the scrub bar (on a TV `↑/↓` leave it, §12.4); only the pointer seeks to the second. Letters and digits follow the single-key shortcuts preference (§10).

---

## 9. States (every view MUST handle all of these)

| State | Rule |
|---|---|
| **Loading** | Skeleton after 300ms. Keep previous data visible while refetching, also when the refetch fails: an error takes the content's place only when there is no content. A subtle top progress line shows inside the overscan margin and safe area |
| **Empty – first run** | Explain and guide, with the action for who can take it ("Add library"); everyone else is told whom to ask |
| **Empty – nothing yet** | Say so once every part has answered, never in place of a part that failed. Say what may still be running to who manages it |
| **Empty – no results** | Name the query and offer a way out ("Clear filters" when filters are active) |
| **Error – recoverable** | Inline, where the content would be: what happened in plain words + Retry. Technical detail behind "Details" |
| **Error – page-level** | Same, full content area. Never a blank screen; the shell (nav) stays usable |
| **Error – page stopped** | A page that stops, or whose code is gone after a server update, shows the page-level error with **Reload**, focused so a remote's OK works. It never reloads by itself, which could loop. Going to another page tries again |
| **Error – part of the shell missing** | A deferred piece of the shell whose code can't be loaded never takes the page away: it is left out, or replaced by a plain link. One the viewer asked for says so in a toast with Reload, and so does the loader of plugin scripts, once per page load |
| **Partial** | Show what loaded; mark what failed inline. One failing row never breaks the page. Items further down a long list that fail say so where the viewer is, pinned to the bottom edge, within a remote's reach |
| **Offline / server unreachable** | A slim banner (`--banner-h`) under the top bar, its icon in `--warning`. Cached content stays browsable; whatever starts playback (`PlayLink`) is disabled, keeps its place and focus, and says why. Auto-recover silently. Only a request that got no answer counts, not a proxy's 502, 503 or 504 |
| **Permission denied** | "You don't have access to this" + link home. Never a raw 403. The page asks the server for nothing (§2.4) |
| **Long-running work** | Progress somewhere persistent (Server → Activity), not a blocking modal. The user can navigate away |
| **Not found** | Says that it no longer exists and why that may be + link home |

---

## 10. Power-user features

- **Command palette (`Ctrl/⌘+K`):** titles, pages, settings and actions in one list, recent choices first, shortcuts beside results. It lists only what the user's role opens (§2.4), under Recent too.
- Choosing replaces the palette's history entry, so Back returns to where it was opened. An action that interrupts others (restart) opens its page's confirmation instead of running.
- **Global shortcuts:** `/` focus the page's search field, else open Search · `G then H` Home · `G then L` libraries · `G then S` settings · `?` cheat sheet · `.` context menu of the focused item · `W` toggle watched · `X` select.
- **Single-key shortcuts** can be turned off per user (WCAG 2.1.4). Then no letter, digit or symbol pressed by itself does anything, on pages and in the player, and the cheat sheet lists only the keys that still work.
- **MUST NOT:** A shortcut fires while typing in an input, or inside an open dialog or menu.
- **Multi-select:** `X`, the checkbox on hover, a list row's checkbox (§6.4) or the menu's Select enters selection mode. `Shift+click` ranges, `Ctrl/⌘+A` all, `Esc` exits. While selecting, a click, Enter or Space selects instead of opening.
- Selected cards get a `--selection-ring` accent ring and a filled checkbox, selected rows an accent edge. A bar floats on `--edge-bottom` with the count, Select all and the bulk actions.
- **Bulk actions** run in batches with "N of M". What fails stays selected, with the reasons behind "View details" (§17).
- **Filters & sort:** filters as chips; more fields and AND/OR rules behind "More filters" (a nested group has a hairline around it and no fill); all of it in the URL. A view can be saved as a **Smart view**, a destination of its own (§5.1) that can be renamed, changed and deleted with Undo.
- **Sort and group by:** titles without the value go last, whatever the direction. A grouped view has a heading with a count per group, in the grid and the list, which is never a focus stop.
- **View modes:** Grid / List per library, remembered. List view has the sortable technical columns.
- **Copyable everything:** IDs, paths, stream info and log lines click-to-copy with brief "Copied" feedback.
- **Live views** (Server → Logs, Activity): new lines follow only while the viewer is at the end, and Pause keeps collecting. Work that stopped or waits says why in a sentence. Technical text is mono, long lists virtualized.

---

## 11. Settings architecture

- **Two clearly separate areas:** **My settings** (any user, their own account and preferences) and **Server** (a role that manages something). The pages, in the sub-nav's order:

| Area | Pages |
|---|---|
| My settings | Profile, Security, Playback, Subtitles, Display, Devices, History |
| Server | General, Appearance, Libraries, Users, Roles, Transcoding, Playback, Networking, Plugins, Notifications, Activity, Statistics, Metrics, Logs, About |

- **Which Server pages a role opens:** a page opens for any setting on it, or for the permission its content needs, and shows the parts the role holds (§2.4). If the settings can't be loaded the page says so, never "You don't have access to this".
- **Layout:** sub-nav (area name, search, page list) left of the page from `md` up. On phones the area's URL *is* the page list, and the back link (§5.1) leads from each page to it.
- **Server pages are generated from the settings schema** (`SchemaForm`), one page per `x-category`; a category the UI doesn't know gets its own page. A page that also manages things shows them first and its settings below. A plugin's settings use the same form.
- **Each page:** common options first, then one collapsed **Advanced** section (§2.3).
- **Field anatomy:** label, one-line plain-language description, then a quiet line: the default, whether it applies after a restart or a metadata refresh, "Learn more" for a technical option, and Reset to default when the value differs. A list is a mono text area, one entry per line.
- **A setting an environment variable fixes** is read-only and names the variable.
- **Settings search** covers every page of the area and lives in the URL. A result opens the page at the field, focused and highlighted.
- **Restart and metadata refresh:** changes that need one say so before saving. Until it's done, every Server page shows a notice that offers it, or says who can. A restart asks first and says what it does to playback.
- **A grant that reaches further than its name** (a settings area, a plugin's scripts) carries a warning where it is given, always on screen and part of the control's description.
- **What an admin changes reaches open apps** without a reload: a role's libraries, navigation and pages, themes, the logo.
- **Security:** adding, removing or turning off a way to sign in, new recovery codes, a new password and a new email address ask for the current password first (`PasswordConfirmDialog`). When the server requires a second step the user hasn't set up, nothing else of the app renders.

### 11.1 Signed-out pages
- One frame for all of them: the server's brand (its logo alone, or TruckBed's whole mark with the server's name), a title, one short form or a result, on the page background (no card).
- Sign-in stays small because every signed-out device, TVs included, downloads it; the other pages are lazy.
- **Only what works is offered:** a passkey where the browser can, a code, a reset link or a sign-up where the server allows them. On TVs and very wide screens signing in with a code comes first, because typing a password with a remote is slow.
- Errors say what to do next. An expired step or a used link offers the way on.
- **MUST:** Asking again who is signed in (on coming back to the tab, after a refused request) keeps the page on screen, signed in or out, with what was typed and the focus. The page changes only when the answer does.
- **MUST:** Asking for a reset link gets the same answer whether or not the account exists.

### 11.2 Plugins
- A plugin's state is a badge in words with an icon, and when something's wrong one plain sentence with the server's text under "Details".
- **Approval:** turning a plugin on always shows what it asks for, in plain words and nothing else. What wasn't approved before is marked **New**.
- **MUST:** The confirm sends exactly the list shown. If the plugin changed meanwhile, the dialog says so and shows the new list.
- **Scripts** carry a warning before approval and on the plugin's page: they run with each person's full access, and nothing sandboxes them.

---

## 12. Input methods

### 12.1 Mouse
Hover reveals secondary affordances, but nothing is *only* reachable by hover.

### 12.2 Touch
No hover-dependent UI. Swipe for rows, long-press for a card's menu.
- **Press feedback:** a finger on anything tappable shows a ripple over that control at once, in `--press`; with reduced motion a tint. One layer does it for every control (`lib/pressFeedback.ts`); components add nothing, and the browser's own tap flash is off.
- **The page doesn't stretch** or bounce when pulled past its top or bottom: bars fixed to the screen would stretch with it.
- **Targets:** on a coarse pointer every control is at least `--hit-min` both ways, tested in `tests/targets.ts`. A control whose own size is smaller adds `shared.fingertip`. A switch, checkbox or radio's label is its target. Column-resize handles are for mouse and keyboard, so touch hides them.
- **Pull-to-refresh** (`PullToRefresh`) on Home, a library and Search refetches the page's data. Touch only. The browser's own is off.
- **Bottom sheets:** on phones menus open in the Dialog's sheet (§6.7), with full-width, fingertip-tall items. Choosing an item closes the sheet first, then acts, so Back history stays clean.

### 12.3 Keyboard
- **MUST:** Everything reachable and operable by keyboard in a logical order.
- **MUST:** Visible focus ring on every focusable element: 2px `--accent-text` outline, 2px offset. Never `outline: none` without a replacement.
- Skip-to-content link. Arrow keys move between the cards of a row or grid; Tab moves between sections.

### 12.4 TV / D-pad / gamepad (10-foot mode)
- No text-heavy UIs, no hover, no tiny targets, no right-click-only actions.
- **Mode, per device.** It belongs to the screen, not the account, so it's kept in the browser: Automatic (on when the browser is a TV or the shell says so), On or Off in My settings → Display. `?tv=1`, `?tv=0`, `?tv=auto` in any URL set it too. It is `data-tv` on `<html>`.
- **Look.** Type, controls, icons and cards scale through tokens (§4.9.1); a component sized in rem grows with its text. A focused card grows by `--card-scale` with the focus ring. The shell keeps 5% in from every edge.
- **Spatial navigation** (`lib/spatialNav.ts`): arrows move focus to the nearest focusable element in that direction. With nothing focused, the first press enters the page at its first card or the element marked as the way in (`data-nav-entry`).
- Moves stay inside the topmost open dialog, and never happen while typing or in a widget with its own arrow keys. Up/Down leave a horizontal slider or a select instead of changing it.
- Up/Down stay in a grid while it goes on that way, waiting for a row that isn't rendered yet: presses can outrun a virtualized grid. Where nothing lies further, the page scrolls.
- Rows and grids of actions carry `data-nav-group` (`"row"`, `"grid"`), which also gives keyboards their arrow keys outside 10-foot mode. A region that drives its own keys carries `data-nav-manual`.
- OK (Enter) also ticks a checkbox, as Space does on a keyboard. Holding it opens a card's menu.
- **Focus is never lost or trapped.** When the focused element leaves the page, its nearest neighbor gets focus, or `<main>`; never `<body>`. The neighbor is looked for where the element would be now, however the layout moved, and in its own row or grid first. Going back to a list puts focus back on the card or link you left from.
- **Back.** Remote Back keys, `BrowserBack` and Backspace when not typing act as browser Back: an open menu, popover or dialog closes first; on the app's first page nothing happens (never leave the app by accident).
- **A plugin page's frame** is one stop. Inside, every key is the page's: arrows don't leave the frame, and Back or Escape that the page doesn't use leaves the page.
- **Player.** Any key shows the controls. With no control focused, Left/Right seek, OK plays/pauses and Up/Down focus Play/Pause. On a control, arrows move between controls. When the controls hide, focus returns to the player.

---

## 13. Accessibility (WCAG 2.2 AA minimum)

- Contrast: text ≥ 4.5:1, large text and UI components ≥ 3:1, in every theme (§4.2).
- Semantic HTML first (`button`, `nav`, `main`, `dialog`, lists, headings in order); ARIA only to fill gaps. Every custom control has the right role, name and state.
- All images: meaningful `alt`, or `alt=""` when decorative or named beside it.
- Pointer targets ≥ 24px, a table's sort buttons and resize handles included, and `--hit-min` on touch (§12.2).
- **Live regions** for toasts, async results and player state changes. A region is mounted before it has something to say, and only its text changes. What is said about a control that has no region of its own goes through the page's one announcer (`lib/announce.ts`).
- **More contrast** (`prefers-contrast: more`): edges and secondary text are as strong as the main text, and what is set apart only by tone gets a hairline (`--tone-edge`).
- **Forced colors** (`forced-colors: active`): the tokens become system colors. What only a fill showed is a fill in `Highlight` or an edge, and what is on, current or picked keeps its mark. Pictures of a theme, logo previews and QR codes keep their own colors.
- **MUST:** A new mark drawn by a fill, a shadow or a gradient gets its forced-colors form in the same change, and a new panel set apart by tone gets `border: var(--tone-edge)`. `tests/look-contrast-modes.spec.ts` checks both modes. Chromium 85 ignores both queries.
- Respect `prefers-reduced-motion` and OS font scaling. Layout survives 200% zoom without horizontal scrolling (except tables).
- **MUST:** A sticky bar never covers the control that has the focus, nor its error: not when the focus moves there, when the bar appears or when it grows. The page scrolls by just what is needed, to the nearest edge (`lib/clearOfBar.ts`).
- **Subtitles** follow the viewer's size (`--text-cue*`, which scales with the viewport), color (`--cue-yellow`, `--cue-cyan`, `--cue-green`, or `--text-1`), background (`--scrim`) and letter edges (the other `--cue-*`), through `::cue`. Burned-in ones keep the file's own look.
- **Tested:** axe's WCAG 2.0, 2.1 and 2.2 A/AA rules run on every main screen at every tier (`apps/ui/tests/axe.ts`). Of the criteria axe can't judge, focus not hidden by a sticky bar is tested for the save bar (`tests/save-bar-focus.spec.ts`), not for the selection bar (§10), which can cover the focused card. Sign-in without a memory test has no automated test.

---

## 14. Writing & voice

- **Plain, calm, short.** Sentence case everywhere ("Add library", not "Add Library").
- Talk to the user as "you". The app doesn't say "I" or "we" ("Can't reach the server", not "We couldn't reach the server").
- Error messages: what happened + what to do. No blame, no jokes, no "Oops!", no exclamation marks.
- No jargon in everyday flows. "Quality", not "Bitrate"; "Couldn't play this video", not "Transcode failed (ffmpeg exit 1)". The jargon goes in "Details".
- Numbers: use digits. Units with a space: `4.2 GB`, `12 Mbps`. Relative dates for recent (`2 hours ago`, `yesterday`), absolute after 7 days (`Mar 3`, with the year if not current).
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
- **MUST:** Every value is a whole phrase a translator can reorder, with its variables interpolated: no fragments, no leading or trailing spaces, no leading colon. A control whose name needs more words than fit uses `SpokenLabel` with two whole phrases.
- Layouts tolerate +40% string length (German, Finnish). Buttons and tabs grow; they never truncate their label.
- Dates, times, numbers, file sizes via `Intl` formatting with user locale.
- RTL through logical CSS properties (Section 18.1). Icons with direction (back arrows, progress) mirror; media controls and timelines do **not**.
- Sorting uses locale-aware collation and ignores leading articles ("The", "A").
- CJK, Arabic, Cyrillic and emoji in *titles* (user data) render correctly with font fallbacks.

---

## 16. Performance budgets

- **Size budgets are [report-only](docs/decisions.md#size-budgets-are-report-only):** `apps/ui/scripts/check-budget.mjs` prints each class without failing the build. Don't cut features or opt out of React Compiler to fit them. Its Chromium 85 CSS guards still fail the build.
- Initial JS (gzipped) for the shell: ≤ 200 KB hard ceiling. Route-level code splitting. Sign-in stays in the initial bundle and must stay small.
- **Lazy, with a budget of their own:** the HLS engine, admin-only screens, the power-user layer (§10) and account pages a device opens once in a while. Everyday clients and TVs don't download them, and they mustn't hide growth in what everyone loads.
- Prefer a small hand-rolled hook over a library mode that costs initial JS.
- Largest Contentful Paint on home (LAN, mid-range laptop): ≤ 1.5s. Interaction to Next Paint: ≤ 200ms.
- No layout shift from images, fonts or late-loading rows (CLS ≈ 0).
- **MUST NOT:** Moving focus or hovering one card re-renders the whole grid or row (weak TV hardware). Keep focus/hover state local to the card; `tests/perf.spec.ts` checks it.
- Grids/lists virtualized past ~200 items. Libraries of 50,000+ items must stay smooth.
- Fonts: `font-display: swap`, preloaded, subset.
- No external network requests from the client except to the user's own server. The one exception is pictures of a plugin's results from its approved hosts (§6.11).

---

## 17. Edge-case catalog

When building or reviewing a view, walk this list.

**Content**
- Title is 1 character / 200 characters / all caps / RTL / contains emoji or symbols; duplicate titles (two "Dune"s).
- No artwork; artwork fails mid-session; extreme aspect ratio artwork; very bright artwork behind white text.
- Missing year, runtime, rating, synopsis — any combination.
- Series with 0 seasons, 1 episode, 1,000+ episodes, missing episodes, specials (season 0), multi-episode files (E01-E02).
- Movie with multiple versions/editions; item with dozens of audio/subtitle tracks; tracks with no language tag.
- Library with 0 items / 1 item / 100,000 items.

**Users & state**
- New user with no history.
- Item finished on another device while this page is open (update state on focus/reconnect).
- Item deleted while user is on its details page or playing it.
- Two admins editing the same setting simultaneously (§6.5).
- Someone who deep-links to a page their role doesn't open (§2.4).
- Session expires mid-action (preserve the action, re-auth, resume).

**Environment**
- Phone portrait/landscape, foldables, 4K monitor at 100% scaling, ultra-wide, TV.
- 200% zoom, large OS font, reduced motion, more contrast, forced colors (§13).
- Slow server (2s+ responses), server unreachable, flapping connection.
- Browser without the needed codec.
- Keyboard-only, screen reader, remote-only.

**Actions**
- Double-click / double-submit any button.
- An action on 1 item vs 500 items (bulk progress + partial failure report: "Done for 497 of 500. 3 failed").
- Undo after navigating away (undo still works from the toast for its lifetime).
- Search with no query, whitespace only, special characters, very long query.

---

## 18. Implementation conventions

- **Components:** TypeScript strict mode, function components and hooks only. One class component exists, the error boundary (`apps/ui/src/components/Boundary.tsx`), because React catches a render's error only in a class. `Optional` wraps each deferred piece of the shell in it.
- **Styling:** one `Component.module.css` next to each component, using tokens only; stylelint and ESLint enforce it. **MUST NOT:** Tailwind or other utility-CSS, CSS-in-JS, or inline `style={{}}` except for truly dynamic values (progress width, artwork color).
- **Data:** all server calls go through TanStack Query hooks in `apps/ui/src/api/`, which wrap the generated client `@truckbed/api-client`. No `fetch` inside components.
- **Structure** (under `apps/ui/src/`):
  - `styles/` — tokens and themes (Section 4), resets, fonts, shared classes (Section 6)
  - `components/` — shared components (Section 6), Radix wrappers included
  - `api/` — TanStack Query hooks over `@truckbed/api-client`
  - `player/` — the `Player` interface and the browser's engine; the player screen uses only the interface, never an engine or the element's playback API
  - `platform/` — everything device-specific and the bridge a native shell injects (`window.truckbedShell`, versioned)
  - `plugins/` — a plugin page's frame and bridge, and the script loader
  - `i18n/` — locale files (Section 15)
  - `routes/` — pages only; no one-off styled components here
- **State:** server state in TanStack Query, URL state in the router (Section 5.2), small UI state in component state or context. No global state library unless this document is updated first.
- **Visual regression:** pixel baselines of the main screens at all four tiers (`tests/pixels.spec.ts`, kept in `tests/__screenshots__`). Accessibility checks (§13) run in CI on every route.

### 18.1 The Chromium 85 floor
Smart TVs don't update their browser engine, so the oldest supported TV sets the CSS and JS floor. Vite compiles JS down to `chrome85`; CSS goes through Lightning CSS with the same target. In practice:
- **Write** logical longhands (`margin-inline-start`, `padding-block-end`, `inline-size`), `inset`, and nesting freely.
- **MUST NOT** use the logical shorthands (`padding-inline`, `margin-block`, `inset-inline`…): they need Chromium 87, and the build can only lower them when the values are literals, never tokens. Write both longhands.
- **MUST NOT** use direction-dependent offsets and radii (`inset-inline-start`/`-end`, `border-start-start-radius`…): the build lowers them to `:lang()` selectors Chromium 85 drops, so the rule silently does nothing. Write `left`/`right` (or the physical radius) with a `[dir="rtl"] &` override.
- **MUST NOT** use the `lh`/`rlh` units or viewport/container units newer than `vh`/`vw`, `aspect-ratio` (use the padding-box technique), `:is()`/`:where()`/`:has()`, or container queries.
- **MUST NOT** use `:focus-visible` on its own. Focus styles go on `:focus`, and `:focus:not(:focus-visible)` removes them for mouse users on newer engines. On Chromium 85 that rule is dropped, so every focus shows, which is right for a remote.
- **MUST NOT** rely on JS APIs newer than Chromium 85 without a polyfill (e.g. `Array.prototype.at`, `Object.hasOwn`, `structuredClone`). None is needed yet; the first one goes in a polyfills module imported first in `main.tsx`.
- Stylelint, the budget script's guards on the built CSS, and a Chromium 85 smoke test enforce this.

---

## 19. Review checklist (run before marking any UI work done)

**Tokens & consistency**
- [ ] No hard-coded colors, sizes, spacing, radii, shadows, durations or z-indexes.
- [ ] Reused existing components and shared classes; no near-duplicates created.
- [ ] Only one primary (accent) action on the screen.
- [ ] `--accent` only as a fill; accent text, icons and focus rings use `--accent-text` (§4.1).
- [ ] One icon set, consistent sizes and strokes; no emoji in UI.

**States**
- [ ] Every state of Section 9 handled, and the edge cases of Section 17 that apply.
- [ ] Missing artwork and missing metadata render cleanly.
- [ ] Long and short strings tested; nothing overflows or overlaps.

**Interaction**
- [ ] Works with mouse, touch, keyboard, and D-pad. Visible focus everywhere.
- [ ] URL reflects state; back/forward and reload work; scroll restored.
- [ ] Async buttons show loading and block double-submit.
- [ ] Destructive actions: undo or specific confirmation.

**Disclosure**
- [ ] Everyday flow has no jargon or advanced controls.
- [ ] Advanced options reachable via a details panel / Advanced section / context menu / command palette.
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

A change to a UI rule bumps the version at the top and adds a row: date, what changed, why. A row stays while its rule does and its reason isn't stated at the rule or in [`docs/decisions.md`](docs/decisions.md).

| Date | Rule | Reason |
|---|---|---|
| 2026-12-01 | v0.7: §5.1 the sidebar is for watching only; no breadcrumb in the settings areas | Owner review: admin links in the sidebar and the "Server ›" crumb were confusing |
| 2026-12-04 | v0.24–0.26: §8 the scrub bar previews a seek, and a lost connection is silent while the buffer plays; §6.5 a focused field shows one ring | Owner reports: nothing said where a click would seek, the error appeared at once, and a focused field had two borders |
| 2026-12-04 | v0.27: §4.9.1 `--sticky-top` and `--edge-bottom`; §6 shared patterns | Sticky headers, toasts and save bars each added up their own offset and missed an inset; route modules repeated the same rules |
| 2026-12-06 | v0.28–0.29: §5.1 the phone back link, and a tab that stays current; §8 two rows of buttons on phones, and sideways means full screen | Owner reports from a phone: no visible way back, no tab marked inside a library, Full screen out of reach, system bars over a sideways player |
| 2026-12-06 | v0.30: §12.2 press feedback; §6.2 a tap on a card never lands on Play | Owner report from a phone: links gave no sign of being pressed until the page changed |
| 2026-12-24 | v0.56–0.57: §8 faded-out controls take no taps, and the server says where to start; §9 a failed refetch or a missing piece of code never takes the page away | A tap to show the controls paused the film, a title opened twice started at the first visit's position, and one failed background request replaced the whole app |
| 2026-12-24 | v0.58: §11 a new email address asks for the current password | A stolen session could move an account's address, and with it its password resets |
| 2026-12-24 | v0.59–0.60: §6.4 selecting, widths and row actions without a drag or a letter key; §6.5 focus on the first wrong field; §6.7 focus on close | Focus was lost after dialogs, a field's error was never read out, and Stop was off the right edge of most screens |
| 2026-12-25 | v0.64: the document holds principles, tokens, component contracts and rules that span screens | It had grown into a second implementation: a copy change touched four files, and a stale sentence outranked the code |
| 2026-12-25 | v0.65: §6.5 nothing moves under a press; §13 a sticky bar never covers the control that has the focus | An error shown on blur moved the button that was being pressed, and the click was lost; the save bar hid the field being edited |
| 2026-12-25 | v0.66: §8 the controls' 3s count from the last input; a finished title ends its playback | The controls hid 3s after they appeared, however recently the mouse had moved; a film left open on its last frame held a conversion |
| 2026-12-25 | v0.67: §11 removing a passkey asks for the current password | For an account whose only second step is a passkey, one request from an open session turned two-step sign-in off |
| 2026-12-25 | v0.68: §7.4 Fix match, a dialog on a movie's or series' page, and where a match came from | A wrong match could only be fixed on the server's disk, which the people who notice it often can't reach |
| 2026-12-26 | v0.69: §5.1 nothing in the bars moves when a deferred piece arrives; §9 plugin scripts that can't be loaded say so in a toast, once per page load; §11.1 asking again who is signed in keeps the page; §12.4 where the neighbor of a removed control is looked for | The account button came late and pushed its neighbors away from under a press; the scripts failed without a word; coming back to the tab emptied the sign-in page; after a row had arrived above, focus jumped to another row |
