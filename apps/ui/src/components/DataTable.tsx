import type { SortOrder } from "@nitrate/api-client";
import { useWindowVirtualizer } from "@tanstack/react-virtual";
import { ArrowDown, ArrowUp, Columns3 } from "lucide-react";
import { useLayoutEffect, useRef, useState, type KeyboardEvent, type PointerEvent, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { cx } from "@/lib/cx";
import { IconButton } from "./Button";
import { Icon } from "./Icon";
import { Menu, MenuCheckboxItem, MenuLabel } from "./Menu";
import { Skeleton } from "./Skeleton";
import s from "./DataTable.module.css";

/**
 * The shared list/table (DESIGN.md §6.4): sticky header, sortable columns (click a header;
 * an arrow shows the direction), resizable columns (drag or arrow keys on the edge handle),
 * toggleable columns (menu, remembered by the caller), right-aligned tabular numbers, mono
 * technical values. Rows are virtualized against the window, so it scales to any count;
 * `rowAt` may return `undefined` for rows still loading (drawn as skeletons).
 */

export type Column<T> = {
  id: string;
  label: string;
  /** Default width in px. */
  width: number;
  minWidth?: number;
  align?: "start" | "end";
  mono?: boolean;
  /** Clicking the header sorts by this server field. */
  sortField?: string;
  /** Can't be hidden (e.g. the title). */
  required?: boolean;
  render: (row: T) => ReactNode;
};

const ROW_HEIGHT = 48;

/** Column widths are per device (screens differ), so they live in localStorage. */
function loadWidths(key: string): Record<string, number> {
  try {
    const parsed: unknown = JSON.parse(localStorage.getItem(`nitrate:columns:${key}`) ?? "{}");
    return parsed && typeof parsed === "object" ? (parsed as Record<string, number>) : {};
  } catch {
    return {};
  }
}

export function DataTable<T>({
  label,
  columns,
  visible,
  onVisibleChange,
  count,
  rowAt,
  rowKey,
  onRowOpen,
  sort,
  onSort,
  storageKey,
  onRangeChange,
}: {
  label: string;
  columns: Column<T>[];
  /** Ids of the shown columns, in order. */
  visible: string[];
  onVisibleChange: (ids: string[]) => void;
  count: number;
  rowAt: (index: number) => T | undefined;
  rowKey: (row: T) => string | number;
  /** Activating a row (click, Enter). */
  onRowOpen: (row: T) => void;
  sort?: { field: string; order: SortOrder };
  onSort?: (field: string) => void;
  /** Remembers column widths under this key. */
  storageKey: string;
  /** Visible row range, for paged data. */
  onRangeChange?: (first: number, last: number) => void;
}) {
  // A mutable virtualizer instance: opt out of the compiler's memoization (as in the grid).
  "use no memo";
  const { t } = useTranslation();
  const bodyRef = useRef<HTMLDivElement>(null);
  const [offsetTop, setOffsetTop] = useState(0);
  const [widths, setWidths] = useState(() => loadWidths(storageKey));
  const shown = visible.map((id) => columns.find((c) => c.id === id)).filter((c): c is Column<T> => Boolean(c));
  // The title column (first) takes spare room; the last track holds the columns menu.
  const template =
    shown
      .map((c, i) => {
        const w = Math.max(c.minWidth ?? 60, widths[c.id] ?? c.width);
        return i === 0 ? `minmax(${w}px, 1fr)` : `${w}px`;
      })
      .join(" ") + " var(--control-md)";
  const headScroll = useRef<HTMLDivElement>(null);

  useLayoutEffect(() => {
    const el = bodyRef.current;
    if (!el) return;
    const measure = () => setOffsetTop(el.getBoundingClientRect().top + window.scrollY);
    measure();
    const ro = new ResizeObserver(measure);
    ro.observe(document.body);
    return () => ro.disconnect();
  }, []);

  const virtualizer = useWindowVirtualizer({
    count,
    estimateSize: () => ROW_HEIGHT,
    overscan: 10,
    scrollMargin: offsetTop,
    onChange: (v) => {
      const rows = v.getVirtualItems();
      if (rows.length) onRangeChange?.(rows[0]!.index, rows[rows.length - 1]!.index);
    },
  });

  const setWidth = (id: string, w: number) =>
    setWidths((prev) => {
      const next = { ...prev, [id]: Math.round(w) };
      localStorage.setItem(`nitrate:columns:${storageKey}`, JSON.stringify(next));
      return next;
    });

  const toggle = (id: string, on: boolean) => {
    if (on) {
      // Keep the declared column order.
      const ids = new Set([...visible, id]);
      onVisibleChange(columns.filter((c) => ids.has(c.id)).map((c) => c.id));
    } else onVisibleChange(visible.filter((v) => v !== id));
  };

  return (
    <div className={s.table} role="table" aria-label={label} aria-rowcount={count + 1}>
      {/* The header sits outside the horizontal scroller so it can stick to the page;
          it follows the body's horizontal scroll. */}
      <div className={s.header} role="rowgroup">
        <div ref={headScroll} className={s.headScroll}>
          <div className={s.row} role="row" style={{ gridTemplateColumns: template }}>
            {shown.map((c) => (
              <HeaderCell
                key={c.id}
                column={c}
                width={Math.max(c.minWidth ?? 60, widths[c.id] ?? c.width)}
                sort={sort}
                onSort={onSort}
                onResize={(w) => setWidth(c.id, w)}
              />
            ))}
            {/* A header cell of its own: a row may only hold cells (ARIA). */}
            <div className={s.columnsMenu} role="columnheader">
              <Menu label={t("table.columns")} trigger={<IconButton icon={Columns3} label={t("table.columns")} size="sm" variant="ghost" />}>
                <MenuLabel>{t("table.columns")}</MenuLabel>
                {columns.map((c) => (
                  <MenuCheckboxItem key={c.id} checked={visible.includes(c.id)} disabled={c.required} onCheckedChange={(on) => toggle(c.id, on)}>
                    {c.label}
                  </MenuCheckboxItem>
                ))}
              </Menu>
            </div>
          </div>
        </div>
      </div>
      <div
        className={s.scroll}
        onScroll={(e) => {
          if (headScroll.current) headScroll.current.scrollLeft = e.currentTarget.scrollLeft;
        }}
      >
        <div ref={bodyRef} role="rowgroup" className={s.body} style={{ blockSize: virtualizer.getTotalSize() }}>
          {virtualizer.getVirtualItems().map((v) => {
            const row = rowAt(v.index);
            const style = {
              gridTemplateColumns: template,
              transform: `translateY(${v.start - virtualizer.options.scrollMargin}px)`,
              blockSize: ROW_HEIGHT,
            };
            if (!row)
              return (
                <div key={`s${v.index}`} className={cx(s.row, s.bodyRow)} style={style} aria-hidden="true">
                  <Skeleton className={s.skeleton} />
                </div>
              );
            const open = () => onRowOpen(row);
            return (
              <div
                key={rowKey(row)}
                className={cx(s.row, s.bodyRow)}
                style={style}
                role="row"
                aria-rowindex={v.index + 2}
                tabIndex={0}
                onClick={open}
                onKeyDown={(e: KeyboardEvent) => {
                  if (e.key === "Enter") open();
                  else if (e.key === "ArrowDown") (e.currentTarget.nextElementSibling as HTMLElement | null)?.focus();
                  else if (e.key === "ArrowUp") (e.currentTarget.previousElementSibling as HTMLElement | null)?.focus();
                  else return;
                  e.preventDefault();
                }}
              >
                {shown.map((c) => (
                  <div key={c.id} role="cell" className={cx(s.cell, c.align === "end" && s.end, c.mono && s.mono)}>
                    {c.render(row)}
                  </div>
                ))}
                {/* Under the header's columns menu. */}
                <div role="cell" />
              </div>
            );
          })}
        </div>
      </div>
    </div>
  );
}

function HeaderCell<T>({
  column,
  width,
  sort,
  onSort,
  onResize,
}: {
  column: Column<T>;
  width: number;
  sort?: { field: string; order: SortOrder };
  onSort?: (field: string) => void;
  onResize: (width: number) => void;
}) {
  const { t } = useTranslation();
  const active = sort && column.sortField === sort.field;
  const ariaSort = active ? (sort.order === "asc" ? "ascending" : "descending") : column.sortField ? "none" : undefined;
  const start = useRef<{ x: number; w: number } | null>(null);
  const rtl = () => document.documentElement.dir === "rtl";

  const onPointerDown = (e: PointerEvent<HTMLDivElement>) => {
    e.preventDefault();
    e.currentTarget.setPointerCapture(e.pointerId);
    start.current = { x: e.clientX, w: width };
  };
  const onPointerMove = (e: PointerEvent<HTMLDivElement>) => {
    if (!start.current) return;
    const dx = (e.clientX - start.current.x) * (rtl() ? -1 : 1);
    onResize(Math.max(column.minWidth ?? 60, start.current.w + dx));
  };
  const onPointerUp = () => {
    start.current = null;
  };

  return (
    <div role="columnheader" aria-sort={ariaSort} className={cx(s.headerCell, column.align === "end" && s.end)}>
      {column.sortField && onSort ? (
        <button type="button" className={cx(s.sortButton, active && s.sorted)} onClick={() => onSort(column.sortField!)}>
          <span className={s.headerLabel}>{column.label}</span>
          {active && <Icon icon={sort.order === "asc" ? ArrowUp : ArrowDown} size="sm" />}
        </button>
      ) : (
        <span className={s.headerLabel}>{column.label}</span>
      )}
      <div
        className={s.resize}
        // A width control: a slider in ARIA terms (arrow keys change the value).
        role="slider"
        aria-orientation="horizontal"
        aria-label={t("table.resize", { column: column.label })}
        aria-valuemin={column.minWidth ?? 60}
        aria-valuemax={1200}
        aria-valuenow={width}
        tabIndex={0}
        onPointerDown={onPointerDown}
        onPointerMove={onPointerMove}
        onPointerUp={onPointerUp}
        onPointerCancel={onPointerUp}
        onKeyDown={(e) => {
          const step = e.shiftKey ? 40 : 10;
          const dir = rtl() ? -1 : 1;
          if (e.key === "ArrowRight") onResize(width + step * dir);
          else if (e.key === "ArrowLeft") onResize(Math.max(column.minWidth ?? 60, width - step * dir));
          else return;
          e.preventDefault();
        }}
      />
    </div>
  );
}
