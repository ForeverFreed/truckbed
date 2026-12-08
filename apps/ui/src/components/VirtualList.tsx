import { defaultRangeExtractor, useWindowVirtualizer, type Range } from "@tanstack/react-virtual";
import { GripVertical } from "lucide-react";
import { useLayoutEffect, useRef, useState, type PointerEvent, type ReactNode } from "react";
import { cx } from "@/lib/cx";
import { Icon } from "./Icon";
import s from "./VirtualList.module.css";

/** A pointer this close to the top or bottom of the window scrolls it while dragging. */
const EDGE = 96;

/** What a row gets to draw: its drag handle (when the list reorders) and whether it's being dragged. */
export type RowDrag = { handle: ReactNode; dragging: boolean };

/** `items` with the one at `from` moved to `to`. */
export function moved<T>(items: readonly T[], from: number, to: number): T[] {
  const next = [...items];
  const [item] = next.splice(from, 1);
  if (item !== undefined) next.splice(to, 0, item);
  return next;
}

/**
 * A long list of rows, virtualized against the window (DESIGN.md §6.4, §16: only the rows near
 * the viewport are in the page), and optionally reordered by dragging (DESIGN.md §6.4,
 * reordering). Each row is measured, so rows may differ in height and grow in 10-foot mode.
 *
 * With `onMove`, every row gets a drag handle: pointer events (mouse, pen, touch), so it works
 * on Chromium 85 and needs no drag-and-drop API. Dragging near the window's top or bottom
 * scrolls it. The handle is for pointers only; the keyboard and remote way to move a row (move
 * up, move down) belongs in the row's own menu, which the caller draws. Playlists use it;
 * collections (planned) are to use it the same way.
 */
export function VirtualList<T>({
  items,
  keyOf,
  estimateSize,
  renderRow,
  onMove,
  handleLabel,
  label,
}: {
  items: readonly T[];
  keyOf: (item: T) => string | number;
  /** A row's height before it's measured, in CSS px. */
  estimateSize: number;
  renderRow: (item: T, index: number, drag: RowDrag | null) => ReactNode;
  /** Makes the list reorderable: the row dragged from `from` was dropped at `to`. */
  onMove?: (from: number, to: number) => void;
  /** The drag handle's tooltip for a row. */
  handleLabel?: (item: T) => string;
  label: string;
}) {
  // TanStack Virtual hands back a mutable instance: opt out of the React Compiler's
  // memoization so rows re-render on scroll.
  "use no memo";
  const listRef = useRef<HTMLOListElement>(null);
  const [offsetTop, setOffsetTop] = useState(0);
  const [drag, setDrag] = useState<{ from: number; to: number; dy: number } | null>(null);
  /** The pointer's side of a drag: where it started and is now, and the edge-scroll loop. */
  const pointer = useRef<{ from: number; startY: number; startScroll: number; clientY: number; frame: number } | null>(null);
  /** The dragged row stays rendered while the list scrolls away from it. */
  const pinned = useRef<number | null>(null);

  useLayoutEffect(() => {
    const el = listRef.current;
    if (!el) return;
    const measure = () => setOffsetTop(el.getBoundingClientRect().top + window.scrollY);
    measure();
    const ro = new ResizeObserver(measure);
    ro.observe(document.body);
    return () => ro.disconnect();
  }, []);

  const virtualizer = useWindowVirtualizer({
    count: items.length,
    estimateSize: () => estimateSize,
    overscan: 6,
    scrollMargin: offsetTop,
    getItemKey: (index) => keyOf(items[index]!),
    rangeExtractor: (range: Range) => {
      const list = defaultRangeExtractor(range);
      const keep = pinned.current;
      return keep === null || list.includes(keep) ? list : [...list, keep].sort((a, b) => a - b);
    },
  });

  /** Where the row dragged from `from` would land, `dy` px from where it started. */
  const targetFor = (from: number, dy: number) => {
    const rows = virtualizer.measurementsCache;
    const row = rows[from];
    if (!row) return from;
    const centre = row.start + row.size / 2 + dy;
    let to = from;
    if (dy > 0) while (to + 1 < rows.length && rows[to + 1]!.start < centre) to += 1;
    else while (to > 0 && rows[to - 1]!.end > centre) to -= 1;
    return to;
  };

  const follow = () => {
    const p = pointer.current;
    if (!p) return;
    const dy = p.clientY - p.startY + window.scrollY - p.startScroll;
    setDrag({ from: p.from, to: targetFor(p.from, dy), dy });
  };

  const finish = (drop: boolean) => {
    const p = pointer.current;
    if (!p) return;
    cancelAnimationFrame(p.frame);
    pointer.current = null;
    pinned.current = null;
    const to = targetFor(p.from, p.clientY - p.startY + window.scrollY - p.startScroll);
    setDrag(null);
    if (drop && to !== p.from) onMove?.(p.from, to);
  };

  const startDrag = (index: number, e: PointerEvent<HTMLElement>) => {
    if (!onMove || e.button !== 0) return;
    e.preventDefault();
    e.currentTarget.setPointerCapture(e.pointerId);
    pinned.current = index;
    const p = { from: index, startY: e.clientY, startScroll: window.scrollY, clientY: e.clientY, frame: 0 };
    pointer.current = p;
    setDrag({ from: index, to: index, dy: 0 });
    // Near an edge, the window scrolls a little every frame, faster the closer the pointer is.
    const tick = () => {
      const now = pointer.current;
      if (!now) return;
      const bottom = window.innerHeight - EDGE;
      const step = now.clientY < EDGE ? (now.clientY - EDGE) / 6 : now.clientY > bottom ? (now.clientY - bottom) / 6 : 0;
      if (step) {
        window.scrollBy(0, step);
        follow();
      }
      now.frame = requestAnimationFrame(tick);
    };
    p.frame = requestAnimationFrame(tick);
  };

  const handleFor = (item: T, index: number) =>
    onMove ? (
      // Pointers only: keyboards and remotes move a row from its menu.
      <span
        className={s.handle}
        aria-hidden="true"
        title={handleLabel?.(item)}
        onPointerDown={(e) => startDrag(index, e)}
        onPointerMove={(e) => {
          if (!pointer.current) return;
          pointer.current.clientY = e.clientY;
          follow();
        }}
        onPointerUp={() => finish(true)}
        onPointerCancel={() => finish(false)}
        onLostPointerCapture={() => finish(true)}
      >
        <Icon icon={GripVertical} size="md" />
      </span>
    ) : null;

  /** How far a row moves while another is dragged past it: the dragged row's height. */
  const shiftOf = (index: number) => {
    if (!drag || index === drag.from) return 0;
    const size = virtualizer.measurementsCache[drag.from]?.size ?? 0;
    if (drag.from < drag.to && index > drag.from && index <= drag.to) return -size;
    if (drag.to < drag.from && index >= drag.to && index < drag.from) return size;
    return 0;
  };

  return (
    <ol ref={listRef} className={cx(s.list, drag && s.reordering)} style={{ blockSize: virtualizer.getTotalSize() }} aria-label={label}>
      {virtualizer.getVirtualItems().map((v) => {
        const item = items[v.index]!;
        const dragging = drag?.from === v.index;
        const y = v.start - virtualizer.options.scrollMargin + (dragging ? drag.dy : shiftOf(v.index));
        return (
          <li
            key={v.key}
            ref={virtualizer.measureElement}
            data-index={v.index}
            className={cx(s.row, dragging && s.dragging)}
            style={{ transform: `translateY(${y}px)` }}
            aria-setsize={items.length}
            aria-posinset={v.index + 1}
          >
            {renderRow(item, v.index, onMove ? { handle: handleFor(item, v.index), dragging } : null)}
          </li>
        );
      })}
    </ol>
  );
}
