import { skipToken, useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { api, call } from "@/api/client";
import type { SeriesTrackPreferences } from "@/lib/seriesPlayback";

export const seriesPlaybackKeys = {
  nextEpisode: (id: number) => ["items", "next-episode", id] as const,
  trackPreferences: (id: number) => ["items", "track-preferences", id] as const,
};

/** Next episode for a series (first unwatched) or after a given episode, across seasons. */
export function useNextEpisode(id: number | undefined, enabled = true) {
  return useQuery({
    queryKey: seriesPlaybackKeys.nextEpisode(id ?? -1),
    queryFn:
      id === undefined || !enabled
        ? skipToken
        : ({ signal }) => call(api.GET("/api/v1/items/{id}/next-episode", { params: { path: { id } }, signal })),
  });
}

/** Remembered per-series audio and subtitle choices for the current user. */
export function useSeriesTrackPreferences(id: number | undefined, enabled = true) {
  return useQuery({
    queryKey: seriesPlaybackKeys.trackPreferences(id ?? -1),
    queryFn:
      id === undefined || !enabled
        ? skipToken
        : ({ signal }) => call(api.GET("/api/v1/items/{id}/track-preferences", { params: { path: { id } }, signal })),
  });
}

/**
 * Persist per-series audio and subtitle choices for the current user. `id` is the series';
 * without one, saving fails at once and sends nothing.
 */
export function useSaveSeriesTrackPreferences(id: number | undefined) {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: (body: SeriesTrackPreferences) => saveSeriesTrackPreferences(id, body),
    onSuccess: (res) => {
      if (id !== undefined) qc.setQueryData(seriesPlaybackKeys.trackPreferences(id), res);
    },
  });
}

/** Saves a series' track choices; rejects without a request when there's no series. */
export function saveSeriesTrackPreferences(id: number | undefined, body: SeriesTrackPreferences) {
  if (id === undefined) return Promise.reject(new Error("track choices are saved for a series, and there is none"));
  return call(api.PUT("/api/v1/items/{id}/track-preferences", { params: { path: { id } }, body }));
}