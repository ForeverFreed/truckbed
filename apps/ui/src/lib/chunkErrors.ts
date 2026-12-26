import { i18n } from "@/i18n";

/**
 * Whether an error is a part of the app that couldn't be loaded. Pages and heavy pieces are files
 * of their own whose names change with every build, and the server only has its own build's: a
 * page open across a server update asks for files that are gone. Vite says so (`vite:preloadError`)
 * with the very error the failed `import()` rejects with.
 */
const seen = new WeakSet<Error>();

/** Starts listening; called before the first render. */
export function initChunkErrors() {
  window.addEventListener("vite:preloadError", (e) => seen.add(e.payload));
}

export const isChunkError = (e: unknown) => e instanceof Error && seen.has(e);

/**
 * Says in a toast that a part of the app couldn't be loaded, and offers Reload (DESIGN.md §9, part
 * of the shell missing). The toasts are such a part too: they load after the first paint.
 */
export function sayPartMissing() {
  import("@/components/Toast").then(
    ({ toast }) =>
      toast({
        title: i18n.t("states.outdatedTitle"),
        description: i18n.t("states.outdatedBody"),
        tone: "error",
        action: { label: i18n.t("common.reload"), onClick: () => window.location.reload() },
      }),
    () => undefined, // The toasts are missing too.
  );
}
