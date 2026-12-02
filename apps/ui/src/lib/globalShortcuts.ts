import { useEffect, useSyncExternalStore } from "react";
import { useNavigate } from "react-router";
import { isTyping, useShortcutsEnabled } from "./shortcuts";

/**
 * Global keyboard shortcuts (DESIGN.md §10) and the two overlays they open: the command
 * palette (`Ctrl/⌘+K`) and the shortcut cheat sheet (`?`). This file is in the initial bundle,
 * so it stays tiny; the overlays themselves are lazy chunks the shell mounts while open.
 */

export type GlobalOverlay = "palette" | "shortcuts" | null;

let overlay: GlobalOverlay = null;
const listeners = new Set<() => void>();

export function openOverlay(next: GlobalOverlay) {
  if (overlay === next) return;
  overlay = next;
  for (const l of listeners) l();
}

export function useGlobalOverlay(): GlobalOverlay {
  return useSyncExternalStore(
    (l) => {
      listeners.add(l);
      return () => listeners.delete(l);
    },
    () => overlay,
  );
}

/** Apple keyboards say ⌘ where everyone else says Ctrl. */
export const isMac = /Mac|iPhone|iPad/.test(navigator.platform || navigator.userAgent);
export const paletteKey = isMac ? "⌘K" : "Ctrl+K";

/** A second key of a `G then …` sequence must follow within this long. */
const SEQUENCE_MS = 1500;

/** `G then …` destinations. */
export const GO_KEYS: Record<string, string> = { h: "/", l: "/libraries", s: "/settings" };

/** Something modal (a dialog, menu or the palette) has focus: its keys are its own. */
const inOverlay = (target: EventTarget | null) =>
  Boolean((target as HTMLElement | null)?.closest?.('[role="dialog"], [role="alertdialog"], [role="menu"], [role="listbox"]'));

/**
 * Focus the current page's own search field (a library's filter, the settings search), or go
 * to the Search page. Fields opt in with `data-page-search`.
 */
function focusSearch(navigate: (to: string) => void) {
  const field = document.querySelector<HTMLInputElement>("[data-page-search]");
  if (field && field.offsetParent !== null) {
    field.focus();
    field.select();
  } else navigate("/search");
}

/**
 * Installs the global shortcuts for the signed-in app shell. `Ctrl/⌘+K` always works;
 * single-key ones (`/`, `?`, `G then H/L/S`) follow the user's shortcut preference and never
 * fire while typing or inside an open dialog or menu (§10).
 */
export function useGlobalShortcuts() {
  const navigate = useNavigate();
  const singleKeys = useShortcutsEnabled();

  useEffect(() => {
    let pendingG = 0;
    const onKey = (e: KeyboardEvent) => {
      if (e.defaultPrevented) return;
      if ((e.ctrlKey || e.metaKey) && !e.altKey && !e.shiftKey && e.key.toLowerCase() === "k") {
        e.preventDefault();
        openOverlay(overlay === "palette" ? null : "palette");
        return;
      }
      if (!singleKeys || e.ctrlKey || e.metaKey || e.altKey) return;
      if (isTyping(e.target) || inOverlay(e.target) || overlay) return;
      const key = e.key.toLowerCase();
      if (pendingG && performance.now() - pendingG < SEQUENCE_MS) {
        pendingG = 0;
        const to = GO_KEYS[key];
        if (to) {
          e.preventDefault();
          void navigate(to);
        }
        return;
      }
      pendingG = 0;
      if (e.key === "/") {
        e.preventDefault();
        focusSearch((to) => void navigate(to));
      } else if (e.key === "?") {
        e.preventDefault();
        openOverlay("shortcuts");
      } else if (key === "g" && !e.shiftKey) {
        pendingG = performance.now();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [navigate, singleKeys]);
}
