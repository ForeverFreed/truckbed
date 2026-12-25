import { type Page, type Route } from "@playwright/test";

/** What the plugin slot specs share: plugin-slots.spec.ts and plugin-slots-layout.spec.ts. */

/** A library query with results (the synthetic samples' "Test Pattern" titles). */
export const Q = "test";
export const HOSTILE = "<b>bold</b><img src=x onerror=alert(1)>";
/** A 64 × 16 PNG. */
export const PNG = Buffer.from(
  "iVBORw0KGgoAAAANSUhEUgAAAEAAAAAQCAYAAACm53kpAAABK0lEQVR42u3WwUcfcBzG8f6SiBERsUNExBijQ8SIiOgQI8b4ETuMMUZEdBh5IiJihxERY0wdIsaIGPtHnr3+j30P78tzfB0+3+/U9OS2M3qmWc1NbjOvBT3Xom1Jy1rRC9tLvdKq1mzreq0Nbdq2tK0d7dreaE9v9c420b7e64Ptoz7psw5shzrSsb7YTnSqM53bLnSpr/pmu9K1bvTd9kM/dad724N+6bcebU/6o7+aGgADYAAEQAAEQAAUQAEUQAEEQAAEQAAUQAEUQAEEQAAEQAAUQAEUQAEEQAAEQAAUQAEUQAEEQAAEQAAUQAEUQAEEQAAEQAAUQAEUQAEEQAAEQAAUQAEUQAEEQAAEQAAUQAEUQAfAABgA4wgOgAEw/gHjFRgAA+A/BfgHtR8+lxAjxdQAAAAASUVORK5CYII=",
  "base64",
);

export type Fulfill = Parameters<Route["fulfill"]>[0];
type FakePlugin = { id: string; title: string; imageHosts?: string[] };

/** `/ui/extensions` lists these plugins, each with a `search_results` slot at `/search`, in this order. */
export async function fakeExtensions(page: Page, plugins: FakePlugin[]) {
  await page.route("**/api/v1/ui/extensions", (route) =>
    route.fulfill({
      json: {
        plugins: plugins.map((p) => ({
          id: p.id,
          name: p.title,
          slots: [{ slot: "search_results", title: p.title, route: "/search" }],
          pages: [],
          scripts: [],
          imageHosts: p.imageHosts ?? [],
        })),
      },
    }),
  );
}

type SlotCalls = { get: string[]; post: { q: string; body: unknown; contentType: string | undefined }[] };

/** Answers plugin `id`'s slot route: `get(q)` for results, `post(body)` for actions. Records each call. */
export async function fakeSlot(
  page: Page,
  id: string,
  answers: { get: (q: string) => Fulfill | Promise<Fulfill>; post?: (body: { action: string; item: string }) => Fulfill | Promise<Fulfill> },
): Promise<SlotCalls> {
  const calls: SlotCalls = { get: [], post: [] };
  await page.route(
    (url) => url.pathname === `/api/v1/plugins/${id}/http/search`,
    async (route) => {
      const request = route.request();
      const q = new URL(request.url()).searchParams.get("q") ?? "";
      if (request.method() === "GET") {
        calls.get.push(q);
        await route.fulfill(await answers.get(q));
        return;
      }
      const body: { action: string; item: string } = request.postDataJSON();
      calls.post.push({ q, body, contentType: request.headers()["content-type"] });
      if (!answers.post) throw new Error("an action on a slot without actions");
      await route.fulfill(await answers.post(body));
    },
  );
  return calls;
}

export const results = (items: unknown[]): Fulfill => ({ json: { items } });

export const region = (page: Page, title: string) => page.getByRole("region", { name: title });
/** A toast saying `text` (the toasts' region, where Radix also keeps a copy for screen readers outside it). */
export const toast = (page: Page, text: string) => page.getByRole("region", { name: /^Notifications/ }).getByText(text, { exact: true });
export const libraryResults = (page: Page) => page.locator("main a[href^='/item/']").first();

/** Fails the test if any dialog (an injected `alert`) opens. */
export function noDialogs(page: Page) {
  const opened: string[] = [];
  page.on("dialog", (d) => {
    opened.push(d.message());
    void d.dismiss();
  });
  return opened;
}

export const DUNE = {
  id: "tmdb-438631",
  title: "Dune",
  subtitle: "2021 · Movie",
  status: "Available",
  actions: [
    { id: "request", label: "Request" },
    { id: "later", label: "Watch later" },
  ],
};
