import type { components } from "@truckbed/api-client";
import { useMutation, useQuery, useQueryClient, type QueryClient } from "@tanstack/react-query";
import { api, call } from "./client";
import { keys } from "./keys";
import { scopes } from "./scopes";

/**
 * Notification destinations (docs/decisions.md, "Notifications are built in"), for Server →
 * Notifications (the `notifications` area). Kept out of `queries.ts` so only that page downloads them.
 */

type Schemas = components["schemas"];
export type Destination = Schemas["NotificationDestination"];
export type DestinationKind = Schemas["DestinationKind"];
export type NotificationEvent = Schemas["NotificationEvent"];
export type NotificationGroup = Schemas["NotificationGroup"];
export type NotificationOptions = Schemas["NotificationOptions"];
export type CreateDestination = Schemas["CreateDestinationRequest"];
export type UpdateDestination = Schemas["UpdateDestinationRequest"];

/** Every destination, by name. */
export function useDestinations() {
  return useQuery({ queryKey: keys.notifications, queryFn: ({ signal }) => call(api.GET("/api/v1/notifications/destinations", { signal })) });
}

/** The events that can notify, the kinds of destination, and whether email works. */
export function useNotificationOptions() {
  return useQuery({
    queryKey: keys.notificationOptions,
    queryFn: ({ signal }) => call(api.GET("/api/v1/notifications/options", { signal })),
    staleTime: 60_000,
  });
}

/** A destination changed: the list, and the problems list (a change clears its delivery problem). */
function changed(qc: QueryClient) {
  return Promise.all([qc.invalidateQueries({ queryKey: keys.notifications }), qc.invalidateQueries({ queryKey: keys.problems })]);
}

export function useCreateDestination() {
  const qc = useQueryClient();
  return useMutation({
    scope: scopes.notifications,
    mutationFn: (body: CreateDestination) => call(api.POST("/api/v1/notifications/destinations", { body })),
    onSuccess: () => changed(qc),
  });
}

/** Changes a destination. A secret left out stays as it is. */
export function useUpdateDestination() {
  const qc = useQueryClient();
  return useMutation({
    scope: scopes.notifications,
    mutationFn: ({ id, ...body }: { id: number } & UpdateDestination) =>
      call(api.PATCH("/api/v1/notifications/destinations/{id}", { params: { path: { id } }, body })),
    onSuccess: () => changed(qc),
  });
}

export function useDeleteDestination() {
  const qc = useQueryClient();
  return useMutation({
    scope: scopes.notifications,
    mutationFn: (id: number) => call(api.DELETE("/api/v1/notifications/destinations/{id}", { params: { path: { id } } })),
    onSuccess: () => changed(qc),
  });
}

/**
 * Sends a test notification now. The answer says whether it arrived or what the service said;
 * a success also clears the destination's delivery problem.
 */
export function useTestDestination() {
  const qc = useQueryClient();
  return useMutation({
    scope: scopes.notifications,
    mutationFn: (id: number) => call(api.POST("/api/v1/notifications/destinations/{id}/test", { params: { path: { id } } })),
    onSuccess: (result) => {
      if (result.ok) void changed(qc);
    },
  });
}
