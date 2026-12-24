/**
 * The page's live region for what has no place of its own to be read from (DESIGN.md §13): a
 * selection's count, a button at work, an error at the field you are in. It is there, empty, from
 * the start: a region that arrives together with its text often isn't read out. Outside #root, and
 * with an explicit `aria-live`, so an open dialog doesn't hide it with the rest of the page.
 */
let region: HTMLElement | null = null;

/** Puts the region on the page, once, for the app's lifetime. */
export function initAnnouncer() {
  if (region) return;
  region = document.createElement("div");
  region.className = "visually-hidden";
  region.setAttribute("aria-live", "polite");
  region.setAttribute("data-announcer", "");
  // Not after the page's last line, where it would make the page a pixel taller than the window.
  region.style.top = "0";
  document.body.append(region);
}

/** Reads `text` out once nothing else is being said. Returns the way to take it back. */
export function announce(text: string): () => void {
  if (region) region.textContent = text;
  return () => {
    if (region?.textContent === text) region.textContent = "";
  };
}
