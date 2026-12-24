import type { Appearance, Theme, ThemeCatalog, ThemeChoice, ThemeColors } from "@truckbed/api-client";
import { useMutation, useQuery, useQueryClient, type QueryClient } from "@tanstack/react-query";
import { binaryBody } from "./binaryBody";
import { api, call } from "./client";
import { keys } from "./keys";
import { isLastWrite, scopes } from "./scopes";

/**
 * Theme hooks (docs/decisions.md, "Themes") for the pages that pick or make themes. Kept out
 * of `queries.ts` so only those pages download them; the theme a client wears is
 * `useAppearance` there.
 */

/** Every theme, the server's theme, and which themes the signed-in user may pick. */
export function useThemes() {
  return useQuery({ queryKey: keys.themes, queryFn: ({ signal }) => call(api.GET("/api/v1/themes", { signal })), staleTime: 60_000 });
}

/** The themes a choice shows: the pair with `matchDevice`, else the one. */
const shownIds = (choice: ThemeChoice) => (choice.matchDevice ? [choice.darkTheme, choice.lightTheme] : [choice.theme]);

/**
 * Wears a choice at once, ahead of the server's answer: picking a theme shows it without a
 * round trip. The request that saves the choice then asks the server what to wear.
 */
function wearNow(qc: QueryClient, choice: ThemeChoice, source: Appearance["source"], themes: Theme[]) {
  const shown = shownIds(choice);
  qc.setQueryData<Appearance>(keys.appearance, { choice, source, themes: themes.filter((t) => shown.includes(t.id)) });
}

/** `wearNow` for a component: `(choice, source, themes) => void`. */
export function useWearNow() {
  const qc = useQueryClient();
  return (choice: ThemeChoice, source: Appearance["source"], themes: Theme[]) => wearNow(qc, choice, source, themes);
}

/**
 * After a write to the themes: the catalog, what this client wears, and the roles that list themes
 * are refetched once the last one waiting is over, or the server's theme picked last would flip back.
 */
function settled(qc: QueryClient) {
  if (!isLastWrite(qc, scopes.themes)) return undefined;
  return Promise.all([
    qc.invalidateQueries({ queryKey: keys.themes }),
    qc.invalidateQueries({ queryKey: keys.appearance }),
    qc.invalidateQueries({ queryKey: keys.roles }),
  ]);
}

/** Sets the server's theme. The catalog shows it at once; a failed save puts the old one back. */
export function useSetServerTheme() {
  const qc = useQueryClient();
  return useMutation({
    scope: scopes.themes,
    mutationFn: (body: ThemeChoice) => call(api.PUT("/api/v1/appearance", { body })),
    onMutate: (body) => {
      qc.setQueryData<ThemeCatalog>(keys.themes, (catalog) => catalog && { ...catalog, server: body });
    },
    onSettled: () => settled(qc),
  });
}

export function useCreateTheme() {
  const qc = useQueryClient();
  return useMutation({
    scope: scopes.themes,
    mutationFn: (body: { name: string; colors: ThemeColors }) => call(api.POST("/api/v1/themes", { body })),
    onSettled: () => settled(qc),
  });
}

export function useUpdateTheme() {
  const qc = useQueryClient();
  return useMutation({
    scope: scopes.themes,
    mutationFn: ({ id, ...body }: { id: string; name: string; colors: ThemeColors }) => call(api.PATCH("/api/v1/themes/{id}", { params: { path: { id } }, body })),
    onSettled: () => settled(qc),
  });
}

export function useDeleteTheme() {
  const qc = useQueryClient();
  return useMutation({
    scope: scopes.themes,
    mutationFn: (id: string) => call(api.DELETE("/api/v1/themes/{id}", { params: { path: { id } } })),
    onSettled: () => settled(qc),
  });
}

/**
 * Sets (a PNG, JPEG or WebP file, at most 1 MiB) or removes (`null`) the server's logo. The
 * server checks the file's content; `/system/info` then names the new logo.
 */
export function useSetLogo() {
  const qc = useQueryClient();
  return useMutation({
    scope: scopes.logo,
    mutationFn: (file: Blob | null) =>
      file
        ? call(api.PUT("/api/v1/system/logo", binaryBody(file)))
        : call(api.DELETE("/api/v1/system/logo")),
    onSuccess: () => qc.invalidateQueries({ queryKey: keys.info }),
  });
}
