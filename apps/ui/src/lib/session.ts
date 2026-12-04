import type { User } from "@truckbed/api-client";
import { createContext, useContext } from "react";

/** The signed-in user, provided by the app root once boot has finished. */
export const UserContext = createContext<User | null>(null);

export function useUser(): User {
  const user = useContext(UserContext);
  if (!user) throw new Error("useUser outside of a signed-in app");
  return user;
}

export function useIsAdmin(): boolean {
  return useUser().role === "admin";
}
