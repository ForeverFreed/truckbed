import AxeBuilder from "@axe-core/playwright";
import { expect, test, type Page, type Request, type Route } from "@playwright/test";
import { MAX_ANSWER_BYTES, MAX_ITEMS } from "../src/lib/pluginSlot";
import { WCAG_TAGS } from "./axe";
import { signIn } from "./fixtures";
import { settled } from "./wait";

/**
 * A plugin's `search_results` slot on the Search page (DESIGN.md §6.11, docs/plugins.md Slots):
 * a section per slot under the library's own results, drawn by the app from the JSON the
 * plugin's route answers, which is untrusted. Every spec shares one server and another spec
 * installs the real test plugin, so nothing here installs one: `/ui/extensions` and each slot's
 * route are faked per test with `page.route` (the server side has its own API tests), and so
 * is `POST /items/match`, which says which results the libraries have. The validator and the
 * picture rule, pure logic, are in plugin-slots-logic.spec.ts.
 */

/** A library query with results (the synthetic samples' "Test Pattern" titles). */
const Q = "test";
/** A query nothing in the libraries matches. */
const NOTHING = "zqxjv";
const HOSTILE = "<b>bold</b><img src=x onerror=alert(1)>";
/** A 64 × 16 PNG. */
const PNG = Buffer.from(
  "iVBORw0KGgoAAAANSUhEUgAAAEAAAAAQCAYAAACm53kpAAABK0lEQVR42u3WwUcfcBzG8f6SiBERsUNExBijQ8SIiOgQI8b4ETuMMUZEdBh5IiJihxERY0wdIsaIGPtHnr3+j30P78tzfB0+3+/U9OS2M3qmWc1NbjOvBT3Xom1Jy1rRC9tLvdKq1mzreq0Nbdq2tK0d7dreaE9v9c420b7e64Ptoz7psw5shzrSsb7YTnSqM53bLnSpr/pmu9K1bvTd9kM/dad724N+6bcebU/6o7+aGgADYAAEQAAEQAAUQAEUQAEEQAAEQAAUQAEUQAEEQAAEQAAUQAEUQAEEQAAEQAAUQAEUQAEEQAAEQAAUQAEUQAEEQAAEQAAUQAEUQAEEQAAEQAAUQAEUQAEEQAAEQAAUQAEUQAfAABgA4wgOgAEw/gHjFRgAA+A/BfgHtR8+lxAjxdQAAAAASUVORK5CYII=",
  "base64",
);

type Fulfill = Parameters<Route["fulfill"]>[0];
type FakePlugin = { id: string; title: string; imageHosts?: string[] };

/** `/ui/extensions` lists these plugins, each with a `search_results` slot at `/search`, in this order. */
async function fakeExtensions(page: Page, plugins: FakePlugin[]) {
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
async function fakeSlot(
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

const results = (items: unknown[]): Fulfill => ({ json: { items } });

type MatchBody = { items: { kind: string; ids: Record<string, string> }[] };

/** Answers `POST /items/match` with `answer(body)`. Records each request's body. */
async function fakeMatch(page: Page, answer: (body: MatchBody) => Fulfill | Promise<Fulfill>): Promise<MatchBody[]> {
  const calls: MatchBody[] = [];
  await page.route("**/api/v1/items/match", async (route) => {
    const body: MatchBody = route.request().postDataJSON();
    calls.push(body);
    await route.fulfill(await answer(body));
  });
  return calls;
}

const region = (page: Page, title: string) => page.getByRole("region", { name: title });
/** A toast saying `text` (the toasts' region, where Radix also keeps a copy for screen readers outside it). */
const toast = (page: Page, text: string) => page.getByRole("region", { name: /^Notifications/ }).getByText(text, { exact: true });
const libraryResults = (page: Page) => page.locator("main a[href^='/item/']").first();

/** Every request the page makes, by URL. */
function requests(page: Page) {
  const seen: Request[] = [];
  page.on("request", (r) => seen.push(r));
  return seen;
}

/** Fails the test if any dialog (an injected `alert`) opens. */
function noDialogs(page: Page) {
  const opened: string[] = [];
  page.on("dialog", (d) => {
    opened.push(d.message());
    void d.dismiss();
  });
  return opened;
}

const DUNE = {
  id: "tmdb-438631",
  title: "Dune",
  subtitle: "2021 · Movie",
  status: "Available",
  actions: [
    { id: "request", label: "Request" },
    { id: "later", label: "Watch later" },
  ],
};

test("a plugin's section shows under the library's results, with its heading and items", async ({ page }) => {
  await signIn(page);
  await fakeExtensions(page, [{ id: "seerr", title: "Seerr" }]);
  const calls = await fakeSlot(page, "seerr", { get: () => results([DUNE, { id: "2", title: "Arrival" }]) });
  await page.goto(`/search?q=${Q}`);
  await expect(libraryResults(page)).toBeVisible();
  const section = region(page, "Seerr");
  await expect(section.getByRole("heading", { level: 2, name: "Seerr" })).toBeVisible();
  await expect(section.getByText("Dune", { exact: true })).toBeVisible();
  await expect(section.getByText("2021 · Movie")).toBeVisible();
  await expect(section.getByText("Available")).toBeVisible();
  await expect(section.getByText("Arrival", { exact: true })).toBeVisible();
  await expect(section.getByRole("button", { name: "Request: Dune" })).toBeVisible();
  // Not library titles: no links, no card menu.
  await expect(section.getByRole("link")).toHaveCount(0);
  await expect(section.getByRole("button", { name: /More|menu/i })).toHaveCount(0);
  // Below the library's results, and after the page's h1 in the heading order.
  const libraryBox = await page.locator("main ul[data-nav-group='grid']").first().boundingBox();
  const sectionBox = await section.boundingBox();
  expect(sectionBox!.y).toBeGreaterThan(libraryBox!.y);
  expect(calls.get).toEqual([Q]);
});

test("plugins aren't asked below two characters, nor per keystroke, and a superseded request is canceled", async ({ page }) => {
  await signIn(page);
  await fakeExtensions(page, [{ id: "seerr", title: "Seerr" }]);
  // The first long-enough query is held: the next one supersedes it.
  const cancelled: string[] = [];
  page.on("requestfailed", (r) => {
    if (new URL(r.url()).pathname.endsWith("/http/search")) cancelled.push(new URL(r.url()).searchParams.get("q") ?? "");
  });
  let held = false;
  const calls = await fakeSlot(page, "seerr", {
    get: async (q) => {
      if (q === "te") {
        held = true;
        await new Promise(() => {});
      }
      return results([{ ...DUNE, title: `Dune for ${q}` }]);
    },
  });
  const library = page.waitForResponse((r) => r.url().includes("/api/v1/search?") && new URL(r.url()).searchParams.get("q") === "t");
  await page.goto("/search?q=t");
  expect((await library).status()).toBe(200);
  await settled(page);
  expect(calls.get, "a one-character query asks no plugin").toEqual([]);
  await expect(region(page, "Seerr")).toHaveCount(0);

  await page.goto("/search?q=te");
  await expect.poll(() => held).toBe(true);
  const input = page.getByRole("searchbox", { name: "Search titles" });
  await input.fill("");
  await input.pressSequentially("dune", { delay: 20 });
  await expect(region(page, "Seerr").getByText("Dune for dune", { exact: true })).toBeVisible();
  await expect.poll(() => cancelled).toContain("te");
  await settled(page);
  await page.unrouteAll({ behavior: "ignoreErrors" });
  // Only the page's debounced query, never a keystroke's.
  expect(calls.get.every((q) => q.trim().length >= 2), calls.get.join(", ")).toBe(true);
  expect(calls.get[calls.get.length - 1]).toBe("dune");
  expect(calls.get.length, calls.get.join(", ")).toBeLessThanOrEqual(3);
});

test("a plugin's texts are shown as text, never as markup", async ({ page }) => {
  await signIn(page);
  const dialogs = noDialogs(page);
  const seen = requests(page);
  await fakeExtensions(page, [{ id: "evil", title: HOSTILE }]);
  await fakeSlot(page, "evil", {
    get: () => results([{ id: "x", title: HOSTILE, subtitle: HOSTILE, status: "<i>new</i>", actions: [{ id: "a", label: "<u>Go</u>" }] }]),
  });
  await page.goto(`/search?q=${Q}`);
  const section = region(page, HOSTILE);
  await expect(section.getByRole("heading", { name: HOSTILE })).toBeVisible();
  // The heading, the title and the subtitle.
  await expect(section.getByText(HOSTILE, { exact: true })).toHaveCount(3);
  await expect(section.getByText("<i>new</i>")).toBeVisible();
  await expect(section.getByRole("button", { name: `<u>Go</u>: ${HOSTILE}` })).toBeVisible();
  // No element came from the text: no <b>, <i>, <u> or <img> anywhere in the section.
  await expect(section.locator("b, i, u, img")).toHaveCount(0);
  await settled(page);
  expect(dialogs).toEqual([]);
  expect(seen.filter((r) => /\/x$/.test(new URL(r.url()).pathname)).map((r) => r.url())).toEqual([]);
});

test("pictures come only from the plugin's routes or its approved hosts", async ({ page }) => {
  await signIn(page);
  const seen = requests(page);
  await fakeExtensions(page, [{ id: "pics", title: "Pictures", imageHosts: ["img.allowed.test"] }]);
  await page.route("https://img.allowed.test/**", (route) => route.fulfill({ status: 200, contentType: "image/png", body: PNG }));
  await page.route("**/api/v1/plugins/pics/http/files/**", (route) =>
    route.request().url().endsWith("/missing.png") ? route.fulfill({ status: 404, body: "" }) : route.fulfill({ status: 200, contentType: "image/png", body: PNG }),
  );
  const rejected = [
    "https://evil.test/a.png",
    "http://img.allowed.test/plain.png",
    "javascript:alert(1)",
    "//evil.test/b.png",
    "/files/../../../../items/1/images/poster",
    "/files/%2e%2e/%2e%2e/%2e%2e/items/1",
    "\\\\evil.test\\c.png",
    "data:image/png;base64,AAAA",
  ];
  await fakeSlot(page, "pics", {
    get: () =>
      results([
        { id: "path", title: "From its route", image: "/files/poster.png" },
        { id: "host", title: "From its host", image: "https://img.allowed.test/poster.png" },
        { id: "upper", title: "Host in capitals", image: "https://IMG.Allowed.TEST/upper.png" },
        { id: "broken", title: "Broken picture", image: "/files/missing.png" },
        ...rejected.map((image, i) => ({ id: `bad-${i}`, title: `Rejected ${i}`, image })),
      ]),
  });
  await page.goto(`/search?q=${Q}`);
  const section = region(page, "Pictures");
  await expect(section.getByText("Rejected 7")).toBeAttached();
  // Lazy pictures load once on screen.
  for (const title of ["From its route", "From its host", "Host in capitals", "Broken picture"]) {
    await section.locator("li", { hasText: title }).scrollIntoViewIfNeeded();
  }
  const loaded = (src: string) => section.locator(`img[src="${src}"]`);
  for (const src of ["/api/v1/plugins/pics/http/files/poster.png", "https://img.allowed.test/poster.png", "https://img.allowed.test/upper.png"]) {
    await expect.poll(() => loaded(src).evaluate((img: HTMLImageElement) => img.complete && img.naturalWidth)).toBe(64);
    await expect(loaded(src)).toHaveAttribute("referrerpolicy", "no-referrer");
    await expect(loaded(src)).toHaveAttribute("loading", "lazy");
    await expect(loaded(src)).toHaveAttribute("alt", "");
  }
  // A broken picture falls back to the placeholder, like a missing one.
  await expect(section.locator("li", { hasText: "Broken picture" }).locator("img")).toHaveCount(0);
  await expect(section.locator("img")).toHaveCount(3);
  await settled(page);
  const urls = seen.map((r) => r.url());
  expect(urls).toContain(`${new URL(page.url()).origin}/api/v1/plugins/pics/http/files/poster.png`);
  expect(urls.filter((u) => /evil\.test|^http:\/\/img\.allowed|\/items\/1\b|^data:|^javascript:/i.test(u))).toEqual([]);
  // Sent without a referrer.
  const fromHost = seen.find((r) => r.url() === "https://img.allowed.test/poster.png");
  expect(fromHost?.headers()["referer"]).toBeUndefined();
});

test("an action that works replaces its item and says what the plugin said", async ({ page }) => {
  await signIn(page);
  await fakeExtensions(page, [{ id: "seerr", title: "Seerr" }]);
  let release: () => void = () => {};
  const answered = new Promise<void>((resolve) => (release = resolve));
  const calls = await fakeSlot(page, "seerr", {
    get: () => results([DUNE, { id: "other", title: "Arrival", status: "Available", actions: [{ id: "request", label: "Request" }] }]),
    post: async ({ item }) => {
      if (item === DUNE.id) {
        await answered;
        return { json: { message: "Requested Dune", item: { id: DUNE.id, title: "Dune", status: "Requested" } } };
      }
      // A replacement with another id isn't taken.
      return { json: { message: "Requested Arrival", item: { id: "not-arrival", title: "Something else", status: "Changed" } } };
    },
  });
  await page.goto(`/search?q=${Q}`);
  const section = region(page, "Seerr");
  const dune = section.getByRole("listitem").filter({ hasText: "Dune" });
  await section.getByRole("button", { name: "Request: Dune" }).focus();
  await page.keyboard.press("Enter");
  // Pending: the pressed button shows it (and keeps focus), the item's other actions wait.
  const pressed = dune.getByRole("button").first();
  await expect(pressed).toHaveAttribute("aria-busy", "true");
  await expect(pressed).toBeFocused();
  await expect(section.getByRole("button", { name: "Watch later: Dune" })).toBeDisabled();
  release();
  await expect(toast(page, "Requested Dune")).toBeVisible();
  await expect(dune.getByText("Requested", { exact: true })).toBeVisible();
  await expect(dune.getByRole("button")).toHaveCount(0);
  // Its buttons went: focus moved to the next action in the section, not to <body>.
  await expect(section.getByRole("button", { name: "Request: Arrival" })).toBeFocused();
  expect(calls.post[0]).toEqual({ q: Q, body: { action: "request", item: DUNE.id }, contentType: "application/json" });

  await page.keyboard.press("Enter");
  await expect(toast(page, "Requested Arrival")).toBeVisible();
  const arrival = section.getByRole("listitem").filter({ hasText: "Arrival" });
  await expect(arrival.getByText("Available")).toBeVisible();
  await expect(section.getByText("Something else")).toHaveCount(0);
});

test("an action that fails says why, in the plugin's words when it gave some", async ({ page }) => {
  await signIn(page);
  await fakeExtensions(page, [{ id: "seerr", title: "Seerr" }]);
  await fakeSlot(page, "seerr", {
    get: () => results([DUNE]),
    post: ({ action }) =>
      action === "request"
        ? { status: 409, json: { message: "Already requested" } }
        : { status: 502, json: { code: "plugin_failed", message: "the plugin couldn't answer: trap" } },
  });
  await page.goto(`/search?q=${Q}`);
  const section = region(page, "Seerr");
  await section.getByRole("button", { name: "Request: Dune" }).click();
  await expect(toast(page, "Already requested")).toBeVisible();
  await expect(section.getByRole("button", { name: "Request: Dune" })).toBeEnabled();
  // By keyboard: on phones the first toast sits over the button.
  await section.getByRole("button", { name: "Watch later: Dune" }).focus();
  await page.keyboard.press("Enter");
  await expect(toast(page, "Couldn't do that. Try again in a moment.")).toBeVisible();
  await expect(page.getByText(/trap/)).toHaveCount(0);
  await expect(section.getByText("Available")).toBeVisible();
});

test("a failing section says so with Retry, and the library's results stay", async ({ page }) => {
  await signIn(page);
  await fakeExtensions(page, [
    { id: "down", title: "Down for now" },
    { id: "off", title: "Turned off" },
  ]);
  let failing = true;
  await fakeSlot(page, "down", { get: () => (failing ? { status: 500, json: { message: "Seerr is down for maintenance" } } : results([DUNE])) });
  await fakeSlot(page, "off", { get: () => ({ status: 503, json: { code: "plugin_unavailable", message: "the plugin is off" } }) });
  await page.goto(`/search?q=${Q}`);
  const down = region(page, "Down for now");
  await expect(down.getByText("Seerr is down for maintenance")).toBeVisible();
  // The server's own errors aren't the plugin's words: a plain line.
  await expect(region(page, "Turned off").getByText("Couldn't load these results.")).toBeVisible();
  await expect(libraryResults(page)).toBeVisible();
  failing = false;
  await down.getByRole("button", { name: "Try again" }).click();
  await expect(down.getByText("Dune", { exact: true })).toBeVisible();
  await expect(down.getByText("Seerr is down for maintenance")).toHaveCount(0);
  await expect(libraryResults(page)).toBeVisible();
});

test("a malformed answer is an error, and malformed items are left out", async ({ page }) => {
  await signIn(page);
  await fakeExtensions(page, [
    { id: "html", title: "Not JSON" },
    { id: "shape", title: "Not a list" },
    { id: "big", title: "Too big" },
    { id: "mixed", title: "Some good" },
  ]);
  await fakeSlot(page, "html", { get: () => ({ status: 200, contentType: "text/html", body: "<html><body>Hello</body></html>" }) });
  await fakeSlot(page, "shape", { get: () => ({ json: { items: { id: "1", title: "Dune" } } }) });
  await fakeSlot(page, "big", { get: () => ({ json: { items: [DUNE], pad: "x".repeat(MAX_ANSWER_BYTES) } }) });
  const many = Array.from({ length: 60 }, (_, i) => ({ id: `v${i}`, title: `Valid ${i}` }));
  await fakeSlot(page, "mixed", {
    get: () =>
      results([
        { title: "No id" },
        { id: "x".repeat(201), title: "Id too long" },
        { id: "n", title: 5 },
        { id: "blank", title: "   " },
        "a string",
        null,
        { id: "dup", title: "First of two", unknown: { nested: true } },
        { id: "dup", title: "Second of two" },
        {
          id: "acts",
          title: "T".repeat(300),
          status: "s".repeat(100),
          actions: [{ id: "a1", label: "One" }, { id: "", label: "No id" }, { id: "a2" }, { id: "a3", label: "Three" }, { id: "a4", label: "Four" }, { id: "a5", label: "Five" }],
        },
        ...many,
      ]),
  });
  await page.goto(`/search?q=${Q}`);
  for (const title of ["Not JSON", "Not a list", "Too big"]) {
    await expect(region(page, title).getByText("Couldn't load these results.")).toBeVisible();
    await expect(region(page, title).getByRole("listitem")).toHaveCount(0);
  }
  const mixed = region(page, "Some good");
  await expect(mixed.getByRole("listitem")).toHaveCount(MAX_ITEMS);
  await expect(mixed.getByText("First of two")).toBeAttached();
  for (const gone of ["Second of two", "No id", "Id too long", "a string", `Valid ${MAX_ITEMS - 2}`]) await expect(mixed.getByText(gone)).toHaveCount(0);
  await expect(mixed.getByText(`Valid ${MAX_ITEMS - 3}`, { exact: true })).toBeAttached();
  const acts = mixed.getByRole("listitem").filter({ hasText: "TTTT" });
  await expect(acts.getByRole("button").locator("[aria-hidden=true]")).toHaveText(["One", "Three", "Four"]);
  await expect(acts.locator("p").first()).toHaveText(`${"T".repeat(199)}…`);
  await expect(acts.getByText(`${"s".repeat(39)}…`)).toBeAttached();
  await expect(libraryResults(page)).toBeVisible();
});

test("two plugins give two sections, in the order listed", async ({ page }) => {
  await signIn(page);
  await fakeExtensions(page, [
    { id: "zeta", title: "Zeta results" },
    { id: "alpha", title: "Alpha results" },
  ]);
  await fakeSlot(page, "zeta", { get: () => results([{ id: "1", title: "From zeta" }]) });
  await fakeSlot(page, "alpha", { get: () => results([{ id: "1", title: "From alpha" }]) });
  await page.goto(`/search?q=${Q}`);
  await expect(region(page, "Zeta results").getByText("From zeta")).toBeVisible();
  await expect(region(page, "Alpha results").getByText("From alpha")).toBeVisible();
  await expect(page.locator("main h2")).toHaveText(["Zeta results", "Alpha results"]);
});

test("'No results' waits for the plugins, and shows only when none has any", async ({ page }) => {
  await signIn(page);
  await fakeExtensions(page, [{ id: "seerr", title: "Seerr" }]);
  let release: () => void = () => {};
  const answered = new Promise<void>((resolve) => (release = resolve));
  let asked = false;
  await fakeSlot(page, "seerr", {
    get: async (q) => {
      asked = true;
      if (q === NOTHING) await answered;
      return results(q === NOTHING ? [] : [{ id: "1", title: `Only the plugin has ${q}` }]);
    },
  });
  const empty = page.getByRole("heading", { name: `No results for “${NOTHING}”` });
  await page.goto(`/search?q=${NOTHING}`);
  await expect.poll(() => asked).toBe(true);
  // Still loading: its skeleton shows (after its delay), the page's empty state doesn't.
  await expect(region(page, "Seerr").locator("[data-skeleton]").first()).toBeAttached();
  await expect(page.getByText(`Nothing in your libraries matches “${NOTHING}”.`)).toBeVisible();
  await expect(empty).toHaveCount(0);
  release();
  await expect(empty).toBeVisible();
  // An empty section isn't shown, not even its heading.
  await expect(region(page, "Seerr")).toHaveCount(0);

  // The plugin has results the libraries don't: no empty state.
  await page.goto(`/search?q=${NOTHING}2`);
  await expect(region(page, "Seerr").getByText(`Only the plugin has ${NOTHING}2`)).toBeVisible();
  await expect(page.getByText(`Nothing in your libraries matches “${NOTHING}2”.`)).toBeVisible();
  await expect(page.getByRole("heading", { name: /^No results for/ })).toHaveCount(0);
});

const movie = (tmdb: string) => ({ kind: "movie", ids: { tmdb } });

test("results the libraries have are left out, the others shown", async ({ page }) => {
  await signIn(page);
  await fakeExtensions(page, [{ id: "seerr", title: "Seerr" }]);
  const arrival = { id: "arrival", title: "Arrival", match: movie("329865"), actions: [{ id: "request", label: "Request" }] };
  const slot = await fakeSlot(page, "seerr", {
    get: () => results([{ ...DUNE, match: { kind: "movie", ids: { tmdb: "438631", imdb: "tt1160419" } } }, arrival, { id: "plain", title: "No match given" }]),
    // The replacement says which title it is too, and stays shown.
    post: () => ({ json: { message: "Requested Arrival", item: { ...arrival, status: "Requested", actions: [] } } }),
  });
  const lookups = await fakeMatch(page, () => ({ json: { matches: [41, null] } }));
  await page.goto(`/search?q=${Q}`);
  const section = region(page, "Seerr");
  await expect(section.getByText("Arrival", { exact: true })).toBeVisible();
  await expect(section.getByText("No match given")).toBeVisible();
  await expect(section.getByText("Dune", { exact: true })).toHaveCount(0);
  await expect(section.getByRole("listitem")).toHaveCount(2);
  // One lookup for the result set, with the matched items only, in order.
  expect(lookups).toEqual([{ items: [{ kind: "movie", ids: { tmdb: "438631", imdb: "tt1160419" } }, movie("329865")] }]);

  await section.getByRole("button", { name: "Request: Arrival" }).click();
  await expect(toast(page, "Requested Arrival")).toBeVisible();
  await expect(section.getByRole("listitem").filter({ hasText: "Arrival" }).getByText("Requested", { exact: true })).toBeVisible();
  await expect(section.getByRole("listitem")).toHaveCount(2);
  expect(slot.post).toHaveLength(1);
  expect(lookups, "the replacement asks nothing").toHaveLength(1);
});

test("a lookup that fails shows every result, without an error", async ({ page }) => {
  await signIn(page);
  await fakeExtensions(page, [
    { id: "five", title: "Server error" },
    { id: "four", title: "Refused" },
  ]);
  await fakeSlot(page, "five", { get: () => results([{ ...DUNE, match: movie("1") }, { id: "b", title: "Beta", match: movie("2") }]) });
  await fakeSlot(page, "four", { get: () => results([{ id: "c", title: "Gamma", match: movie("3") }]) });
  const lookups = await fakeMatch(page, (body) =>
    body.items[0]?.ids.tmdb === "1" ? { status: 500, json: { code: "internal", message: "boom" } } : { status: 400, json: { code: "bad_request", message: "no" } },
  );
  await page.goto(`/search?q=${Q}`);
  const five = region(page, "Server error");
  await expect(five.getByText("Dune", { exact: true })).toBeVisible();
  await expect(five.getByText("Beta", { exact: true })).toBeVisible();
  await expect(region(page, "Refused").getByText("Gamma", { exact: true })).toBeVisible();
  await expect(page.getByText("Couldn't load these results.")).toHaveCount(0);
  await expect(page.getByRole("button", { name: "Try again" })).toHaveCount(0);
  await settled(page);
  await expect(page.getByRole("region", { name: /^Notifications/ }).getByRole("listitem")).toHaveCount(0);
  // Asked once per section, not again behind the viewer's back.
  expect(lookups).toHaveLength(2);
});

test("a section whose results the libraries all have isn't shown", async ({ page }) => {
  await signIn(page);
  await fakeExtensions(page, [{ id: "seerr", title: "Seerr" }]);
  await fakeSlot(page, "seerr", { get: () => results([{ ...DUNE, match: movie("438631") }, { id: "b", title: "Beta", match: { kind: "series", ids: { tvdb: "7" } } }]) });
  const lookups = await fakeMatch(page, () => ({ json: { matches: [3, 9] } }));
  await page.goto(`/search?q=${NOTHING}`);
  // Neither the libraries nor the plugin has anything left: the page's empty state.
  await expect(page.getByRole("heading", { name: `No results for “${NOTHING}”` })).toBeVisible();
  await expect(region(page, "Seerr")).toHaveCount(0);
  await expect(page.getByText(`Nothing in your libraries matches “${NOTHING}”.`)).toHaveCount(0);
  expect(lookups).toHaveLength(1);
});

test("no result shows before the lookup has answered", async ({ page }) => {
  await signIn(page);
  await fakeExtensions(page, [{ id: "seerr", title: "Seerr" }]);
  await fakeSlot(page, "seerr", { get: () => results([{ ...DUNE, match: movie("438631") }, { id: "plain", title: "No match given" }]) });
  let release: () => void = () => {};
  const answered = new Promise<void>((resolve) => (release = resolve));
  let asked = false;
  await fakeMatch(page, async () => {
    asked = true;
    await answered;
    return { json: { matches: [12] } };
  });
  // Every time a result's title is put on the page, and whether the lookup had answered by then.
  await page.addInitScript(() => {
    const seen: string[] = [];
    Object.assign(window, { seenTitles: seen, lookupAnswered: false });
    new MutationObserver((records) => {
      for (const record of records) {
        for (const node of Array.from(record.addedNodes)) {
          for (const title of ["Dune", "No match given"]) {
            if (node.textContent?.includes(title)) seen.push(`${title} ${(window as Window & { lookupAnswered?: boolean }).lookupAnswered ? "after" : "before"}`);
          }
        }
      }
    }).observe(document, { childList: true, subtree: true });
  });
  const seenTitles = () => page.evaluate(() => [...new Set((window as Window & { seenTitles?: string[] }).seenTitles)]);
  const empty = page.getByRole("heading", { name: `No results for “${NOTHING}”` });
  await page.goto(`/search?q=${NOTHING}`);
  await expect.poll(() => asked).toBe(true);
  // Still loading: the skeleton (after its delay), no row, and no empty state.
  const section = region(page, "Seerr");
  await expect(section.locator("[data-skeleton]").first()).toBeAttached();
  await expect(section.getByRole("listitem")).toHaveCount(0);
  await expect(page.getByText("Dune", { exact: true })).toHaveCount(0);
  await expect(page.getByText("No match given")).toHaveCount(0);
  await expect(empty).toHaveCount(0);
  await page.evaluate(() => Object.assign(window, { lookupAnswered: true }));
  release();
  await expect(section.getByText("No match given")).toBeVisible();
  await expect(section.getByRole("listitem")).toHaveCount(1);
  await expect(page.getByText("Dune", { exact: true })).toHaveCount(0);
  await expect(empty).toHaveCount(0);
  // Never a row before the answer, and the hidden one never at all.
  expect(await seenTitles()).toEqual(["No match given after"]);
});

test("the actions are reachable by keyboard and remote", async ({ page }, info) => {
  await signIn(page);
  await fakeExtensions(page, [{ id: "seerr", title: "Seerr" }]);
  await fakeSlot(page, "seerr", { get: () => results([DUNE]), post: () => ({ json: { message: "Requested Dune" } }) });
  await page.goto(`/search?q=${Q}`);
  const section = region(page, "Seerr");
  const button = section.getByRole("button", { name: "Request: Dune" });
  await expect(button).toBeVisible();
  const focused = (el: typeof section) => el.evaluate((e) => e === document.activeElement || e.contains(document.activeElement));
  // Tab from the search field reaches it.
  await page.getByRole("searchbox", { name: "Search titles" }).focus();
  for (let i = 0; i < 200 && !(await focused(button)); i++) await page.keyboard.press("Tab");
  await expect(button).toBeFocused();
  await page.keyboard.press("Enter");
  await expect(toast(page, "Requested Dune")).toBeVisible();
  if (info.project.name === "tv") {
    // A remote: Down from the library's last result reaches the section's actions, and they move between each other.
    await page.locator("main ul[data-nav-group='grid'] a[href^='/item/'][title]").last().focus();
    for (let i = 0; i < 20 && !(await focused(section)); i++) await page.keyboard.press("ArrowDown");
    await expect(section.locator("button:focus")).toHaveCount(1);
    await section.getByRole("button", { name: "Watch later: Dune" }).focus();
    await page.keyboard.press("ArrowLeft");
    await expect(button).toBeFocused();
  }
});

test("accessibility and layout with long and hostile texts", async ({ page }, info) => {
  await signIn(page);
  const dialogs = noDialogs(page);
  await fakeExtensions(page, [{ id: "long", title: "A plugin with a rather long section title that keeps going", imageHosts: ["img.allowed.test"] }]);
  await page.route("https://img.allowed.test/**", (route) => route.fulfill({ status: 200, contentType: "image/png", body: PNG }));
  const word = "Supercalifragilisticexpialidocious".repeat(4);
  await fakeSlot(page, "long", {
    get: () =>
      results([
        { ...DUNE, image: "https://img.allowed.test/poster.png" },
        {
          id: "long",
          title: `${word} ${"A very long title ".repeat(10)}`,
          subtitle: "1984 · Movie · ".repeat(12),
          status: "Partially available in 4K",
          actions: [
            { id: "a", label: "Request in 4K and HD both" },
            { id: "b", label: word.slice(0, 40) },
            { id: "c", label: "Report an issue" },
          ],
        },
        { id: "hostile", title: HOSTILE, status: "Pending" },
      ]),
  });
  await page.goto(`/search?q=${Q}`);
  const section = region(page, "A plugin with a rather long section title that keeps going");
  await expect(section.getByRole("listitem")).toHaveCount(3);
  await section.scrollIntoViewIfNeeded();
  await settled(page);
  const overflow = await page.evaluate(() => document.documentElement.scrollWidth - window.innerWidth);
  expect(overflow, `the page scrolls sideways by ${overflow}px`).toBeLessThanOrEqual(0);
  // Every row stays inside the section.
  const sectionBox = (await section.boundingBox())!;
  for (const row of await section.getByRole("listitem").all()) {
    const box = (await row.boundingBox())!;
    expect(box.x + box.width).toBeLessThanOrEqual(sectionBox.x + sectionBox.width + 0.5);
  }
  const axe = await new AxeBuilder({ page }).withTags(WCAG_TAGS).analyze();
  const violations = axe.violations.map((v) => `${v.id} (${v.impact}): ${v.nodes.map((n) => n.target.join(" ")).slice(0, 3).join(", ")}`);
  expect(violations).toEqual([]);
  expect(dialogs).toEqual([]);
  await section.screenshot({ path: `/state/screens/e2e/pw-${info.project.name}-plugin-slots.png` });
});
