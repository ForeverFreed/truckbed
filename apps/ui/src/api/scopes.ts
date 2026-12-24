/**
 * What each write changes. Mutations that share a scope run one at a time, in the order they were
 * made (TanStack Query's `scope`): the server gets the last choice last, and an older answer
 * never lands over a newer one in the cache. Two hooks that write the same thing on the server,
 * or the same cache entry, share one. Every mutation has a scope (`tests/api-logic.spec.ts`).
 *
 * `onMutate` doesn't wait its turn, so an optimistic change shows at once. A mutation must not
 * wait for another one of its own scope: that one never starts.
 */
export const scopes = {
  /** Who is signed in here: sign-in, sign-up, first-run setup, signing out. */
  session: { id: "session" },
  /** Your own account (`me`): profile, picture, password, second step, passkeys. */
  account: { id: "account" },
  /** A new password through an emailed link. */
  passwordReset: { id: "password-reset" },
  preferences: { id: "preferences" },
  /** The devices signed in as you. */
  devices: { id: "devices" },
  /** Watched marks and positions, and the history that goes with them. */
  watched: { id: "watched" },
  /** The audio and subtitle choices remembered for one series. */
  seriesTracks: (seriesId: number | undefined) => ({ id: `series-tracks-${seriesId}` }),
  /** Your playlists: the list and every playlist's entries. */
  playlists: { id: "playlists" },
  /** Your saved library views. */
  views: { id: "views" },
  /** The libraries and the work on them: scans, the index, metadata refreshes. */
  libraries: { id: "libraries" },
  /** Other people's accounts and how they sign in. */
  users: { id: "users" },
  invites: { id: "invites" },
  roles: { id: "roles" },
  /** The server's settings, and the restart that applies them. */
  settings: { id: "settings" },
  /** Mail sent on request: it changes nothing, and can take long. */
  mail: { id: "mail" },
  /** Notification destinations; a test clears a destination's delivery problem. */
  notifications: { id: "notifications" },
  /** Plugins and their settings. */
  plugins: { id: "plugins" },
  /** The results one plugin slot shows. */
  pluginSlot: (pluginId: string, route: string) => ({ id: `plugin-slot:${pluginId}:${route}` }),
  /** Custom themes and the server's own. */
  themes: { id: "themes" },
  logo: { id: "logo" },
  /** Playbacks on the server: stops and messages. */
  playbacks: { id: "playbacks" },
};
