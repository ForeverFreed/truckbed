import type { components } from "@truckbed/api-client";
import { keepPreviousData, useQuery } from "@tanstack/react-query";
import { api, call } from "./client";

/**
 * System metrics (docs/decisions.md, "System metrics"): the server's CPU, memory, graphics
 * card and bandwidth use for Server → Metrics (`manage_settings`). Kept out of `queries.ts`
 * so only that page downloads it.
 */

type Schemas = components["schemas"];
export type MetricsReport = Schemas["MetricsReport"];
export type MetricPoint = Schemas["MetricPoint"];
export type MetricsRange = Schemas["MetricsRange"];
export type MetricSources = Schemas["MetricSources"];

export const RANGES: MetricsRange[] = ["hour", "day", "week", "month"];

/** The report for `range`, fetched again each time the server takes a sample while the page is open. */
export function useMetrics(range: MetricsRange) {
  return useQuery({
    queryKey: ["system", "metrics", range] as const,
    queryFn: ({ signal }) => call(api.GET("/api/v1/system/metrics", { params: { query: { range } }, signal })),
    // The graphs keep their place while another range loads.
    placeholderData: keepPreviousData,
    refetchInterval: (query) => (query.state.data?.sampleSeconds ?? 10) * 1000,
  });
}
