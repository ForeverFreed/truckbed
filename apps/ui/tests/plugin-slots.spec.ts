import { expect, test } from "@playwright/test";
import { clip, MAX_ITEMS, parseActionAnswer, parseItem, parseMessage, parseResults, slotImageSrc } from "../src/lib/pluginSlot";

/**
 * A plugin's `search_results` slot (docs/plugins.md, Slots): reading its untrusted answer.
 */

// ---- the validator and the picture rule (pure logic, one tier) ------------------------------

test.describe("reading a slot's answer", () => {
  // Playwright requires a destructuring pattern for the (unused) fixtures argument.
  // eslint-disable-next-line no-empty-pattern
  test.beforeEach(({}, info) => test.skip(info.project.name !== "lg", "pure logic, tier-independent"));

  test("results: shape, dropped items, caps and lengths", () => {
    expect(parseResults(undefined)).toBeNull();
    expect(parseResults([])).toBeNull();
    expect(parseResults({ items: "no" })).toBeNull();
    expect(parseResults({ items: [] })).toEqual([]);
    const items = parseResults({ items: [{ id: "1", title: " Dune ", extra: 1 }, { id: 2, title: "x" }, { id: "3" }, { id: "1", title: "again" }] });
    expect(items).toEqual([{ id: "1", title: "Dune", subtitle: null, image: null, status: null, actions: [] }]);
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

  test("action answers and messages", () => {
    expect(parseActionAnswer(undefined)).toEqual({ message: null, item: null });
    expect(parseActionAnswer({ message: "m".repeat(400), item: { id: "1", title: "t" } })).toEqual({
      message: `${"m".repeat(299)}…`,
      item: { id: "1", title: "t", subtitle: null, image: null, status: null, actions: [] },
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
