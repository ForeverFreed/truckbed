import { useLayoutEffect, useRef } from "react";

/**
 * Nothing moves under a press (DESIGN.md §6.5). What a field shows or clears because it lost the
 * focus moves the page. When a press took the focus, that has to wait until the press is over:
 * otherwise the button goes out from under the pointer between down and up, and gets no click.
 *
 * A press is followed by its pointer events and by its mouse events, because either can be the
 * only ones around the focus change. A tap moves the focus at the mouse events that come after its
 * pointer has gone up. A press on a disabled control, or on one that opens a menu, has no mouse
 * events. The browser delivers the click together with the release, so it is over by the next frame.
 */
let down = false;
/** The frame that ends the press, once it is released. */
let ending = 0;
const waiting = new Set<() => void>();

function press() {
  cancelAnimationFrame(ending);
  ending = 0;
  down = true;
}

function release(e: MouseEvent) {
  if (!down || ending || e.buttons) return;
  ending = requestAnimationFrame(() => {
    ending = 0;
    down = false;
    const due = Array.from(waiting);
    waiting.clear();
    for (const run of due) run();
  });
}

const early = { capture: true, passive: true };
for (const type of ["pointerdown", "mousedown"] as const) window.addEventListener(type, press, early);
// The page isn't told of every release (a menu of the system's takes it): then the pointer moves
// again with no button down. A press that the browser turns into a drag or a scroll is canceled.
for (const type of ["pointerup", "mouseup", "pointercancel", "pointermove"] as const) window.addEventListener(type, release, early);

/** Runs `run` now, or, while something is being pressed, right after that press and its click. */
export function afterPress(run: () => void) {
  if (down) waiting.add(run);
  else run();
}

/**
 * `run` for a field's `onBlur`, through `afterPress`. It is the last render's: the click may have
 * changed what there is to say about the field (Discard, Reset to default).
 */
export function useAfterPress<Args extends unknown[]>(run: (...args: Args) => void): (...args: Args) => void {
  const latest = useRef(run);
  useLayoutEffect(() => {
    latest.current = run;
  });
  return (...args) => afterPress(() => latest.current(...args));
}
