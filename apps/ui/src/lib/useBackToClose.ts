import { useContext, useEffect, useRef, useState } from "react";
import { UNSAFE_NavigationContext, useLocation, useNavigate } from "react-router";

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
    // The same URL, query included (a bare "." would drop it).
    void navigate(
      { pathname: location.pathname, search: location.search, hash: location.hash },
      { state: { ...(location.state as object | null), overlay: mine }, preventScrollReset: true },
    );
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

type Go = (to: unknown, state?: unknown, opts?: unknown) => void;
type PatchableNavigator = { push: Go; replace: Go };

const pathOf = (to: unknown) =>
  typeof to === "string" ? new URL(to, window.location.href).pathname : ((to as { pathname?: string }).pathname ?? window.location.pathname);

/**
 * Route in-app navigations to another page through `onLeave` (which may run them later).
 * Same-page navigations (search params, overlay entries) pass straight through. Returns the
 * undo. A module function: it mutates the router's navigator, which a component mustn't.
 */
function interceptNavigation(nav: PatchableNavigator, onLeave: (go: () => void) => void) {
  const { push, replace } = nav;
  const wrap =
    (original: Go): Go =>
    (to, state, opts) => {
      if (pathOf(to) === window.location.pathname) return original.call(nav, to, state, opts);
      onLeave(() => {
        nav.push = push;
        nav.replace = replace;
        // Leaving from our guard entry: take its place rather than stack on it.
        (original === push && currentOverlay() !== undefined ? replace : original).call(nav, to, state, opts);
      });
    };
  nav.push = wrap(push);
  nav.replace = wrap(replace);
  return () => {
    nav.push = push;
    nav.replace = replace;
  };
}

/**
 * Unsaved changes + navigation away → confirm (DESIGN.md §6.5), without a data router (whose
 * `useBlocker` would cost ~18 KB gzip of initial JS). While `active`:
 * - in-app navigation to another page is held, and `pending` is set until `proceed`/`stay`;
 * - browser Back first lands on a same-URL guard entry (as overlays do, above), which also
 *   asks; `stay` puts the guard entry back.
 * Closing or reloading the tab is covered by `beforeunload`.
 */
export function useLeaveGuard(active: boolean) {
  const { navigator } = useContext(UNSAFE_NavigationContext);
  const location = useLocation();
  const navigate = useNavigate();
  const [pending, setPending] = useState<{ go: () => void } | null>(null);
  const [armed, setArmed] = useState(0);

  useEffect(() => {
    if (!active) return;
    return interceptNavigation(navigator as unknown as PatchableNavigator, (go) => setPending({ go }));
  }, [active, navigator]);

  useEffect(() => {
    if (!active) return;
    const onUnload = (e: BeforeUnloadEvent) => {
      e.preventDefault();
      e.returnValue = "";
    };
    window.addEventListener("beforeunload", onUnload);
    return () => window.removeEventListener("beforeunload", onUnload);
  }, [active]);

  useEffect(() => {
    if (!active) return;
    const mine = ++counter;
    const below = location.key;
    let left = false;
    // The same URL, query included (a bare "." would drop it).
    void navigate(
      { pathname: location.pathname, search: location.search, hash: location.hash },
      { state: { ...(location.state as object | null), overlay: mine }, preventScrollReset: true },
    );
    const onPop = () => {
      const now = currentOverlay();
      if (now === undefined || now < mine) {
        left = true;
        setPending({ go: () => void navigate(-1) });
      }
    };
    window.addEventListener("popstate", onPop);
    return () => {
      window.removeEventListener("popstate", onPop);
      if (!left && currentOverlay() === mine) {
        // Dropping the guard entry is a Back to the entry below: keep the scroll where it is
        // (the shell restores the position saved for that entry, AppShell's scroll restoration).
        sessionStorage.setItem(`scroll:${below}`, String(window.scrollY));
        void navigate(-1);
      }
    };
    // Re-armed by `stay`; `location` is read at that moment.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [active, armed]);

  return {
    pending: pending !== null,
    proceed: () => {
      const p = pending;
      setPending(null);
      p?.go();
    },
    stay: () => {
      // After a Back the guard entry is gone: put it back.
      if (pending && currentOverlay() === undefined) setArmed((a) => a + 1);
      setPending(null);
    },
  };
}
