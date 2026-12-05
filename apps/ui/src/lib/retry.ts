/**
 * The default query retry, given how often the query failed so far and the HTTP status of the
 * failure (`undefined` when it wasn't an API error): at most two more attempts, and none for an
 * answer the server gave on purpose (4xx) or a request that never reached it (status 0; the
 * connection probe handles that).
 */
export function shouldRetry(failures: number, status: number | undefined): boolean {
  return failures < 2 && (status === undefined || status >= 500);
}
