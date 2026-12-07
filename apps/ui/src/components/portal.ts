import { createContext, useContext } from "react";

/**
 * Where floating layers (menus, tooltips, popovers, dialogs) render. Normally <body>; the
 * player provides its own root, because only the full-screen element is drawn in full screen.
 */
export const PortalContainer = createContext<HTMLElement | null>(null);

export function usePortalContainer(): HTMLElement | undefined {
  return useContext(PortalContainer) ?? undefined;
}

/**
 * Whether a component renders inside a dialog. A layer it opens (a select's list) has to sit
 * above the dialog, not at the dropdown level below the dialog's scrim (DESIGN.md §4.8).
 */
export const InDialog = createContext(false);
