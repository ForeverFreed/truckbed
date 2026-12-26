import { isText, platform } from "@/platform";
import { historyIndex } from "./routerInternals";
import { isTv } from "./tv";

/**
 * Remote-control navigation (DESIGN.md §12.3–12.4), in-house and tiny (it's in the initial
 * bundle; every TV needs it before the first key press):
 *
 * - Arrow keys move focus to the nearest focusable element in that direction, by geometry.
 *   In 10-foot mode everywhere; otherwise only between cards inside a row or grid marked
 *   `data-nav-group` (keyboard users Tab between sections, arrows within them).
 * - Moves stay inside the topmost open dialog. They never happen while typing, inside menus
 *   and listboxes (Radix moves those), on keys a control already handled (`defaultPrevented`)
 *   or inside a region that drives its own keys (`data-nav-manual`, the player).
 * - The remotes' Back keys (webOS 461 `GoBack`, Tizen 10009 `XF86Back`, `BrowserBack`, and
 *   Backspace when not typing) act like browser Back: an open overlay closes first; at the
 *   app's first page nothing happens.
 * - Focus is never lost: when the focused element leaves the page (a re-rendered or
 *   virtualized list), its nearest neighbor gets focus, or <main>; never <body>.
 */

type Dir = "left" | "right" | "up" | "down";
const DIRS: Record<string, Dir> = { ArrowLeft: "left", ArrowRight: "right", ArrowUp: "up", ArrowDown: "down" };
export const arrowDir = (key: string): Dir | undefined => DIRS[key];

/** A frame (a plugin page) is one stop: focusing it puts focus in its document. */
const FOCUSABLE = "a[href], button, input, select, textarea, iframe, [tabindex]";
/** Widgets that move focus with arrows themselves. */
const OWN_ARROWS = '[role="menu"], [role="menubar"], [role="listbox"], [role="tree"]';
const REGION = "main, aside, header, [role=dialog], [role=alertdialog]";
const OVERLAY = '[role="dialog"], [role="alertdialog"], [role="menu"], [role="listbox"]';

/** The topmost open dialog, or the page. */
function scopeOf(target: Element | null): HTMLElement {
  const manual = target?.closest<HTMLElement>("[data-nav-manual]");
  if (manual) return manual;
  const dialogs = document.querySelectorAll<HTMLElement>('[role="dialog"], [role="alertdialog"]');
  return dialogs[dialogs.length - 1] ?? document.body;
}

/** Laid out, reachable by Tab, and not parked off the page (the skip link). */
function usable(el: HTMLElement): boolean {
  if (el.tabIndex < 0 || (el as HTMLButtonElement).disabled || el.closest("[aria-hidden=true], [inert]")) return false;
  const r = el.getBoundingClientRect();
  return r.width > 0 && r.height > 0 && r.bottom + window.scrollY > 0 && r.right + window.scrollX > 0;
}

const candidates = (scope: HTMLElement) => Array.from(scope.querySelectorAll<HTMLElement>(FOCUSABLE)).filter(usable);

export const reduced = () => window.matchMedia("(prefers-reduced-motion: reduce)").matches;

/** Focus `el` and bring it into view (smoothly unless reduced motion; rows scroll sideways). */
function focusInto(el: HTMLElement, center = false) {
  el.focus({ preventScroll: true });
  el.scrollIntoView({ block: center ? "center" : "nearest", inline: "nearest", behavior: reduced() ? "auto" : "smooth" });
}

/** Distance from `o` to `r` going `dir`, or Infinity when `r` isn't that way. */
function score(dir: Dir, o: DOMRect, r: DOMRect): number {
  const horizontal = dir === "left" || dir === "right";
  // Past the origin's center line and its far edge in that direction.
  const ahead =
    dir === "right" ? r.left >= o.left + o.width / 2 && r.right > o.right
    : dir === "left" ? r.right <= o.right - o.width / 2 && r.left < o.left
    : dir === "down" ? r.top >= o.top + o.height / 2 && r.bottom > o.bottom
    : r.bottom <= o.bottom - o.height / 2 && r.top < o.top;
  if (!ahead) return Infinity;
  const primary = Math.max(0, dir === "right" ? r.left - o.right : dir === "left" ? o.left - r.right : dir === "down" ? r.top - o.bottom : o.top - r.bottom);
  // Across: 0 while the two overlap, then the gap; the center offset breaks ties.
  const [a0, a1, b0, b1] = horizontal ? [o.top, o.bottom, r.top, r.bottom] : [o.left, o.right, r.left, r.right];
  const gap = Math.max(0, b0 - a1, a0 - b1);
  const offset = Math.abs((a0 + a1) / 2 - (b0 + b1) / 2);
  return primary + gap * 2 + offset * 0.1;
}

/** The element of `pool` nearest to `from` going `dir`, if any. */
function nearestTo(dir: Dir, from: HTMLElement, pool: HTMLElement[]): HTMLElement | null {
  const o = from.getBoundingClientRect();
  let best: HTMLElement | null = null;
  let bestScore = Infinity;
  for (const el of pool) {
    if (el === from || el.contains(from) || from.contains(el)) continue;
    const s = score(dir, o, el.getBoundingClientRect());
    if (s < bestScore) {
      bestScore = s;
      best = el;
    }
  }
  return best;
}

/**
 * The grid `from` is in, when the grid goes on past `from` going `dir` (Up/Down). A
 * virtualized grid is as tall as all its rows, rendered or not.
 */
function gridAhead(dir: Dir, from: HTMLElement): HTMLElement | null {
  if (dir !== "up" && dir !== "down") return null;
  const grid = from.closest<HTMLElement>('[data-nav-group="grid"]');
  if (!grid) return null;
  const g = grid.getBoundingClientRect();
  const o = from.getBoundingClientRect();
  return (dir === "up" ? g.top < o.top - o.height / 2 : g.bottom > o.bottom + o.height / 2) ? grid : null;
}

/** A move waiting for a virtualized grid to render the row it goes to. */
let waiting = 0;

/**
 * The row that way isn't rendered yet: the virtualizer renders rows when it hears about a
 * scroll, a frame or more after the key press that scrolled. Faster presses (a held key, a
 * slow TV, a busy machine) outrun it. Wait for the row rather than jump out of the grid
 * (to the toolbar above it). Presses meanwhile are absorbed: one move at a time.
 */
function awaitRow(dir: Dir, from: HTMLElement) {
  if (waiting) return;
  const started = performance.now();
  const tick = () => {
    waiting = 0;
    // Focus moved on (or the card went away; focus recovery handles that).
    if (document.activeElement !== from) return;
    const grid = gridAhead(dir, from);
    if (!grid) return;
    const next = nearestTo(dir, from, candidates(grid));
    if (next) focusInto(next, isTv());
    else if (performance.now() - started < 1000) waiting = requestAnimationFrame(tick);
    // Still nothing: bring the next row into view; the next press finds it.
    else window.scrollBy({ top: (dir === "down" ? 1 : -1) * from.getBoundingClientRect().height, behavior: reduced() ? "auto" : "smooth" });
  };
  waiting = requestAnimationFrame(tick);
}

/**
 * Moves focus from `from` one step `dir` within `scope`. With nothing focused, enters the
 * scope at its first element on screen. Returns whether focus moved (or will, once a
 * virtualized grid has rendered the row it goes to).
 */
export function moveFocus(dir: Dir, from: HTMLElement | null, scope: HTMLElement = scopeOf(from)): boolean {
  const all = candidates(scope);
  if (!from || from === document.body || !scope.contains(from) || !all.includes(from)) {
    const area = scope === document.body ? (document.getElementById("main") ?? scope) : scope;
    // Each element is measured once.
    const onScreen = all
      .filter((el) => area.contains(el))
      .map((el) => ({ el, r: el.getBoundingClientRect() }))
      .filter(({ r }) => r.bottom > 0 && r.top < window.innerHeight);
    // Start at the page's main thing: its first card, or an element marked as the way in
    // (the details page's Play), before headers and toolbars.
    const preferred = onScreen.filter(({ el }) => el.closest("[data-nav-group], [data-nav-entry]"));
    const pool = preferred.length ? preferred : onScreen;
    pool.sort((a, b) => a.r.top - b.r.top || a.r.left - b.r.left);
    // An empty page (still loading) has no way in yet; never jump out to the sidebar.
    const first = pool[0]?.el ?? (area === scope ? all[0] : undefined);
    if (!first) return false;
    focusInto(first);
    return true;
  }
  const nearest = (pool: HTMLElement[]) => nearestTo(dir, from, pool);
  // Up and Down stay inside a grid while it goes on that way, even when the next row isn't
  // rendered yet (a virtualized grid catching up with the scroll).
  const grid = gridAhead(dir, from);
  if (grid) {
    const next = nearest(all.filter((el) => grid.contains(el)));
    if (next) focusInto(next, isTv());
    else awaitRow(dir, from);
    return true;
  }
  // Up and Down stay in the same part of the page (content, sidebar, top bar) while there's
  // anything that way: the sidebar is reached by Left, not by sliding off a column of cards.
  const region = from.closest(REGION);
  const best = (dir === "up" || dir === "down" ? nearest(all.filter((el) => el.closest(REGION) === region)) : null) ?? nearest(all);
  if (!best) return false;
  focusInto(best, isTv() && (dir === "up" || dir === "down"));
  return true;
}

/** Can the caret still move this way inside a text field? Then the key is the field's. */
function caretMoves(el: HTMLElement, dir: Dir): boolean {
  if (!isText(el)) return false;
  const input = el as HTMLInputElement;
  let start: number | null = null;
  try {
    start = input.selectionStart;
  } catch {
    // Number inputs have no caret: arrows step them, so they keep Left/Right only.
  }
  if (start === null) return dir === "left" || dir === "right";
  const end = input.selectionEnd ?? start;
  if (dir === "left" || (dir === "up" && el.tagName === "TEXTAREA")) return start > 0 || end > 0;
  if (dir === "right" || (dir === "down" && el.tagName === "TEXTAREA")) return end < input.value.length;
  return false;
}

function onArrow(e: KeyboardEvent) {
  const dir = DIRS[e.key];
  if (!dir || e.defaultPrevented || e.altKey || e.ctrlKey || e.metaKey || e.shiftKey) return;
  const target = e.target as HTMLElement;
  if (target.closest(OWN_ARROWS) || caretMoves(target, dir) || target.closest("[data-nav-manual]")) return;
  if (!isTv()) {
    // Keyboard: arrows only between the cards of a row (sideways) or a grid.
    const group = target.closest<HTMLElement>("[data-nav-group]");
    if (!group || (group.dataset.navGroup === "row" && (dir === "up" || dir === "down"))) return;
    if (moveFocus(dir, target, group)) e.preventDefault();
    return;
  }
  if (document.querySelector("[data-nav-manual]")) return;
  if (moveFocus(dir, target)) e.preventDefault();
  else if ((dir === "up" || dir === "down") && scopeOf(target) === document.body) {
    // Nothing further that way: scroll, so text-only stretches (and unloaded rows) come into view.
    window.scrollBy({ top: (dir === "down" ? 0.6 : -0.6) * window.innerHeight, behavior: reduced() ? "auto" : "smooth" });
    e.preventDefault();
  }
}

/**
 * 10-foot mode, before any control sees the key: Up/Down leave a horizontal slider (the scrub
 * bar, volume) or a select instead of changing it, so a remote can't get stuck on one.
 */
function onArrowCapture(e: KeyboardEvent) {
  const dir = DIRS[e.key];
  if ((dir !== "up" && dir !== "down") || !isTv() || e.altKey || e.ctrlKey || e.metaKey) return;
  const target = e.target as HTMLElement;
  const role = target.getAttribute("role");
  const sideways = role === "slider" && target.getAttribute("aria-orientation") !== "vertical";
  if (!sideways && !(role === "combobox" && target.tagName === "BUTTON")) return;
  e.preventDefault();
  moveFocus(dir, target);
}

/** Closes the open menu, popover or dialog the way Esc does (Radix listens for it). */
export function closeOverlay() {
  const at = (document.activeElement as HTMLElement | null) ?? document.body;
  at.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", code: "Escape", bubbles: true, cancelable: true }));
}

/**
 * What a remote's Back does on a page (DESIGN.md §12.4); a plugin page's frame asks for it too.
 * Menus, popovers and dialogs close first (dialogs also drop their history entry, see
 * useBackToClose), so Back never leaves a page with an overlay open.
 */
export function goBack() {
  if (document.querySelector(OVERLAY)) {
    closeOverlay();
    return;
  }
  // At the app's first entry there's nowhere in the app to go back to.
  if (historyIndex() > 0) window.history.back();
}

function onBack(e: KeyboardEvent) {
  if (e.defaultPrevented || !platform.isBackKey(e) || document.querySelector("[data-nav-manual]")) return;
  e.preventDefault();
  goBack();
}

/** A place on the page, which stays the same when the page scrolls. */
export type PagePoint = { x: number; y: number };

/** The middle of `el`. */
export function pagePoint(el: HTMLElement): PagePoint {
  const r = el.getBoundingClientRect();
  return { x: r.left + r.width / 2 + window.scrollX, y: r.top + r.height / 2 + window.scrollY };
}

/** Focuses the control nearest to `at` in the topmost dialog or the page, or <main>. One in `group` comes before any other. */
export function focusNear(at: PagePoint, group?: HTMLElement | null) {
  const scope = scopeOf(null);
  const inGroup = group && scope.contains(group) ? candidates(group) : [];
  let best: HTMLElement | null = null;
  let bestDist = Infinity;
  for (const el of inGroup.length ? inGroup : candidates(scope)) {
    const p = pagePoint(el);
    const d = Math.hypot(p.x - at.x, p.y - at.y);
    if (d < bestDist) {
      bestDist = d;
      best = el;
    }
  }
  const target = best ?? (scope === document.body ? document.getElementById("main") : scope);
  target?.focus({ preventScroll: true });
}

/** Where `el` starts on the page. */
function pageStart(el: Element): PagePoint {
  const r = el.getBoundingClientRect();
  return { x: r.left + window.scrollX, y: r.top + window.scrollY };
}

/**
 * How far the middle of `el`, at `at`, is from the start of everything that can tell later where it
 * would be: itself, each element it is in, and what comes right before one of those.
 */
function offsetsOf(el: HTMLElement, at: PagePoint): Map<Element, PagePoint> {
  const offsets = new Map<Element, PagePoint>();
  for (let step: Element | null = el; step && step !== document.body; step = step.parentElement)
    for (const mark of [step, step.previousElementSibling]) {
      if (!mark) continue;
      const start = pageStart(mark);
      offsets.set(mark, { x: at.x - start.x, y: at.y - start.y });
    }
  return offsets;
}

/** The last element to have focus, where it was when it got it, and what was around it, for recovery. */
let last: { el: HTMLElement; at: PagePoint; offsets: Map<Element, PagePoint> } | null = null;
/** What went from the page, what it was in, and what came right before it there. */
type Removal = { went: Element; parent: Element; before: Element | null };
/** How the last focused element left: by itself, or with something it was in. */
let removal: Removal | null = null;

/** Notes the removal that took the last focused element away. Runs on every change of the page, so it reads no layout. */
function noteRemoval(changes: MutationRecord[]) {
  if (!last || last.el.isConnected) return;
  for (const { target, removedNodes, previousSibling } of changes)
    for (const went of Array.from(removedNodes))
      if (went instanceof Element && target instanceof Element && went.contains(last.el))
        removal = {
          went,
          parent: target,
          before: previousSibling instanceof CharacterData ? previousSibling.previousElementSibling : previousSibling instanceof Element ? previousSibling : null,
        };
}

/** The first of `el` and what comes after it that the layout places in turn. A virtualized list's rows aren't. */
function inFlow(el: Element | null): Element | null {
  while (el && ["absolute", "fixed"].includes(getComputedStyle(el).position)) el = el.nextElementSibling;
  return el;
}

/**
 * Where the element that went would be. The layout can have moved since it got the focus (a row that
 * arrived above, a shelf scrolled sideways), so this is measured from what is there: what has taken
 * its place, or else what it came after, or what it was in.
 */
function placeOf({ went, parent, before }: Removal, offsets: Map<Element, PagePoint>): PagePoint | null {
  const successor = inFlow(before ? before.nextElementSibling : parent.firstElementChild);
  for (const [mark, as] of [[successor, went], [before, before], [parent, parent]] as const) {
    const offset = as && offsets.get(as);
    if (!offset || !mark?.isConnected || mark.getClientRects().length === 0) continue;
    const start = pageStart(mark);
    return { x: start.x + offset.x, y: start.y + offset.y };
  }
  return null;
}

function recover() {
  if (!last || last.el.isConnected) return;
  // It went away with its dialog, which gives focus back itself (`returnFocus.ts`), maybe later.
  if (last.el.closest("[data-returns-focus]")) return;
  const active = document.activeElement;
  if (active && active !== document.body) return;
  // A region with its own keys (the player) takes focus itself.
  const manual = document.querySelector<HTMLElement>("[data-nav-manual]");
  if (manual) {
    last = null;
    manual.focus({ preventScroll: true });
    return;
  }
  const { at, offsets } = last;
  last = null;
  // A row or a grid that is still there keeps the focus, as it does for the arrow keys.
  focusNear((removal && placeOf(removal, offsets)) ?? at, removal?.parent.closest<HTMLElement>("[data-nav-group]"));
}

let installed = false;

/** Installs the key handling and focus recovery once, for the app's lifetime. */
export function initSpatialNav() {
  if (installed) return;
  installed = true;
  window.addEventListener("keydown", onArrowCapture, true);
  window.addEventListener("keydown", onArrow);
  window.addEventListener("keydown", onBack);
  document.addEventListener("focusin", (e) => {
    const el = e.target as HTMLElement;
    if (el === document.body) return;
    const at = pagePoint(el);
    last = { el, at, offsets: offsetsOf(el, at) };
    removal = null;
  });
  // Removing the focused element moves focus to <body> without a focus event on old engines.
  // Recovery waits a task, so libraries that put focus back themselves (Radix returning it
  // to a trigger after a menu or dialog closes) go first.
  let pending = false;
  new MutationObserver((changes) => {
    noteRemoval(changes);
    if (pending) return;
    pending = true;
    window.setTimeout(() => {
      pending = false;
      recover();
    }, 0);
  }).observe(document.body, { childList: true, subtree: true });
}
