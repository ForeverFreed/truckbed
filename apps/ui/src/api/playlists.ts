import type { AddToPlaylistResult, PlaylistDetail } from "@truckbed/api-client";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { api, call } from "./client";

/**
 * Playlists (docs/decisions.md#playlists): the signed-in account's own ordered lists of movies
 * and episodes. Only asked for while the role has them (`User.playlists`); the routes answer 403
 * otherwise. The keys sit under `items`, so whatever refetches titles (watched marks, a title
 * leaving the library) refetches the playlists too.
 */
export const playlistKeys = {
  all: ["items", "playlists"] as const,
  list: ["items", "playlists", "list"] as const,
  detail: (id: number) => ["items", "playlists", "detail", id] as const,
};

/** The longest name a playlist takes (the server's limit). */
export const MAX_PLAYLIST_NAME = 80;

/** Your playlists, by name. */
export function usePlaylists(enabled = true) {
  return useQuery({
    queryKey: playlistKeys.list,
    queryFn: ({ signal }) => call(api.GET("/api/v1/playlists", { signal })),
    enabled,
  });
}

/** One of your playlists with its titles, in playing order. */
export function usePlaylist(id: number | undefined, enabled = true) {
  return useQuery({
    queryKey: playlistKeys.detail(id ?? -1),
    queryFn: ({ signal }) => call(api.GET("/api/v1/playlists/{id}", { params: { path: { id: id! } }, signal })),
    enabled: enabled && id !== undefined,
  });
}

/** Writes to one playlist run one after the other, in the order they were made. */
const scopeOf = (id: number) => ({ id: `playlist-${id}` });
/** Writes to the list (new, renamed, deleted playlists). */
const LIST_SCOPE = { id: "playlists" };

function useChanged() {
  const qc = useQueryClient();
  return () => qc.invalidateQueries({ queryKey: playlistKeys.all });
}

export function useCreatePlaylist() {
  const changed = useChanged();
  return useMutation({
    scope: LIST_SCOPE,
    mutationFn: (name: string) => call(api.POST("/api/v1/playlists", { body: { name } })),
    onSuccess: changed,
  });
}

export function useRenamePlaylist() {
  const changed = useChanged();
  return useMutation({
    scope: LIST_SCOPE,
    mutationFn: ({ id, name }: { id: number; name: string }) => call(api.PATCH("/api/v1/playlists/{id}", { params: { path: { id } }, body: { name } })),
    onSuccess: changed,
  });
}

export function useDeletePlaylist() {
  const qc = useQueryClient();
  return useMutation({
    scope: LIST_SCOPE,
    mutationFn: (id: number) => call(api.DELETE("/api/v1/playlists/{id}", { params: { path: { id } } })),
    onSuccess: (_, id) => {
      qc.removeQueries({ queryKey: playlistKeys.detail(id) });
      return qc.invalidateQueries({ queryKey: playlistKeys.list });
    },
  });
}

/**
 * Adds titles to a playlist (a series or season as its episodes), before the entry `before`
 * names or at the end. Answers how many were added and how many were there already.
 */
export function useAddToPlaylist() {
  const changed = useChanged();
  return useMutation({
    mutationFn: ({ id, itemIds, before }: { id: number; itemIds: number[]; before?: number | null }): Promise<AddToPlaylistResult> =>
      call(api.POST("/api/v1/playlists/{id}/items", { params: { path: { id } }, body: { itemIds, before: before ?? null } })),
    onSuccess: changed,
  });
}

/** Writes that change one playlist's entries: removing and moving, in order, shown at once. */
export function usePlaylistEntries(id: number) {
  const qc = useQueryClient();
  const key = playlistKeys.detail(id);
  const mutationKey = ["playlist", id];
  const changed = useChanged();
  // Refetched once the last queued write is done: a refetch between two would show the list
  // without the later one for a moment.
  const settled = () => (qc.isMutating({ mutationKey }) <= 1 ? changed() : undefined);
  /** Shows the entries as they will be, and puts them back if the server says no. */
  const optimistic = async (change: (d: PlaylistDetail) => PlaylistDetail) => {
    await qc.cancelQueries({ queryKey: key });
    const before = qc.getQueryData<PlaylistDetail>(key);
    if (before) qc.setQueryData(key, change(before));
    return { before };
  };
  const rollback = (_e: unknown, _v: unknown, ctx: { before?: PlaylistDetail } | undefined) => {
    if (ctx?.before) qc.setQueryData(key, ctx.before);
  };
  return {
    remove: useMutation({
      mutationKey,
      scope: scopeOf(id),
      mutationFn: (itemId: number) => call(api.DELETE("/api/v1/playlists/{id}/items/{item}", { params: { path: { id, item: itemId } } })),
      onMutate: (itemId) => optimistic((d) => ({ ...d, entries: d.entries.filter((e) => e.item.id !== itemId) })),
      onError: rollback,
      onSettled: settled,
    }),
    /** Puts a removed title back where it was: before `before`, or at the end. */
    restore: useMutation({
      mutationKey,
      scope: scopeOf(id),
      mutationFn: ({ itemId, before }: { itemId: number; before: number | null }) =>
        call(api.POST("/api/v1/playlists/{id}/items", { params: { path: { id } }, body: { itemIds: [itemId], before } })),
      onSettled: settled,
    }),
    /** Moves an entry from one place in the list to another (`entries` is the list as it will be). */
    move: useMutation({
      mutationKey,
      scope: scopeOf(id),
      mutationFn: ({ itemId, before }: { itemId: number; before: number | null; entries: PlaylistDetail["entries"] }) =>
        call(api.POST("/api/v1/playlists/{id}/items/{item}/move", { params: { path: { id, item: itemId } }, body: { before } })),
      onMutate: ({ entries }) => optimistic((d) => ({ ...d, entries })),
      onError: rollback,
      onSettled: settled,
    }),
  };
}
