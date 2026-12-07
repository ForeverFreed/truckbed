import { useLiveEvents } from "@/api/events";
import { accessKey, useCan, useUser } from "@/lib/session";

/**
 * Mounts the app's one live event stream (api/events.ts). A component of its own so the shell
 * can load it after first paint.
 */
export default function LiveEvents() {
  const user = useUser();
  useLiveEvents(user.id, accessKey(user), { users: useCan("manage_users"), libraries: useCan("manage_libraries") });
  return null;
}
