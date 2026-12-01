import { createContext, useContext } from "react";

/**
 * Where floating layers (menus, tooltips, popovers, dialogs) render. Normally <body>; the
 * player provides its own root, because only the full-screen element is drawn in full screen.
 */
export const PortalContainer = createContext<HTMLElement | null>(null);

export function usePortalContainer(): HTMLElement | undefined {
  return useContext(PortalContainer) ?? undefined;
}
