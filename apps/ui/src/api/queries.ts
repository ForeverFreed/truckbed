import type { Appearance, BulkResult, components, CreateUserRequest, Library, LibraryActivity, LogLevel, SavedQuery, UpdateUserRequest, User, UserPreferences } from "@truckbed/api-client";
import { keepPreviousData, skipToken, useInfiniteQuery, useMutation, useQuery, useQueryClient, type QueryClient } from "@tanstack/react-query";
import { libraryQueryParams, viewKey, type GenreKey, type LibraryViewState } from "@/lib/libraryView";
import { api, ApiError, call, callStatus } from "./client";
import { isLive, setStreamsPaused, waitForRestart } from "./live";

/**
 * TanStack Query hooks for every server read and write (DESIGN.md §18). Components never
 * call `api` directly: these give them caching, stale-while-revalidate and retries (§9).
 */

export const keys = {
  setup: ["setup"] as const,
  me: ["me"] as const,
  authOptions: ["auth", "options"] as const,
  libraries: ["libraries"] as const,
  activity: ["libraries", "activity"] as const,
  resume: ["items", "resume"] as const,
  latest: (libraryId: number) => ["items", "latest", libraryId] as const,
  libraryPage: (libraryId: number, view: string, page: number) => ["items", "library", libraryId, view, page] as const,
  filterOptions: (libraryId: number) => ["items", "filters", libraryId] as const,
  genreSections: (libraryId: number, view: string) => ["items", "genres", libraryId, view] as const,
  similar: (id: number) => ["items", "similar", id] as const,
  preferences: ["preferences"] as const,
  item: (id: number) => ["items", "detail", id] as const,
  children: (id: number) => ["items", "children", id] as const,
  search: (q: string) => ["items", "search", q] as const,
  quickSearch: (q: string) => ["items", "search", "quick", q] as const,
  users: ["users"] as const,
  roles: ["roles"] as const,
  invites: ["invites"] as const,
  settings: ["settings"] as const,
  hardware: ["system", "transcoding"] as const,
  sessions: ["playback", "sessions"] as const,
  problems: ["system", "problems"] as const,
  info: ["system", "info"] as const,
  logs: (level: string, q: string) => ["system", "logs", level, q] as const,
  audit: ["settings", "audit"] as const,
  devices: ["devices"] as const,
  directories: (path: string) => ["system", "directories", path] as const,
  views: ["views"] as const,
  appearance: ["appearance"] as const,
  themes: ["themes"] as const,
  notifications: ["notifications", "destinations"] as const,
  notificationOptions: ["notifications", "options"] as const,
  /** Watch history and statistics (`api/history.ts`). */
  history: ["history"] as const,
  /** Installed plugins (`api/plugins.ts`). */
  plugins: ["plugins"] as const,
  /** What the signed-in account's plugins add to the app (`api/extensions.ts`). */
  uiExtensions: ["ui", "extensions"] as const,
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

/**
 * The theme this client wears (`lib/theme.ts`): the signed-in user's own, or the server's.
 * Asked for signed out too, so the sign-in pages wear the server's theme.
 */
export function useAppearance() {
  return useQuery({
    queryKey: keys.appearance,
    queryFn: ({ signal }) => call(api.GET("/api/v1/appearance", { signal })),
    staleTime: 5 * 60_000,
  });
}

/** What the sign-in page can offer (create account, forgot password, sign in with a code). */
export function useAuthOptions() {
  return useQuery({
    queryKey: keys.authOptions,
    queryFn: ({ signal }) => call(api.GET("/api/v1/auth/options", { signal })),
    staleTime: 60_000,
  });
}

/** The client id every sign-in from this app sends (the device list shows it). */
export const CLIENT = "truckbed-web";

export type MfaChallenge = components["schemas"]["MfaChallenge"];
export type LoginResult = { kind: "signedIn"; user: User } | { kind: "mfa"; challenge: MfaChallenge };

/**
 * Password sign-in. 200 signs in; 202 means a second step is needed (`{mfaToken, methods}`):
 * the sign-in page asks for a code or a passkey and finishes with `useMfaLogin`/a passkey.
 */
export function useLogin() {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: async (body: { username: string; password: string; deviceName: string }): Promise<LoginResult> => {
      const { data, status } = await callStatus(api.POST("/api/v1/auth/login", { body: { ...body, client: CLIENT } }));
      if (status === 202 && "mfaToken" in data) return { kind: "mfa", challenge: data };
      if ("user" in data) return { kind: "signedIn", user: data.user };
      throw new ApiError(status, "unexpected_answer", "the sign-in answer has neither a user nor a second step");
    },
    onSuccess: (res) => {
      if (res.kind === "signedIn") signedIn(qc, res.user);
    },
  });
}

/** The second sign-in step: an authenticator code or a recovery code. */
export function useMfaLogin() {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: (body: { mfaToken: string; code: string }) => call(api.POST("/api/v1/auth/login/mfa", { body })),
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
 * see the new user, or would keep showing the old one). The theme is kept the same way and
 * asked for again: who is signed in decides whose theme it is.
 */
export function clearUserData(qc: QueryClient) {
  qc.removeQueries({ predicate: (q) => q.queryKey[0] !== "setup" && q.queryKey[0] !== keys.me[0] && q.queryKey[0] !== keys.appearance[0] });
  void qc.invalidateQueries({ queryKey: keys.appearance });
}

/** Signed out (or the session ended): forget the user, and `Boot` shows sign-in. */
export function signedOut(qc: QueryClient) {
  clearUserData(qc);
  void qc.resetQueries({ queryKey: keys.me });
}

/** Someone signed in on this page (password, code, passkey, sign-up, quick connect). */
export function signedIn(qc: QueryClient, user: User) {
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

/** Your own profile: the name others see. Updates the signed-in user everywhere. */
export function useUpdateMe() {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: (body: { displayName?: string; email?: string }) => call(api.PATCH("/api/v1/me", { body })),
    onSuccess: (user) => {
      qc.setQueryData(keys.me, user);
      void qc.invalidateQueries({ queryKey: keys.users });
    },
  });
}

/** Sets (a JPEG/PNG/WebP blob) or removes (`null`) your profile picture. */
export function useSetAvatar() {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: (picture: Blob | null) =>
      picture
        ? call(
            api.PUT("/api/v1/me/avatar", {
              // Sent as raw bytes (`format: binary`; the generated type says string).
              body: picture as unknown as string,
              bodySerializer: (b) => b as unknown as Blob,
              headers: { "Content-Type": picture.type || "application/octet-stream" },
            }),
          )
        : call(api.DELETE("/api/v1/me/avatar")),
    onSuccess: (user) => {
      qc.setQueryData(keys.me, user);
      void qc.invalidateQueries({ queryKey: keys.users });
    },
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
    // How many, and how far back, is the server's setting (playback.continue_watching_*).
    queryFn: ({ signal }) => call(api.GET("/api/v1/items/resume", { signal })),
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

/**
 * Fetch options for one page of a library grid or list, or of one of its genre sections
 * (used through `useQueries`).
 */
export function libraryPageQuery(libraryId: number, view: LibraryViewState, page: number, section?: GenreKey) {
  return {
    queryKey: keys.libraryPage(libraryId, viewKey(view, section), page),
    queryFn: ({ signal }: { signal: AbortSignal }) =>
      call(
        api.GET("/api/v1/libraries/{id}/items", {
          params: {
            path: { id: libraryId },
            query: { ...libraryQueryParams(view, section), limit: LIBRARY_PAGE_SIZE, offset: page * LIBRARY_PAGE_SIZE },
          },
          signal,
        }),
      ),
  };
}

/** Ids of every item a library view shows, in its order (select all, DESIGN.md §10). */
export function libraryIds(libraryId: number, view: LibraryViewState): Promise<number[]> {
  return call(
    api.GET("/api/v1/libraries/{id}/items/ids", { params: { path: { id: libraryId }, query: libraryQueryParams(view) } }),
  ).then((r) => r.ids);
}

/** A view grouped by genre: its sections (genre and count), alphabetical, "No genre" last. */
export function useGenreSections(libraryId: number, view: LibraryViewState) {
  return useQuery({
    queryKey: keys.genreSections(libraryId, viewKey(view)),
    queryFn: ({ signal }) =>
      call(api.GET("/api/v1/libraries/{id}/items/genres", { params: { path: { id: libraryId }, query: libraryQueryParams(view) }, signal })),
  });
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
    queryFn: id === undefined ? skipToken : ({ signal }) => call(api.GET("/api/v1/items/{id}/children", { params: { path: { id } }, signal })),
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

/** The command palette's few title matches (DESIGN.md §10). */
export function useQuickSearch(q: string) {
  return useQuery({
    queryKey: keys.quickSearch(q),
    enabled: q.trim().length > 0,
    placeholderData: keepPreviousData,
    queryFn: ({ signal }) => call(api.GET("/api/v1/search", { params: { query: { q, limit: 6 } }, signal })),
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

/** The server takes at most this many ids per bulk request. */
const BULK_CHUNK = 1000;

/**
 * Runs a bulk action over any number of items, 1000 per request, carrying on past failures
 * (DESIGN.md §17: "Marked 497 of 500. 3 failed."). `onProgress` gets the count done so far.
 */
async function inChunks(ids: number[], run: (chunk: number[]) => Promise<BulkResult>, onProgress?: (done: number) => void): Promise<BulkResult> {
  const total: BulkResult = { succeeded: [], failed: [] };
  for (let i = 0; i < ids.length; i += BULK_CHUNK) {
    const r = await run(ids.slice(i, i + BULK_CHUNK));
    total.succeeded.push(...r.succeeded);
    total.failed.push(...r.failed);
    onProgress?.(Math.min(ids.length, i + BULK_CHUNK));
  }
  return total;
}

/** Bulk actions for a selection: mark watched/unwatched, refresh metadata (`manage_libraries`). */
export function useBulkActions() {
  const qc = useQueryClient();
  const done = () => qc.invalidateQueries({ queryKey: ["items"] });
  return {
    played: useMutation({
      mutationFn: ({ ids, played, onProgress }: { ids: number[]; played: boolean; onProgress?: (done: number) => void }) =>
        inChunks(ids, (chunk) => call(api.POST("/api/v1/items/bulk/played", { body: { ids: chunk, played } })), onProgress),
      onSettled: done,
    }),
    refresh: useMutation({
      mutationFn: ({ ids, onProgress }: { ids: number[]; onProgress?: (done: number) => void }) =>
        inChunks(ids, (chunk) => call(api.POST("/api/v1/items/bulk/refresh", { body: { ids: chunk } })), onProgress),
      onSettled: done,
    }),
  };
}

// ---- smart views -----------------------------------------------------------------------

/** Your saved library views (DESIGN.md §10, Smart views), in sidebar order. */
export function useViews() {
  return useQuery({ queryKey: keys.views, queryFn: ({ signal }) => call(api.GET("/api/v1/me/views", { signal })), staleTime: 5 * 60_000 });
}

export function useViewMutations() {
  const qc = useQueryClient();
  const changed = () => qc.invalidateQueries({ queryKey: keys.views });
  return {
    create: useMutation({
      mutationFn: (body: { libraryId: number; name: string; query: SavedQuery }) => call(api.POST("/api/v1/me/views", { body })),
      onSuccess: changed,
    }),
    update: useMutation({
      mutationFn: ({ id, ...body }: { id: number; libraryId: number; name: string; query: SavedQuery }) =>
        call(api.PUT("/api/v1/me/views/{id}", { params: { path: { id } }, body })),
      onSuccess: changed,
    }),
    remove: useMutation({
      mutationFn: (id: number) => call(api.DELETE("/api/v1/me/views/{id}", { params: { path: { id } } })),
      onSuccess: changed,
    }),
  };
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
 * then saved; the server's copy wins if the save fails. Each save sends the whole object, so
 * saves run one at a time in the order they were made, and only the last one's answer is
 * applied: an earlier answer would undo the changes still waiting behind it.
 */
export function useUpdatePreferences() {
  const qc = useQueryClient();
  // This save is still pending while its callbacks run, so 1 means nothing waits behind it.
  const isLatest = () => qc.isMutating({ mutationKey: keys.preferences }) <= 1;
  const save = useMutation({
    mutationKey: keys.preferences,
    scope: { id: "preferences" },
    mutationFn: (body: UserPreferences) => call(api.PUT("/api/v1/me/preferences", { body })),
    onSuccess: (saved) => {
      if (isLatest()) qc.setQueryData(keys.preferences, saved);
      // New default languages of one's own: the player reads what applies from the signed-in user.
      const me = qc.getQueryData<User>(keys.me);
      const role = me?.roleLanguageDefaults;
      if (
        me &&
        role &&
        ((saved.audioLanguage ?? role.audioLanguage) !== me.languageDefaults?.audioLanguage ||
          (saved.subtitleLanguage ?? role.subtitleLanguage) !== me.languageDefaults?.subtitleLanguage ||
          (saved.subtitleMode ?? role.subtitleMode) !== me.languageDefaults?.subtitleMode)
      )
        void qc.invalidateQueries({ queryKey: keys.me, exact: true });
      // A new theme of one's own: ask the server what to wear now.
      const worn = qc.getQueryData<Appearance>(keys.appearance);
      const own = worn?.source === "user" ? worn.choice : null;
      if (JSON.stringify(own) !== JSON.stringify(saved.theme ?? null)) return qc.invalidateQueries({ queryKey: keys.appearance });
    },
    onError: () => {
      if (isLatest()) return qc.invalidateQueries({ queryKey: keys.preferences });
    },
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

/**
 * Scan and index activity (`manage_libraries`): polled every 2 s while something runs or is
 * queued, every 15 s otherwise.
 */
export function useActivity(enabled = true) {
  return useQuery({
    queryKey: keys.activity,
    queryFn: ({ signal }) => call(api.GET("/api/v1/libraries/activity", { signal })),
    enabled,
    // Live events push changes while connected (api/events.ts); polling is the fallback.
    refetchInterval: (q) => (isLive() ? 60_000 : isBusy(q.state.data) ? 2000 : 15000),
  });
}

export function isBusy(a: LibraryActivity | undefined) {
  return Boolean(a && (a.running || a.queued.length > 0 || a.index.state === "running"));
}

/** Pauses (`true`) or resumes the full library index; the answer is the new activity. */
export function useIndexControl(onError: (error: unknown) => void) {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: (pause: boolean) => call(api.POST(pause ? "/api/v1/libraries/index/pause" : "/api/v1/libraries/index/resume")),
    scope: { id: "library-index" },
    onSuccess: (activity) => qc.setQueryData(keys.activity, activity),
    onError,
  });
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
    /** Rescans every library and re-fetches every title's metadata (clears the settings'
     * `metadataRefreshSuggested`). */
    refreshAll: useMutation({
      mutationFn: () => call(api.POST("/api/v1/libraries/scan", { params: { query: { refreshMetadata: true } } })),
      onSuccess: () => Promise.all([qc.invalidateQueries({ queryKey: keys.activity }), qc.invalidateQueries({ queryKey: keys.settings })]),
    }),
  };
}

/** Every account, or (`inactiveMonths`: 3, 6 or 12) only those inactive that long. */
export function useUsers(inactiveMonths?: number) {
  return useQuery({
    queryKey: inactiveMonths ? [...keys.users, "inactive", inactiveMonths] : keys.users,
    queryFn: ({ signal }) => call(api.GET("/api/v1/users", { params: { query: { inactiveMonths } }, signal })),
  });
}

/** Emails an account the password-reset link (`manage_users`). */
export function useSendPasswordReset() {
  return useMutation({
    mutationFn: (id: number) => call(api.POST("/api/v1/users/{id}/password-reset", { params: { path: { id } } })),
  });
}

export function useUserMutations() {
  const qc = useQueryClient();
  // A role's row counts its users.
  const changed = () => Promise.all([qc.invalidateQueries({ queryKey: keys.users }), qc.invalidateQueries({ queryKey: keys.roles })]);
  return {
    create: useMutation({
      mutationFn: (body: CreateUserRequest) => call(api.POST("/api/v1/users", { body })),
      onSuccess: changed,
    }),
    update: useMutation({
      mutationFn: ({ id, ...body }: { id: number } & UpdateUserRequest) => call(api.PATCH("/api/v1/users/{id}", { params: { path: { id } }, body })),
      onSuccess: changed,
    }),
    remove: useMutation({
      mutationFn: (id: number) => call(api.DELETE("/api/v1/users/{id}", { params: { path: { id } } })),
      onSuccess: changed,
    }),
  };
}

export function useSettings(enabled = true) {
  return useQuery({ queryKey: keys.settings, queryFn: ({ signal }) => call(api.GET("/api/v1/settings", { signal })), enabled });
}

/**
 * Save one settings section. `version` is the section's version from `GET /settings`
 * (`If-Match`): the server answers 412 when someone else saved in between; `"*"` overwrites.
 */
export function useSaveSettings() {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: ({ section, values, version }: { section: string; values: Record<string, unknown>; version: string }) =>
      call(api.PUT("/api/v1/settings/{section}", { params: { path: { section }, header: { "If-Match": version } }, body: values })),
    onSuccess: (view) => {
      qc.setQueryData(keys.settings, view);
      void qc.invalidateQueries({ queryKey: keys.hardware });
      void qc.invalidateQueries({ queryKey: keys.audit });
      void qc.invalidateQueries({ queryKey: keys.problems });
      // `plugins.allow_scripts` applies when saved: the plugins list says so, and the scripts follow.
      void qc.invalidateQueries({ queryKey: keys.plugins });
      void qc.invalidateQueries({ queryKey: keys.uiExtensions });
    },
  });
}

/** Apply a `truckbed.toml` (as from the export). The whole file is validated first. */
export function useImportSettings() {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: (toml: string) => call(api.POST("/api/v1/settings/import", { body: { toml } })),
    onSuccess: (view) => {
      qc.setQueryData(keys.settings, view);
      void qc.invalidateQueries({ queryKey: keys.audit });
      void qc.invalidateQueries({ queryKey: keys.problems });
      void qc.invalidateQueries({ queryKey: keys.plugins });
      void qc.invalidateQueries({ queryKey: keys.uiExtensions });
    },
  });
}

/** Who changed which settings, newest first; pages back by entry id. */
export function useSettingsAudit() {
  return useInfiniteQuery({
    queryKey: keys.audit,
    initialPageParam: undefined as number | undefined,
    queryFn: ({ pageParam, signal }) =>
      call(api.GET("/api/v1/settings/audit", { params: { query: { limit: AUDIT_PAGE, before: pageParam } }, signal })),
    getNextPageParam: (last) => (last.length < AUDIT_PAGE ? undefined : last[last.length - 1]?.id),
  });
}
const AUDIT_PAGE = 100;

/** Restart the server, then wait until it answers again and refetch everything. */
export function useRestartServer() {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: async () => {
      setStreamsPaused(true);
      try {
        await call(api.POST("/api/v1/system/restart"));
        await waitForRestart();
      } finally {
        setStreamsPaused(false);
      }
    },
    onSuccess: () => qc.invalidateQueries(),
  });
}

export function useSystemInfo() {
  return useQuery({ queryKey: keys.info, queryFn: ({ signal }) => call(api.GET("/api/v1/system/info", { signal })) });
}

/** Server-wide problems (`manage_settings`): refreshed every minute and when live events reconnect. */
export function useProblems() {
  return useQuery({
    queryKey: keys.problems,
    queryFn: ({ signal }) => call(api.GET("/api/v1/system/problems", { signal })),
    refetchInterval: 60_000,
  });
}

/** The newest server log lines (oldest first), filtered on the server. */
export function useLogs(level: LogLevel | undefined, q: string) {
  return useQuery({
    queryKey: keys.logs(level ?? "", q),
    queryFn: ({ signal }) =>
      call(api.GET("/api/v1/system/logs", { params: { query: { limit: 1000, level, q: q || undefined } }, signal })),
    staleTime: Infinity,
    gcTime: 0,
    refetchOnWindowFocus: false,
  });
}

/** Stop someone's playback (`manage_users`). */
/** Stops and messages go to the same playbacks: one at a time, in order. */
const SESSIONS_SCOPE = { id: "playback-sessions" };

/** Stops anyone's playback (`manage_users`), with an optional message its viewer sees. */
export function useStopSession() {
  const qc = useQueryClient();
  return useMutation({
    scope: SESSIONS_SCOPE,
    mutationFn: ({ session, message }: { session: string; message: string | null }) =>
      call(api.POST("/api/v1/playback/{session}/stop", { params: { path: { session } }, body: { message } })),
    onSettled: () => qc.invalidateQueries({ queryKey: keys.sessions }),
  });
}

/** A message to one playback's viewer (`manage_users`). */
export function useSendMessage() {
  return useMutation({
    scope: SESSIONS_SCOPE,
    mutationFn: ({ session, text }: { session: string; text: string }) =>
      call(api.POST("/api/v1/playback/{session}/message", { params: { path: { session } }, body: { text } })),
  });
}

/** A message to everyone watching (`manage_users`); resolves to how many playbacks got it. */
export function useMessageEveryone() {
  return useMutation({
    scope: SESSIONS_SCOPE,
    mutationFn: (text: string) => call(api.POST("/api/v1/playback/messages", { body: { text } })),
  });
}

// ---- devices ---------------------------------------------------------------------------

export function useDevices() {
  return useQuery({ queryKey: keys.devices, queryFn: ({ signal }) => call(api.GET("/api/v1/me/sessions", { signal })) });
}

export function useDeviceMutations() {
  const qc = useQueryClient();
  const changed = () => qc.invalidateQueries({ queryKey: keys.devices });
  return {
    signOut: useMutation({
      mutationFn: (id: number) => call(api.DELETE("/api/v1/me/sessions/{id}", { params: { path: { id } } })),
      onSuccess: changed,
    }),
    signOutOthers: useMutation({
      mutationFn: () => call(api.DELETE("/api/v1/me/sessions")),
      onSuccess: changed,
    }),
  };
}

/**
 * Approve a quick-connect code shown on another device: it signs in as you on its next check,
 * so the device list is refreshed a few seconds later.
 */
export function useApproveDevice() {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: (code: string) => call(api.POST("/api/v1/me/quick-connect", { body: { code } })),
    onSuccess: () => {
      window.setTimeout(() => void qc.invalidateQueries({ queryKey: keys.devices }), 4000);
    },
  });
}

/** `manage_users`: sign a user out on every device. */
export function useSignOutEverywhere() {
  return useMutation({
    mutationFn: (id: number) => call(api.DELETE("/api/v1/users/{id}/sessions", { params: { path: { id } } })),
  });
}

export function useHardware() {
  return useQuery({
    queryKey: keys.hardware,
    queryFn: ({ signal }) => call(api.GET("/api/v1/system/transcoding", { signal })),
  });
}

/** Active playback sessions (`manage_users`): the top bar's "watching now" indicator and Activity's table. */
export function usePlaybackSessions(enabled: boolean) {
  return useQuery({
    queryKey: keys.sessions,
    queryFn: ({ signal }) => call(api.GET("/api/v1/playback", { signal })),
    enabled,
    // Pushed by live events while connected (api/events.ts).
    refetchInterval: () => (isLive() ? 120_000 : 30_000),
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