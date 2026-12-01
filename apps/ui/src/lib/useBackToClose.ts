import { useEffect, useRef } from "react";
import { useLocation, useNavigate } from "react-router";

let counter = 0;

/**
 * Browser Back closes the topmost overlay before it leaves the page (DESIGN.md §5.2). While
 * `open`, a history entry for the same URL is pushed; going back pops it and calls `onClose`.
 * Closing another way (Esc, a button) removes that entry again.
 */
export function useBackToClose(open: boolean, onClose: () => void) {
  const location = useLocation();
  const navigate = useNavigate();
  const id = useRef(0);
  /** Our entry has become the current one at least once (the push has landed). */
  const seen = useRef(false);
  const closeRef = useRef(onClose);
  useEffect(() => {
    closeRef.current = onClose;
  });

  useEffect(() => {
    if (open && id.current === 0) {
      id.current = ++counter;
      seen.current = false;
      void navigate(".", { state: { ...(location.state as object | null), overlay: id.current }, preventScrollReset: true });
    } else if (!open && id.current !== 0) {
      // Closed by the UI: drop our entry if it's still the current one.
      const usr = (window.history.state as { usr?: { overlay?: number } } | null)?.usr;
      if (usr?.overlay === id.current) void navigate(-1);
      id.current = 0;
    }
    // Only reacts to open/close; `location.state` is read at that moment.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [open]);

  useEffect(() => {
    if (!open || id.current === 0) return;
    const current = (location.state as { overlay?: number } | null)?.overlay;
    if (current === id.current) {
      seen.current = true;
      return;
    }
    // Our entry was popped (Back) or replaced by a navigation: close.
    if (seen.current) {
      id.current = 0;
      seen.current = false;
      closeRef.current();
    }
  }, [open, location]);
}
