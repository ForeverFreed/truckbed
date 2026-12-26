import { expect } from "@playwright/test";
import { clip, MAX_ITEMS, parseActionAnswer, parseItem, parseMessage, parseResults, slotImageSrc } from "../src/lib/pluginSlot";
import { test } from "./test";

/**
 * Reading a plugin slot's untrusted answer (docs/plugins.md Slots): the validator and the
 * picture rule. Pure logic, no page, so it runs once, in the `logic` project
 * (playwright.config.ts); plugin-slots.spec.ts draws the slots on the Search page.
 */

test.describe("reading a slot's answer", () => {
  test("results: shape, dropped items, caps and lengths", () => {
    expect(parseResults(undefined)).toBeNull();
    expect(parseResults([])).toBeNull();
    expect(parseResults({ items: "no" })).toBeNull();
    expect(parseResults({ items: [] })).toEqual([]);
    const items = parseResults({ items: [{ id: "1", title: " Dune ", extra: 1 }, { id: 2, title: "x" }, { id: "3" }, { id: "1", title: "again" }] });
    expect(items).toEqual([{ id: "1", title: "Dune", subtitle: null, image: null, status: null, actions: [], match: null }]);
    expect(parseResults({ items: Array.from({ length: 80 }, (_, i) => ({ id: `${i}`, title: "t" })) })).toHaveLength(MAX_ITEMS);
  });

  test("items: optional fields, actions and lengths", () => {
    expect(parseItem({ id: "a".repeat(200), title: "ok" })?.id).toHaveLength(200);
    expect(parseItem({ id: "a".repeat(201), title: "ok" })).toBeNull();
    expect(parseItem({ id: "", title: "ok" })).toBeNull();
    expect(parseItem({ id: "1", title: "\u0000\n " })).toBeNull();
    const item = parseItem({
      id: "1",
      title: "x".repeat(250),
      subtitle: 7,
      status: "s".repeat(50),
      image: { url: "/a" },
      actions: [{ id: "a", label: "A" }, { id: "a", label: "Again" }, { label: "no id" }, { id: "b", label: "l".repeat(60) }, { id: "c", label: "C" }, { id: "d", label: "D" }],
    });
    expect(item?.title).toBe(`${"x".repeat(199)}…`);
    expect(item?.subtitle).toBeNull();
    expect(item?.status).toBe(`${"s".repeat(39)}…`);
    expect(item?.image).toBeNull();
    expect(item?.actions).toEqual([
      { id: "a", label: "A" },
      { id: "b", label: `${"l".repeat(39)}…` },
      { id: "c", label: "C" },
    ]);
    expect(parseItem({ id: "1", title: "a\u0007b\nc" })?.title).toBe("a b c");
    expect(clip("😀".repeat(5), 3)).toBe("😀😀…");
  });

  test("match: which title an item is, malformed ones ignored and the item kept", () => {
    const item = (match: unknown) => parseItem({ id: "1", title: "Dune", match });
    expect(item({ kind: "movie", ids: { tmdb: "438631", imdb: "tt1160419" } })?.match).toEqual({ kind: "movie", ids: { tmdb: "438631", imdb: "tt1160419" } });
    expect(item({ kind: "series", ids: { tvdb: "121361" }, extra: 1 })?.match).toEqual({ kind: "series", ids: { tvdb: "121361" } });
    expect(parseItem({ id: "1", title: "Dune" })?.match).toBeNull();
    // Malformed: the item stays, without a match.
    for (const bad of [
      null,
      "movie",
      [],
      { ids: { tmdb: "1" } },
      { kind: "episode", ids: { tmdb: "1" } },
      { kind: "Movie", ids: { tmdb: "1" } },
      { kind: "movie" },
      { kind: "movie", ids: [] },
      { kind: "movie", ids: ["tmdb", "1"] },
      { kind: "movie", ids: {} },
      { kind: "movie", ids: { tmdb: 438631 } },
      { kind: "movie", ids: { tmdb: "" } },
      { kind: "movie", ids: { TMDB: "1" } },
      { kind: "movie", ids: { "": "1" } },
      { kind: "movie", ids: { "tm-db": "1" } },
      { kind: "movie", ids: { ["a".repeat(33)]: "1" } },
      { kind: "movie", ids: { tmdb: "1".repeat(65) } },
    ]) {
      expect(item(bad), JSON.stringify(bad)).toEqual({ id: "1", title: "Dune", subtitle: null, image: null, status: null, actions: [], match: null });
    }
    // Ids the server would refuse are left out, the rest kept; lengths in characters.
    expect(item({ kind: "movie", ids: { tmdb: "1", Bad: "2", imdb: 3, tvdb: "4", ["p".repeat(32)]: "😀".repeat(64) } })?.match).toEqual({
      kind: "movie",
      ids: { tmdb: "1", tvdb: "4", ["p".repeat(32)]: "😀".repeat(64) },
    });
    // Only the first 8 entries are read.
    const many = Object.fromEntries(Array.from({ length: 12 }, (_, i) => [`p${i}`, `${i}`]));
    expect(Object.keys(item({ kind: "movie", ids: many })?.match?.ids ?? {})).toEqual(["p0", "p1", "p2", "p3", "p4", "p5", "p6", "p7"]);
    const late = Object.fromEntries([...Array.from({ length: 8 }, (_, i) => [`P${i}`, "x"]), ["tmdb", "1"]]);
    expect(item({ kind: "movie", ids: late })?.match).toBeNull();
    // A `__proto__` key from JSON is an id like any other, not the object's prototype.
    const proto = parseResults(JSON.parse('{"items":[{"id":"1","title":"t","match":{"kind":"movie","ids":{"__proto__":"x","tmdb":"1"}}}]}'));
    expect(JSON.stringify(proto?.[0]?.match)).toBe('{"kind":"movie","ids":{"__proto__":"x","tmdb":"1"}}');
    // A replacement item is read the same way.
    expect(parseActionAnswer({ item: { id: "1", title: "t", match: { kind: "series", ids: { tmdb: "1" } } } }).item?.match).toEqual({ kind: "series", ids: { tmdb: "1" } });
  });

  test("action answers and messages", () => {
    expect(parseActionAnswer(undefined)).toEqual({ message: null, item: null });
    expect(parseActionAnswer({ message: "m".repeat(400), item: { id: "1", title: "t" } })).toEqual({
      message: `${"m".repeat(299)}…`,
      item: { id: "1", title: "t", subtitle: null, image: null, status: null, actions: [], match: null },
    });
    expect(parseActionAnswer({ item: { title: "no id" } }).item).toBeNull();
    expect(parseMessage({ message: 5 })).toBeNull();
    expect(parseMessage("plain")).toBeNull();
  });

  test("pictures: the plugin's own routes or its approved hosts only", () => {
    const hosts = ["img.allowed.test"];
    const src = (image: string, h: string[] = hosts) => slotImageSrc("seerr", image, h);
    expect(src("/files/poster.png")).toBe("/api/v1/plugins/seerr/http/files/poster.png");
    expect(src("/files/poster.png?w=3")).toBe("/api/v1/plugins/seerr/http/files/poster.png?w=3");
    expect(src("https://img.allowed.test/a.png")).toBe("https://img.allowed.test/a.png");
    expect(src("https://IMG.ALLOWED.test/a.png")).toBe("https://img.allowed.test/a.png");
    expect(src("https://img.allowed.test:8443/a.png")).toBe("https://img.allowed.test:8443/a.png");
    expect(src("https://anything.test/a.png", ["*"])).toBe("https://anything.test/a.png");
    for (const bad of [
      "",
      "files/poster.png",
      "//evil.test/a.png",
      "/files//a.png",
      "/files/../x",
      "/files/./x",
      "/files/%2e%2e/x",
      "/files/%2E%2E/x",
      "/files/a%2fb",
      "/files/a%5Cb",
      "/files\\a",
      "\\\\evil.test\\a",
      "/files/a b.png",
      "https://evil.test/a.png",
      "https://img.allowed.test.evil.test/a.png",
      "https://user:pw@img.allowed.test/a.png",
      "http://img.allowed.test/a.png",
      "javascript:alert(1)",
      "data:image/png;base64,AAAA",
      "blob:https://img.allowed.test/1",
    ]) {
      expect(src(bad), bad).toBeNull();
    }
    expect(slotImageSrc("seerr", null, hosts)).toBeNull();
    expect(slotImageSrc("a b", "/x.png", hosts)).toBe("/api/v1/plugins/a%20b/http/x.png");
  });
});
