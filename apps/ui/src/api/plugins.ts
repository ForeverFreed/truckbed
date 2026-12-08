import type { components } from "@truckbed/api-client";
import { useMutation, useQuery, useQueryClient, type QueryClient } from "@tanstack/react-query";
import { api, call, callStatus, isApiError } from "./client";
import { keys } from "./queries";

/**
 * Plugin hooks (`docs/plugins.md`), admins only. Kept out of `queries.ts` so
 * only the Server → Plugins pages (and the command palette, which lists them) download them.
 */

type Schemas = components["schemas"];
export type PluginsView = Schemas["PluginsView"];
export type Plugin = Schemas["PluginDto"];
export type BrokenPlugin = Schemas["BrokenPluginDto"];
export type Capabilities = Schemas["CapabilitiesDto"];
export type PluginState = Schemas["PluginStateDto"];
export type PluginTask = Schemas["PluginTaskDto"];
export type PluginRoute = Schemas["PluginRouteDto"];
export type PluginUi = Schemas["PluginUiDto"];
export type UiSlotName = Schemas["UiSlotName"];
export type PluginSettingsView = Schemas["PluginSettingsView"];

/** The largest plugin file the server takes (`docs/plugins.md`, Limits). */
export const MAX_PLUGIN_BYTES = 64 * 1024 * 1024;

export const pluginKeys = {
  all: keys.plugins,
  one: (id: string) => ["plugins", "one", id] as const,
  settings: (id: string) => ["plugins", "settings", id] as const,
};

/** Every plugin, the broken files in the folder, and whether plugins run at all. */
export function usePlugins(enabled = true) {
  return useQuery({ queryKey: pluginKeys.all, queryFn: ({ signal }) => call(api.GET("/api/v1/plugins", { signal })), enabled });
}

export function usePlugin(id: string) {
  return useQuery({
    queryKey: pluginKeys.one(id),
    queryFn: ({ signal }) => call(api.GET("/api/v1/plugins/{id}", { params: { path: { id } }, signal })),
    retry: (count, e) => !isApiError(e, 404) && count < 2,
  });
}

/** A plugin's state changed: the list, the plugin, server problems and what plugins add to the app follow. */
function changed(qc: QueryClient, plugin?: Plugin) {
  if (plugin) qc.setQueryData(pluginKeys.one(plugin.id), plugin);
  void qc.invalidateQueries({ queryKey: pluginKeys.all });
  void qc.invalidateQueries({ queryKey: keys.problems });
  void qc.invalidateQueries({ queryKey: keys.uiExtensions });
}

export function usePluginMutations() {
  const qc = useQueryClient();
  return {
    /** Upload a `.wasm` file: 201 with the plugin (new ones start off; updates keep their state). */
    install: useMutation({
      mutationFn: (file: Blob) =>
        call(
          api.POST("/api/v1/plugins", {
            // `format: binary` (the generated type says string); the browser sends the file as it is.
            body: file as unknown as string,
            bodySerializer: (b) => b as unknown as BodyInit,
            headers: { "Content-Type": "application/wasm" },
          }),
        ),
      onSuccess: (plugin) => changed(qc, plugin),
    }),
    rescan: useMutation({
      mutationFn: () => call(api.POST("/api/v1/plugins/rescan")),
      onSuccess: (view) => {
        qc.setQueryData(pluginKeys.all, view);
        void qc.invalidateQueries({ queryKey: ["plugins", "one"] });
        void qc.invalidateQueries({ queryKey: keys.problems });
        void qc.invalidateQueries({ queryKey: keys.uiExtensions });
      },
    }),
    /** Turn on, approving exactly `capabilities` (what the admin was shown). 409: it asks for more now. */
    enable: useMutation({
      mutationFn: ({ id, capabilities }: { id: string; capabilities: Capabilities }) =>
        call(api.POST("/api/v1/plugins/{id}/enable", { params: { path: { id } }, body: { capabilities } })),
      onSuccess: (plugin) => changed(qc, plugin),
      onError: () => changed(qc),
    }),
    disable: useMutation({
      mutationFn: (id: string) => call(api.POST("/api/v1/plugins/{id}/disable", { params: { path: { id } } })),
      onSuccess: (plugin) => changed(qc, plugin),
    }),
    remove: useMutation({
      mutationFn: (id: string) => call(api.DELETE("/api/v1/plugins/{id}", { params: { path: { id } } })),
      onSuccess: (_, id) => {
        qc.removeQueries({ queryKey: pluginKeys.one(id) });
        qc.removeQueries({ queryKey: pluginKeys.settings(id) });
        changed(qc);
      },
    }),
    /** Start a task; it runs in the background (202). Its outcome shows later as the plugin's error and last run. */
    runTask: useMutation({
      mutationFn: ({ id, task }: { id: string; task: string }) =>
        callStatus(api.POST("/api/v1/plugins/{id}/tasks/{task}", { params: { path: { id, task } } })),
      onSuccess: (_, { id }) => {
        // Pick up its last run now and, after a moment, how it went.
        void qc.invalidateQueries({ queryKey: pluginKeys.one(id) });
        window.setTimeout(() => {
          void qc.invalidateQueries({ queryKey: pluginKeys.one(id) });
          void qc.invalidateQueries({ queryKey: pluginKeys.all });
        }, 2000);
      },
    }),
  };
}

export function usePluginSettings(id: string, enabled = true) {
  return useQuery({
    queryKey: pluginKeys.settings(id),
    queryFn: ({ signal }) => call(api.GET("/api/v1/plugins/{id}/settings", { params: { path: { id } }, signal })),
    enabled,
  });
}

/**
 * Save a plugin's settings. `version` is from `GET` (`If-Match`): 412 when someone else saved in
 * between; `"*"` overwrites. `null` puts a field back to its default. The plugin restarts.
 */
export function useSavePluginSettings(id: string) {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: ({ values, version }: { values: Record<string, unknown>; version: string }) =>
      call(api.PUT("/api/v1/plugins/{id}/settings", { params: { path: { id }, header: { "If-Match": version } }, body: values })),
    onSuccess: (view) => {
      qc.setQueryData(pluginKeys.settings(id), view);
      changed(qc);
      void qc.invalidateQueries({ queryKey: pluginKeys.one(id) });
      void qc.invalidateQueries({ queryKey: keys.audit });
    },
  });
}
