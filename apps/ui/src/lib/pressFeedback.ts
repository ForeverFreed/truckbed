/**
 * Press feedback for touch (DESIGN.md §12.2): a finger on anything tappable shows a ripple
 * from where it landed, at once, whatever the tap then does. One layer laid over the pressed
 * control does it for every link, button, row and card, so components carry no markup or
 * styles for it (`.press-layer` in base.css). Mouse and keyboard keep hover and focus.
 *
 * While the last input was a finger, `<html>` carries `data-touch`: a tap focuses what it
 * lands on, and what a control shows on focus for keys and remotes (a card's Play button) has
 * to stay away from under the finger.
 */

/** What counts as tappable. A label counts when it is the target of a checkbox or radio. */
const TARGETS =
  'a[href], button, summary, [role="button"], [role="link"], [role="menuitem"], [role="menuitemradio"], [role="menuitemcheckbox"], [role="option"], [role="tab"], [role="switch"], [role="checkbox"], [role="radio"]';
const OFF = ':disabled, [aria-disabled="true"], [data-no-press]';

/**
 * How long a finger rests before the ripple shows. A touch that turns into a scroll is
 * cancelled within this, so scrolling a list doesn't flash the row under the finger; a tap
 * shorter than this shows its ripple when the finger lifts.
 */
const SHOW_DELAY_MS = 80;
/** The least time a ripple stays at full strength, so a quick tap is still seen. */
const HOLD_MS = 120;

function targetOf(node: EventTarget | null): HTMLElement | null {
  if (!(node instanceof Element)) return null;
  let el = node.closest<HTMLElement>(TARGETS);
  if (!el) {
    const label = node.closest("label");
    const control = label?.control;
    if (label && control instanceof HTMLInputElement && (control.type === "checkbox" || control.type === "radio")) el = control.disabled ? null : label;
  }
  return el && !el.matches(OFF) ? el : null;
}

type Box = { top: number; right: number; bottom: number; left: number };

/**
 * Where `el` can be seen: its box cut down to every scrolling ancestor's (a card half out of
 * its row, a menu item under the menu's edge), and whether it sits in something stuck to the
 * screen (a bar, a menu, a dialog) rather than in the scrolling page.
 */
function visiblePart(el: HTMLElement): { box: Box; pinned: boolean } {
  const r = el.getBoundingClientRect();
  const box = { top: r.top, right: r.right, bottom: r.bottom, left: r.left };
  let pinned = !el.closest("main");
  for (let p = el.parentElement; p && p !== document.body; p = p.parentElement) {
    const style = getComputedStyle(p);
    if (style.position === "fixed" || style.position === "sticky") pinned = true;
    if (style.overflowX === "visible" && style.overflowY === "visible") continue;
    const c = p.getBoundingClientRect();
    box.top = Math.max(box.top, c.top);
    box.right = Math.min(box.right, c.right);
    box.bottom = Math.min(box.bottom, c.bottom);
    box.left = Math.max(box.left, c.left);
  }
  return { box, pinned };
}

export function initPressFeedback() {
  const layer = document.createElement("div");
  layer.className = "press-layer";
  layer.setAttribute("aria-hidden", "true");
  const ink = document.createElement("span");
  ink.className = "press-ink";
  layer.append(ink);

  let pending: { target: HTMLElement; x: number; y: number; timer: number } | null = null;
  let shown: { target: HTMLElement; at: number } | null = null;
  let fade = 0;

  const show = () => {
    if (!pending) return;
    const { target, x, y } = pending;
    window.clearTimeout(pending.timer);
    pending = null;
    if (!target.isConnected) return;
    const r = target.getBoundingClientRect();
    const { box, pinned } = visiblePart(target);
    if (box.bottom <= box.top || box.right <= box.left) return;
    if (!layer.isConnected) document.body.append(layer);
    window.clearTimeout(fade);
    layer.removeAttribute("data-on");
    layer.toggleAttribute("data-pinned", pinned);
    layer.style.left = `${r.left}px`;
    layer.style.top = `${r.top}px`;
    layer.style.width = `${r.width}px`;
    layer.style.height = `${r.height}px`;
    layer.style.borderRadius = getComputedStyle(target).borderRadius;
    layer.style.clipPath = `inset(${box.top - r.top}px ${r.right - box.right}px ${r.bottom - box.bottom}px ${box.left - r.left}px)`;
    // The ink grows from the finger until it covers the control's farthest corner.
    const reach = Math.hypot(Math.max(x - r.left, r.right - x), Math.max(y - r.top, r.bottom - y));
    ink.style.left = `${x - r.left}px`;
    ink.style.top = `${y - r.top}px`;
    ink.style.width = `${reach * 2}px`;
    ink.style.height = `${reach * 2}px`;
    // The starting state has to be laid out before the grown one, or nothing animates.
    void layer.offsetWidth;
    layer.setAttribute("data-on", "");
    shown = { target, at: performance.now() };
  };

  const hide = (now = false) => {
    if (pending) window.clearTimeout(pending.timer);
    pending = null;
    if (!shown) return;
    const wait = now ? 0 : Math.max(0, HOLD_MS - (performance.now() - shown.at));
    shown = null;
    window.clearTimeout(fade);
    fade = window.setTimeout(() => layer.removeAttribute("data-on"), wait);
  };

  // In the capture phase: the mark is there before the tap moves the focus.
  const root = document.documentElement;
  document.addEventListener("pointerdown", (e) => root.toggleAttribute("data-touch", e.pointerType === "touch"), { passive: true, capture: true });
  document.addEventListener("keydown", () => root.removeAttribute("data-touch"), { passive: true, capture: true });

  document.addEventListener(
    "pointerdown",
    (e) => {
      if (e.pointerType === "mouse" || !e.isPrimary) return;
      hide(true);
      const target = targetOf(e.target);
      if (!target) return;
      pending = { target, x: e.clientX, y: e.clientY, timer: window.setTimeout(show, SHOW_DELAY_MS) };
    },
    { passive: true },
  );
  document.addEventListener("pointerup", () => {
    show();
    hide();
  });
  // The browser took the touch over (a scroll, a pinch), or the page moved under the layer.
  document.addEventListener("pointercancel", () => hide(true));
  window.addEventListener("scroll", () => hide(true), { passive: true, capture: true });
}
