import type { SortField, SortOrder } from "@nitrate/api-client";
import { useQueries } from "@tanstack/react-query";
import { useWindowVirtualizer } from "@tanstack/react-virtual";
import { ArrowDownNarrowWide, ArrowUpNarrowWide, Search } from "lucide-react";
import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { useSearchParams } from "react-router";
import { LIBRARY_PAGE_SIZE, libraryPageQuery, useLibraries } from "@/api/queries";
import { IconButton } from "@/components/Button";
import { TextInput } from "@/components/Field";
import { Icon } from "@/components/Icon";
import { MediaCard } from "@/components/MediaCard";
import { Page } from "@/components/Page";
import { Select } from "@/components/Select";
import { Delayed, Skeleton } from "@/components/Skeleton";
import { EmptyState, ErrorState, NotFound } from "@/components/States";
import { formatNumber } from "@/lib/format";
import grid from "./Grid.module.css";
import s from "./Library.module.css";

const SORTS: { value: SortField; defaultOrder: SortOrder }[] = [
  { value: "title", defaultOrder: "asc" },
  { value: "date_added", defaultOrder: "desc" },
  { value: "year", defaultOrder: "desc" },
  { value: "rating", defaultOrder: "desc" },
];

function parseSort(v: string | null): SortField {
  return SORTS.some((x) => x.value === v) ? (v as SortField) : "title";
}

/** A library's items: a virtualized poster grid with sort and filter, all in the URL (§5.2). */
export default function Library({ id }: { id: number }) {
  const { t } = useTranslation();
  const libraries = useLibraries();
  const library = libraries.data?.find((l) => l.id === id);
  const [params, setParams] = useSearchParams();
  const sort = parseSort(params.get("sort"));
  const rawOrder = params.get("order");
  const order: SortOrder =
    rawOrder === "asc" || rawOrder === "desc" ? rawOrder : (SORTS.find((x) => x.value === sort)?.defaultOrder ?? "asc");
  const query = params.get("q") ?? "";
  const [input, setInput] = useState(query);

  const update = (next: Record<string, string | null>) =>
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

  useEffect(() => {
    if (input.trim() === query) return;
    const timer = window.setTimeout(() => update({ q: input.trim() || null }), 300);
    return () => window.clearTimeout(timer);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [input, query]);

  if (libraries.error && !libraries.data) return <ErrorState error={libraries.error} onRetry={() => void libraries.refetch()} page />;
  if (!libraries.data) return null;
  if (!library) return <NotFound title={t("library.notFound")} body={t("library.notFoundBody")} />;

  const sortLabels: Record<SortField, string> = {
    title: t("library.sortTitle"),
    date_added: t("library.sortAdded"),
    year: t("library.sortYear"),
    rating: t("library.sortRating"),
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
              value={input}
              onChange={(e) => setInput(e.target.value)}
              maxLength={200}
            />
          </div>
          <div className={s.sort}>
            <Select
              aria-label={t("library.sortBy")}
              value={sort}
              onValueChange={(v) => {
                const next = parseSort(v);
                update({ sort: next === "title" ? null : next, order: null });
              }}
              options={SORTS.map((x) => ({ value: x.value, label: sortLabels[x.value] }))}
            />
          </div>
          <IconButton
            icon={order === "asc" ? ArrowUpNarrowWide : ArrowDownNarrowWide}
            label={order === "asc" ? t("library.ascending") : t("library.descending")}
            onClick={() => update({ order: order === "asc" ? "desc" : "asc" })}
            variant="secondary"
          />
        </>
      }
    >
      <PosterGrid key={`${sort}|${order}|${query}`} libraryId={id} sort={sort} order={order} query={query} />
    </Page>
  );
}

const GAP = 16;
/** Title + subtitle lines under each poster (MediaCard). */
const CAPTION = 52;

function PosterGrid({ libraryId, sort, order, query }: { libraryId: number; sort: SortField; order: SortOrder; query: string }) {
  // TanStack Virtual hands back a mutable instance: opt out of the React Compiler's
  // memoization so virtual rows re-render on scroll.
  "use no memo";
  const { t } = useTranslation();
  const gridRef = useRef<HTMLDivElement>(null);
  const [width, setWidth] = useState(0);
  const [offsetTop, setOffsetTop] = useState(0);
  // Pages the visible rows touch (first and last), set by the virtualizer as it scrolls.
  const [visiblePages, setVisiblePages] = useState<[number, number]>([0, 0]);
  const pages: number[] = [0];
  for (let p = Math.max(1, visiblePages[0]); p <= visiblePages[1]; p++) pages.push(p);

  // Page 0 (it carries the total) plus the visible pages, fetched and cached by TanStack
  // Query: pages scrolled past stay cached, and coming back shows them instantly (DESIGN.md §9).
  const results = useQueries({ queries: pages.map((p) => libraryPageQuery(libraryId, sort, order, query, p)) });
  const first = results[0];
  const total = first?.data?.total ?? null;
  const ready = total !== null;
  const itemAt = (i: number) => {
    const page = Math.floor(i / LIBRARY_PAGE_SIZE);
    const idx = pages.indexOf(page);
    return idx >= 0 ? results[idx]?.data?.items[i - page * LIBRARY_PAGE_SIZE] : undefined;
  };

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
  }, [ready]);

  const min = parseFloat(getComputedStyle(document.documentElement).getPropertyValue("--poster-min")) || 140;
  const cols = Math.max(2, Math.floor((width + GAP) / (min + GAP)));
  const cardWidth = width > 0 ? (width - GAP * (cols - 1)) / cols : min;
  const rowHeight = Math.round(cardWidth * 1.5 + CAPTION);
  const rowCount = total ? Math.ceil(total / cols) : 0;

  const virtualizer = useWindowVirtualizer({
    count: rowCount,
    estimateSize: () => rowHeight + GAP + 8,
    overscan: 3,
    scrollMargin: offsetTop,
    onChange: (v) => {
      const rows = v.getVirtualItems();
      if (!rows.length || total === null) return;
      const firstItem = rows[0]!.index * cols;
      const lastItem = Math.min(total - 1, (rows[rows.length - 1]!.index + 1) * cols - 1);
      const next: [number, number] = [Math.floor(firstItem / LIBRARY_PAGE_SIZE), Math.floor(lastItem / LIBRARY_PAGE_SIZE)];
      setVisiblePages((prev) => (prev[0] === next[0] && prev[1] === next[1] ? prev : next));
    },
  });

  useEffect(() => {
    virtualizer.measure();
  }, [rowHeight, virtualizer]);

  const rows = virtualizer.getVirtualItems();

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
    return query ? (
      <EmptyState title={t("library.noMatches", { query })} />
    ) : (
      <EmptyState title={t("library.emptyTitle")}>{t("library.emptyBody")}</EmptyState>
    );

  const failed = results.find((r) => r.error);
  return (
    <>
      <p className={s.count}>{t("library.count", { count: total, formatted: formatNumber(total) })}</p>
      <div ref={gridRef} className={s.grid} style={{ blockSize: virtualizer.getTotalSize() }}>
        {rows.map((row) => {
          const start = row.index * cols;
          const cells = [];
          for (let i = start; i < Math.min(start + cols, total); i++) {
            const item = itemAt(i);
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
      {failed?.error && <ErrorState error={failed.error} onRetry={() => void failed.refetch()} />}
    </>
  );
}