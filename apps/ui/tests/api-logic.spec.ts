import { readdir, readFile } from "node:fs/promises";
import path from "node:path";
import { expect } from "@playwright/test";
import { onlineManager } from "@tanstack/react-query";
import type { LibraryViewPrefs, UserPreferences } from "@truckbed/api-client";
import type { Source } from "../src/api/eventStream";
import { keys } from "../src/api/keys";
import { createReachability } from "../src/api/reachability";
import { createReportQueue } from "../src/api/reportQueue";
import { keyedDebounce } from "../src/lib/debounce";
import { preferencesChange } from "../src/lib/preferences";
import type { Timers } from "../src/lib/timers";
import { resolveBridge } from "../src/platform/bridge";
import { test } from "./test";

/**
 * The app's request and connection logic, without a page: it runs once, in the `logic` project
 * (playwright.config.ts). Timers are a fake clock the tests move by hand.
 */

/** A clock that only moves when told to; `advance` runs what falls due, in order. */
function fakeClock() {
  let now = 0;
  let nextId = 1;
  const due = new Map<number, { at: number; fn: () => void }>();
  const timers: Timers = {
    set(fn, ms) {
      const id = nextId++;
      due.set(id, { at: now + ms, fn });
      return id;
    },
    clear: (id) => void due.delete(id),
  };
  return {
    timers,
    /** Timers waiting to run. */
    waiting: () => due.size,
    async advance(ms: number) {
      const end = now + ms;
      for (;;) {
        const [id, next] = [...due].filter(([, t]) => t.at <= end).sort(([, a], [, b]) => a.at - b.at)[0] ?? [];
        if (id === undefined || !next) break;
        due.delete(id);
        now = next.at;
        next.fn();
        await settled();
      }
      now = end;
    },
  };
}

const VIEW: LibraryViewPrefs = {
  columns: [],
  filters: { addedWithinDays: null, codecs: [], hdr: null, missingMetadata: null, played: null, resolutions: [] },
  group: "none",
  order: "asc",
  sort: "title",
  view: "grid",
};
const PREFERENCES: UserPreferences = {
  audioLanguage: null,
  autoplayNext: true,
  density: "comfortable",
  disclosure: {},
  keyboardShortcuts: true,
  libraries: {},
  showTechBadges: false,
  subtitleBackground: true,
  subtitleColor: "white",
  subtitleEdge: "outline",
  subtitleLanguage: null,
  subtitleMode: null,
  subtitleSize: "medium",
  theme: null,
};

/** Lets promise callbacks that are already due run (a macrotask turn, not a wait for time). */
const settled = () => new Promise<void>((resolve) => setTimeout(resolve, 0));

test.describe("reachability", () => {
  test("asks again on one chain, however often the browser says it's back online", async () => {
    const clock = fakeClock();
    let asked = 0;
    let up = false;
    const reachability = createReachability({
      health: () => {
        asked++;
        return Promise.resolve(up);
      },
      timers: clock.timers,
      retryMs: 4000,
    });
    reachability.reportUnreachable();
    expect(reachability.reachable()).toBe(false);
    expect(clock.waiting()).toBe(1);
    // The connection flaps: each `online` asks at once, two of them while an answer is on its way.
    reachability.probeNow();
    await settled();
    reachability.probeNow();
    reachability.probeNow();
    await settled();
    expect(asked).toBe(3);
    expect(clock.waiting(), "one ask waits, whatever came before").toBe(1);
    await clock.advance(4000);
    expect(asked).toBe(4);
    await clock.advance(4000);
    expect(asked, "one ask per period").toBe(5);
    // A request failing meanwhile doesn't start a second chain either.
    reachability.reportUnreachable();
    expect(clock.waiting()).toBe(1);
    // The server is back: the next answer says so, and the asking stops.
    up = true;
    await clock.advance(4000);
    expect(asked).toBe(6);
    expect(reachability.reachable()).toBe(true);
    expect(clock.waiting()).toBe(0);
  });

  test("tells its subscribers and onChange about changes only", async () => {
    const clock = fakeClock();
    const changes: boolean[] = [];
    let told = 0;
    const reachability = createReachability({ health: () => Promise.resolve(true), timers: clock.timers, retryMs: 4000, onChange: (v) => changes.push(v) });
    const unsubscribe = reachability.subscribe(() => told++);
    reachability.reportReachable();
    reachability.reportUnreachable();
    reachability.reportUnreachable();
    await clock.advance(4000);
    unsubscribe();
    reachability.reportUnreachable();
    expect(changes).toEqual([false, true, false]);
    expect(told).toBe(2);
  });
});

test.describe("debouncing invalidations", () => {
  test("a burst that never pauses still fires every maxWait", async () => {
    const clock = fakeClock();
    const fired: string[] = [];
    const later = keyedDebounce((key: string[]) => fired.push(key.join("/")), { wait: 1500, maxWait: 5000, timers: clock.timers });
    // A long scan: an event every second for 12 s.
    for (let s = 0; s < 12; s++) {
      later(["items"]);
      await clock.advance(1000);
    }
    expect(fired).toEqual(["items", "items"]);
    // It ends: once quiet, the rest is picked up.
    await clock.advance(1500);
    expect(fired).toEqual(["items", "items", "items"]);
    expect(clock.waiting()).toBe(0);
  });

  test("a short burst fires once, after it pauses; keys don't share a burst", async () => {
    const clock = fakeClock();
    const fired: string[] = [];
    const later = keyedDebounce((key: string[]) => fired.push(key.join("/")), { wait: 1500, maxWait: 5000, timers: clock.timers });
    later(["items"]);
    later(["libraries"]);
    await clock.advance(1000);
    later(["items"]);
    await clock.advance(1000);
    expect(fired).toEqual(["libraries"]);
    await clock.advance(500);
    expect(fired).toEqual(["libraries", "items"]);
    later(["items"]);
    later.cancel();
    await clock.advance(10_000);
    expect(fired).toEqual(["libraries", "items"]);
  });
});

test.describe("report queue", () => {
  /** A queue whose reports are answered by the test. */
  function queue() {
    const clock = fakeClock();
    const sent: { report: string; answer: (a: string) => void; aborted: () => boolean }[] = [];
    const q = createReportQueue<string, string>({
      send: (report, signal) =>
        new Promise((resolve) => {
          sent.push({ report, answer: resolve, aborted: () => signal.aborted });
          signal.addEventListener("abort", () => resolve("given up"));
        }),
      replaced: "replaced",
      timers: clock.timers,
      timeoutMs: 15_000,
    });
    return { clock, sent, q, names: () => sent.map((s) => s.report) };
  }

  test("one report is on its way at a time, and the newest waiting one replaces the older", async () => {
    const { clock, sent, q, names } = queue();
    const answers = ["a", "b", "c"].map((r) => q.report(r));
    await settled();
    expect(names()).toEqual(["a"]);
    expect(await answers[1]).toBe("replaced");
    sent[0]!.answer("ok a");
    expect(await answers[0]).toBe("ok a");
    await settled();
    expect(names()).toEqual(["a", "c"]);
    sent[1]!.answer("ok c");
    expect(await answers[2]).toBe("ok c");
    // Nothing waits: the next one goes out at once.
    void q.report("d");
    expect(names()).toEqual(["a", "c", "d"]);
    sent[2]!.answer("ok d");
    await settled();
    expect(clock.waiting()).toBe(0);
  });

  test("a report that gets no answer is given up, and the next one goes out", async () => {
    const { clock, sent, q, names } = queue();
    const lost = q.report("a");
    void q.report("b");
    await clock.advance(14_999);
    expect(names()).toEqual(["a"]);
    await clock.advance(1);
    expect(await lost).toBe("given up");
    await settled();
    expect(sent[0]!.aborted()).toBe(true);
    expect(names()).toEqual(["a", "b"]);
  });

  test("flushing sends the one waiting in place of the one on its way, once", async () => {
    const { sent, q, names } = queue();
    void q.report("a");
    const last = (report: string) => `${report} (last)`;
    q.flush(last);
    expect(sent[0]!.aborted(), "with nothing waiting, the one on its way is left alone").toBe(false);
    void q.report("b");
    q.flush(last);
    expect(sent[0]!.aborted()).toBe(true);
    // Sent before anything else runs: the page may be gone after this.
    expect(names()).toEqual(["a", "b (last)"]);
    // The order still holds after it.
    void q.report("c");
    await settled();
    expect(names()).toEqual(["a", "b (last)"]);
    sent[1]!.answer("ok b");
    await settled();
    expect(names()).toEqual(["a", "b (last)", "c"]);
  });
});

/**
 * Modules that talk to the server set up the page's connection watch when they load: give
 * them a `window` whose timers never run, then load them.
 */
async function loadApi() {
  if (!("window" in globalThis)) Object.assign(globalThis, { window: { addEventListener: () => {}, setTimeout: () => 0, clearTimeout: () => {} } });
  const client = await import("../src/api/client");
  const seriesPlayback = await import("../src/api/seriesPlayback");
  const eventStream = await import("../src/api/eventStream");
  const pluginPages = await import("../src/api/pluginPages");
  return { ...client, ...seriesPlayback, ...eventStream, ...pluginPages };
}

test.describe("requests", () => {
  test.afterEach(() => onlineManager.setOnline(true));

  test("only a network failure marks the server unreachable", async () => {
    const { api, call, ApiError, hasCode, callPluginRoute } = await loadApi();
    /** A request through the app's client whose fetch does `fetch`. */
    const ask = (fetch: () => Promise<Response>) => call(api.GET("/api/v1/setup", { baseUrl: "http://truckbed.invalid", fetch })).catch((e: unknown) => e);
    // A body that isn't JSON (a proxy's page with a 200): an answer came, so the app stays online.
    expect(await ask(() => Promise.resolve(new Response("<h1>Hello</h1>")))).toBeInstanceOf(SyntaxError);
    expect(onlineManager.isOnline()).toBe(true);
    // A proxy's error page while the server is away is an answer too.
    for (const status of [502, 503, 504]) {
      const error = await ask(() => Promise.resolve(new Response("<h1>Bad Gateway</h1>", { status })));
      expect(error).toBeInstanceOf(ApiError);
      expect(error).toMatchObject({ status, code: "http" });
      expect(onlineManager.isOnline()).toBe(true);
    }
    // An abort is the caller's.
    const abort = new DOMException("aborted", "AbortError");
    expect(await ask(() => Promise.reject(abort))).toBe(abort);
    expect(onlineManager.isOnline()).toBe(true);
    // A TypeError from anywhere but fetch: a request that can't be made (its content type isn't a
    // header's value), a mistake in the code around it.
    const unsent = await callPluginRoute("probe", "/x", { method: "POST", body: "a", contentType: "a\nb" }).catch((e: unknown) => e);
    expect(unsent).toBeInstanceOf(TypeError);
    expect(onlineManager.isOnline()).toBe(true);
    const mistake = new TypeError("x is undefined");
    expect(await call(Promise.reject(mistake)).catch((e: unknown) => e)).toBe(mistake);
    expect(onlineManager.isOnline()).toBe(true);
    // fetch's own TypeError: no answer at all.
    const lost = await ask(() => Promise.reject(new TypeError("Failed to fetch")));
    expect(lost).toBeInstanceOf(ApiError);
    expect(hasCode(lost, "network")).toBe(true);
    expect(onlineManager.isOnline()).toBe(false);
  });

  test("saving a series' track choices without a series fails before any request", async () => {
    const { saveSeriesTrackPreferences, ApiError } = await loadApi();
    const failure = await saveSeriesTrackPreferences(undefined, { audio: null, subtitle: null }).catch((e: unknown) => e);
    // A request would have gone to `/items/undefined/...` (and, without a server here, failed as a network error).
    expect(failure).toBeInstanceOf(Error);
    expect(failure).not.toBeInstanceOf(ApiError);
    expect(String(failure)).not.toContain("/items/undefined");
    expect(onlineManager.isOnline()).toBe(true);
  });
});

test.describe("event streams", () => {
  /** A stand-in for the browser's `EventSource`, driven by the test. */
  class FakeSource implements Source {
    readyState = 0;
    private listeners = new Map<string, ((e: MessageEvent) => void)[]>();
    addEventListener(type: string, listener: (e: MessageEvent) => void) {
      this.listeners.set(type, [...(this.listeners.get(type) ?? []), listener]);
    }
    close() {
      this.readyState = 2;
    }
    private emit(type: string) {
      for (const l of this.listeners.get(type) ?? []) l({ data: "{}" } as MessageEvent);
    }
    /** The server's stream opened. */
    open() {
      this.readyState = 1;
      this.emit("ready");
    }
    /** The connection was lost: the browser tries again by itself. */
    drop() {
      this.readyState = 0;
      this.emit("error");
    }
    /** An answer that isn't an event stream: the browser gives up. */
    refuse() {
      this.readyState = 2;
      this.emit("error");
    }
  }

  async function stream() {
    const { createEventStream } = await loadApi();
    const clock = fakeClock();
    const sources: FakeSource[] = [];
    const log: string[] = [];
    const follow = createEventStream({
      connect: () => {
        const source = new FakeSource();
        sources.push(source);
        return source;
      },
      timers: clock.timers,
      handlers: { ready: (missed) => log.push(missed ? "ready again" : "ready"), lost: () => log.push("lost"), events: {} },
    });
    return { clock, sources, log, follow, last: () => sources[sources.length - 1]! };
  }

  test("a refused stream is opened again, ever less often but never less than every 30 s", async () => {
    const { clock, sources, log, last } = await stream();
    last().open();
    // Lost: the browser reconnects this source itself.
    last().drop();
    expect(clock.waiting()).toBe(0);
    last().open();
    expect(log).toEqual(["ready", "lost", "ready again"]);
    const waits: number[] = [];
    for (let i = 0; i < 8; i++) {
      last().refuse();
      const before = sources.length;
      let waited = 0;
      while (sources.length === before && waited < 60_000) {
        await clock.advance(1000);
        waited += 1000;
      }
      waits.push(waited);
    }
    expect(waits).toEqual([1000, 2000, 4000, 8000, 16_000, 30_000, 30_000, 30_000]);
    // Back: whoever follows it is told events were missed, and the next outage starts over.
    last().open();
    expect(log[log.length - 1]).toBe("ready again");
    last().refuse();
    const before = sources.length;
    await clock.advance(1000);
    expect(sources).toHaveLength(before + 1);
  });

  test("the next try can be made at once, one at a time, and closing ends them", async () => {
    const { clock, sources, last, follow } = await stream();
    last().open();
    follow.retryNow();
    expect(sources, "an open stream is left alone").toHaveLength(1);
    last().refuse();
    follow.retryNow();
    follow.retryNow();
    expect(sources).toHaveLength(2);
    expect(clock.waiting()).toBe(0);
    last().refuse();
    follow.close();
    await clock.advance(60_000);
    expect(sources).toHaveLength(2);
  });
});

test("every mutation says what it writes, so writes to one thing run in order", async ({}, info) => {
  const src = path.join(info.project.testDir, "../src");
  const files = (await readdir(src, { recursive: true })).filter((f) => /\.tsx?$/.test(f));
  const unscoped: string[] = [];
  let mutations = 0;
  for (const file of files) {
    const source = await readFile(path.join(src, file), "utf8");
    for (const { index } of source.matchAll(/\buseMutation\(\{/g)) {
      mutations++;
      // The options' own keys: the text at the first level of braces.
      let depth = 0;
      let own = "";
      for (let i = index + "useMutation(".length; i < source.length; i++) {
        const c = source[i]!;
        if ("({[".includes(c)) depth++;
        else if (")}]".includes(c) && --depth === 0) break;
        else if (depth === 1) own += c;
      }
      if (!/\bscope: scopes\b/.test(own)) unscoped.push(`${file}:${source.slice(0, index).split("\n").length}`);
    }
  }
  expect(mutations, "mutations found in src").toBeGreaterThan(50);
  expect(unscoped, "useMutation without `scope: scopes.…` (src/api/scopes.ts)").toEqual([]);
});

test("a preferences change is sent as what it changed and nothing else", () => {
  const shown = { ...PREFERENCES, audioLanguage: "eng", disclosure: { techDetails: true, cast: true }, libraries: { "1": VIEW, "2": VIEW, "3": VIEW } };
  // The screen writes a whole group of fields and a whole map, with one thing changed in each.
  const picked = {
    ...shown,
    audioLanguage: "fre",
    subtitleLanguage: shown.subtitleLanguage,
    disclosure: { ...shown.disclosure, advanced: true },
    libraries: { ...shown.libraries, "2": { ...VIEW, sort: "rating" as const } },
  };
  expect(preferencesChange(shown, picked)).toStrictEqual({ audioLanguage: "fre", disclosure: { advanced: true }, libraries: { "2": { ...VIEW, sort: "rating" } } });
  // Off, closed and none are values like any other.
  expect(preferencesChange(shown, { ...shown, autoplayNext: false, audioLanguage: null, disclosure: { techDetails: false, cast: true } })).toStrictEqual({
    autoplayNext: false,
    audioLanguage: null,
    disclosure: { techDetails: false },
  });
  // An entry that is gone is said to be: leaving it out would keep it.
  expect(preferencesChange(shown, { ...shown, disclosure: { cast: true }, libraries: { "1": VIEW, "3": VIEW, "4": VIEW } })).toStrictEqual({
    disclosure: { techDetails: null },
    libraries: { "2": null, "4": VIEW },
  });
  // A copy of the same is no change.
  expect(preferencesChange(shown, { ...shown, disclosure: { ...shown.disclosure }, libraries: { ...shown.libraries, "1": { ...VIEW } } })).toStrictEqual({});
});

test("a query key's prefix reaches only what is part of it", () => {
  // How TanStack Query matches a key given to `invalidateQueries`: segment by segment.
  const reaches = (prefix: readonly unknown[], key: readonly unknown[]) => prefix.every((p, i) => JSON.stringify(p) === JSON.stringify(key[i]));
  expect(reaches(keys.items.search("quick"), keys.items.quickSearch("dune"))).toBe(false);
  expect(reaches(keys.settings, keys.settingsAudit)).toBe(false);
  expect(reaches(keys.me, keys.security.totp)).toBe(false);
  expect(reaches(keys.items.children(undefined), keys.items.children(1))).toBe(false);
  // What a prefix is meant to reach: every title (watched marks show everywhere), a plugin's parts.
  expect(reaches(keys.items.all, keys.playlists.detail(3))).toBe(true);
  expect(reaches(keys.items.all, keys.items.nextEpisode(3))).toBe(true);
  expect(reaches(keys.plugins.all, keys.plugins.settings("x"))).toBe(true);
  expect(reaches(keys.plugins.each, keys.plugins.one("x"))).toBe(true);
  expect(reaches(keys.history.all, keys.history.statistics("me", 30))).toBe(true);
});

test.describe("the shell bridge", () => {
  test("optional members of the wrong type are left out, the rest kept", () => {
    const shell = {
      version: 1,
      name: "typed",
      tv: "yes",
      streamToken: true,
      mediaKeys: "on",
      pipHint: 1,
      fullscreen: { active: () => false, toggle: () => {} },
      tabBar: { set: () => {}, onSelect: () => () => {} },
      changeServer() {
        return this.name;
      },
      on: undefined,
    };
    const bridge = resolveBridge(shell);
    expect(bridge?.name).toBe("typed");
    expect(bridge?.tv).toBeUndefined();
    expect(bridge?.mediaKeys).toBeUndefined();
    expect(bridge?.pipHint).toBeUndefined();
    // `subscribe` is missing: the browser's full screen is used instead.
    expect(bridge?.fullscreen).toBeUndefined();
    expect(bridge?.streamToken).toBe(true);
    expect(bridge?.tabBar).toBe(shell.tabBar);
    expect(bridge?.on).toBeUndefined();
    // A member keeps the shell's `this`, however the UI calls it.
    const changeServer = bridge?.changeServer;
    expect(changeServer?.()).toBe("typed");
  });
});
