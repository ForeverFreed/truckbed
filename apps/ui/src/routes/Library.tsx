import type { ItemSummary, LibraryFilters, LibraryFilterOptions, Resolution, SortField } from "@nitrate/api-client";
import { useQueries } from "@tanstack/react-query";
import { useWindowVirtualizer } from "@tanstack/react-virtual";
import { ArrowDownNarrowWide, ArrowUpNarrowWide, Check, LayoutGrid, List, Search, X } from "lucide-react";
import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { useNavigate, useSearchParams } from "react-router";
import { LIBRARY_PAGE_SIZE, libraryPageQuery, useFilterOptions, useLibraries, usePreferences, useUpdatePreferences } from "@/api/queries";
import { Chip, MenuChip } from "@/components/Badge";
import { Button, IconButton } from "@/components/Button";
import { DataTable, type Column } from "@/components/DataTable";
import { TextInput } from "@/components/Field";
import { Icon } from "@/components/Icon";
import { MediaCard } from "@/components/MediaCard";
import { Menu, MenuCheckboxItem, MenuRadioGroup, MenuRadioItem } from "@/components/Menu";
import { Page } from "@/components/Page";
import { Select } from "@/components/Select";
import { Delayed, Skeleton } from "@/components/Skeleton";
import { EmptyState, ErrorState, NotFound } from "@/components/States";
import { codecName, formatBytes, formatDate, formatNumber, formatRuntime, hdrLabel } from "@/lib/format";
import {
  activeFilterCount,
  ADDED_DAYS,
  defaultOrder,
  parseView,
  RESOLUTIONS,
  SORTS,
  toPrefs,
  VIEW_KEYS,
  viewParams,
  type LibraryViewState,
} from "@/lib/libraryView";
import { isWatched } from "@/lib/useWatchedToggle";
import grid from "./Grid.module.css";
import s from "./Library.module.css";

const DEFAULT_COLUMNS = ["title", "year", "runtime", "rating", "resolution", "codec", "size", "added", "watched"];

/**
 * A library's items as a virtualized poster grid or a list (DESIGN.md §6.4), with sort,
 * filter chips and search. Everything lives in the URL (§5.2); the view is remembered per
 * library in the user's preferences and restored when the URL doesn't say.
 */
export default function Library({ id }: { id: number }) {
  const { t } = useTranslation();
  const libraries = useLibraries();
  const library = libraries.data?.find((l) => l.id === id);
  const prefs = usePreferences();
  const updatePrefs = useUpdatePreferences();
  const [params, setParams] = useSearchParams();
  const view = parseView(params);
  const [input, setInput] = useState(view.q);
  const remembered = prefs.data?.libraries[String(id)];
  const columns = remembered?.columns.length ? remembered.columns : DEFAULT_COLUMNS;

  // Restore the remembered view when the URL doesn't specify one (once per library).
  const restored = useRef<number | null>(null);
  const urlHasView = VIEW_KEYS.some((k) => params.has(k));
  useEffect(() => {
    if (!prefs.data || restored.current === id) return;
    restored.current = id;
    if (urlHasView || !remembered) return;
    setParams(
      (prev) => {
        const p = new URLSearchParams(prev);
        for (const [k, v] of Object.entries(viewParams(remembered))) if (v !== null) p.set(k, v);
        return p;
      },
      { replace: true },
    );
  }, [prefs.data, id, urlHasView, remembered, setParams]);

  const setUrl = (next: Record<string, string | null>) =>
    setParams(
      (prev) => {
        const p = new URLSearchParams(prev);
        for (const [k, v] of Object.entries(next)) {
          if (v === null || v === "") p.delete(k);
          else p.set(k, v);
        }
        return p;
      },
      { replace: true },
    );

  /** Change the view: URL first, then remember it for this library. */
  const change = (patch: Partial<Omit<LibraryViewState, "q">>, cols = columns) => {
    const next = { ...view, ...patch, filters: { ...view.filters, ...patch.filters } };
    setUrl(viewParams(next));
    updatePrefs.update((p) => ({ ...p, libraries: { ...p.libraries, [String(id)]: toPrefs(next, cols) } }));
  };
  const setFilters = (f: Partial<LibraryFilters>) => change({ filters: { ...view.filters, ...f } });

  useEffect(() => {
    if (input.trim() === view.q) return;
    const timer = window.setTimeout(() => setUrl({ q: input.trim() || null }), 300);
    return () => window.clearTimeout(timer);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [input, view.q]);

  if (libraries.error && !libraries.data) return <ErrorState error={libraries.error} onRetry={() => void libraries.refetch()} page />;
  if (!libraries.data || (!prefs.data && !prefs.error)) return null;
  if (!library) return <NotFound title={t("library.notFound")} body={t("library.notFoundBody")} />;

  const sortLabels: Record<SortField, string> = {
    title: t("library.sortTitle"),
    date_added: t("library.sortAdded"),
    year: t("library.sortYear"),
    rating: t("library.sortRating"),
    runtime: t("library.sortRuntime"),
    size: t("library.sortSize"),
  };

  return (
    <Page
      title={library.name}
      toolbar={
        <>
          <div className={s.filter} role="search">
            <Icon icon={Search} size="sm" className={s.filterIcon} />
            <TextInput
              type="search"
              className={s.filterInput}
              aria-label={t("library.filter", { library: library.name })}
              placeholder={t("library.filterPlaceholder")}
              data-page-search
              value={input}
              onChange={(e) => setInput(e.target.value)}
              maxLength={200}
            />
          </div>
          <div className={s.sort}>
            <Select
              aria-label={t("library.sortBy")}
              value={view.sort}
              onValueChange={(v) => {
                const sort = SORTS.find((x) => x.value === v)?.value ?? "title";
                change({ sort, order: defaultOrder(sort) });
              }}
              options={SORTS.map((x) => ({ value: x.value, label: sortLabels[x.value] }))}
            />
          </div>
          <IconButton
            icon={view.order === "asc" ? ArrowUpNarrowWide : ArrowDownNarrowWide}
            label={view.order === "asc" ? t("library.ascending") : t("library.descending")}
            onClick={() => change({ order: view.order === "asc" ? "desc" : "asc" })}
            variant="secondary"
          />
          <div className={s.viewToggle} role="group" aria-label={t("library.view")}>
            <IconButton icon={LayoutGrid} label={t("library.viewGrid")} pressed={view.view === "grid"} onClick={() => change({ view: "grid" })} variant="ghost" />
            <IconButton icon={List} label={t("library.viewList")} pressed={view.view === "list"} onClick={() => change({ view: "list" })} variant="ghost" />
          </div>
        </>
      }
    >
      <FilterBar libraryId={id} filters={view.filters} onChange={setFilters} onClear={() => change({ filters: emptyFilters() })} />
      <Items
        key={JSON.stringify([view.sort, view.order, view.q, view.filters])}
        libraryId={id}
        view={view}
        columns={columns}
        onColumnsChange={(cols) => change({}, cols)}
        onSort={(field) => {
          const sort = field as SortField;
          change(sort === view.sort ? { order: view.order === "asc" ? "desc" : "asc" } : { sort, order: defaultOrder(sort) });
        }}
      />
    </Page>
  );
}

const emptyFilters = (): LibraryFilters => ({
  played: null,
  resolutions: [],
  codecs: [],
  hdr: null,
  addedWithinDays: null,
  missingMetadata: null,
});

/** Filter chips (DESIGN.md §6.9): only values that occur in this library are offered. */
function FilterBar({
  libraryId,
  filters,
  onChange,
  onClear,
}: {
  libraryId: number;
  filters: LibraryFilters;
  onChange: (f: Partial<LibraryFilters>) => void;
  onClear: () => void;
}) {
  const { t } = useTranslation();
  const options: LibraryFilterOptions | undefined = useFilterOptions(libraryId).data;
  const resolutions = RESOLUTIONS.filter((r) => options?.resolutions.includes(r) || filters.resolutions.includes(r));
  const codecs = [...new Set([...(options?.videoCodecs ?? []), ...filters.codecs])];
  const active = activeFilterCount(filters);
  const toggleIn = <T,>(list: T[], v: T, on: boolean) => (on ? [...list, v] : list.filter((x) => x !== v));
  const resLabel: Record<Resolution, string> = { uhd: "4K", fhd: "1080p", hd: "720p", sd: "SD" };

  return (
    <div className={s.chips} role="group" aria-label={t("library.filters")}>
      <Chip pressed={filters.played === false} onPressedChange={(on) => onChange({ played: on ? false : null })}>
        {t("library.unwatched")}
      </Chip>
      <Chip pressed={filters.played === true} onPressedChange={(on) => onChange({ played: on ? true : null })}>
        {t("library.watched")}
      </Chip>
      {resolutions.length > 1 &&
        resolutions.map((r) => (
          <Chip key={r} pressed={filters.resolutions.includes(r)} onPressedChange={(on) => onChange({ resolutions: toggleIn(filters.resolutions, r, on) })}>
            {resLabel[r]}
          </Chip>
        ))}
      {(options?.hdr || filters.hdr != null) && (
        <Chip pressed={filters.hdr === true} onPressedChange={(on) => onChange({ hdr: on ? true : null })}>
          {t("library.hdr")}
        </Chip>
      )}
      {codecs.length > 1 && (
        <Menu
          label={t("library.codec")}
          align="start"
          trigger={
            <MenuChip active={filters.codecs.length > 0}>
              {filters.codecs.length ? t("library.codecCount", { count: filters.codecs.length }) : t("library.codec")}
            </MenuChip>
          }
        >
          {codecs.map((c) => (
            <MenuCheckboxItem key={c} checked={filters.codecs.includes(c)} onCheckedChange={(on) => onChange({ codecs: toggleIn(filters.codecs, c, on) })}>
              {codecName(c)}
            </MenuCheckboxItem>
          ))}
        </Menu>
      )}
      <Menu
        label={t("library.added")}
        align="start"
        trigger={
          <MenuChip active={Boolean(filters.addedWithinDays)}>
            {filters.addedWithinDays ? t("library.addedWithin", { count: filters.addedWithinDays }) : t("library.added")}
          </MenuChip>
        }
      >
        <MenuRadioGroup value={String(filters.addedWithinDays ?? "")} onValueChange={(v) => onChange({ addedWithinDays: v ? Number(v) : null })}>
          <MenuRadioItem value="">{t("library.addedAny")}</MenuRadioItem>
          {ADDED_DAYS.map((d) => (
            <MenuRadioItem key={d} value={String(d)}>
              {t("library.addedWithin", { count: d })}
            </MenuRadioItem>
          ))}
        </MenuRadioGroup>
      </Menu>
      <Chip pressed={filters.missingMetadata === true} onPressedChange={(on) => onChange({ missingMetadata: on ? true : null })}>
        {t("library.missingMetadata")}
      </Chip>
      {active > 0 && (
        <Button size="sm" variant="ghost" icon={X} onClick={onClear}>
          {t("library.clearFilters")}
        </Button>
      )}
    </div>
  );
}

/** Pages of a library view, fetched as they come into view and cached (DESIGN.md §9). */
function useLibraryPages(libraryId: number, view: LibraryViewState) {
  // Pages the visible rows touch (first and last), reported by the virtualizer.
  const [visiblePages, setVisiblePages] = useState<[number, number]>([0, 0]);
  const pages: number[] = [0];
  for (let p = Math.max(1, visiblePages[0]); p <= visiblePages[1]; p++) pages.push(p);
  // Page 0 carries the total; pages scrolled past stay in the query cache.
  const results = useQueries({ queries: pages.map((p) => libraryPageQuery(libraryId, view, p)) });
  const first = results[0];
  const total = first?.data?.total ?? null;
  const itemAt = (i: number): ItemSummary | undefined => {
    const page = Math.floor(i / LIBRARY_PAGE_SIZE);
    const idx = pages.indexOf(page);
    return idx >= 0 ? results[idx]?.data?.items[i - page * LIBRARY_PAGE_SIZE] : undefined;
  };
  const setRange = (firstItem: number, lastItem: number) => {
    const next: [number, number] = [Math.floor(firstItem / LIBRARY_PAGE_SIZE), Math.floor(lastItem / LIBRARY_PAGE_SIZE)];
    setVisiblePages((prev) => (prev[0] === next[0] && prev[1] === next[1] ? prev : next));
  };
  return { first, total, itemAt, setRange, failed: results.find((r) => r.error) };
}

function Items({
  libraryId,
  view,
  columns,
  onColumnsChange,
  onSort,
}: {
  libraryId: number;
  view: LibraryViewState;
  columns: string[];
  onColumnsChange: (cols: string[]) => void;
  onSort: (field: string) => void;
}) {
  const { t } = useTranslation();
  const pages = useLibraryPages(libraryId, view);
  const { first, total, failed } = pages;
  if (first?.error && total === null) return <ErrorState error={first.error} onRetry={() => void first.refetch()} />;
  if (total === null)
    return (
      <Delayed>
        <div className={grid.posters} aria-hidden="true">
          {Array.from({ length: 18 }, (_, i) => (
            <Skeleton key={i} className={grid.skeletonPoster} />
          ))}
        </div>
      </Delayed>
    );
  if (total === 0)
    return activeFilterCount(view.filters) > 0 || view.q ? (
      <EmptyState title={view.q ? t("library.noMatches", { query: view.q }) : t("library.noFilterMatches")} />
    ) : (
      <EmptyState title={t("library.emptyTitle")}>{t("library.emptyBody")}</EmptyState>
    );
  return (
    <>
      <p className={s.count}>{t("library.count", { count: total, formatted: formatNumber(total) })}</p>
      {view.view === "list" ? (
        <ItemTable pages={pages} total={total} columns={columns} onColumnsChange={onColumnsChange} sort={view} onSort={onSort} libraryId={libraryId} />
      ) : (
        <PosterGrid pages={pages} total={total} />
      )}
      {failed?.error && <ErrorState error={failed.error} onRetry={() => void failed.refetch()} />}
    </>
  );
}

const GAP = 16;
/** Title + subtitle lines under each poster (MediaCard). */
const CAPTION = 52;

function PosterGrid({ pages, total }: { pages: ReturnType<typeof useLibraryPages>; total: number }) {
  // TanStack Virtual hands back a mutable instance: opt out of the React Compiler's
  // memoization so virtual rows re-render on scroll.
  "use no memo";
  const gridRef = useRef<HTMLDivElement>(null);
  const [width, setWidth] = useState(0);
  const [offsetTop, setOffsetTop] = useState(0);

  useLayoutEffect(() => {
    const el = gridRef.current;
    if (!el) return;
    const measure = () => {
      setWidth(el.clientWidth);
      setOffsetTop(el.getBoundingClientRect().top + window.scrollY);
    };
    measure();
    const ro = new ResizeObserver(measure);
    ro.observe(el);
    return () => ro.disconnect();
  }, []);

  const min = parseFloat(getComputedStyle(document.documentElement).getPropertyValue("--poster-min")) || 140;
  const cols = Math.max(2, Math.floor((width + GAP) / (min + GAP)));
  const cardWidth = width > 0 ? (width - GAP * (cols - 1)) / cols : min;
  const rowHeight = Math.round(cardWidth * 1.5 + CAPTION);
  const rowCount = Math.ceil(total / cols);

  const virtualizer = useWindowVirtualizer({
    count: rowCount,
    estimateSize: () => rowHeight + GAP + 8,
    overscan: 3,
    scrollMargin: offsetTop,
    onChange: (v) => {
      const rows = v.getVirtualItems();
      if (!rows.length) return;
      pages.setRange(rows[0]!.index * cols, Math.min(total - 1, (rows[rows.length - 1]!.index + 1) * cols - 1));
    },
  });

  useEffect(() => {
    virtualizer.measure();
  }, [rowHeight, virtualizer]);

  return (
    <div ref={gridRef} className={s.grid} style={{ blockSize: virtualizer.getTotalSize() }}>
      {virtualizer.getVirtualItems().map((row) => {
        const start = row.index * cols;
        const cells = [];
        for (let i = start; i < Math.min(start + cols, total); i++) {
          const item = pages.itemAt(i);
          cells.push(
            item ? (
              <MediaCard key={item.id} item={item} width={cardWidth} />
            ) : (
              <div key={`s${i}`} aria-hidden="true">
                <Skeleton className={grid.skeletonPoster} />
              </div>
            ),
          );
        }
        return (
          <div
            key={row.key}
            className={s.row}
            style={{
              transform: `translateY(${row.start - virtualizer.options.scrollMargin}px)`,
              gridTemplateColumns: `repeat(${cols}, minmax(0, 1fr))`,
              blockSize: rowHeight,
            }}
          >
            {cells}
          </div>
        );
      })}
    </div>
  );
}

function ItemTable({
  pages,
  total,
  columns,
  onColumnsChange,
  sort,
  onSort,
  libraryId,
}: {
  pages: ReturnType<typeof useLibraryPages>;
  total: number;
  columns: string[];
  onColumnsChange: (cols: string[]) => void;
  sort: LibraryViewState;
  onSort: (field: string) => void;
  libraryId: number;
}) {
  const { t } = useTranslation();
  const navigate = useNavigate();
  const resLabel: Record<Resolution, string> = { uhd: "4K", fhd: "1080p", hd: "720p", sd: "SD" };
  const all: Column<ItemSummary>[] = [
    { id: "title", label: t("library.colTitle"), width: 320, minWidth: 160, sortField: "title", required: true, render: (r) => <span className={s.cellTitle}>{r.title}</span> },
    { id: "year", label: t("library.colYear"), width: 80, align: "end", sortField: "year", render: (r) => r.year ?? "" },
    { id: "runtime", label: t("library.colRuntime"), width: 96, align: "end", sortField: "runtime", render: (r) => formatRuntime(r.runtimeMs) },
    { id: "rating", label: t("library.colRating"), width: 80, align: "end", sortField: "rating", render: (r) => (r.communityRating ? r.communityRating.toFixed(1) : "") },
    { id: "resolution", label: t("library.colResolution"), width: 104, render: (r) => (r.media.resolution ? resLabel[r.media.resolution] : "") },
    { id: "codec", label: t("library.colCodec"), width: 96, mono: true, render: (r) => r.media.videoCodec ?? "" },
    { id: "hdr", label: t("library.colHdr"), width: 96, render: (r) => hdrLabel(r.media.hdr) },
    { id: "size", label: t("library.colSize"), width: 104, align: "end", sortField: "size", render: (r) => (r.media.size ? formatBytes(r.media.size) : "") },
    { id: "added", label: t("library.colAdded"), width: 128, sortField: "date_added", render: (r) => formatDate(r.createdAt) },
    {
      id: "watched",
      label: t("library.colWatched"),
      width: 88,
      render: (r) =>
        r.unplayedCount > 0 ? (
          <span className={s.muted}>{t("media.unwatched", { count: r.unplayedCount })}</span>
        ) : isWatched(r) ? (
          <span aria-label={t("media.watched")}>
            <Icon icon={Check} size="sm" />
          </span>
        ) : (
          ""
        ),
    },
  ];
  return (
    <DataTable
      label={t("library.listLabel")}
      columns={all}
      visible={columns}
      onVisibleChange={onColumnsChange}
      count={total}
      rowAt={pages.itemAt}
      rowKey={(r) => r.id}
      onRowOpen={(r) => void navigate(`/item/${r.id}`)}
      sort={{ field: sort.sort, order: sort.order }}
      onSort={onSort}
      storageKey={`library-${libraryId}`}
      onRangeChange={pages.setRange}
    />
  );
}