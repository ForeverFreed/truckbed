/**
 * A length token from tokens.css, in px, as it stands now (10-foot mode and breakpoints
 * included), for layout code that has to compute with it. `fallback` when it isn't a length.
 */
export function tokenPx(name: string, fallback: number): number {
  return parseFloat(getComputedStyle(document.documentElement).getPropertyValue(name)) || fallback;
}
