import { useEffect, useRef } from "react";
import { useLocation, useNavigate } from "react-router";

let counter = 0;

type OverlayState = { usr?: { overlay?: number } } | null;
const currentOverlay = () => (window.history.state as OverlayState)?.usr?.overlay;

/**
 * Browser Back closes the topmost overlay before it leaves the page (DESIGN.md §5.2). While
 * `open`, a history entry for the same URL is pushed; going back pops it and calls `onClose`.
 * Closing another way (Esc, a button) removes that entry again.
 *
 * Back is detected with `popstate`, which fires only for Back/Forward (never for our own
 * push), so it can't be missed however quickly it follows the open.
 */
export function useBackToClose(open: boolean, onClose: () => void) {
  const location = useLocation();
  const navigate = useNavigate();
  const id = useRef(0);
  const closeRef = useRef(onClose);
  useEffect(() => {
    closeRef.current = onClose;
  });

  useEffect(() => {
    if (!open) return;
    const mine = ++counter;
    id.current = mine;
    void navigate(".", { state: { ...(location.state as object | null), overlay: mine }, preventScrollReset: true });
    const onPop = () => {
      // Moved off our entry: close. An overlay opened on top of this one has a higher id;
      // popping its entry lands back on ours, which keeps this one open.
      const now = currentOverlay();
      if (now === undefined || now < mine) {
        id.current = 0;
        closeRef.current();
      }
    };
    window.addEventListener("popstate", onPop);
    return () => {
      window.removeEventListener("popstate", onPop);
      // Closed by the UI: drop our entry if it's still the current one.
      if (id.current === mine && currentOverlay() === mine) void navigate(-1);
      id.current = 0;
    };
    // Only reacts to open/close; `location.state` is read at that moment.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [open]);
}
