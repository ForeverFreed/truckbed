/**
 * Which page each history entry of this visit showed, so a link to the page above (the phone
 * top bar's back link) can go back to that entry when it's the one right behind, and the
 * page returns with its scroll position and focus (DESIGN.md §5.2). Nothing is known about
 * entries from before a reload; the link then opens the page afresh.
 */
const trail = new Map<number, string>();

/** React Router numbers its history entries in `history.state.idx`. */
const index = () => (window.history.state as { idx?: number } | null)?.idx ?? 0;

/** The current entry shows `path` (pathname and query). */
export function recordEntry(path: string) {
  trail.set(index(), path);
}

/** Whether this visit has a page to go back to. */
export const hasPreviousEntry = () => index() > 0;

/** Whether Back from here lands on `path`. */
export function isPreviousEntry(path: string): boolean {
  const i = index();
  return i > 0 && trail.get(i - 1) === path;
}
