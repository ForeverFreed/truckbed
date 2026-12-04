import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { api, call } from "@/api/client";
import type { SeriesTrackPreferences } from "@/lib/seriesPlayback";

export type NextEpisodeResponse = { episode: import("@truckbed/api-client").ItemSummary | null };
export type TrackPreferencesResponse = { preferences: SeriesTrackPreferences | null };

export const seriesPlaybackKeys = {
  nextEpisode: (id: number) => ["items", "next-episode", id] as const,
  trackPreferences: (id: number) => ["items", "track-preferences", id] as const,
};

/** Next episode for a series (first unwatched) or after a given episode, across seasons. */
export function useNextEpisode(id: number | undefined, enabled = true) {
  return useQuery({
    queryKey: seriesPlaybackKeys.nextEpisode(id ?? -1),
    enabled: enabled && id !== undefined,
    queryFn: ({ signal }) => call(api.GET("/api/v1/items/{id}/next-episode", { params: { path: { id: id! } }, signal })),
  });
}

/** Remembered per-series audio and subtitle choices for the current user. */
export function useSeriesTrackPreferences(id: number | undefined, enabled = true) {
  return useQuery({
    queryKey: seriesPlaybackKeys.trackPreferences(id ?? -1),
    enabled: enabled && id !== undefined,
    queryFn: ({ signal }) => call(api.GET("/api/v1/items/{id}/track-preferences", { params: { path: { id: id! } }, signal })),
  });
}

/** Persist per-series audio and subtitle choices for the current user. */
export function useSaveSeriesTrackPreferences(id: number | undefined) {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: (body: SeriesTrackPreferences) =>
      call(api.PUT("/api/v1/items/{id}/track-preferences", { params: { path: { id: id! } }, body })),
    onSuccess: (res) => {
      if (id !== undefined) qc.setQueryData(seriesPlaybackKeys.trackPreferences(id), res);
    },
  });
}