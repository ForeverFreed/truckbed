import type { FilterGroup, ItemSummary, LibraryFilters, LibraryFilterOptions, Resolution, SmartView, SortField } from "@truckbed/api-client";
import { useQueries } from "@tanstack/react-query";
import { useWindowVirtualizer } from "@tanstack/react-virtual";
import { ArrowDownNarrowWide, ArrowUpNarrowWide, BookmarkPlus, Check, Ellipsis, LayoutGrid, List, Search, X } from "lucide-react";
import { lazy, Suspense, useEffect, useLayoutEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { useNavigate, useSearchParams } from "react-router";
import {
  LIBRARY_PAGE_SIZE,
  libraryIds,
  libraryPageQuery,
  useFilterOptions,
  useLibraries,
  usePreferences,
  useUpdatePreferences,
  useViewMutations,
  useViews,
} from "@/api/queries";
import { Chip, MenuChip } from "@/components/Badge";
import { Button, IconButton } from "@/components/Button";
import { DataTable, type Column } from "@/components/DataTable";
import { TextInput } from "@/components/Field";
import { Icon } from "@/components/Icon";
import { MediaCard } from "@/components/MediaCard";
import { Menu, MenuCheckboxItem, MenuItem, MenuRadioGroup, MenuRadioItem, MenuSeparator } from "@/components/Menu";
import { Page } from "@/components/Page";
import { Select } from "@/components/Select";
import { Delayed, Skeleton } from "@/components/Skeleton";
import { EmptyState, ErrorState, NotFound } from "@/components/States";
import { toast } from "@/components/Toast";
import { errorText } from "@/lib/errors";
import { codecName, formatBytes, formatDate, formatNumber, formatRuntime, hdrLabel } from "@/lib/format";
import {
  activeFilterCount,
  ADDED_DAYS,
  cleanFilter,
  defaultOrder,
  filterRuleCount,
  isDetailColumn,
  isDetailSort,
  parseView,
  RESOLUTIONS,
  sameQuery,
  savedQueryParams,
  SORTS,
  toPrefs,
  toSavedQuery,
  VIEW_KEYS,
  viewParams,
  withoutFileDetails,
  type LibraryViewState,
} from "@/lib/libraryView";
import { useFileDetails } from "@/lib/session";
import { createSelection, SelectionContext, useSelectedCount, useSelecting, type Selection } from "@/lib/selection";
import { settle } from "@/lib/settle";
import { isTyping, useShortcutsEnabled } from "@/lib/shortcuts";
import { useDraft } from "@/lib/useDraft";
import { useMediaQuery } from "@/lib/useMediaQuery";
import { isWatched } from "@/lib/useWatchedToggle";
import { PullToRefresh } from "@/components/PullToRefresh";
import shared from "@/styles/shared.module.css";
import grid from "./Grid.module.css";
import s from "./Library.module.css";

// Loads once something is selected (DESIGN.md §10 multi-select).
const BulkBar = lazy(() => import("@/components/BulkBar"));

const DEFAULT_COLUMNS = ["title", "year", "runtime", "rating", "resolution", "codec", "size", "added", "watched"];

/**
 * A library's items as a virtualized poster grid or a list (DESIGN.md §6.4), with sort,
 * filter chips and search. Everything lives in the URL (§5.2); the view is remembered per
 * library in the user's preferences and restored when the URL doesn't say.
 */
export default function Library({ id }: { id: number }) {
  // A smart view (`sv`) is its own page: switching views starts fresh (search box included).
  const [params] = useSearchParams();
  return <LibraryPage key={params.get("sv") ?? ""} id={id} />;
}

function LibraryPage({ id }: { id: number }) {
  const { t } = useTranslation();
  const navigate = useNavigate();
  const libraries = useLibraries();
  const library = libraries.data?.find((l) => l.id === id);
  const prefs = usePreferences();
  const updatePrefs = useUpdatePreferences();
  const [params, setParams] = useSearchParams();
  // A role without file details can't sort or filter by them (the server refuses), so a URL,
  // remembered view or smart view that does opens without those parts.
  const fileDetails = useFileDetails();
  const asked = parseView(params);
  const view = fileDetails ? asked : withoutFileDetails(asked);
  const remembered = prefs.data?.libraries[String(id)];
  const columns = remembered?.columns.length ? remembered.columns : DEFAULT_COLUMNS;
  const sorts = SORTS.filter((x) => fileDetails || !isDetailSort(x.value));
  /** The file-detail columns a role without them doesn't see stay remembered for when it does. */
  const withHiddenColumns = (cols: string[]) => [...cols, ...columns.filter(isDetailColumn)];
  const filterOptions = useFilterOptions(id).data;
  const moreOpen = params.get("more") === "1";
  // The smart view this page shows, if any (DESIGN.md §10).
  const views = useViews();
  const viewMutations = useViewMutations();
  const svId = Number(params.get("sv")) || null;
  const smart = views.data?.find((v) => v.id === svId && v.libraryId === id) ?? null;
  const [naming, setNaming] = useState<"create" | "rename" | "copy" | null>(null);
  // Phones reach a library from the Libraries tab; the top bar leads back there.
  const phone = !useMediaQuery("(min-width: 900px)");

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

  /** Change the view: URL first, then remember it for this library (not for a smart view). */
  const change = (patch: Partial<Omit<LibraryViewState, "q">>, cols = columns) => {
    const next = { ...view, ...patch, filters: { ...view.filters, ...patch.filters } };
    setUrl(viewParams(next));
    if (!svId) updatePrefs.update((p) => ({ ...p, libraries: { ...p.libraries, [String(id)]: toPrefs(next, cols) } }));
  };
  /** The filter builder's rules: URL only (a smart view remembers them). */
  const setFilter = (filter: FilterGroup | null) => setUrl({ where: viewParams({ ...view, filter }).where ?? null });

  /** Open a saved view's URL (keeping grid/list). */
  const openSmart = (v: SmartView) => {
    const p = savedQueryParams(v.id, v.query);
    if (view.view === "list") p.set("view", "list");
    void navigate({ pathname: `/library/${id}`, search: `?${p.toString()}` }, { replace: true });
  };
  const saveSmart = (name: string) => {
    const query = toSavedQuery(view);
    const done = (v: SmartView) => {
      setNaming(null);
      toast({ title: t("views.saved", { name: v.name }) });
      openSmart(v);
    };
    return naming === "rename" && smart
      ? viewMutations.update.mutateAsync({ id: smart.id, libraryId: id, name, query: smart.query }).then(() => {
          setNaming(null);
        })
      : viewMutations.create.mutateAsync({ libraryId: id, name, query }).then(done);
  };
  const deleteSmart = (v: SmartView) =>
    settle(
      viewMutations.remove.mutateAsync(v.id),
      () => {
        setUrl({ sv: null });
        toast({
          title: t("views.deleted", { name: v.name }),
          action: {
            label: t("common.undo"),
            onClick: () =>
              settle(viewMutations.create.mutateAsync({ libraryId: id, name: v.name, query: v.query }), openSmart, (e) =>
                toast({ title: errorText(e), tone: "error" }),
              ),
          },
        });
      },
      (e) => toast({ title: errorText(e), tone: "error" }),
    );
  const setFilters = (f: Partial<LibraryFilters>) => change({ filters: { ...view.filters, ...f } });

  // The filter box reaches the URL once typing pauses.
  const [input, setInput] = useDraft(view.q, (q) => setUrl({ q }), { delay: 300, trim: true });

  if (libraries.error && !libraries.data) return <ErrorState error={libraries.error} onRetry={() => void libraries.refetch()} page />;
  if (!libraries.data || (!prefs.data && !prefs.error)) return null;
  if (!library) return <NotFound title={t("library.notFound")} body={t("library.notFoundBody")} />;

  const sortLabels: Record<SortField, string> = {
    title: t("library.sortTitle"),
    date_added: t("library.sortAdded"),
    release_date: t("library.sortReleaseDate"),
    rating: t("library.sortRating"),
    runtime: t("library.sortRuntime"),
    size: t("library.sortSize"),
    resolution: t("library.sortResolution"),
  };

  const modified = smart ? !sameQuery(view, smart.query, fileDetails) : false;
  return (
    <Page
      title={smart ? smart.name : library.name}
      crumbs={[...(phone ? [{ to: "/libraries", label: t("nav.libraries") }] : []), ...(smart ? [{ to: `/library/${id}`, label: library.name }] : [])]}
      actions={
        smart ? (
          <>
            {modified && (
              <Button
                size="sm"
                variant="secondary"
                loading={viewMutations.update.isPending}
                onClick={() =>
                  settle(
                    viewMutations.update.mutateAsync({ id: smart.id, libraryId: id, name: smart.name, query: toSavedQuery(view) }),
                    () => toast({ title: t("views.updated", { name: smart.name }) }),
                    (e) => toast({ title: errorText(e), tone: "error" }),
                  )
                }
              >
                {t("views.saveChanges")}
              </Button>
            )}
            <Menu label={t("views.actions", { name: smart.name })} trigger={<IconButton icon={Ellipsis} label={t("views.actions", { name: smart.name })} variant="ghost" />}>
              <MenuItem onSelect={() => setNaming("rename")}>{t("views.rename")}</MenuItem>
              <MenuItem onSelect={() => setNaming("copy")}>{t("views.saveAsNew")}</MenuItem>
              <MenuSeparator />
              <MenuItem danger onSelect={() => deleteSmart(smart)}>
                {t("views.delete")}
              </MenuItem>
            </Menu>
          </>
        ) : (
          <Button size="sm" variant="ghost" icon={BookmarkPlus} onClick={() => setNaming("create")}>
            {t("views.save")}
          </Button>
        )
      }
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
                const sort = sorts.find((x) => x.value === v)?.value ?? "title";
                change({ sort, order: defaultOrder(sort) });
              }}
              options={sorts.map((x) => ({ value: x.value, label: sortLabels[x.value] }))}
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
      <FilterBar
        libraryId={id}
        filters={view.filters}
        onChange={setFilters}
        onClear={() => change({ filters: emptyFilters(), filter: null })}
        rules={filterRuleCount(view.filter)}
        moreOpen={moreOpen}
        onMore={() => setUrl({ more: moreOpen ? null : "1" })}
      />
      {moreOpen && (
        <Suspense fallback={null}>
          <FilterBuilder value={view.filter} onChange={setFilter} options={filterOptions} onClose={() => setUrl({ more: null })} />
        </Suspense>
      )}
      {naming && (
        <Suspense fallback={null}>
          <SmartViewDialog
            mode={naming === "rename" ? "rename" : "create"}
            initialName={naming === "rename" && smart ? smart.name : naming === "copy" && smart ? t("views.copyName", { name: smart.name }) : ""}
            onSubmit={saveSmart}
            onClose={() => setNaming(null)}
          />
        </Suspense>
      )}
      <PullToRefresh />
      <Items
        key={JSON.stringify([view.sort, view.order, view.q, view.filters, cleanFilter(view.filter)])}
        libraryId={id}
        view={view}
        columns={fileDetails ? columns : columns.filter((c) => !isDetailColumn(c))}
        onColumnsChange={(cols) => change({}, fileDetails ? cols : withHiddenColumns(cols))}
        onSort={(field) => {
          const sort = field as SortField;
          change(sort === view.sort ? { order: view.order === "asc" ? "desc" : "asc" } : { sort, order: defaultOrder(sort) });
        }}
      />
    </Page>
  );
}

const FilterBuilder = lazy(() => import("@/components/FilterBuilder"));
const SmartViewDialog = lazy(() => import("@/components/SmartViewDialog"));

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
  rules,
  moreOpen,
  onMore,
}: {
  libraryId: number;
  filters: LibraryFilters;
  onChange: (f: Partial<LibraryFilters>) => void;
  onClear: () => void;
  /** Rules in effect from "More filters". */
  rules: number;
  moreOpen: boolean;
  onMore: () => void;
}) {
  const { t } = useTranslation();
  const options: LibraryFilterOptions | undefined = useFilterOptions(libraryId).data;
  const resolutions = RESOLUTIONS.filter((r) => options?.resolutions.includes(r) || filters.resolutions.includes(r));
  const codecs = [...new Set([...(options?.videoCodecs ?? []), ...filters.codecs])];
  const active = activeFilterCount(filters) + (rules > 0 ? 1 : 0);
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
      <Chip pressed={moreOpen} onPressedChange={onMore} count={rules || undefined}>
        {t("filters.open")}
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
  const titleOf = (id: number) => {
    for (const r of results) {
      const hit = r.data?.items.find((i) => i.id === id);
      if (hit) return hit.title;
    }
    return undefined;
  };
  return { first, total, itemAt, setRange, titleOf, failed: results.find((r) => r.error) };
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
  // A fresh selection per view: this component is keyed by the view's query.
  const [selection] = useState(createSelection);
  useSelectionKeys(selection, libraryId, view);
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
    return activeFilterCount(view.filters) > 0 || filterRuleCount(view.filter) > 0 || view.q ? (
      <EmptyState title={view.q ? t("library.noMatches", { query: view.q }) : t("library.noFilterMatches")} />
    ) : (
      <EmptyState title={t("library.emptyTitle")}>{t("library.emptyBody")}</EmptyState>
    );
  return (
    <SelectionContext.Provider value={{ selection, idAt: (i) => pages.itemAt(i)?.id }}>
      <p className={s.count}>{t("library.count", { count: total, formatted: formatNumber(total) })}</p>
      {view.view === "list" ? (
        <ItemTable
          pages={pages}
          total={total}
          columns={columns}
          onColumnsChange={onColumnsChange}
          sort={view}
          onSort={onSort}
          libraryId={libraryId}
          selection={selection}
        />
      ) : (
        <PosterGrid pages={pages} total={total} />
      )}
      {failed?.error && <ErrorState error={failed.error} onRetry={() => void failed.refetch()} />}
      <SelectionBar selection={selection} libraryId={libraryId} view={view} total={total} titleOf={pages.titleOf} />
    </SelectionContext.Provider>
  );
}

/** The bulk bar, while anything is selected (its own component: selecting re-renders only it). */
function SelectionBar(props: { selection: Selection; libraryId: number; view: LibraryViewState; total: number; titleOf: (id: number) => string | undefined }) {
  if (!useSelecting(props.selection)) return null;
  return (
    <Suspense fallback={null}>
      <BulkBar {...props} />
    </Suspense>
  );
}

/**
 * Selection keys for the whole list (DESIGN.md §10): Esc clears it; Ctrl/⌘+A selects every
 * item of the view while selecting. Never while typing or inside a dialog or menu.
 */
function useSelectionKeys(selection: Selection, libraryId: number, view: LibraryViewState) {
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.defaultPrevented || selection.size === 0 || isTyping(e.target)) return;
      if ((e.target as HTMLElement | null)?.closest?.('[role="dialog"], [role="menu"], [role="listbox"]')) return;
      if (e.key === "Escape") {
        e.preventDefault();
        selection.clear();
      } else if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "a") {
        e.preventDefault();
        void libraryIds(libraryId, view).then((ids) => selection.set(ids), () => undefined);
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [selection, libraryId, view]);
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
  // The caption is in rem: 10-foot mode's bigger type makes it taller.
  const rem = parseFloat(getComputedStyle(document.documentElement).fontSize) / 16 || 1;
  const rowHeight = Math.round(cardWidth * 1.5 + CAPTION * rem);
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
    <div ref={gridRef} className={s.grid} style={{ blockSize: virtualizer.getTotalSize() }} data-nav-group="grid">
      {virtualizer.getVirtualItems().map((row) => {
        const start = row.index * cols;
        const cells = [];
        for (let i = start; i < Math.min(start + cols, total); i++) {
          const item = pages.itemAt(i);
          cells.push(
            item ? (
              <MediaCard key={item.id} item={item} width={cardWidth} index={i} />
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
  selection,
}: {
  pages: ReturnType<typeof useLibraryPages>;
  total: number;
  columns: string[];
  onColumnsChange: (cols: string[]) => void;
  sort: LibraryViewState;
  onSort: (field: string) => void;
  libraryId: number;
  selection: Selection;
}) {
  const { t } = useTranslation();
  const navigate = useNavigate();
  const keys = useShortcutsEnabled();
  // Re-render the visible rows when the selection changes.
  const selecting = useSelectedCount(selection) > 0;
  const fileDetails = useFileDetails();
  const resLabel: Record<Resolution, string> = { uhd: "4K", fhd: "1080p", hd: "720p", sd: "SD" };
  const every: Column<ItemSummary>[] = [
    { id: "title", label: t("library.colTitle"), width: 320, minWidth: 160, sortField: "title", required: true, render: (r) => <span className={s.cellTitle}>{r.title}</span> },
    { id: "year", label: t("library.colYear"), width: 80, align: "end", sortField: "release_date", render: (r) => r.year ?? "" },
    { id: "runtime", label: t("library.colRuntime"), width: 96, align: "end", sortField: "runtime", render: (r) => formatRuntime(r.runtimeMs) },
    { id: "rating", label: t("library.colRating"), width: 80, align: "end", sortField: "rating", render: (r) => (r.communityRating ? r.communityRating.toFixed(1) : "") },
    { id: "resolution", label: t("library.colResolution"), width: 104, sortField: "resolution", render: (r) => (r.media.resolution ? resLabel[r.media.resolution] : "") },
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
          <span className={shared.mutedSmall}>{t("media.unwatched", { count: r.unplayedCount })}</span>
        ) : isWatched(r) ? (
          <>
            <Icon icon={Check} size="sm" />
            <span className="visually-hidden">{t("media.watched")}</span>
          </>
        ) : (
          ""
        ),
    },
  ];
  const all = fileDetails ? every : every.filter((c) => !isDetailColumn(c.id));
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
      selection={{
        selecting,
        isSelected: (r) => selection.has(r.id),
        toggle: (r, index, range) => (range ? selection.extend(index, (i) => pages.itemAt(i)?.id) : selection.toggle(r.id, index)),
        keys,
      }}
    />
  );
}