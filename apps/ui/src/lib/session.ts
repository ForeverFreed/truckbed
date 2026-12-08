import type { components, User } from "@truckbed/api-client";
import { createContext, useContext } from "react";

export type Permission = components["schemas"]["Permission"];

/** Every permission a role can hold, in the order the UI lists them. */
export const PERMISSIONS = ["manage_users", "manage_libraries", "manage_settings", "manage_plugins"] as const satisfies readonly Permission[];

/** The signed-in user, provided by the app root once boot has finished. */
export const UserContext = createContext<User | null>(null);

export function useUser(): User {
  const user = useContext(UserContext);
  if (!user) throw new Error("useUser outside of a signed-in app");
  return user;
}

/**
 * Whether the signed-in user's role holds a permission. Controls and pages ask for the
 * permission the server checks for what they do (DESIGN.md §2.4).
 */
export function useCan(permission: Permission): boolean {
  return useUser().permissions.includes(permission);
}

/** The same check as a function, for code that asks about several permissions. */
export function usePermissions(): (permission: Permission) => boolean {
  const { permissions } = useUser();
  return (permission) => permissions.includes(permission);
}

/** Whether the user manages anything at all: the Server area exists for them. */
export function useCanAny(): boolean {
  return useUser().permissions.length > 0;
}

/** Whether the user's role shows file details (size, bitrate, codecs, file names). */
export function useFileDetails(): boolean {
  return useUser().fileDetails;
}

/** Whether the user's role gives them playlists: when not, nothing about playlists shows. */
export function usePlaylistsOn(): boolean {
  return useUser().playlists;
}

/**
 * What decides which data the server gives this user. When it changes, everything cached is
 * out of date (`components/LiveEvents.tsx`).
 */
export function accessKey(user: User): string {
  return JSON.stringify([user.id, user.roleId, [...user.permissions].sort(), user.fileDetails, user.playlists, user.allLibraries, [...user.libraryIds].sort()]);
}
