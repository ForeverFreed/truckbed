import { expect, type Page } from "@playwright/test";
import { setUp, signIn, signInAs } from "./fixtures";
import { test } from "./test";
import { settled } from "./wait";

/**
 * Live updates (`src/api/eventStream.ts`) behind a reverse proxy: while the server restarts, the
 * proxy answers for it with 502, which ends an EventSource for good. The app opens a new one until
 * the server is back, and refetches what it may have missed. The proxy is made up in the browser;
 * once the server is "back", the streams and events are the real ones.
 */

/**
 * Answers the page's event streams the way a proxy does around a restart: the first stream opens
 * and is cut off, the next `errors` get a 502, and then the server is there again.
 */
async function restartBehindProxy(page: Page, errors: number, logs = false) {
  const seen = { answers: [] as string[] };
  await page.route(
    (url) => url.pathname === "/api/v1/events" && url.searchParams.has("logs") === logs,
    async (route) => {
      const n = seen.answers.length;
      if (n === 0) {
        seen.answers.push("cut off");
        // The browser reconnects by itself after a stream that was open (`retry`: how soon).
        await route.fulfill({ status: 200, contentType: "text/event-stream", body: "retry: 20\nevent: ready\ndata: {}\n\n" });
      } else if (n <= errors) {
        seen.answers.push("502");
        await route.fulfill({ status: 502, contentType: "text/html", body: "<h1>502 Bad Gateway</h1>" });
      } else {
        seen.answers.push("server");
        await route.continue();
      }
    },
  );
  return seen;
}

test("live updates come back after a proxy answered for a restarting server", async ({ page }, info) => {
  const movie = await setUp(page, `live-${info.project.name}-${info.repeatEachIndex}`);
  const seen = await restartBehindProxy(page, 2);
  await page.goto("/");
  // The tries are 1 s and then 2 s apart.
  await expect.poll(() => seen.answers, { message: "the stream was asked for until the server answered", timeout: 10_000 }).toEqual(["cut off", "502", "502", "server"]);
  // A proxy's error is an answer: the app isn't offline.
  await expect(page.getByText("Can't reach the server")).toHaveCount(0);
  // Events may have been missed meanwhile, so what's on screen is asked for again.
  await settled(page);

  // The new stream delivers: the title is marked on another device, and Home follows.
  const refetched = page.waitForResponse((r) => new URL(r.url()).pathname === "/api/v1/items/resume");
  expect((await page.request.post(`/api/v1/items/${movie}/played`)).ok()).toBe(true);
  expect((await refetched).status()).toBe(200);
  expect(seen.answers, "one stream is open").toHaveLength(4);
});

test("a stream that never opened is asked for again, and the page catches up once it does", async ({ page }, info) => {
  await signInAs(page, `live-first-${info.project.name}-${info.repeatEachIndex}`);
  let streams = 0;
  await page.route("**/api/v1/events", (route) => (++streams === 1 ? route.fulfill({ status: 503, body: "" }) : route.continue()));
  const me: number[] = [];
  page.on("request", (r) => {
    if (new URL(r.url()).pathname === "/api/v1/auth/me") me.push(streams);
  });
  await page.goto("/");
  await expect.poll(() => streams).toBe(2);
  // Whatever changed between the page's first answers and the stream was missed.
  await expect.poll(() => me[me.length - 1], { message: "asked again after the stream opened" }).toBe(2);
});

test("the live log carries on after a proxy answered for a restarting server", async ({ page }) => {
  await signIn(page);
  const seen = await restartBehindProxy(page, 1, true);
  /** How many answers the stream had had at each request for the log's lines. */
  const asked: number[] = [];
  page.on("request", (r) => {
    if (new URL(r.url()).pathname === "/api/v1/system/logs") asked.push(seen.answers.length);
  });
  await page.goto("/admin/logs");
  await expect.poll(() => seen.answers).toEqual(["cut off", "502", "server"]);
  await expect.poll(() => asked[asked.length - 1], { message: "the lines missed meanwhile are asked for" }).toBe(3);
});
