import type { LibraryFilters, LibraryView, LibraryViewPrefs, Resolution, SortField, SortOrder } from "@nitrate/api-client";

/**
 * A library's view (sort, order, filters, grid/list) as it lives in the URL (DESIGN.md §5.2:
 * every filter and sort has a URL) and in the user's remembered preferences (§5.2 SHOULD).
 * URL keys: `sort`, `order`, `view`, `q`, `played` (1/0), `res` (comma list), `codec`
 * (comma list), `hdr` (1/0), `added` (days), `missing` (1).
 */
export type LibraryViewState = {
  sort: SortField;
  order: SortOrder;
  view: LibraryView;
  q: string;
  filters: LibraryFilters;
};

export const SORTS: { value: SortField; defaultOrder: SortOrder }[] = [
  { value: "title", defaultOrder: "asc" },
  { value: "date_added", defaultOrder: "desc" },
  { value: "year", defaultOrder: "desc" },
  { value: "rating", defaultOrder: "desc" },
  { value: "runtime", defaultOrder: "desc" },
  { value: "size", defaultOrder: "desc" },
];

export const RESOLUTIONS: Resolution[] = ["uhd", "fhd", "hd", "sd"];
export const ADDED_DAYS = [7, 30, 90] as const;

/** URL keys that make up the view; if none is present, remembered preferences apply. */
export const VIEW_KEYS = ["sort", "order", "view", "played", "res", "codec", "hdr", "added", "missing"] as const;

const bool = (v: string | null) => (v === "1" ? true : v === "0" ? false : null);
const list = (v: string | null) => (v ? v.split(",").filter(Boolean) : []);

export function defaultOrder(sort: SortField): SortOrder {
  return SORTS.find((x) => x.value === sort)?.defaultOrder ?? "asc";
}

export function parseView(params: URLSearchParams): LibraryViewState {
  const rawSort = params.get("sort");
  const sort: SortField = SORTS.some((x) => x.value === rawSort) ? (rawSort as SortField) : "title";
  const rawOrder = params.get("order");
  const order: SortOrder = rawOrder === "asc" || rawOrder === "desc" ? rawOrder : defaultOrder(sort);
  const added = Number(params.get("added"));
  return {
    sort,
    order,
    view: params.get("view") === "list" ? "list" : "grid",
    q: params.get("q") ?? "",
    filters: {
      played: bool(params.get("played")),
      resolutions: list(params.get("res")).filter((r): r is Resolution => (RESOLUTIONS as string[]).includes(r)),
      codecs: list(params.get("codec")).slice(0, 30),
      hdr: bool(params.get("hdr")),
      addedWithinDays: added > 0 ? added : null,
      missingMetadata: params.get("missing") === "1" ? true : null,
    },
  };
}

/** The view as URL params (defaults left out, so URLs stay short). `q` is kept as is. */
export function viewParams(v: Omit<LibraryViewState, "q">): Record<string, string | null> {
  const f = v.filters;
  return {
    sort: v.sort === "title" ? null : v.sort,
    order: v.order === defaultOrder(v.sort) ? null : v.order,
    view: v.view === "grid" ? null : v.view,
    played: f.played == null ? null : f.played ? "1" : "0",
    res: f.resolutions?.length ? f.resolutions.join(",") : null,
    codec: f.codecs?.length ? f.codecs.join(",") : null,
    hdr: f.hdr == null ? null : f.hdr ? "1" : "0",
    added: f.addedWithinDays ? String(f.addedWithinDays) : null,
    missing: f.missingMetadata ? "1" : null,
  };
}

export function toPrefs(v: LibraryViewState, columns: string[]): LibraryViewPrefs {
  return { view: v.view, sort: v.sort, order: v.order, filters: v.filters, columns };
}

/** Stable cache key for a view (everything that changes the server's answer). */
export function viewKey(v: LibraryViewState): string {
  return JSON.stringify([v.sort, v.order, v.q, libraryQueryParams(v)]);
}

export function activeFilterCount(f: LibraryFilters): number {
  return (
    (f.played == null ? 0 : 1) +
    (f.resolutions?.length ? 1 : 0) +
    (f.codecs?.length ? 1 : 0) +
    (f.hdr == null ? 0 : 1) +
    (f.addedWithinDays ? 1 : 0) +
    (f.missingMetadata ? 1 : 0)
  );
}

/** Query parameters for `GET /libraries/{id}/items`. */
export function libraryQueryParams(v: LibraryViewState) {
  const f = v.filters;
  return {
    sort: v.sort,
    order: v.order,
    search: v.q || undefined,
    played: f.played ?? undefined,
    resolution: f.resolutions?.length ? f.resolutions.join(",") : undefined,
    codec: f.codecs?.length ? f.codecs.join(",") : undefined,
    hdr: f.hdr ?? undefined,
    addedWithinDays: f.addedWithinDays ?? undefined,
    missingMetadata: f.missingMetadata ?? undefined,
  };
}
