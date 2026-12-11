import { createContext, useEffect, useSyncExternalStore } from "react";
import { i18n } from "@/i18n";

/**
 * The current page's title (document title), breadcrumb and phone back link (top bar,
 * DESIGN.md §5.1). Pages set them through `Page`, `usePageTitle` or `usePageBack`.
 */
export type Crumb = { label: string; to: string };

/** Inside a `Page`, which names the page itself: a state shown there leaves the title alone. */
export const InPage = createContext(false);

let current: { title: string; crumbs: Crumb[] } = { title: "", crumbs: [] };
/** Where the phone top bar's back link leads: a page, or `history` for the page the viewer came from. */
export type PageParent = Crumb | "history";

/** The page above the current one, for pages that show no breadcrumb (the settings areas). */
let back: PageParent | null = null;
const listeners = new Set<() => void>();
/** The server's name, for the browser tab (`@/lib/branding`); `null` until it is known. */
let site: string | null = null;

const subscribe = (l: () => void) => {
  listeners.add(l);
  return () => listeners.delete(l);
};

function set(next: typeof current) {
  current = next;
  document.title = next.title ? (site ? i18n.t("app.pageTitle", { page: next.title, server: site }) : next.title) : (site ?? i18n.t("app.name"));
  listeners.forEach((l) => l());
}

/** Names the server in the browser tab's title ("Home · Media at home"). */
export function setSiteName(name: string | null) {
  if (name === site) return;
  site = name;
  set(current);
}

/**
 * `restore`: put the previous title back on unmount, for a view shown over a page that stays
 * mounted (settings search results over the hidden settings page).
 */
export function usePageTitle(title: string, crumbs: Crumb[] = [], { restore = false }: { restore?: boolean } = {}) {
  const key = JSON.stringify(crumbs);
  useEffect(() => {
    const prev = current;
    const mine = { title, crumbs: JSON.parse(key) as Crumb[] };
    set(mine);
    return () => {
      if (restore && current === mine) set(prev);
    };
  }, [title, key, restore]);
}

/**
 * The page above this one, where the page has no breadcrumb to say so: the phone top bar
 * shows it as its back link. `history`: the page has no fixed place (a movie is reached from
 * Home, a library or Search), so the link goes back. `null` sets none; it clears when the
 * caller unmounts.
 */
export function usePageBack(target: PageParent | null) {
  const history = target === "history";
  const to = history ? undefined : target?.to;
  const label = history ? undefined : target?.label;
  useEffect(() => {
    if (!history && (!to || !label)) return;
    const mine: PageParent = history ? "history" : { to: to!, label: label! };
    back = mine;
    listeners.forEach((l) => l());
    return () => {
      if (back !== mine) return;
      back = null;
      listeners.forEach((l) => l());
    };
  }, [history, to, label]);
}

export function useCurrentPage() {
  return useSyncExternalStore(subscribe, () => current);
}

/** Where the phone top bar's back link leads: the page set with `usePageBack`, else the last crumb. */
export function usePageParent(): PageParent | null {
  const page = useSyncExternalStore(subscribe, () => current);
  const above = useSyncExternalStore(subscribe, () => back);
  return above ?? page.crumbs[page.crumbs.length - 1] ?? null;
}
