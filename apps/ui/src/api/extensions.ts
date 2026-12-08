import type { components } from "@truckbed/api-client";
import { useQuery } from "@tanstack/react-query";
import { api, call } from "./client";
import { keys } from "./queries";

/**
 * What the signed-in account's running plugins add to the app (`GET /ui/extensions`,
 * `docs/plugins.md` UI extensions): slots, pages and scripts, already filtered to what the
 * account may use. The plugin admin mutations and saving server settings refetch it.
 */

type Schemas = components["schemas"];
export type UiExtensions = Schemas["UiExtensionsView"];
export type PluginUiExtensions = Schemas["PluginUiExtensionsDto"];

/** `signedIn`: only asked for with an account. A newly running plugin shows up when the app is next focused. */
export function useUiExtensions(signedIn: boolean) {
  return useQuery({
    queryKey: keys.uiExtensions,
    queryFn: ({ signal }) => call(api.GET("/api/v1/ui/extensions", { signal })),
    enabled: signedIn,
    staleTime: 60_000,
    refetchOnWindowFocus: true,
  });
}

/** A plugin page as the navigation lists it (`/plugin/:pluginId/:pageId`). */
export type PluginPageEntry = { pluginId: string; pluginName: string; pageId: string; title: string; to: string };

/** Every page the signed-in account's plugins add, in the list's order (plugins by id, pages as listed). */
export function pluginPageEntries(extensions: UiExtensions | undefined): PluginPageEntry[] {
  return (extensions?.plugins ?? []).flatMap((p) =>
    p.pages.map((page) => ({
      pluginId: p.id,
      pluginName: p.name,
      pageId: page.id,
      title: page.title,
      to: `/plugin/${encodeURIComponent(p.id)}/${encodeURIComponent(page.id)}`,
    })),
  );
}

/** The plugin pages for the navigation: none until the list is in, none without plugins. */
export function usePluginPages(): PluginPageEntry[] {
  return pluginPageEntries(useUiExtensions(true).data);
}
