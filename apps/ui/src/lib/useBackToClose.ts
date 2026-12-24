import { useEffect, useEffectEvent, useRef, useState } from "react";
import { useLocation, useNavigate, type Location, type NavigateOptions, type Navigator, type To } from "react-router";
import { historyUserState, useRouterNavigator } from "./routerInternals";

/** The overlay or guard entry the current history entry is, if it is one. */
const currentOverlay = (): number | undefined => {
  const state = historyUserState();
  return typeof state === "object" && state !== null && "overlay" in state && typeof state.overlay === "number" ? state.overlay : undefined;
};

let counter = 0;

/**
 * The id for a new overlay or guard entry: higher than any before it, and than the entry it goes
 * on top of. History entries outlive a reload and this counter doesn't, so the current entry can
 * still carry the id of an overlay that was open before one.
 */
const nextOverlay = () => (counter = Math.max(counter, currentOverlay() ?? 0) + 1);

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
  // Effect Events: the location is read when the entry is pushed, so the effect only reacts to open/close.
  const pushEntry = useEffectEvent((mine: number) => {
    const { to, options } = overlayEntry(location, mine);
    void navigate(to, options);
  });
  const back = useEffectEvent(() => void navigate(-1));
  const close = useEffectEvent(onClose);

  useEffect(() => {
    if (!open) return;
    const mine = nextOverlay();
    id.current = mine;
    pushEntry(mine);
    const onPop = () => {
      // Moved off our entry: close. An overlay opened on top of this one has a higher id;
      // popping its entry lands back on ours, which keeps this one open.
      const now = currentOverlay();
      if (now === undefined || now < mine) {
        id.current = 0;
        close();
      }
    };
    window.addEventListener("popstate", onPop);
    return () => {
      window.removeEventListener("popstate", onPop);
      // Closed by the UI: drop our entry if it's still the current one.
      if (id.current === mine && currentOverlay() === mine) back();
      id.current = 0;
    };
  }, [open]);
}

/** A history entry for the same URL as `location`, query included (a bare "." would drop it), marked as `overlay`'s. */
function overlayEntry(location: Location, overlay: number): { to: To; options: NavigateOptions } {
  return {
    to: { pathname: location.pathname, search: location.search, hash: location.hash },
    options: { state: { ...(location.state as object | null), overlay }, preventScrollReset: true },
  };
}

type Go = Navigator["push"];

const pathOf = (to: To) => (typeof to === "string" ? new URL(to, window.location.href).pathname : (to.pathname ?? window.location.pathname));

/**
 * Route in-app navigations to another page through `onLeave` (which may run them later).
 * Same-page navigations (search params, overlay entries) pass straight through. Returns the
 * undo. A module function: it mutates the router's navigator, which a component mustn't.
 */
function interceptNavigation(nav: Navigator, onLeave: (go: () => void) => void) {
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
  const navigator = useRouterNavigator();
  const location = useLocation();
  const navigate = useNavigate();
  const [pending, setPending] = useState<{ go: () => void } | null>(null);
  const [armed, setArmed] = useState(0);
  /** The guard entry's id. */
  const guard = useRef(0);
  // Effect Events: the location is read when the guard entry is pushed (on arming).
  /** Pushes the guard entry; returns the key of the entry below it. */
  const pushEntry = useEffectEvent((mine: number) => {
    const { to, options } = overlayEntry(location, mine);
    void navigate(to, options);
    return location.key;
  });
  const back = useEffectEvent(() => void navigate(-1));
  // Back went past the guard entry: ask, and leaving goes back once more.
  const askBeforeBack = useEffectEvent(() => setPending({ go: () => void navigate(-1) }));

  useEffect(() => {
    if (!active) return;
    return interceptNavigation(navigator, (go) => setPending({ go }));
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

  // Re-armed by `stay`.
  useEffect(() => {
    if (!active) return;
    const mine = nextOverlay();
    guard.current = mine;
    let left = false;
    const below = pushEntry(mine);
    const onPop = () => {
      const now = currentOverlay();
      if (now === undefined || now < mine) {
        left = true;
        askBeforeBack();
      }
    };
    window.addEventListener("popstate", onPop);
    return () => {
      window.removeEventListener("popstate", onPop);
      if (!left && currentOverlay() === mine) {
        // Dropping the guard entry is a Back to the entry below: keep the scroll where it is
        // (the shell restores the position saved for that entry, AppShell's scroll restoration).
        sessionStorage.setItem(`scroll:${below}`, String(window.scrollY));
        back();
      }
    };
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
      if (pending && (currentOverlay() ?? 0) < guard.current) setArmed((a) => a + 1);
      setPending(null);
    },
  };
}
