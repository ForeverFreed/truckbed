import type { components } from "@truckbed/api-client";
import { useInfiniteQuery, useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { api, call } from "./client";
import { keys } from "./queries";

/**
 * Watch history and statistics (docs/decisions.md, "Watch history and statistics"): your own
 * in My settings → History, anyone's on Server → Statistics (`manage_users`). Kept out of
 * `queries.ts` so only those pages download them.
 */

type Schemas = components["schemas"];
export type HistoryEntry = Schemas["HistoryEntryDto"];
export type Statistics = Schemas["StatisticsDto"];
export type RankedTitle = Schemas["RankedTitle"];
export type UserTotals = Schemas["UserTotalsDto"];

/** A statistics period: 7, 30 or 90 days, or all time (`null`). */
export type Period = 7 | 30 | 90 | null;
export const PERIODS: Period[] = [7, 30, 90, null];

/** Whose history: the signed-in user's (`"me"`) or another account's id. */
export type Whose = "me" | number;

const PAGE = 50;

const historyKeys = {
  list: (whose: Whose) => [...keys.history, "list", whose] as const,
  statistics: (whose: Whose, days: Period) => [...keys.history, "statistics", whose, days] as const,
  mostPlayed: (days: Period) => [...keys.history, "most-played", days] as const,
  users: (days: Period) => [...keys.history, "users", days] as const,
};

const days = (period: Period) => period ?? undefined;

/** A watch history, newest first, a page at a time. */
export function useHistory(whose: Whose) {
  return useInfiniteQuery({
    queryKey: historyKeys.list(whose),
    initialPageParam: undefined as number | undefined,
    queryFn: ({ pageParam, signal }) => {
      const query = { limit: PAGE, before: pageParam };
      return whose === "me"
        ? call(api.GET("/api/v1/me/history", { params: { query }, signal }))
        : call(api.GET("/api/v1/users/{id}/history", { params: { path: { id: whose }, query }, signal }));
    },
    getNextPageParam: (last) => last.nextBefore ?? undefined,
  });
}

export function useStatistics(whose: Whose, period: Period) {
  return useQuery({
    queryKey: historyKeys.statistics(whose, period),
    queryFn: ({ signal }) => {
      const query = { days: days(period) };
      return whose === "me"
        ? call(api.GET("/api/v1/me/statistics", { params: { query }, signal }))
        : call(api.GET("/api/v1/users/{id}/statistics", { params: { path: { id: whose }, query }, signal }));
    },
  });
}

/** The ten movies and ten series watched most. Needs `manage_users`. */
export function useMostPlayed(period: Period) {
  return useQuery({
    queryKey: historyKeys.mostPlayed(period),
    queryFn: ({ signal }) => call(api.GET("/api/v1/statistics/most-played", { params: { query: { days: days(period) } }, signal })),
  });
}

/** Every account's totals. Needs `manage_users`. */
export function useUserTotals(period: Period) {
  return useQuery({
    queryKey: historyKeys.users(period),
    queryFn: ({ signal }) => call(api.GET("/api/v1/statistics/users", { params: { query: { days: days(period) } }, signal })),
  });
}

/** Writes to a history run one after the other. */
const scope = { id: "history" };

/**
 * Removing an entry or clearing a history also resets watched marks and resume positions:
 * the history, the statistics and every title's watch state are refetched.
 */
function useChanged() {
  const qc = useQueryClient();
  return () => Promise.all([qc.invalidateQueries({ queryKey: keys.history }), qc.invalidateQueries({ queryKey: ["items"] })]);
}

/** Removes one entry, and resets that title's watched mark and resume position. */
export function useRemoveEntry(whose: Whose) {
  const changed = useChanged();
  return useMutation({
    scope,
    mutationFn: (entry: number) =>
      whose === "me"
        ? call(api.DELETE("/api/v1/me/history/{entry}", { params: { path: { entry } } }))
        : call(api.DELETE("/api/v1/users/{id}/history/{entry}", { params: { path: { id: whose, entry } } })),
    onSuccess: changed,
  });
}

/** Clears a whole history, and every watched mark and resume position with it. */
export function useClearHistory(whose: Whose) {
  const changed = useChanged();
  return useMutation({
    scope,
    mutationFn: () => (whose === "me" ? call(api.DELETE("/api/v1/me/history")) : call(api.DELETE("/api/v1/users/{id}/history", { params: { path: { id: whose } } }))),
    onSuccess: changed,
  });
}
