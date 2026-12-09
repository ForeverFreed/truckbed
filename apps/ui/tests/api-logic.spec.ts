import { expect, test } from "@playwright/test";
import { createReachability } from "../src/api/reachability";
import { keyedDebounce } from "../src/lib/debounce";
import type { Timers } from "../src/lib/timers";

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
