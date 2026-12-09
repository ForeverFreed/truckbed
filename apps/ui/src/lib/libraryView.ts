import type { FilterField, FilterGroup, FilterRule, GroupBy, LibraryFilters, LibraryView, LibraryViewPrefs, Resolution, SavedQuery, SortField, SortOrder } from "@truckbed/api-client";

/**
 * A library's view (sort, order, grouping, filters, grid/list) as it lives in the URL
 * (DESIGN.md §5.2: every filter and sort has a URL) and in the user's remembered preferences
 * (§5.2 SHOULD). URL keys: `sort`, `order`, `group` (`genre`), `view`, `q`, `played` (1/0),
 * `res` (comma list), `codec` (comma list), `hdr` (1/0), `added` (days), `missing` (1),
 * `where` (the "More filters" rules, JSON) and `sv` (the smart view it was opened from).
 */
export type LibraryViewState = {
  sort: SortField;
  order: SortOrder;
  group: GroupBy;
  view: LibraryView;
  q: string;
  filters: LibraryFilters;
  /** The filter builder's rules, possibly with rules still being filled in. */
  filter: FilterGroup | null;
};

export const SORTS: { value: SortField; defaultOrder: SortOrder }[] = [
  { value: "title", defaultOrder: "asc" },
  { value: "date_added", defaultOrder: "desc" },
  { value: "release_date", defaultOrder: "desc" },
  { value: "rating", defaultOrder: "desc" },
  { value: "runtime", defaultOrder: "desc" },
  { value: "size", defaultOrder: "desc" },
  { value: "resolution", defaultOrder: "desc" },
];

/**
 * Sort values from before the current API, as old URLs and bookmarks carry them: sort by year
 * became sort by release date.
 */
const OLD_SORTS: Record<string, SortField> = { year: "release_date" };

/**
 * What tells a file detail (size, resolution, codec, HDR). A role without file details gets
 * none of them from the server, which also refuses to sort or filter by them: the order and
 * the matches would tell what the fields don't.
 */
const DETAIL_SORTS: readonly SortField[] = ["size", "resolution"];
const DETAIL_FIELDS: readonly FilterField[] = ["resolution", "codec", "hdr", "size"];
const DETAIL_COLUMNS: readonly string[] = ["resolution", "codec", "hdr", "size"];
export const isDetailSort = (sort: SortField) => DETAIL_SORTS.includes(sort);
export const isDetailField = (field: FilterField) => DETAIL_FIELDS.includes(field);
export const isDetailColumn = (column: string) => DETAIL_COLUMNS.includes(column);

const withoutDetailRules = (g: FilterGroup): FilterGroup => ({
  match: g.match,
  rules: (g.rules ?? []).filter((r) => !isDetailField(r.field)),
  groups: (g.groups ?? []).map(withoutDetailRules),
});

/**
 * The view a role without file details gets from a URL, a remembered view or a smart view
 * that sorts or filters by one: the same view without those parts (title order instead).
 */
export function withoutFileDetails<V extends Pick<LibraryViewState, "sort" | "order" | "filters"> & { filter?: FilterGroup | null }>(v: V): V {
  const sort = isDetailSort(v.sort) ? "title" : v.sort;
  return {
    ...v,
    sort,
    order: sort === v.sort ? v.order : defaultOrder(sort),
    filters: { ...v.filters, resolutions: [], codecs: [], hdr: null },
    filter: v.filter ? withoutDetailRules(v.filter) : null,
  };
}

export const RESOLUTIONS: Resolution[] = ["uhd", "fhd", "hd", "sd"];
export const ADDED_DAYS = [7, 30, 90] as const;

/** URL keys that make up the view; if none is present, remembered preferences apply. */
export const VIEW_KEYS = ["sort", "order", "group", "view", "played", "res", "codec", "hdr", "added", "missing", "where", "sv"] as const;

const bool = (v: string | null) => (v === "1" ? true : v === "0" ? false : null);
const list = (v: string | null) => (v ? v.split(",").filter(Boolean) : []);

export function defaultOrder(sort: SortField): SortOrder {
  return SORTS.find((x) => x.value === sort)?.defaultOrder ?? "asc";
}

export function parseView(params: URLSearchParams): LibraryViewState {
  const rawSort = params.get("sort") ?? "";
  const sort: SortField = SORTS.find((x) => x.value === rawSort)?.value ?? OLD_SORTS[rawSort] ?? "title";
  const rawOrder = params.get("order");
  const order: SortOrder = rawOrder === "asc" || rawOrder === "desc" ? rawOrder : defaultOrder(sort);
  const added = Number(params.get("added"));
  return {
    sort,
    order,
    group: params.get("group") === "genre" ? "genre" : "none",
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
    filter: parseFilter(params.get("where")),
  };
}

/** A filter group from the URL, or `null` when it's missing or not one. */
function parseFilter(raw: string | null): FilterGroup | null {
  if (!raw) return null;
  try {
    const g: unknown = JSON.parse(raw);
    return isGroup(g) ? g : null;
  } catch {
    return null;
  }
}

const isRule = (r: unknown): boolean => {
  if (typeof r !== "object" || r === null) return false;
  const x: Partial<FilterRule> = r;
  return typeof x.field === "string" && typeof x.op === "string";
};

const isGroup = (g: unknown): g is FilterGroup => {
  if (typeof g !== "object" || g === null) return false;
  const x: Partial<FilterGroup> = g;
  return (
    (x.match === "all" || x.match === "any") &&
    (x.rules === undefined || (Array.isArray(x.rules) && x.rules.every(isRule))) &&
    (x.groups === undefined || (Array.isArray(x.groups) && x.groups.every(isGroup)))
  );
};

/** A rule the user hasn't finished (no value yet) doesn't filter anything. */
const complete = (r: FilterRule) => r.value !== null && r.value !== undefined && r.value !== "" && !(typeof r.value === "number" && Number.isNaN(r.value));

/** The rules that actually filter: unfinished rules and empty groups left out; `null` if none. */
export function cleanFilter(g: FilterGroup | null | undefined): FilterGroup | null {
  if (!g) return null;
  const rules = (g.rules ?? []).filter(complete).map((r) => ({ field: r.field, op: r.op, value: r.value }));
  const groups = (g.groups ?? []).map(cleanFilter).filter((x): x is FilterGroup => x !== null);
  return rules.length || groups.length ? { match: g.match, rules, groups } : null;
}

/** Rules in effect (for the "More filters" count). */
export function filterRuleCount(g: FilterGroup | null | undefined): number {
  const c = cleanFilter(g);
  if (!c) return 0;
  return (c.rules ?? []).length + (c.groups ?? []).reduce((n, x) => n + filterRuleCount(x), 0);
}

/** The view as URL params (defaults left out, so URLs stay short). `q` is kept as is. */
export function viewParams(v: Omit<LibraryViewState, "q" | "filter"> & { filter?: FilterGroup | null }): Record<string, string | null> {
  const f = v.filters;
  return {
    // Kept while rules are being filled in (unfinished ones survive a reload).
    where: v.filter && ((v.filter.rules ?? []).length || (v.filter.groups ?? []).length) ? JSON.stringify(v.filter) : null,
    sort: v.sort === "title" ? null : v.sort,
    order: v.order === defaultOrder(v.sort) ? null : v.order,
    group: v.group === "none" ? null : v.group,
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
  return { view: v.view, sort: v.sort, order: v.order, group: v.group, filters: v.filters, columns };
}

/**
 * One section of a view grouped by genre: titles with this genre, or (`null`) the titles
 * without one.
 */
export type GenreKey = { genre: string | null };

/** Stable cache key for a view, or one of its genre sections (everything that changes the server's answer). */
export function viewKey(v: LibraryViewState, section?: GenreKey): string {
  return JSON.stringify(libraryQueryParams(v, section));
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

/** Query parameters for `GET /libraries/{id}/items`, for the whole view or one genre section. */
export function libraryQueryParams(v: LibraryViewState, section?: GenreKey) {
  const f = v.filters;
  const filter = cleanFilter(v.filter);
  return {
    genre: section?.genre ?? undefined,
    noGenre: section && section.genre === null ? true : undefined,
    filter: filter ? JSON.stringify(filter) : undefined,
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

/** A smart view's saved query, from a library view. */
export function toSavedQuery(v: LibraryViewState): SavedQuery {
  return { sort: v.sort, order: v.order, group: v.group, search: v.q || null, filters: v.filters, filter: cleanFilter(v.filter) };
}

/** URL params that open a smart view (its query, plus `sv` to name it). */
export function savedQueryParams(id: number, q: SavedQuery): URLSearchParams {
  const p = new URLSearchParams();
  const v = viewParams({ sort: q.sort, order: q.order, group: q.group, view: "grid", filters: q.filters, filter: q.filter ?? null });
  for (const [k, val] of Object.entries(v)) if (val !== null && k !== "view") p.set(k, val);
  if (q.search) p.set("q", q.search);
  p.set("sv", String(id));
  return p;
}

/**
 * Whether a view shows what a saved query does (so there's nothing to save). Without file
 * details the saved query counts as the part of it this user can open.
 */
export function sameQuery(v: LibraryViewState, q: SavedQuery, fileDetails = true): boolean {
  return JSON.stringify(normalize(toSavedQuery(v))) === JSON.stringify(normalize(fileDetails ? q : withoutFileDetails(q)));
}

const normalize = (q: SavedQuery): SavedQuery => ({
  sort: q.sort,
  order: q.order,
  group: q.group,
  search: q.search || null,
  filters: {
    played: q.filters.played ?? null,
    resolutions: [...(q.filters.resolutions ?? [])].sort(),
    codecs: [...(q.filters.codecs ?? [])].sort(),
    hdr: q.filters.hdr ?? null,
    addedWithinDays: q.filters.addedWithinDays ?? null,
    missingMetadata: q.filters.missingMetadata ?? null,
  },
  filter: cleanFilter(q.filter),
});
