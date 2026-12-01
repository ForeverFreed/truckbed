import { useEffect, useSyncExternalStore } from "react";
import { i18n } from "@/i18n";

/**
 * The current page's title (document title) and breadcrumb (top bar, DESIGN.md §5.1). Pages
 * set them through `Page` or `usePageTitle`.
 */
export type Crumb = { label: string; to: string };

let current: { title: string; crumbs: Crumb[] } = { title: "", crumbs: [] };
const listeners = new Set<() => void>();

function set(next: typeof current) {
  current = next;
  document.title = next.title ? `${next.title} · ${i18n.t("app.name")}` : i18n.t("app.name");
  listeners.forEach((l) => l());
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

export function useCurrentPage() {
  return useSyncExternalStore(
    (l) => {
      listeners.add(l);
      return () => listeners.delete(l);
    },
    () => current,
  );
}
