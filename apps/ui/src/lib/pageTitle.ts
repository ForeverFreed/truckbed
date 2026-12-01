import { useEffect, useSyncExternalStore } from "react";
import { i18n } from "@/i18n";

/**
 * The current page's title (document title) and breadcrumb (top bar, DESIGN.md §5.1). Pages
 * set them through `Page` or `usePageTitle`.
 */
export type Crumb = { label: string; to: string };

let current: { title: string; crumbs: Crumb[] } = { title: "", crumbs: [] };
const listeners = new Set<() => void>();

export function usePageTitle(title: string, crumbs: Crumb[] = []) {
  const key = JSON.stringify(crumbs);
  useEffect(() => {
    current = { title, crumbs: JSON.parse(key) as Crumb[] };
    document.title = title ? `${title} · ${i18n.t("app.name")}` : i18n.t("app.name");
    listeners.forEach((l) => l());
  }, [title, key]);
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
