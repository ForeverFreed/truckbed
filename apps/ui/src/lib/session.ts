import type { components, User } from "@truckbed/api-client";
import { createContext, useContext } from "react";

type Schemas = components["schemas"];

/**
 * What a role can hold beside its settings areas. The API's `manage_settings` isn't one of them
 * here: it only says that a role holds every area, and what is asked for is always an area.
 */
export type Permission = Exclude<Schemas["Permission"], "manage_settings">;
/** A part of the server's settings, with the pages and actions that belong to it. */
export type SettingsArea = Schemas["SettingsArea"];

/** Every permission a role can hold, in the order the UI lists them. */
export const PERMISSIONS = ["manage_users", "manage_libraries", "manage_plugins"] as const satisfies readonly Permission[];

/** Every settings area, in the contract's order. */
export const SETTINGS_AREAS = Object.keys({
  server: 0,
  sign_in: 0,
  email: 0,
  library: 0,
  metadata: 0,
  transcoding: 0,
  playback: 0,
  plugins: 0,
  metrics: 0,
  logs: 0,
  notifications: 0,
  appearance: 0,
} satisfies Record<SettingsArea, 0>) as SettingsArea[];

/** What a page, a control or its data can ask for; `any_area` is at least one settings area, whichever it is. */
export type Need = Permission | SettingsArea | "any_area";
/** Whether the signed-in user's role gives what is asked for (`useAccess`). */
export type Access = (need: Need) => boolean;

/** What a role gives, as a role and an account both carry it. */
type Granted = Pick<User, "permissions" | "settingsAreas">;

/** The signed-in user, provided by the app root once boot has finished. */
export const UserContext = createContext<User | null>(null);

export function useUser(): User {
  const user = useContext(UserContext);
  if (!user) throw new Error("useUser outside of a signed-in app");
  return user;
}

/** The one answer to "may this account do X" (an area and a permission never share a name); components ask through the hooks below. */
export const gives = ({ permissions, settingsAreas }: Granted, need: Need): boolean =>
  need === "any_area" ? settingsAreas.length > 0 : settingsAreas.some((a) => a === need) || permissions.some((p) => p === need);

/**
 * Whether the signed-in user's role holds a permission. Controls and pages ask for what the
 * server checks for what they do (DESIGN.md §2.4).
 */
export function useCan(permission: Permission): boolean {
  return gives(useUser(), permission);
}

/** Whether the signed-in user's role holds a settings area, or any (`any_area`). */
export function useHolds(area: SettingsArea | "any_area"): boolean {
  return gives(useUser(), area);
}

/** The same checks as a function, for code that asks about several. */
export function useAccess(): Access {
  const user = useUser();
  return (need) => gives(user, need);
}

/** Whether the user manages anything at all: the Server area exists for them. */
export function useCanAny(): boolean {
  const { permissions, settingsAreas } = useUser();
  return permissions.length > 0 || settingsAreas.length > 0;
}

/**
 * Whether the signed-in user may change a role or an account, or give the role out: it holds
 * no permission and no settings area their own role lacks.
 */
export function useReach(): (target: Granted) => boolean {
  const user = useUser();
  return (target) => PERMISSIONS.every((p) => !gives(target, p) || gives(user, p)) && target.settingsAreas.every((a) => gives(user, a));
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
  return JSON.stringify([
    user.id,
    user.roleId,
    [...user.permissions].sort(),
    [...user.settingsAreas].sort(),
    user.fileDetails,
    user.playlists,
    user.allLibraries,
    [...user.libraryIds].sort(),
  ]);
}
