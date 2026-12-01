import type { ItemSummary, Library, LibraryActivity, User, UserPreferences } from "@nitrate/api-client";
import { keepPreviousData, useMutation, useQuery, useQueryClient, type QueryClient } from "@tanstack/react-query";
import { libraryQueryParams, viewKey, type LibraryViewState } from "@/lib/libraryView";
import { api, call } from "./client";

/**
 * TanStack Query hooks for every server read and write (DESIGN.md §18). Components never
 * call `api` directly: these give them caching, stale-while-revalidate and retries (§9).
 */

export const keys = {
  setup: ["setup"] as const,
  me: ["me"] as const,
  libraries: ["libraries"] as const,
  activity: ["libraries", "activity"] as const,
  resume: ["items", "resume"] as const,
  latest: (libraryId: number) => ["items", "latest", libraryId] as const,
  libraryPage: (libraryId: number, view: string, page: number) => ["items", "library", libraryId, view, page] as const,
  filterOptions: (libraryId: number) => ["items", "filters", libraryId] as const,
  similar: (id: number) => ["items", "similar", id] as const,
  preferences: ["preferences"] as const,
  item: (id: number) => ["items", "detail", id] as const,
  children: (id: number) => ["items", "children", id] as const,
  search: (q: string) => ["items", "search", q] as const,
  users: ["users"] as const,
  settings: ["settings"] as const,
  hardware: ["system", "transcoding"] as const,
  sessions: ["playback", "sessions"] as const,
  directories: (path: string) => ["system", "directories", path] as const,
};

// ---- session ---------------------------------------------------------------------------

export function useSetupStatus() {
  return useQuery({ queryKey: keys.setup, queryFn: ({ signal }) => call(api.GET("/api/v1/setup", { signal })) });
}

export function useMe(enabled: boolean) {
  return useQuery({
    queryKey: keys.me,
    queryFn: ({ signal }) => call(api.GET("/api/v1/auth/me", { signal })),
    enabled,
    retry: false,
  });
}

export function useLogin() {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: (body: { username: string; password: string; deviceName: string }) =>
      call(api.POST("/api/v1/auth/login", { body: { ...body, client: "nitrate-web" } })),
    onSuccess: (res) => signedIn(qc, res.user),
  });
}

export function useSetup() {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: (body: { setupToken: string; username: string; password: string; displayName: string | null }) =>
      call(api.POST("/api/v1/setup", { body })),
    onSuccess: (res) => {
      qc.setQueryData(keys.setup, { setupRequired: false });
      signedIn(qc, res.user);
    },
  });
}

/**
 * Drop everything cached for the current user. `me` is kept as a query and updated in
 * place: `Boot` observes it, and an observer keeps watching a removed query (it would never
 * see the new user, or would keep showing the old one).
 */
export function clearUserData(qc: QueryClient) {
  qc.removeQueries({ predicate: (q) => q.queryKey[0] !== "setup" && q.queryKey[0] !== keys.me[0] });
}

/** Signed out (or the session ended): forget the user, and `Boot` shows sign-in. */
export function signedOut(qc: QueryClient) {
  clearUserData(qc);
  void qc.resetQueries({ queryKey: keys.me });
}

function signedIn(qc: QueryClient, user: User) {
  // A different user may sign in on the same page: drop everything cached for the old one.
  clearUserData(qc);
  qc.setQueryData(keys.me, user);
}

export function useLogout() {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: () => call(api.POST("/api/v1/auth/logout")),
    onSettled: () => signedOut(qc),
  });
}

export function useChangePassword() {
  return useMutation({
    mutationFn: (body: { currentPassword: string; newPassword: string }) =>
      call(api.PUT("/api/v1/auth/password", { body })),
  });
}

// ---- browsing --------------------------------------------------------------------------

export function useLibraries() {
  return useQuery({
    queryKey: keys.libraries,
    queryFn: ({ signal }) => call(api.GET("/api/v1/libraries", { signal })),
  });
}

export function useResume() {
  return useQuery({
    queryKey: keys.resume,
    queryFn: ({ signal }) => call(api.GET("/api/v1/items/resume", { params: { query: { limit: 20 } }, signal })),
  });
}

export function useLatest(libraryId: number) {
  return useQuery({
    queryKey: keys.latest(libraryId),
    queryFn: ({ signal }) =>
      call(api.GET("/api/v1/items/latest", { params: { query: { libraryId, limit: 24 } }, signal })),
  });
}

export const LIBRARY_PAGE_SIZE = 100;

/** Fetch options for one page of a library grid or list (used through `useQueries`). */
export function libraryPageQuery(libraryId: number, view: LibraryViewState, page: number) {
  return {
    queryKey: keys.libraryPage(libraryId, viewKey(view), page),
    queryFn: ({ signal }: { signal: AbortSignal }) =>
      call(
        api.GET("/api/v1/libraries/{id}/items", {
          params: {
            path: { id: libraryId },
            query: { ...libraryQueryParams(view), limit: LIBRARY_PAGE_SIZE, offset: page * LIBRARY_PAGE_SIZE },
          },
          signal,
        }),
      ),
  };
}

/** Values the library's filter chips can offer. */
export function useFilterOptions(libraryId: number) {
  return useQuery({
    queryKey: keys.filterOptions(libraryId),
    queryFn: ({ signal }) => call(api.GET("/api/v1/libraries/{id}/filters", { params: { path: { id: libraryId } }, signal })),
    staleTime: 60_000,
  });
}

/** "More like this" on a details page. */
export function useSimilar(id: number) {
  return useQuery({
    queryKey: keys.similar(id),
    queryFn: ({ signal }) =>
      call(api.GET("/api/v1/items/{id}/similar", { params: { path: { id }, query: { limit: 20 } }, signal })),
  });
}

export function useItem(id: number) {
  return useQuery({
    queryKey: keys.item(id),
    queryFn: ({ signal }) => call(api.GET("/api/v1/items/{id}", { params: { path: { id } }, signal })),
  });
}

export function useChildren(id: number | undefined) {
  return useQuery({
    queryKey: keys.children(id ?? -1),
    queryFn: ({ signal }) => call(api.GET("/api/v1/items/{id}/children", { params: { path: { id: id! } }, signal })),
    enabled: id !== undefined,
  });
}

/** Episode overviews aren't in the children list: one detail fetch per episode (one season at a time). */
export function useEpisodeOverviews(episodes: ItemSummary[] | undefined) {
  return useQuery({
    queryKey: ["items", "overviews", episodes?.map((e) => e.id).join(",") ?? ""],
    enabled: Boolean(episodes?.length),
    placeholderData: keepPreviousData,
    queryFn: async ({ signal }) => {
      const all = await Promise.all(
        (episodes ?? []).map((e) =>
          call(api.GET("/api/v1/items/{id}", { params: { path: { id: e.id } }, signal })).catch(() => null),
        ),
      );
      const map = new Map<number, string>();
      for (const d of all) if (d?.overview) map.set(d.id, d.overview);
      return map;
    },
  });
}

export function useSearch(q: string) {
  return useQuery({
    queryKey: keys.search(q),
    enabled: q.trim().length > 0,
    placeholderData: keepPreviousData,
    queryFn: ({ signal }) => call(api.GET("/api/v1/search", { params: { query: { q, limit: 60 } }, signal })),
  });
}

/** Mark watched/unwatched. Optimistic (DESIGN.md §1.2); the caller offers Undo (§6.7). */
export function useSetPlayed() {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: ({ id, played }: { id: number; played: boolean }) => {
      const path = { params: { path: { id } } };
      return played ? call(api.POST("/api/v1/items/{id}/played", path)) : call(api.DELETE("/api/v1/items/{id}/played", path));
    },
    onMutate: async ({ id, played }) => {
      await qc.cancelQueries({ queryKey: keys.item(id) });
      qc.setQueryData(keys.item(id), (old: { userData: { played: boolean } } | undefined) =>
        old ? { ...old, userData: { ...old.userData, played } } : old,
      );
    },
    onSettled: () => qc.invalidateQueries({ queryKey: ["items"] }),
  });
}

export function useRefreshItem() {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: (id: number) => call(api.POST("/api/v1/items/{id}/refresh", { params: { path: { id } } })),
    onSettled: (_d, _e, id) => qc.invalidateQueries({ queryKey: keys.item(id) }),
  });
}

// ---- preferences -----------------------------------------------------------------------

/** The user's UI preferences, loaded once per session (server copy follows them around). */
export function usePreferences() {
  return useQuery({
    queryKey: keys.preferences,
    queryFn: ({ signal }) => call(api.GET("/api/v1/me/preferences", { signal })),
    staleTime: Infinity,
  });
}

/**
 * Change preferences: applied locally at once (DESIGN.md §11: user preferences auto-save),
 * then saved; the server's copy wins if the save fails.
 */
export function useUpdatePreferences() {
  const qc = useQueryClient();
  const save = useMutation({
    mutationFn: (body: UserPreferences) => call(api.PUT("/api/v1/me/preferences", { body })),
    onSuccess: (saved) => qc.setQueryData(keys.preferences, saved),
    onError: () => qc.invalidateQueries({ queryKey: keys.preferences }),
  });
  const update = (change: (p: UserPreferences) => UserPreferences) => {
    const current = qc.getQueryData<UserPreferences>(keys.preferences);
    if (!current) return;
    const next = change(current);
    qc.setQueryData(keys.preferences, next);
    save.mutate(next);
  };
  return { update, isPending: save.isPending, isSuccess: save.isSuccess, error: save.error };
}

// ---- admin -----------------------------------------------------------------------------

/** Scan activity: polled every 2 s while something runs or is queued, every 15 s otherwise. */
export function useActivity() {
  return useQuery({
    queryKey: keys.activity,
    queryFn: ({ signal }) => call(api.GET("/api/v1/libraries/activity", { signal })),
    refetchInterval: (q) => (isBusy(q.state.data) ? 2000 : 15000),
  });
}

export function isBusy(a: LibraryActivity | undefined) {
  return Boolean(a && (a.running || a.queued.length > 0));
}

export function useLibraryMutations() {
  const qc = useQueryClient();
  const changed = () => {
    void qc.invalidateQueries({ queryKey: keys.libraries });
    void qc.invalidateQueries({ queryKey: keys.activity });
    void qc.invalidateQueries({ queryKey: ["items"] });
  };
  return {
    create: useMutation({
      mutationFn: (body: { name: string; kind: Library["kind"]; paths: string[] }) =>
        call(api.POST("/api/v1/libraries", { body })),
      onSuccess: changed,
    }),
    update: useMutation({
      mutationFn: ({ id, ...body }: { id: number; name: string; paths: string[] }) =>
        call(api.PATCH("/api/v1/libraries/{id}", { params: { path: { id } }, body })),
      onSuccess: changed,
    }),
    remove: useMutation({
      mutationFn: (id: number) => call(api.DELETE("/api/v1/libraries/{id}", { params: { path: { id } } })),
      onSuccess: changed,
    }),
    scan: useMutation({
      mutationFn: ({ id, refreshMetadata }: { id: number; refreshMetadata: boolean }) =>
        call(api.POST("/api/v1/libraries/{id}/scan", { params: { path: { id }, query: { refreshMetadata } } })),
      onSuccess: () => qc.invalidateQueries({ queryKey: keys.activity }),
    }),
    scanAll: useMutation({
      mutationFn: () => call(api.POST("/api/v1/libraries/scan")),
      onSuccess: () => qc.invalidateQueries({ queryKey: keys.activity }),
    }),
  };
}

export function useUsers() {
  return useQuery({ queryKey: keys.users, queryFn: ({ signal }) => call(api.GET("/api/v1/users", { signal })) });
}

export function useUserMutations() {
  const qc = useQueryClient();
  const changed = () => qc.invalidateQueries({ queryKey: keys.users });
  return {
    create: useMutation({
      mutationFn: (body: {
        username: string;
        password: string;
        displayName: string | null;
        role: User["role"];
        allLibraries: boolean;
        libraryIds: number[];
      }) => call(api.POST("/api/v1/users", { body })),
      onSuccess: changed,
    }),
    update: useMutation({
      mutationFn: ({
        id,
        ...body
      }: {
        id: number;
        displayName: string;
        role: User["role"];
        allLibraries: boolean;
        libraryIds: number[];
        disabled: boolean;
        password: string | null;
      }) => call(api.PATCH("/api/v1/users/{id}", { params: { path: { id } }, body })),
      onSuccess: changed,
    }),
    remove: useMutation({
      mutationFn: (id: number) => call(api.DELETE("/api/v1/users/{id}", { params: { path: { id } } })),
      onSuccess: changed,
    }),
  };
}

export function useSettings() {
  return useQuery({ queryKey: keys.settings, queryFn: ({ signal }) => call(api.GET("/api/v1/settings", { signal })) });
}

export function useSaveSettings() {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: ({ section, values }: { section: string; values: Record<string, unknown> }) =>
      call(api.PUT("/api/v1/settings/{section}", { params: { path: { section } }, body: values })),
    onSuccess: (view) => {
      qc.setQueryData(keys.settings, view);
      void qc.invalidateQueries({ queryKey: keys.hardware });
    },
  });
}

export function useHardware() {
  return useQuery({
    queryKey: keys.hardware,
    queryFn: ({ signal }) => call(api.GET("/api/v1/system/transcoding", { signal })),
  });
}

/** Active playback sessions (admins): the top bar's "watching now" indicator. */
export function usePlaybackSessions(enabled: boolean) {
  return useQuery({
    queryKey: keys.sessions,
    queryFn: ({ signal }) => call(api.GET("/api/v1/playback", { signal })),
    enabled,
    refetchInterval: 30_000,
  });
}

export function useDirectories(path: string) {
  return useQuery({
    queryKey: keys.directories(path),
    queryFn: ({ signal }) => call(api.GET("/api/v1/system/directories", { params: { query: { path } }, signal })),
    placeholderData: keepPreviousData,
    retry: false,
  });
}