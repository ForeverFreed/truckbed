import { createContext, useSyncExternalStore } from "react";

/**
 * Multi-select (DESIGN.md §10): which items of a list are selected. A small external store, so
 * selecting one card re-renders that card and the bulk bar, not the whole grid (§16). A list
 * provides one through `SelectionContext`; cards outside such a list can't be selected.
 * Selection mode is simply "something is selected".
 */
export type Selection = {
  has(id: number): boolean;
  readonly size: number;
  ids(): number[];
  /** Select or unselect one item; `index` (its position in the list) anchors Shift ranges. */
  toggle(id: number, index?: number): void;
  /** Select everything from the anchor to `index`, given the ids at each position. */
  extend(index: number, idAt: (i: number) => number | undefined): void;
  /** Replace the selection (select all; keep only what failed). */
  set(ids: Iterable<number>): void;
  clear(): void;
  subscribe: (listener: () => void) => () => void;
};

export function createSelection(): Selection {
  let selected = new Set<number>();
  let anchor: number | null = null;
  const listeners = new Set<() => void>();
  const changed = (next: Set<number>) => {
    selected = next;
    for (const l of listeners) l();
  };
  return {
    has: (id) => selected.has(id),
    get size() {
      return selected.size;
    },
    ids: () => [...selected],
    toggle(id, index) {
      const next = new Set(selected);
      if (next.has(id)) next.delete(id);
      else next.add(id);
      if (index !== undefined) anchor = index;
      changed(next);
    },
    extend(index, idAt) {
      const from = anchor ?? index;
      const next = new Set(selected);
      for (let i = Math.min(from, index); i <= Math.max(from, index); i++) {
        const id = idAt(i);
        if (id !== undefined) next.add(id);
      }
      anchor = index;
      changed(next);
    },
    set(ids) {
      changed(new Set(ids));
    },
    clear() {
      anchor = null;
      if (selected.size) changed(new Set());
    },
    subscribe(listener) {
      listeners.add(listener);
      return () => listeners.delete(listener);
    },
  };
}

/** A selectable list: its selection, and the item id at each position (for Shift ranges). */
export const SelectionContext = createContext<{ selection: Selection; idAt: (index: number) => number | undefined } | null>(null);

const noop = () => () => {};

/** How many items are selected (0: not in selection mode). */
export function useSelectedCount(sel: Selection | null): number {
  return useSyncExternalStore(sel ? sel.subscribe : noop, () => sel?.size ?? 0);
}

/** Whether the list is in selection mode (changes only on entering and leaving it). */
export function useSelecting(sel: Selection | null): boolean {
  return useSyncExternalStore(sel ? sel.subscribe : noop, () => (sel?.size ?? 0) > 0);
}

/** Whether this one item is selected. */
export function useIsSelected(sel: Selection | null, id: number): boolean {
  return useSyncExternalStore(sel ? sel.subscribe : noop, () => sel?.has(id) ?? false);
}
