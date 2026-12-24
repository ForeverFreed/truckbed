import type { components } from "@truckbed/api-client";
import { useMutation, useQuery, useQueryClient, type QueryClient } from "@tanstack/react-query";
import type { Permission, SettingsArea } from "@/lib/session";
import { api, call } from "./client";
import { keys } from "./keys";
import { scopes } from "./scopes";

/**
 * Role hooks (docs/decisions.md, "Roles and permissions"), for users who manage users. Kept
 * out of `queries.ts` so only the Server pages that use them download them.
 */

type Schemas = components["schemas"];
export type Role = Schemas["RoleDto"];
export type LibraryAccess = Schemas["LibraryAccess"];
/** A role's settings as its form holds them. The settings go area by area, so `permissions` never carries `manage_settings`. */
export type RoleInput = Required<Omit<Schemas["CreateRoleRequest"], "permissions" | "settingsAreas">> & {
  permissions: Permission[];
  settingsAreas: SettingsArea[];
};

/** Every role: Admin, the default role, then the others by name. */
export function useRoles(enabled = true) {
  return useQuery({ queryKey: keys.roles, queryFn: ({ signal }) => call(api.GET("/api/v1/roles", { signal })), enabled });
}

/**
 * A role changed: its accounts and invites show its name and what it gives. When it is the
 * signed-in user's own role, the server ends their event stream and `api/events.ts` follows.
 */
function changed(qc: QueryClient) {
  return Promise.all([
    qc.invalidateQueries({ queryKey: keys.roles }),
    qc.invalidateQueries({ queryKey: keys.users }),
    qc.invalidateQueries({ queryKey: keys.invites }),
  ]);
}

export function useCreateRole() {
  const qc = useQueryClient();
  return useMutation({
    scope: scopes.roles,
    mutationFn: (body: RoleInput) => call(api.POST("/api/v1/roles", { body })),
    onSuccess: () => changed(qc),
  });
}

/** Changes a role. The built-in Admin role takes a new name and nothing else. */
export function useUpdateRole() {
  const qc = useQueryClient();
  return useMutation({
    scope: scopes.roles,
    mutationFn: ({ id, ...body }: { id: number } & (RoleInput | Pick<RoleInput, "name">)) =>
      call(api.PATCH("/api/v1/roles/{id}", { params: { path: { id } }, body })),
    onSuccess: () => changed(qc),
  });
}

export function useDeleteRole() {
  const qc = useQueryClient();
  return useMutation({
    scope: scopes.roles,
    mutationFn: (id: number) => call(api.DELETE("/api/v1/roles/{id}", { params: { path: { id } } })),
    onSuccess: () => changed(qc),
  });
}
