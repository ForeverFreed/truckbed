import type { UserPreferences } from "@truckbed/api-client";

const same = (a: unknown, b: unknown) => JSON.stringify(a) === JSON.stringify(b);

/** `onto` with the entries of `to` that differ from `from`. */
function changedEntries<T>(from: Record<string, T>, to: Record<string, T>, onto: Record<string, T>): Record<string, T> {
  const next = { ...onto };
  for (const [key, value] of Object.entries(to)) if (!same(from[key], value)) next[key] = value;
  return next;
}

/**
 * Preferences are saved as one document, and another device may have changed it since this one
 * read it. This puts a change made here (`from`, what the screen showed, to `to`) on the newest
 * copy: only the fields that changed, and in the per-library views and the panels' open states
 * only the libraries and panels that did.
 */
export function applyChange(from: UserPreferences, to: UserPreferences, newest: UserPreferences): UserPreferences {
  const next = { ...newest };
  const take = <K extends keyof UserPreferences>(key: K) => {
    if (!same(from[key], to[key])) next[key] = to[key];
  };
  for (const key of Object.keys(to) as (keyof UserPreferences)[]) take(key);
  next.libraries = changedEntries(from.libraries, to.libraries, newest.libraries);
  next.disclosure = changedEntries(from.disclosure, to.disclosure, newest.disclosure);
  return next;
}
