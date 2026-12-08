import type { Appearance, Theme, ThemeCatalog, ThemeChoice, ThemeColors } from "@truckbed/api-client";
import { useMutation, useQuery, useQueryClient, type QueryClient } from "@tanstack/react-query";
import { api, call } from "./client";
import { keys } from "./queries";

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
export const shownIds = (choice: ThemeChoice) => (choice.matchDevice ? [choice.darkTheme, choice.lightTheme] : [choice.theme]);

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

/** A theme changed: the catalog, what this client wears, and the roles that list themes. */
function changed(qc: QueryClient) {
  return Promise.all([
    qc.invalidateQueries({ queryKey: keys.themes }),
    qc.invalidateQueries({ queryKey: keys.appearance }),
    qc.invalidateQueries({ queryKey: keys.roles }),
  ]);
}

/** Writes to the themes run one after the other. */
const scope = { id: "themes" };

/** Sets the server's theme. The catalog shows it at once; a failed save puts the old one back. */
export function useSetServerTheme() {
  const qc = useQueryClient();
  return useMutation({
    scope,
    mutationFn: (body: ThemeChoice) => call(api.PUT("/api/v1/appearance", { body })),
    onMutate: (body) => {
      qc.setQueryData<ThemeCatalog>(keys.themes, (catalog) => catalog && { ...catalog, server: body });
    },
    onSettled: () => changed(qc),
  });
}

export function useCreateTheme() {
  const qc = useQueryClient();
  return useMutation({
    scope,
    mutationFn: (body: { name: string; colors: ThemeColors }) => call(api.POST("/api/v1/themes", { body })),
    onSuccess: () => changed(qc),
  });
}

export function useUpdateTheme() {
  const qc = useQueryClient();
  return useMutation({
    scope,
    mutationFn: ({ id, ...body }: { id: string; name: string; colors: ThemeColors }) => call(api.PATCH("/api/v1/themes/{id}", { params: { path: { id } }, body })),
    onSuccess: () => changed(qc),
  });
}

export function useDeleteTheme() {
  const qc = useQueryClient();
  return useMutation({
    scope,
    mutationFn: (id: string) => call(api.DELETE("/api/v1/themes/{id}", { params: { path: { id } } })),
    onSuccess: () => changed(qc),
  });
}

/** Writes to the logo run one after the other. */
const logoScope = { id: "logo" };

/**
 * Sets (a PNG, JPEG or WebP file, at most 1 MiB) or removes (`null`) the server's logo. The
 * server checks the file's content; `/system/info` then names the new logo.
 */
export function useSetLogo() {
  const qc = useQueryClient();
  return useMutation({
    scope: logoScope,
    mutationFn: (file: Blob | null) =>
      file
        ? call(
            api.PUT("/api/v1/system/logo", {
              // Sent as raw bytes: the serializer hands the browser the file as it is.
              body: "",
              bodySerializer: () => file,
              headers: { "Content-Type": file.type || "application/octet-stream" },
            }),
          )
        : call(api.DELETE("/api/v1/system/logo")),
    onSuccess: () => qc.invalidateQueries({ queryKey: keys.info }),
  });
}
