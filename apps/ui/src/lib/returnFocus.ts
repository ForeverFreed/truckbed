import { focusNear, pagePoint, type PagePoint } from "./spatialNav";

/**
 * Where focus goes when a dialog closes (DESIGN.md §6.7, §12.4): back to what had it before. Our
 * dialogs open from state, not from a Radix trigger, so Radix has nothing to return focus to, and
 * a field with `autoFocus` has taken it before Radix could say that the dialog opened. So the
 * last element to have focus is noted all the time, one for the page and one for each dialog.
 */
const DIALOG = '[role="dialog"], [role="alertdialog"]';
/** Gone by the time a dialog opened from one closes: the control it belongs to counts instead. */
const MENU = '[role="menu"], [role="listbox"]';

/** The last element to have focus in each dialog, and on the page (`null`); the latest is last. */
const trail = new Map<Element | null, { el: HTMLElement; at: PagePoint }>();

function note(el: EventTarget | null) {
  if (!(el instanceof HTMLElement) || el === document.body) return;
  const menu = el.closest(MENU);
  if (menu) {
    // A menu is labeled by its trigger, which a pointer opens without focusing it. A card's ⋯
    // isn't a tab stop: its menu hands focus to the card itself (`Menu`'s `focusOnClose`).
    const trigger = document.getElementById(menu.getAttribute("aria-labelledby") ?? "");
    if (trigger && trigger.tabIndex >= 0) note(trigger);
    return;
  }
  const dialog = el.closest(DIALOG);
  trail.delete(dialog);
  trail.set(dialog, { el, at: pagePoint(el) });
}

note(document.activeElement);
document.addEventListener("focusin", (e) => note(e.target));

/**
 * Focuses what last had focus outside the dialog that closed, in the dialog below or on the page,
 * or the neighbor of an element that is gone. When nothing on the page ever had focus, the page
 * itself gets it.
 */
function returnFocus(e: Event) {
  e.preventDefault();
  for (const dialog of trail.keys()) if (dialog === e.target || dialog?.isConnected === false) trail.delete(dialog);
  const last = Array.from(trail.values()).pop();
  const main = document.getElementById("main");
  const to = last ? last.el : main;
  if (last && !last.el.isConnected) focusNear(last.at);
  // The page itself is on screen wherever it is scrolled to.
  else to?.focus({ preventScroll: to === main });
}

/** For a Radix dialog's `Content`. The attribute tells focus recovery that the dialog sees to it. */
export const returnsFocus = { onCloseAutoFocus: returnFocus, "data-returns-focus": "" };
