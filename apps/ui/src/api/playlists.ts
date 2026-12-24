import type { AddToPlaylistResult, PlaylistDetail } from "@truckbed/api-client";
import { skipToken, useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { api, call } from "./client";
import { keys } from "./keys";
import { isLastWrite, pendingWrites, scopes } from "./scopes";

/**
 * Playlists (docs/decisions.md#playlists): the signed-in account's own ordered lists of movies
 * and episodes. Only asked for while the role has them (`User.playlists`); the routes answer 403
 * otherwise. The keys sit under `items` (`keys.playlists`), so whatever refetches titles
 * (watched marks, a title leaving the library) refetches the playlists too.
 */

/** The longest name a playlist takes (the server's limit). */
export const MAX_PLAYLIST_NAME = 80;

/** Your playlists, by name. */
export function usePlaylists(enabled = true) {
  return useQuery({
    queryKey: keys.playlists.list,
    queryFn: ({ signal }) => call(api.GET("/api/v1/playlists", { signal })),
    enabled,
  });
}

/** One of your playlists with its titles, in playing order. */
export function usePlaylist(id: number | undefined, enabled = true) {
  return useQuery({
    queryKey: keys.playlists.detail(id),
    queryFn: id === undefined || !enabled ? skipToken : ({ signal }) => call(api.GET("/api/v1/playlists/{id}", { params: { path: { id } }, signal })),
  });
}

/**
 * After a write to the playlists: refetched once the last one waiting is over. A refetch between
 * two would show the list without the later one for a moment.
 */
function useSettled() {
  const qc = useQueryClient();
  return () => (isLastWrite(qc, scopes.playlists) ? qc.invalidateQueries({ queryKey: keys.playlists.all }) : undefined);
}

type Entries = PlaylistDetail["entries"];

/** `entries` with the title `id` where it was in `before`: after the nearest one ahead of it there that is still in the list. */
function putBack(entries: Entries, before: Entries, id: number): Entries {
  const was = before.findIndex((e) => e.item.id === id);
  const entry = before[was];
  if (!entry) return entries;
  const rest = entries.filter((e) => e.item.id !== id);
  const ahead = new Set(before.slice(0, was).map((e) => e.item.id));
  let at = 0;
  rest.forEach((e, i) => {
    if (ahead.has(e.item.id)) at = i + 1;
  });
  return [...rest.slice(0, at), entry, ...rest.slice(at)];
}

/** Whether a mutation's variables are a removal, a move or a return of the title `id`. */
const changesEntry = (variables: unknown, id: number) => variables === id || (typeof variables === "object" && variables !== null && "itemId" in variables && variables.itemId === id);

export function useCreatePlaylist() {
  const settled = useSettled();
  return useMutation({
    scope: scopes.playlists,
    mutationFn: (name: string) => call(api.POST("/api/v1/playlists", { body: { name } })),
    onSettled: settled,
  });
}

export function useRenamePlaylist() {
  const settled = useSettled();
  return useMutation({
    scope: scopes.playlists,
    mutationFn: ({ id, name }: { id: number; name: string }) => call(api.PATCH("/api/v1/playlists/{id}", { params: { path: { id } }, body: { name } })),
    onSettled: settled,
  });
}

export function useDeletePlaylist() {
  const qc = useQueryClient();
  const settled = useSettled();
  return useMutation({
    scope: scopes.playlists,
    mutationFn: (id: number) => call(api.DELETE("/api/v1/playlists/{id}", { params: { path: { id } } })),
    onSuccess: (_, id) => qc.removeQueries({ queryKey: keys.playlists.detail(id) }),
    onSettled: settled,
  });
}

/**
 * Adds titles to a playlist (a series or season as its episodes), before the entry `before`
 * names or at the end. Answers how many were added and how many were there already.
 */
export function useAddToPlaylist() {
  const settled = useSettled();
  return useMutation({
    scope: scopes.playlists,
    mutationFn: ({ id, itemIds, before }: { id: number; itemIds: number[]; before?: number | null }): Promise<AddToPlaylistResult> =>
      call(api.POST("/api/v1/playlists/{id}/items", { params: { path: { id } }, body: { itemIds, before: before ?? null } })),
    onSettled: settled,
  });
}

/**
 * Writes that change one playlist's entries: removing and moving, in order, shown at once. One
 * that fails puts only its own title back, and only when no later change to it waits.
 */
export function usePlaylistEntries(id: number) {
  const qc = useQueryClient();
  const key = keys.playlists.detail(id);
  const settled = useSettled();
  /** Shows the entries as they will be. */
  const optimistic = async (change: (entries: Entries) => Entries) => {
    await qc.cancelQueries({ queryKey: key });
    const before = qc.getQueryData<PlaylistDetail>(key);
    if (before) qc.setQueryData(key, { ...before, entries: change(before.entries) });
    return { before: before?.entries };
  };
  const undo = (itemId: number, before: Entries | undefined) => {
    const changes = pendingWrites(qc, scopes.playlists).filter((m) => changesEntry(m.state.variables, itemId));
    if (before && changes.length <= 1) qc.setQueryData<PlaylistDetail>(key, (d) => d && { ...d, entries: putBack(d.entries, before, itemId) });
  };
  return {
    remove: useMutation({
      scope: scopes.playlists,
      mutationFn: (itemId: number) => call(api.DELETE("/api/v1/playlists/{id}/items/{item}", { params: { path: { id, item: itemId } } })),
      onMutate: (itemId) => optimistic((entries) => entries.filter((e) => e.item.id !== itemId)),
      onError: (_e, itemId, context) => undo(itemId, context?.before),
      onSettled: settled,
    }),
    /** Puts a removed title back where it was: before `before`, or at the end. */
    restore: useMutation({
      scope: scopes.playlists,
      mutationFn: ({ itemId, before }: { itemId: number; before: number | null }) =>
        call(api.POST("/api/v1/playlists/{id}/items", { params: { path: { id } }, body: { itemIds: [itemId], before } })),
      onSettled: settled,
    }),
    /** Moves an entry from one place in the list to another (`entries` is the list as it will be). */
    move: useMutation({
      scope: scopes.playlists,
      mutationFn: ({ itemId, before }: { itemId: number; before: number | null; entries: Entries }) =>
        call(api.POST("/api/v1/playlists/{id}/items/{item}/move", { params: { path: { id, item: itemId } }, body: { before } })),
      onMutate: ({ entries }) => optimistic(() => entries),
      onError: (_e, { itemId }, context) => undo(itemId, context?.before),
      onSettled: settled,
    }),
  };
}
