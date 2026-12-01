import { usePreferences } from "@/api/queries";

/**
 * Whether single-key shortcuts (`W`, ...) are on. Users of voice control or screen readers
 * can turn them off (DESIGN.md §10, WCAG 2.1.4); modified keys (Ctrl+K) always work.
 */
export function useShortcutsEnabled(): boolean {
  return usePreferences().data?.keyboardShortcuts !== false;
}

/** The event came from somewhere text is typed. */
export function isTyping(target: EventTarget | null): boolean {
  const el = target as HTMLElement | null;
  return Boolean(el && (el.isContentEditable || /^(INPUT|TEXTAREA|SELECT)$/.test(el.tagName)));
}
