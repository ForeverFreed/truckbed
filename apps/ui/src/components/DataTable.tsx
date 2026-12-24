import type { SortOrder } from "@truckbed/api-client";
import { useWindowVirtualizer } from "@tanstack/react-virtual";
import { ArrowDown, ArrowUp, Check, Columns3 } from "lucide-react";
import { useLayoutEffect, useRef, useState, type KeyboardEvent, type MouseEvent, type PointerEvent, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { Link, useNavigate } from "react-router";
import { cx } from "@/lib/cx";
import { IconButton } from "./Button";
import { ColumnWidths } from "./ColumnWidths";
import { Icon } from "./Icon";
import { Menu, MenuCheckboxItem, MenuItem, MenuLabel, MenuSeparator } from "./Menu";
import { Skeleton } from "./Skeleton";
import s from "./DataTable.module.css";
import { arrowDir } from "@/lib/spatialNav";
import { tokenPx } from "@/lib/tokens";
import { isTv } from "@/lib/tv";

export type TableSelection<T> = {
  /**
   * How many rows are selected. With any, clicks select rather than open; and a change of it
   * draws the rows again, which `isSelected` can't ask for by itself.
   */
  count: number;
  isSelected: (row: T) => boolean;
  toggle: (row: T, index: number, range: boolean) => void;
  /** What the row's checkbox is called ("Select Alien"). */
  label: (row: T) => string;
  /** Single-key shortcuts are on (`X`). */
  keys: boolean;
};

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
  /** The first column's is in a link where rows open a page: no links or buttons in it. */
  render: (row: T) => ReactNode;
  /** The first column's controls where rows open a page (a menu button, say): beside its link. */
  actions?: (row: T) => ReactNode;
};

/** The widest a column can be dragged or keyed to, in px. */
const MAX_WIDTH = 1200;

/** Column widths are per device (screens differ), so they live in localStorage. */
function loadWidths(key: string): Record<string, number> {
  try {
    const parsed: unknown = JSON.parse(localStorage.getItem(`truckbed:columns:${key}`) ?? "{}");
    return parsed && typeof parsed === "object" ? (parsed as Record<string, number>) : {};
  } catch {
    return {};
  }
}

/**
 * The shared list/table (DESIGN.md §6.4): sticky header, sortable columns (click a header;
 * an arrow shows the direction), resizable columns (drag or arrow keys on the edge handle, or
 * the columns menu's dialog), toggleable columns (menu, remembered by the caller), right-aligned tabular numbers, mono
 * technical values. Rows are virtualized against the window, so it scales to any count;
 * `rowAt` may return `undefined` for rows still loading (drawn as skeletons).
 *
 * With `selection` (multi-select, DESIGN.md §10) a checkbox column leads: the whole cell is the
 * checkbox, Left from the row reaches it and Right goes back. Space (or `X`) on a row selects it
 * too, and while anything is selected a click or Enter selects instead of opening (Shift: a
 * range). It is then an ARIA grid, whose rows can say they're selected.
 *
 * With `rowTo` a row opens a page (click, Enter), and its first cell holds the link that says
 * so to assistive tech. A row that opens nothing and can't be selected is no tab stop.
 *
 * With `headingAt` some rows head a group (a library grouped by genre): drawn across the
 * table, never focused; Up and Down step over them.
 */
export function DataTable<T>({
  label,
  columns,
  visible,
  onVisibleChange,
  count,
  rowAt,
  rowKey,
  rowTo,
  sort,
  onSort,
  storageKey,
  onRangeChange,
  selection,
  headingAt,
}: {
  label: string;
  columns: Column<T>[];
  /** Ids of the shown columns, in order. */
  visible: string[];
  onVisibleChange: (ids: string[]) => void;
  count: number;
  rowAt: (index: number) => T | undefined;
  rowKey: (row: T) => string | number;
  /** The page a row opens; `undefined` for a row without one. */
  rowTo?: (row: T) => string | undefined;
  sort?: { field: string; order: SortOrder };
  onSort?: (field: string) => void;
  /** Remembers column widths under this key. */
  storageKey: string;
  /** Visible row range, for paged data. */
  onRangeChange?: (first: number, last: number) => void;
  selection?: TableSelection<T>;
  /** The heading of a group, for a row that heads one (its index then has no `rowAt`). */
  headingAt?: (index: number) => ReactNode | undefined;
}) {
  // A mutable virtualizer instance: opt out of the compiler's memoization (as in the grid).
  "use no memo";
  const { t } = useTranslation();
  const navigate = useNavigate();
  const bodyRef = useRef<HTMLDivElement>(null);
  const [offsetTop, setOffsetTop] = useState(0);
  const [widths, setWidths] = useState(() => loadWidths(storageKey));
  const [settingWidths, setSettingWidths] = useState(false);
  // Default widths are for 1× type; 10-foot mode's text is 1.5× (DESIGN.md §12.4). Widths a
  // user dragged are remembered per device, so they're already the TV's.
  const scale = isTv() ? 1.5 : 1;
  // A row is as tall as a large control (`--control-lg`), which 10-foot mode makes taller.
  const rowHeight = tokenPx("--control-lg", 48);
  const minOf = (c: Column<T>) => (c.minWidth ?? 60) * scale;
  const widthOf = (c: Column<T>) => Math.max(minOf(c), widths[c.id] ?? c.width * scale);
  const shown = visible.map((id) => columns.find((c) => c.id === id)).filter((c): c is Column<T> => Boolean(c));
  // The title column (first) takes spare room; the last track holds the columns menu.
  const template =
    (selection ? "var(--control-md) " : "") +
    shown
      .map((c, i) => {
        const w = widthOf(c);
        return i === 0 ? `minmax(${w}px, 1fr)` : `${w}px`;
      })
      .join(" ") + " var(--control-md)";
  const headScroll = useRef<HTMLDivElement>(null);
  const bodyScroll = useRef<HTMLDivElement>(null);
  /** Where the header was put to follow the body: only a scroll to elsewhere is its own. */
  const followed = useRef(0);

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
    estimateSize: () => rowHeight,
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
      localStorage.setItem(`truckbed:columns:${storageKey}`, JSON.stringify(next));
      return next;
    });

  const cell = selection ? "gridcell" : "cell";
  const selecting = Boolean(selection?.count);

  const toggle = (id: string, on: boolean) => {
    if (on) {
      // Keep the declared column order.
      const ids = new Set([...visible, id]);
      onVisibleChange(columns.filter((c) => ids.has(c.id)).map((c) => c.id));
    } else onVisibleChange(visible.filter((v) => v !== id));
  };

  return (
    <div
      className={s.table}
      role={selection ? "grid" : "table"}
      aria-multiselectable={selection ? true : undefined}
      aria-label={label}
      aria-rowcount={count + 1}
    >
      {/* The header sits outside the horizontal scroller so it can stick to the page;
          it follows the body's horizontal scroll, and the body the header's, which scrolls
          by itself to show a control that gets focus. */}
      <div className={s.header} role="rowgroup">
        <div
          ref={headScroll}
          className={s.headScroll}
          onScroll={(e) => {
            const { scrollLeft } = e.currentTarget;
            if (bodyScroll.current && scrollLeft !== followed.current) bodyScroll.current.scrollLeft = scrollLeft;
          }}
        >
          <div className={s.row} role="row" style={{ gridTemplateColumns: template }}>
            {selection && (
              <div role="columnheader" className={s.headerCell}>
                <span className="visually-hidden">{t("select.column")}</span>
              </div>
            )}
            {shown.map((c, i) => (
              <HeaderCell
                key={c.id}
                column={c}
                last={i === shown.length - 1}
                width={widthOf(c)}
                min={minOf(c)}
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
                <MenuSeparator />
                <MenuItem onSelect={() => setSettingWidths(true)}>{t("table.openWidths")}</MenuItem>
              </Menu>
              <ColumnWidths
                open={settingWidths}
                onOpenChange={setSettingWidths}
                columns={shown.map((c) => ({ id: c.id, label: c.label, width: widthOf(c), min: minOf(c) }))}
                max={MAX_WIDTH}
                onResize={setWidth}
              />
            </div>
          </div>
        </div>
      </div>
      <div
        ref={bodyScroll}
        className={s.scroll}
        onScroll={(e) => {
          if (!headScroll.current) return;
          headScroll.current.scrollLeft = e.currentTarget.scrollLeft;
          followed.current = headScroll.current.scrollLeft;
        }}
      >
        <div ref={bodyRef} role="rowgroup" className={s.body} style={{ blockSize: virtualizer.getTotalSize() }}>
          {virtualizer.getVirtualItems().map((v) => {
            const style = {
              gridTemplateColumns: template,
              transform: `translateY(${v.start - virtualizer.options.scrollMargin}px)`,
              blockSize: rowHeight,
            };
            const heading = headingAt?.(v.index);
            if (heading !== undefined)
              return (
                <div key={`h${v.index}`} className={cx(s.row, s.groupRow)} style={style} role="row" aria-rowindex={v.index + 2}>
                  <div role={cell} className={s.groupCell}>
                    {heading}
                  </div>
                </div>
              );
            const row = rowAt(v.index);
            if (!row)
              return (
                <div key={`s${v.index}`} className={cx(s.row, s.bodyRow)} style={style} aria-hidden="true">
                  <Skeleton className={s.skeleton} />
                </div>
              );
            const to = rowTo?.(row);
            const open = () => to !== undefined && void navigate(to);
            const active = to !== undefined || Boolean(selection);
            const selected = selection?.isSelected(row) ?? false;
            const select = (range: boolean) => selection?.toggle(row, v.index, range);
            return (
              <div
                // Grouped, one row can show up in several groups.
                key={headingAt ? `${v.index}:${rowKey(row)}` : rowKey(row)}
                className={cx(s.row, s.bodyRow, active && s.activeRow, selected && s.selectedRow)}
                style={style}
                role="row"
                aria-rowindex={v.index + 2}
                aria-selected={selection ? selected : undefined}
                tabIndex={active ? 0 : undefined}
                onClick={(e) => {
                  if (!ofRow(e)) return;
                  if (selection && (selecting || e.shiftKey)) select(e.shiftKey && selecting);
                  else open();
                }}
                onKeyDown={(e: KeyboardEvent<HTMLDivElement>) => {
                  const box = e.currentTarget.querySelector<HTMLElement>("[data-row-select]");
                  const onBox = e.target === box;
                  // Keys in the row's other controls are theirs. (A click on the title focuses its link.)
                  const onRow = e.target === e.currentTarget || (e.target as Element).hasAttribute("data-row-link");
                  if (!onRow && !onBox) return;
                  // Enter and Space press the checkbox like any button.
                  if (onBox && (e.key === "Enter" || e.key === " ")) return;
                  const plain = !e.altKey && !e.ctrlKey && !e.metaKey;
                  const way = plain ? arrowDir(e.key) : undefined;
                  const toBox = document.documentElement.dir === "rtl" ? "right" : "left";
                  if (way === "up" || way === "down") {
                    const next = nextRow(e.currentTarget, way === "down" ? "nextElementSibling" : "previousElementSibling");
                    // Past the last row, the page's own arrows go on.
                    if (!next) return;
                    ((onBox && next.querySelector<HTMLElement>("[data-row-select]")) || next).focus();
                  } else if (way) {
                    if (!box || onBox === (way === toBox)) return;
                    (onBox ? e.currentTarget : box).focus();
                  } else if (selection && plain && ((selection.keys && (e.key === "x" || e.key === "X")) || e.key === " " || (e.key === "Enter" && selecting)))
                    select(e.shiftKey);
                  else if (e.key === "Enter") open();
                  else return;
                  e.preventDefault();
                }}
              >
                {selection && (
                  <div role={cell} className={s.cell}>
                    {/* Over the whole cell; the box under it only shows the state. */}
                    <button
                      type="button"
                      role="checkbox"
                      aria-checked={selected}
                      aria-label={selection.label(row)}
                      className={s.selectCell}
                      data-row-select=""
                      onClick={(e) => select(e.shiftKey)}
                    />
                    <span className={cx(s.selectBox, selected && s.selectBoxOn)} aria-hidden="true">
                      {selected && <Icon icon={Check} size="sm" />}
                    </span>
                  </div>
                )}
                {shown.map((c, i) => (
                  <div
                    key={c.id}
                    role={cell}
                    className={cx(s.cell, i === 0 && to !== undefined && s.linkCell, i === 0 && to !== undefined && c.actions && s.actionsCell, c.align === "end" && s.end, c.mono && s.mono)}
                  >
                    {i === 0 && to !== undefined ? (
                      <>
                        {/* The row is the tab stop; a plain click is the row's too, as it may select. */}
                        <Link to={to} tabIndex={-1} className={s.rowLink} data-row-link="" onClick={(e) => (e.ctrlKey || e.metaKey ? e.stopPropagation() : e.preventDefault())}>
                          {c.render(row)}
                        </Link>
                        {c.actions?.(row)}
                      </>
                    ) : (
                      c.render(row)
                    )}
                  </div>
                ))}
                {/* Under the header's columns menu. */}
                <div role={cell} className={s.lastCell} />
              </div>
            );
          })}
        </div>
      </div>
    </div>
  );
}

/** Whether a click is on the row itself, not on a control in it or in a menu or dialog one of them opened. */
function ofRow(e: MouseEvent<HTMLElement>): boolean {
  return e.target instanceof Element && e.currentTarget.contains(e.target) && !e.target.closest("button, a:not([data-row-link])");
}

/** The next focusable row that way, past group headings. */
function nextRow(from: Element, way: "nextElementSibling" | "previousElementSibling"): HTMLElement | null {
  let el = from[way];
  while (el instanceof HTMLElement && el.tabIndex < 0) el = el[way];
  return el instanceof HTMLElement ? el : null;
}

function HeaderCell<T>({
  column,
  last,
  width,
  min,
  sort,
  onSort,
  onResize,
}: {
  column: Column<T>;
  /** The last column's handle stays inside it, clear of the columns menu beyond. */
  last: boolean;
  width: number;
  min: number;
  sort?: { field: string; order: SortOrder };
  onSort?: (field: string) => void;
  onResize: (width: number) => void;
}) {
  const { t } = useTranslation();
  const active = sort && column.sortField === sort.field;
  const ariaSort = active ? (sort.order === "asc" ? "ascending" : "descending") : column.sortField ? "none" : undefined;
  const start = useRef<{ x: number; w: number } | null>(null);
  const rtl = () => document.documentElement.dir === "rtl";
  const resize = (w: number) => onResize(Math.min(MAX_WIDTH, Math.max(min, w)));

  const onPointerDown = (e: PointerEvent<HTMLDivElement>) => {
    e.preventDefault();
    e.currentTarget.setPointerCapture(e.pointerId);
    start.current = { x: e.clientX, w: width };
  };
  const onPointerMove = (e: PointerEvent<HTMLDivElement>) => {
    if (!start.current) return;
    const dx = (e.clientX - start.current.x) * (rtl() ? -1 : 1);
    resize(start.current.w + dx);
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
        className={cx(s.resize, last && s.resizeLast)}
        // A width control: a slider in ARIA terms (arrow keys change the value).
        role="slider"
        aria-orientation="horizontal"
        aria-label={t("table.resize", { column: column.label })}
        aria-valuemin={min}
        aria-valuemax={MAX_WIDTH}
        aria-valuenow={width}
        tabIndex={0}
        onPointerDown={onPointerDown}
        onPointerMove={onPointerMove}
        onPointerUp={onPointerUp}
        onPointerCancel={onPointerUp}
        onKeyDown={(e) => {
          const step = e.shiftKey ? 40 : 10;
          const dir = rtl() ? -1 : 1;
          if (e.key === "ArrowRight") resize(width + step * dir);
          else if (e.key === "ArrowLeft") resize(width - step * dir);
          else return;
          e.preventDefault();
        }}
      />
    </div>
  );
}
