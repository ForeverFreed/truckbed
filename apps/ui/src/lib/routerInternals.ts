import { useContext } from "react";
import { UNSAFE_NavigationContext, type Navigator } from "react-router";

/**
 * The parts of React Router that aren't its public API, in one place. Checked against
 * react-router 8.5.3: re-check each one when upgrading.
 *
 * - `UNSAFE_NavigationContext` holds the navigator `useNavigate` and `<Link>` call `push` and
 *   `replace` on. The leave guard (`useLeaveGuard` in `./useBackToClose`) swaps those two
 *   methods to hold a navigation, because `useBlocker` needs a data router.
 * - `BrowserRouter` writes `{ usr, key, idx }` into `history.state`: `usr` is the `state` a
 *   navigation was given, `idx` numbers the app's entries from 0.
 */

/** The router's navigator, whose `push` and `replace` the leave guard swaps. */
export function useRouterNavigator(): Navigator {
  return useContext(UNSAFE_NavigationContext).navigator;
}

/** The `state` the current history entry was navigated to with, read from `history.state`. */
export function historyUserState(): unknown {
  const state: unknown = window.history.state;
  return typeof state === "object" && state !== null && "usr" in state ? state.usr : undefined;
}

/** The current entry's place in the app's history: 0 for the first page the app showed. */
export function historyIndex(): number {
  const state: unknown = window.history.state;
  return typeof state === "object" && state !== null && "idx" in state && typeof state.idx === "number" ? state.idx : 0;
}
