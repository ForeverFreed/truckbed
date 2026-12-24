/**
 * Whether an error is a part of the app that couldn't be loaded. Pages and heavy pieces are files
 * of their own whose names change with every build, and the server only has its own build's: a
 * page open across a server update asks for files that are gone. Vite says so (`vite:preloadError`)
 * with the very error the failed `import()` rejects with.
 */
const seen = new WeakSet<Error>();

/** Starts listening; called before the first render. */
export function initChunkErrors() {
  window.addEventListener("vite:preloadError", (e) => seen.add(e.payload));
}

export const isChunkError = (e: unknown) => e instanceof Error && seen.has(e);
