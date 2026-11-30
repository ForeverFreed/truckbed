import type { ItemSummary, SortField, SortOrder } from "@nitrate/api-client";
import { useWindowVirtualizer } from "@tanstack/react-virtual";
import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { useLocation, useSearch } from "wouter";
import { PosterCard } from "../components/Cards";
import { EmptyState, ErrorState, Loading, Spinner } from "../components/States";
import { api, call, errorMessage } from "../lib/api";
import { pluralize } from "../lib/format";
import { useSession } from "../lib/session";

const SORTS: { value: SortField; label: string; defaultOrder: SortOrder }[] = [
  { value: "title", label: "Title", defaultOrder: "asc" },
  { value: "date_added", label: "Date added", defaultOrder: "desc" },
  { value: "year", label: "Year", defaultOrder: "desc" },
  { value: "rating", label: "Rating", defaultOrder: "desc" },
];

function parseSort(v: string | null): SortField {
  return SORTS.some((s) => s.value === v) ? (v as SortField) : "title";
}

export default function LibraryPage({ id }: { id: number }) {
  const { libraries } = useSession();
  const library = libraries.find((l) => l.id === id);
  const search = useSearch();
  const [location, navigate] = useLocation();
  const params = new URLSearchParams(search);
  const sort = parseSort(params.get("sort"));
  const order: SortOrder =
    params.get("order") === "asc" || params.get("order") === "desc"
      ? (params.get("order") as SortOrder)
      : (SORTS.find((s) => s.value === sort)?.defaultOrder ?? "asc");
  const query = params.get("q") ?? "";
  const [input, setInput] = useState(query);

  const setParams = (next: Record<string, string | null>) => {
    const p = new URLSearchParams(search);
    for (const [k, v] of Object.entries(next)) {
      if (v === null || v === "") p.delete(k);
      else p.set(k, v);
    }
    const qs = p.toString();
    navigate(qs ? `${location}?${qs}` : location, { replace: true });
  };

  // Debounced search: update the URL (and so the grid) 300 ms after typing stops.
  useEffect(() => {
    if (input.trim() === query) return;
    const t = window.setTimeout(() => setParams({ q: input.trim() || null }), 300);
    return () => window.clearTimeout(t);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [input, query]);

  if (!library) return <ErrorState title="Library not found" message="It may have been removed, or you don't have access." />;

  return (
    <div className="page">
      <div className="page-head library-head">
        <h1>{library.name}</h1>
        <div className="toolbar" role="search">
          <label className="search">
            <span className="sr-only">Search {library.name}</span>
            <input
              type="search"
              placeholder={`Search ${library.name}`}
              value={input}
              onChange={(e) => setInput(e.target.value)}
            />
          </label>
          <label className="select">
            <span className="sr-only">Sort by</span>
            <select
              value={sort}
              onChange={(e) => {
                const s = parseSort(e.target.value);
                setParams({ sort: s === "title" ? null : s, order: null });
              }}
            >
              {SORTS.map((s) => (
                <option key={s.value} value={s.value}>
                  {s.label}
                </option>
              ))}
            </select>
          </label>
          <button
            type="button"
            className="btn btn-ghost"
            onClick={() => setParams({ order: order === "asc" ? "desc" : "asc" })}
            aria-label={order === "asc" ? "Ascending. Switch to descending" : "Descending. Switch to ascending"}
          >
            {order === "asc" ? "↑ Asc" : "↓ Desc"}
          </button>
        </div>
      </div>
      <PosterGrid key={`${id}|${sort}|${order}|${query}`} libraryId={id} sort={sort} order={order} query={query} />
    </div>
  );
}

const PAGE_SIZE = 100;
const GAP = 16;
/** Title + subtitle lines under each poster; matches .poster-card text in app.css. */
const CAPTION_HEIGHT = 48;

function PosterGrid({
  libraryId,
  sort,
  order,
  query,
}: {
  libraryId: number;
  sort: SortField;
  order: SortOrder;
  query: string;
}) {
  // TanStack Virtual hands back a mutable instance; opt this component out of the
  // React Compiler's memoization so virtual rows re-render on scroll.
  "use no memo";
  const [total, setTotal] = useState<number | null>(null);
  const [items, setItems] = useState<(ItemSummary | undefined)[]>([]);
  const [error, setError] = useState<string | null>(null);
  const requested = useRef(new Set<number>());
  const gridRef = useRef<HTMLDivElement>(null);
  const [width, setWidth] = useState(0);
  const [offsetTop, setOffsetTop] = useState(0);
  const scrollKey = `scroll:${location.pathname}${location.search}`;
  const lastScroll = useRef(0);
  const restored = useRef(false);

  const loadPage = (page: number) => {
    if (requested.current.has(page)) return;
    requested.current.add(page);
    call(
      api.GET("/api/v1/libraries/{id}/items", {
        params: {
          path: { id: libraryId },
          query: { sort, order, search: query || undefined, limit: PAGE_SIZE, offset: page * PAGE_SIZE },
        },
      }),
    ).then(
      (res) => {
        setTotal(res.total);
        setItems((prev) => {
          const next = prev.slice();
          res.items.forEach((item, i) => {
            next[res.offset + i] = item;
          });
          return next;
        });
      },
      (e: unknown) => {
        requested.current.delete(page);
        setError(errorMessage(e));
      },
    );
  };

  useEffect(() => {
    loadPage(0);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  useLayoutEffect(() => {
    const el = gridRef.current;
    if (!el) return;
    const update = () => {
      setWidth(el.clientWidth);
      setOffsetTop(el.getBoundingClientRect().top + window.scrollY);
    };
    update();
    const ro = new ResizeObserver(update);
    ro.observe(el);
    return () => ro.disconnect();
  }, [total === null]);

  const minCard = width < 520 ? 104 : width < 900 ? 140 : width < 1500 ? 168 : 192;
  const cols = Math.max(2, Math.floor((width + GAP) / (minCard + GAP)));
  const cardWidth = width > 0 ? (width - GAP * (cols - 1)) / cols : minCard;
  const rowHeight = Math.round(cardWidth * 1.5 + CAPTION_HEIGHT);
  const rowCount = total ? Math.ceil(total / cols) : 0;
  const imageWidth = cardWidth * (window.devicePixelRatio || 1) > 340 ? 480 : 320;

  const virtualizer = useWindowVirtualizer({
    count: rowCount,
    estimateSize: () => rowHeight + GAP,
    overscan: 3,
    scrollMargin: offsetTop,
  });

  useEffect(() => {
    virtualizer.measure();
  }, [rowHeight, virtualizer]);

  const rows = virtualizer.getVirtualItems();
  const first = rows.length ? rows[0]!.index * cols : 0;
  const last = rows.length ? Math.min((total ?? 0) - 1, (rows[rows.length - 1]!.index + 1) * cols - 1) : 0;

  // Fetch every page that the visible (+overscan) rows touch.
  useEffect(() => {
    if (total === null) return;
    for (let p = Math.floor(first / PAGE_SIZE); p <= Math.floor(last / PAGE_SIZE); p++) loadPage(p);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [first, last, total]);

  // Remember the scroll position so coming back from an item lands in the same place.
  // A layout effect, so the cleanup runs inside the commit: before the browser can fire
  // the scroll event that clamps the position once the (shorter) next page is laid out.
  useLayoutEffect(() => {
    const onScroll = () => {
      lastScroll.current = window.scrollY;
    };
    window.addEventListener("scroll", onScroll, { passive: true });
    return () => {
      window.removeEventListener("scroll", onScroll);
      if (restored.current) sessionStorage.setItem(scrollKey, String(lastScroll.current));
    };
  }, [scrollKey]);

  useEffect(() => {
    if (total === null || restored.current) return;
    restored.current = true;
    const saved = Number(sessionStorage.getItem(scrollKey));
    if (saved > 0) window.scrollTo(0, saved);
  }, [total, scrollKey]);

  if (error && total === null) return <ErrorState message={error} onRetry={() => (setError(null), loadPage(0))} />;
  if (total === null) return <Loading />;
  if (total === 0)
    return (
      <EmptyState title={query ? "No matches" : "This library is empty"}>
        <p className="muted">
          {query
            ? `Nothing matches “${query}”.`
            : "No items have been found yet. If a scan is running, they'll show up when it finishes."}
        </p>
      </EmptyState>
    );

  return (
    <>
      <p className="muted grid-count">{pluralize(total, "item")}</p>
      <div ref={gridRef} className="vgrid" style={{ height: virtualizer.getTotalSize() }}>
        {rows.map((row) => {
          const start = row.index * cols;
          const cells = [];
          for (let i = start; i < Math.min(start + cols, total); i++) {
            const item = items[i];
            cells.push(
              item ? (
                <PosterCard key={item.id} item={item} width={imageWidth} />
              ) : (
                <div key={`s${i}`} className="poster-card skeleton" aria-hidden="true">
                  <div className="card-media">
                    <div className="art art-poster" />
                  </div>
                </div>
              ),
            );
          }
          return (
            <div
              key={row.key}
              className="vgrid-row"
              style={{
                transform: `translateY(${row.start - virtualizer.options.scrollMargin}px)`,
                gridTemplateColumns: `repeat(${cols}, minmax(0, 1fr))`,
                height: rowHeight,
              }}
            >
              {cells}
            </div>
          );
        })}
      </div>
      {error && (
        <p className="form-error" role="alert">
          <Spinner small /> {error}
        </p>
      )}
    </>
  );
}
