import type { FilterGroup, GenreSection, GroupBy, ItemSummary, LibraryFilters, LibraryFilterOptions, SmartView, SortField } from "@truckbed/api-client";
import { useQueries } from "@tanstack/react-query";
import { useWindowVirtualizer } from "@tanstack/react-virtual";
import { ArrowDownNarrowWide, ArrowUpNarrowWide, BookmarkPlus, Check, CircleAlert, Ellipsis, LayoutGrid, List, Search, X } from "lucide-react";
import { lazy, Suspense, useEffect, useLayoutEffect, useRef, useState, type KeyboardEvent as ReactKeyboardEvent, type RefObject } from "react";
import { useTranslation } from "react-i18next";
import { useLocation, useNavigate, useSearchParams } from "react-router";
import {
  LIBRARY_PAGE_SIZE,
  libraryIds,
  libraryPageQuery,
  useFilterOptions,
  useGenreSections,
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
import { cx } from "@/lib/cx";
import { errorText } from "@/lib/errors";
import { codecName, formatBytes, formatDate, formatNumber, formatRuntime, hdrLabel, resolutionName } from "@/lib/format";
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
import { tokenPx } from "@/lib/tokens";
import { useDraft } from "@/lib/useDraft";
import { useMediaQuery } from "@/lib/useMediaQuery";
import { isWatched } from "@/lib/useWatchedToggle";
import { PullToRefresh } from "@/components/PullToRefresh";
import shared from "@/styles/shared.module.css";
import { ClearSearch } from "./ClearSearch";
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

  // Restore the remembered view when the viewer arrives at a URL without one: on opening the
  // library, on choosing it again while it's open, and on Back. What the page's own changes
  // (`setUrl`) leave out of the URL is meant.
  const { key: entry } = useLocation();
  const ownChange = useRef(false);
  const seen = useRef<{ id: number; entry: string } | null>(null);
  const urlHasView = VIEW_KEYS.some((k) => params.has(k));
  useEffect(() => {
    if (!prefs.data || (seen.current?.id === id && seen.current.entry === entry)) return;
    const own = ownChange.current;
    ownChange.current = false;
    seen.current = { id, entry };
    if (own || urlHasView || !remembered) return;
    setParams(
      (prev) => {
        const p = new URLSearchParams(prev);
        for (const [k, v] of Object.entries(viewParams(remembered))) if (v !== null) p.set(k, v);
        return p;
      },
      { replace: true },
    );
  }, [prefs.data, id, entry, urlHasView, remembered, setParams]);

  const setUrl = (next: Record<string, string | null>) => {
    ownChange.current = true;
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
  };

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
  if (!libraries.data || (!prefs.data && !prefs.error))
    return (
      <Page title={library?.name ?? ""}>
        <GridSkeleton />
      </Page>
    );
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
  const groupLabels: Record<GroupBy, string> = { none: t("library.groupNone"), genre: t("library.groupGenre") };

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
            {input && <ClearSearch onClear={() => setInput("")} />}
          </div>
          <div className={s.select}>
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
          <div className={s.select}>
            <Select
              aria-label={t("library.groupBy")}
              value={view.group}
              onValueChange={(v) => change({ group: GROUPS.find((g) => g === v) ?? "none" })}
              options={GROUPS.map((g) => ({ value: g, label: groupLabels[g] }))}
            />
          </div>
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
        key={JSON.stringify([view.sort, view.order, view.group, view.q, view.filters, cleanFilter(view.filter)])}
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

const GROUPS: GroupBy[] = ["none", "genre"];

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
            {resolutionName(r)}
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

/**
 * The rows of a library view as the grid and the list draw them: titles, and in a view
 * grouped by genre a heading before each group's titles. Rows are fetched by the page as
 * they come into view, and cached (DESIGN.md §9).
 */
type ViewPages = {
  /** Rows, headings included. */
  count: number;
  itemAt: (row: number) => ItemSummary | undefined;
  /** The rows on screen (first and last), reported by the virtualizer. */
  setRange: (first: number, last: number) => void;
  titleOf: (id: number) => string | undefined;
  /** Pages on screen that couldn't be loaded, also while they are tried again. */
  failed: PageResult[];
  /** Grouped by genre: each group's heading row and how many titles follow it, in order. */
  groups?: Group[];
};

type PageResult = { data?: unknown; error: Error | null; errorUpdateCount: number; isFetching: boolean; refetch: () => unknown };

/** The error itself is gone while the page is tried again, so the count of errors tells. */
const failedIn = (results: PageResult[]) => results.filter((r) => !r.data && r.errorUpdateCount > 0);

type Group = { start: number; count: number; genre: string | null };

/** The group a row is in (the last one starting at or before it). */
function groupAt(groups: Group[], row: number): number {
  let lo = 0;
  let hi = groups.length - 1;
  while (lo < hi) {
    const mid = (lo + hi + 1) >> 1;
    if (groups[mid]!.start <= row) lo = mid;
    else hi = mid - 1;
  }
  return lo;
}

/** Pages of an ungrouped library view. */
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
  const pagesOf: ViewPages = { count: total ?? 0, itemAt, setRange, titleOf: titleIn(results), failed: failedIn(results) };
  return { first, total, pages: pagesOf };
}

/**
 * Pages of a view grouped by genre: each group's titles are the items list narrowed to its
 * genre, fetched by the page as its rows come into view.
 */
function useGroupPages(libraryId: number, view: LibraryViewState, sections: GenreSection[]): ViewPages {
  const groups: Group[] = [];
  let count = 0;
  for (const g of sections) {
    groups.push({ start: count, count: g.count, genre: g.genre ?? null });
    count += 1 + g.count;
  }
  // "group:page" for every page the visible rows touch; before the first report, the first
  // page of the groups that start near the top.
  const [visible, setVisible] = useState<string[]>([]);
  const wanted = (visible.length ? visible : groups.filter((g) => g.start < 60).map((_, i) => `${i}:0`)).filter((k) => Number(k.split(":")[0]) < groups.length);
  const results = useQueries({
    queries: wanted.map((k) => {
      const [g, page] = k.split(":").map(Number) as [number, number];
      return libraryPageQuery(libraryId, view, page, { genre: groups[g]!.genre });
    }),
  });
  const itemAt = (row: number): ItemSummary | undefined => {
    if (!groups.length) return undefined;
    const gi = groupAt(groups, row);
    const offset = row - groups[gi]!.start - 1;
    if (offset < 0) return undefined;
    const page = Math.floor(offset / LIBRARY_PAGE_SIZE);
    const idx = wanted.indexOf(`${gi}:${page}`);
    return idx >= 0 ? results[idx]?.data?.items[offset - page * LIBRARY_PAGE_SIZE] : undefined;
  };
  const setRange = (first: number, last: number) => {
    if (!groups.length) return;
    const next: string[] = [];
    for (let gi = groupAt(groups, first); gi <= groupAt(groups, last); gi++) {
      const g = groups[gi]!;
      const lo = Math.max(0, first - g.start - 1);
      const hi = Math.min(g.count - 1, last - g.start - 1);
      for (let p = Math.floor(lo / LIBRARY_PAGE_SIZE); hi >= lo && p <= Math.floor(hi / LIBRARY_PAGE_SIZE); p++) next.push(`${gi}:${p}`);
    }
    if (next.length) setVisible((prev) => (prev.join() === next.join() ? prev : next));
  };
  return { count, itemAt, setRange, titleOf: titleIn(results), failed: failedIn(results), groups };
}

/** A title's name from the pages fetched so far (the bulk bar's messages). */
const titleIn = (results: { data?: { items: ItemSummary[] } }[]) => (id: number) => {
  for (const r of results) {
    const hit = r.data?.items.find((i) => i.id === id);
    if (hit) return hit.title;
  }
  return undefined;
};

type ItemsProps = {
  libraryId: number;
  view: LibraryViewState;
  columns: string[];
  onColumnsChange: (cols: string[]) => void;
  onSort: (field: string) => void;
};

function Items(props: ItemsProps) {
  return props.view.group === "genre" ? <GroupedItems {...props} /> : <FlatItems {...props} />;
}

function FlatItems(props: ItemsProps) {
  const { first, total, pages } = useLibraryPages(props.libraryId, props.view);
  if (first?.error && total === null) return <ErrorState error={first.error} onRetry={() => void first.refetch()} />;
  return <ItemsBody {...props} total={total} pages={pages} />;
}

/** The library's posters while they load, after the first 300 ms (§6.10). */
function GridSkeleton() {
  return (
    <Delayed>
      <div className={grid.posters} aria-hidden="true">
        {Array.from({ length: 18 }, (_, i) => (
          <Skeleton key={i} className={grid.skeletonPoster} />
        ))}
      </div>
    </Delayed>
  );
}

/** A view grouped by genre (DESIGN.md §10): a heading per genre, then each genre's titles. */
function GroupedItems(props: ItemsProps) {
  const sections = useGenreSections(props.libraryId, props.view);
  const pages = useGroupPages(props.libraryId, props.view, sections.data?.sections ?? []);
  if (sections.error && !sections.data) return <ErrorState error={sections.error} onRetry={() => void sections.refetch()} />;
  return <ItemsBody {...props} total={sections.data?.total ?? null} pages={pages} />;
}

function ItemsBody({
  libraryId,
  view,
  columns,
  onColumnsChange,
  onSort,
  total,
  pages,
}: ItemsProps & {
  /** Titles in the view, each counted once; `null` while loading. */
  total: number | null;
  pages: ViewPages;
}) {
  const { t } = useTranslation();
  const retry = useRef<HTMLButtonElement>(null);
  const [barHeight, setBarHeight] = useState(0);
  // A fresh selection per view: this component is keyed by the view's query.
  const [selection] = useState(createSelection);
  useSelectionKeys(selection, libraryId, view);
  if (total === null) return <GridSkeleton />;
  if (total === 0)
    return activeFilterCount(view.filters) > 0 || filterRuleCount(view.filter) > 0 || view.q ? (
      <EmptyState title={view.q ? t("library.noMatches", { query: view.q }) : t("library.noFilterMatches")} />
    ) : (
      <EmptyState title={t("library.emptyTitle")}>{t("library.emptyBody")}</EmptyState>
    );
  return (
    <SelectionContext.Provider value={{ selection, idAt: (i) => pages.itemAt(i)?.id }}>
      <p className={s.count}>{t("library.count", { count: total, formatted: formatNumber(total) })}</p>
      <div onKeyDownCapture={(e) => toRetry(e, retry.current)}>
        {view.view === "list" ? (
          <ItemTable pages={pages} columns={columns} onColumnsChange={onColumnsChange} sort={view} onSort={onSort} libraryId={libraryId} selection={selection} />
        ) : (
          <PosterGrid pages={pages} />
        )}
      </div>
      <FailedTitles failed={pages.failed} retryRef={retry} above={barHeight} />
      <SelectionBar selection={selection} libraryId={libraryId} view={view} total={total} titleOf={pages.titleOf} onHeight={setBarHeight} />
    </SelectionContext.Provider>
  );
}

/**
 * Up or Down from the last loaded title that way, with rows ahead that couldn't be loaded: on to
 * Try again. Nothing in those rows takes focus, so a remote would stop there.
 */
function toRetry(e: ReactKeyboardEvent<HTMLElement>, retry: HTMLElement | null) {
  const down = e.key === "ArrowDown";
  if (!retry || !(down || e.key === "ArrowUp") || e.altKey || e.ctrlKey || e.metaKey || e.shiftKey) return;
  const from = e.target as HTMLElement;
  // A card's link in the grid (its caption is one too, out of the tab order), a row in the list.
  const title = "a[href]:not([tabindex='-1']), [role='row'][tabindex]";
  if (!from.matches(title)) return;
  const { top, height } = from.getBoundingClientRect();
  const ahead = (what: string) =>
    Array.from(e.currentTarget.querySelectorAll(what)).some((el) => (el.getBoundingClientRect().top - top) * (down ? 1 : -1) > height / 2);
  if (ahead(title) || !ahead("[data-skeleton]")) return;
  e.preventDefault();
  retry.focus();
}

/** A group's heading: the genre (or "No genre") and how many titles it holds. */
function GroupHeading({ group, inTable = false }: { group: Group; inTable?: boolean }) {
  const { t } = useTranslation();
  return (
    <h2 className={cx(s.groupHeading, inTable && s.groupHeadingInTable)}>
      <span className={s.groupName}>{group.genre ?? t("library.noGenre")}</span>{" "}
      <span className={s.groupCount}>{t("library.count", { count: group.count, formatted: formatNumber(group.count) })}</span>
    </h2>
  );
}

/**
 * Titles on screen that couldn't be loaded (DESIGN.md §9), pinned to the bottom edge where the
 * viewer is: the list can be thousands of rows long. It follows the list in tab order.
 */
function FailedTitles({
  failed,
  retryRef,
  above,
}: {
  failed: PageResult[];
  retryRef: RefObject<HTMLButtonElement | null>;
  /** The height of the bulk bar below it, 0 without one. */
  above: number;
}) {
  const { t } = useTranslation();
  // The last reason stays while the titles are tried again.
  const [reason, setReason] = useState<Error | null>(null);
  const error = failed.find((r) => r.error)?.error ?? null;
  if (error && error !== reason) setReason(error);
  if (failed.length === 0) return null;
  return (
    <div className={s.failed} style={above ? { marginBlockEnd: above } : undefined} role="alert">
      <Icon icon={CircleAlert} size="md" className={s.failedIcon} />
      <p className={s.failedText}>
        {t("library.someFailed")} {reason && <span className={s.failedReason}>{errorText(reason)}</span>}
      </p>
      <Button
        ref={retryRef}
        size="sm"
        variant="secondary"
        className={s.failedRetry}
        loading={failed.every((r) => r.isFetching)}
        onClick={() => {
          for (const r of failed) void r.refetch();
        }}
      >
        {t("common.retry")}
      </Button>
    </div>
  );
}

type SelectionBarProps = { selection: Selection; libraryId: number; view: LibraryViewState; total: number; titleOf: (id: number) => string | undefined };

/** The bulk bar, while anything is selected (its own component: selecting re-renders only it). */
function SelectionBar({ onHeight, ...props }: SelectionBarProps & { onHeight: (px: number) => void }) {
  const around = useRef<HTMLDivElement>(null);
  if (!useSelecting(props.selection)) return null;
  return (
    <div ref={around}>
      <Suspense fallback={null}>
        <BulkBar {...props} />
        <BarHeight around={around} onHeight={onHeight} />
      </Suspense>
    </div>
  );
}

/** Reports the bulk bar's height, which depends on how its actions wrap; 0 when it leaves. */
function BarHeight({ around, onHeight }: { around: RefObject<HTMLDivElement | null>; onHeight: (px: number) => void }) {
  useEffect(() => {
    const bar = around.current?.firstElementChild;
    if (!bar) return;
    const ro = new ResizeObserver(() => onHeight(Math.ceil(bar.getBoundingClientRect().height)));
    ro.observe(bar);
    return () => {
      ro.disconnect();
      onHeight(0);
    };
  }, [around, onHeight]);
  return null;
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

/** Title + subtitle lines under each poster (MediaCard), at 1rem type. */
const CAPTION = 52;
/** A group's heading row in the grid, at 1rem type. */
const HEADING = 56;

/** One row of the poster grid: a group's heading, or the cards of rows `start` to `end` (exclusive). */
type GridRow = { heading: Group } | { start: number; end: number };

/** The grid's rows: `cols` cards each, and in a grouped view a heading row before each group. */
function gridRows(pages: ViewPages, cols: number): { rowCount: number; rowAt: (r: number) => GridRow } {
  const groups = pages.groups;
  if (!groups) {
    return { rowCount: Math.ceil(pages.count / cols), rowAt: (r) => ({ start: r * cols, end: Math.min(pages.count, (r + 1) * cols) }) };
  }
  // The grid row each group's heading is on.
  const firstRows: Group[] = [];
  let rowCount = 0;
  for (const g of groups) {
    firstRows.push({ ...g, start: rowCount });
    rowCount += 1 + Math.ceil(g.count / cols);
  }
  return {
    rowCount,
    rowAt: (r) => {
      const gi = groupAt(firstRows, r);
      const g = groups[gi]!;
      const k = r - firstRows[gi]!.start;
      if (k === 0) return { heading: g };
      const start = g.start + 1 + (k - 1) * cols;
      return { start, end: Math.min(g.start + 1 + g.count, start + cols) };
    },
  };
}

function PosterGrid({ pages }: { pages: ViewPages }) {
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

  // The same tokens as the CSS: the cards' least width, the gap between them (Library.module.css
  // `.row`) and between rows (Grid.module.css `.posters`).
  const min = tokenPx("--poster-min", 140);
  const gap = tokenPx("--space-4", 16);
  const rowGap = tokenPx("--space-5", 24);
  const cols = Math.max(2, Math.floor((width + gap) / (min + gap)));
  const cardWidth = width > 0 ? (width - gap * (cols - 1)) / cols : min;
  // The caption and headings are in rem: 10-foot mode's bigger type makes them taller.
  const rem = parseFloat(getComputedStyle(document.documentElement).fontSize) / 16 || 1;
  const rowHeight = Math.round(cardWidth * 1.5 + CAPTION * rem);
  const headingHeight = Math.round(HEADING * rem);
  const { rowCount, rowAt } = gridRows(pages, cols);
  const grouped = Boolean(pages.groups);
  const rowRange = (r: number): [number, number] => {
    const row = rowAt(r);
    return "heading" in row ? [row.heading.start, row.heading.start] : [row.start, Math.max(row.start, row.end - 1)];
  };

  const virtualizer = useWindowVirtualizer({
    count: rowCount,
    estimateSize: (r) => ("heading" in rowAt(r) ? headingHeight : rowHeight + rowGap),
    overscan: 3,
    scrollMargin: offsetTop,
    onChange: (v) => {
      const rows = v.getVirtualItems();
      if (!rows.length) return;
      pages.setRange(rowRange(rows[0]!.index)[0], rowRange(rows[rows.length - 1]!.index)[1]);
    },
  });

  // Row sizes come from `estimateSize`: measure again when they or the rows change.
  const shape = `${rowHeight}:${headingHeight}:${cols}:${pages.groups?.map((g) => g.count).join() ?? ""}`;
  useEffect(() => {
    virtualizer.measure();
  }, [shape, virtualizer]);

  return (
    <div ref={gridRef} className={s.grid} style={{ blockSize: virtualizer.getTotalSize() }} data-nav-group="grid">
      {virtualizer.getVirtualItems().map((v) => {
        const row = rowAt(v.index);
        const transform = `translateY(${v.start - virtualizer.options.scrollMargin}px)`;
        if ("heading" in row)
          return (
            <div key={v.key} className={s.groupRow} style={{ transform, blockSize: headingHeight }}>
              <GroupHeading group={row.heading} />
            </div>
          );
        const cells = [];
        for (let i = row.start; i < row.end; i++) {
          const item = pages.itemAt(i);
          cells.push(
            item ? (
              // Grouped, one title can show up in several groups.
              <MediaCard key={grouped ? `${i}:${item.id}` : item.id} item={item} width={cardWidth} index={i} />
            ) : (
              <div key={`s${i}`} aria-hidden="true">
                <Skeleton className={grid.skeletonPoster} />
              </div>
            ),
          );
        }
        return (
          <div key={v.key} className={s.row} style={{ transform, gridTemplateColumns: `repeat(${cols}, minmax(0, 1fr))`, blockSize: rowHeight }}>
            {cells}
          </div>
        );
      })}
    </div>
  );
}

function ItemTable({
  pages,
  columns,
  onColumnsChange,
  sort,
  onSort,
  libraryId,
  selection,
}: {
  pages: ViewPages;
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
  const every: Column<ItemSummary>[] = [
    { id: "title", label: t("library.colTitle"), width: 320, minWidth: 160, sortField: "title", required: true, render: (r) => <span className={s.cellTitle}>{r.title}</span> },
    { id: "year", label: t("library.colYear"), width: 80, align: "end", sortField: "release_date", render: (r) => r.year ?? "" },
    { id: "runtime", label: t("library.colRuntime"), width: 96, align: "end", sortField: "runtime", render: (r) => formatRuntime(r.runtimeMs) },
    { id: "rating", label: t("library.colRating"), width: 80, align: "end", sortField: "rating", render: (r) => (r.communityRating ? r.communityRating.toFixed(1) : "") },
    { id: "resolution", label: t("library.colResolution"), width: 104, sortField: "resolution", render: (r) => (r.media.resolution ? resolutionName(r.media.resolution) : "") },
    { id: "codec", label: t("library.colCodec"), width: 96, mono: true, render: (r) => codecName(r.media.videoCodec) },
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
  const groups = pages.groups;
  return (
    <DataTable
      label={t("library.listLabel")}
      columns={all}
      visible={columns}
      onVisibleChange={onColumnsChange}
      count={pages.count}
      rowAt={pages.itemAt}
      headingAt={groups ? (i) => (groups[groupAt(groups, i)]?.start === i ? <GroupHeading group={groups[groupAt(groups, i)]!} inTable /> : undefined) : undefined}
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