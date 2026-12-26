import type { UpdatePreferencesRequest, UserPreferences } from "@truckbed/api-client";

const same = (a: unknown, b: unknown) => JSON.stringify(a) === JSON.stringify(b);

/** The entries that differ between two maps; `null` for one that is gone. */
function changedEntries<T>(from: Record<string, T>, to: Record<string, T>): Record<string, T | null> {
  const change: Record<string, T | null> = {};
  for (const key of Object.keys(from)) if (!(key in to)) change[key] = null;
  for (const [key, value] of Object.entries(to)) if (!same(from[key], value)) change[key] = value;
  return change;
}

/**
 * What to send for a change made here, from what the screen showed (`from`) to what it shows
 * after it (`to`): only the fields that changed, and in the per-library views and the panels'
 * open states only the libraries and panels that did. Another device may have changed the rest
 * since this one read it, and the server keeps what a request leaves out.
 */
export function preferencesChange(from: UserPreferences, to: UserPreferences): UpdatePreferencesRequest {
  const change: UpdatePreferencesRequest = { ...to };
  for (const key of Object.keys(to) as (keyof UserPreferences)[]) if (same(from[key], to[key])) delete change[key];
  if (change.libraries) change.libraries = changedEntries(from.libraries, to.libraries);
  if (change.disclosure) change.disclosure = changedEntries(from.disclosure, to.disclosure);
  return change;
}
