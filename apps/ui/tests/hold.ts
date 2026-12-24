import type { Page, Request, Route } from "@playwright/test";

/**
 * Holds the page's `method` requests to `url` until `release` says how they are answered:
 * `route.fulfill(...)` or `route.abort(...)`. A request made after that is answered the same way.
 */
export async function hold(page: Page, url: string | RegExp, method = "GET") {
  /** The requests held so far, answered or not. */
  const asked: Request[] = [];
  let release!: (answer: (route: Route) => Promise<void>) => void;
  const answer = new Promise<(route: Route) => Promise<void>>((resolve) => (release = resolve));
  await page.route(url, async (route) => {
    if (route.request().method() !== method) return route.fallback();
    asked.push(route.request());
    await (await answer)(route);
  });
  return { asked, release };
}

/** An error as the server answers it. */
export const refuse = (status: number, code: string, message: string) => (route: Route) => route.fulfill({ status, json: { code, message } });
