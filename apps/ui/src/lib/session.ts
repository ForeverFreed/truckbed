import type { Library, User } from "@nitrate/api-client";
import { createContext, useContext } from "react";

export type Session = {
  user: User;
  libraries: Library[];
  /** Re-fetch the library list (nav, home rows) after an admin change. */
  reloadLibraries: () => void;
  signOut: () => void;
};

export const SessionContext = createContext<Session | null>(null);

export function useSession(): Session {
  const session = useContext(SessionContext);
  if (!session) throw new Error("useSession outside of a signed-in shell");
  return session;
}
