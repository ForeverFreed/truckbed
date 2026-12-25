import type { components, SettingsView } from "@truckbed/api-client";
import { expect, test, type Locator, type Page, type TestInfo } from "@playwright/test";
import { signIn, signInAs } from "./fixtures";
import { NEEDS_FIXING, openTranscoding, saveBar } from "./settings";
import { idle, opened, settled } from "./wait";

/**
 * Nothing moves under a press (DESIGN.md §6.5): a press that takes the focus from a field reaches
 * what it was aimed at, although what the field shows for it (its error, the save bar's line)
 * moves the page. Each test puts the control where the page will move, and checks afterwards that
 * it did. No setting is saved.
 */

type Point = { x: number; y: number };
const WAYS = ["click", "tap"] as const;

const press = (page: Page, way: (typeof WAYS)[number], at: Point) => (way === "tap" ? page.touchscreen.tap(at.x, at.y) : page.mouse.click(at.x, at.y));
const needsTouch = (way: (typeof WAYS)[number], info: TestInfo) => test.skip(way === "tap" && !info.project.use.hasTouch, "a tap needs a touch screen");

async function boxOf(what: Locator) {
  const box = await what.boundingBox();
  expect(box, "on the page").not.toBeNull();
  return box!;
}

/**
 * Just inside the control's top or bottom edge, where moving it by a line is enough to miss it.
 * Nothing covers it there yet.
 */
async function edge(what: Locator, side: "top" | "bottom"): Promise<Point> {
  const box = await boxOf(what);
  const at = { x: Math.round(box.x + box.width / 2), y: Math.round(side === "top" ? box.y + 4 : box.y + box.height - 4) };
  expect(await what.evaluate((el, { x, y }) => el.contains(document.elementFromPoint(x, y)), at), "the control is what a press there hits").toBe(true);
  return at;
}

const toMiddle = (what: Locator) => what.evaluate((el) => el.scrollIntoView({ block: "center", behavior: "instant" }));

const processor = (page: Page) => page.getByLabel("Conversions at once on the processor");
const card = (page: Page) => page.getByLabel("Conversions at once on the graphics card");
const advanced = (page: Page) => page.getByRole("main").getByRole("button", { name: "Advanced", exact: true });
const error = (page: Page) => page.getByText("Enter 1 or more.");

for (const way of WAYS) {
  test(`a ${way} on the button right above the save bar reaches it, and the bar grows after it`, async ({ page }, info) => {
    needsTouch(way, info);
    // Low enough for the page to scroll, however many rows it has.
    await page.setViewportSize({ width: page.viewportSize()!.width, height: 600 });
    await openTranscoding(page);
    await processor(page).fill("0");
    await expect(saveBar(page)).toBeVisible();
    await idle(page);
    const above = async () => {
      const button = await boxOf(advanced(page));
      return Math.round((await boxOf(saveBar(page))).y - button.y - button.height);
    };
    // From the top of the page, where the bar is stuck to the window.
    await page.evaluate(() => window.scrollTo({ top: 0, behavior: "instant" }));
    await page.evaluate((by) => window.scrollBy({ top: by, behavior: "instant" }), 2 - (await above()));
    expect(await above(), "px between the button and the bar").toBe(2);

    const at = await edge(advanced(page), "bottom");
    await press(page, way, at);
    await expect(advanced(page)).toHaveAttribute("aria-expanded", "true");
    await expect(saveBar(page)).toContainText(NEEDS_FIXING);
    expect((await boxOf(saveBar(page))).y, "the bar's top edge, past where the press was").toBeLessThan(at.y);
  });

  test(`a ${way} on the button right below an invalid field reaches it, and the error shows after it`, async ({ page }, info) => {
    needsTouch(way, info);
    // Without a description the error is a line of its own, which pushes what is below down.
    await page.route("**/api/v1/settings", async (route) => {
      const response = await route.fetch();
      const view = (await response.json()) as SettingsView;
      const { properties } = view.schema as { properties?: Record<string, { properties: Record<string, { description?: string }> }> };
      delete properties!.transcoding!.properties.max_cpu_transcodes!.description;
      return route.fulfill({ response, json: view });
    });
    await openTranscoding(page);
    const reset = page.getByRole("button", { name: "Reset to default: Conversions at once on the graphics card" });
    await card(page).fill("3");
    await processor(page).fill("0");
    await toMiddle(reset);
    const below = async () => (await boxOf(card(page))).y - (await boxOf(processor(page))).y;
    const before = await below();

    await press(page, way, await edge(reset, "top"));
    await expect(card(page)).toHaveValue("4");
    await expect(error(page)).toBeVisible();
    await expect(processor(page)).toHaveAttribute("aria-invalid", "true");
    expect((await below()) - before, "px the error pushed the next field down").toBeGreaterThan(8);
  });

  test(`a ${way} on Save changes isn't lost when the bar grows under it`, async ({ page }, info) => {
    needsTouch(way, info);
    await openTranscoding(page);
    await processor(page).fill("0");
    const save = saveBar(page).getByRole("button", { name: "Save changes" });
    await press(page, way, await edge(save, "bottom"));
    await expect(processor(page)).toBeFocused();
    await expect(processor(page)).toHaveAttribute("aria-invalid", "true");
    await expect(saveBar(page)).toContainText(NEEDS_FIXING);
  });

  test(`a ${way} beside an empty name reaches the dialog's button, when the error shows and when it goes`, async ({ page }, info) => {
    needsTouch(way, info);
    await signInAs(page, `press-name-${way}-${info.project.name}-${info.repeatEachIndex}`);
    await page.goto("/playlists");
    const open = page.getByRole("main").getByRole("button", { name: "New playlist" }).first();
    const dialog = page.getByRole("dialog", { name: "New playlist" });
    const name = dialog.getByLabel("Name");
    // A dialog grows from its middle, a phone's sheet from the screen's bottom edge: Cancel or Close moves.
    const sheet = page.viewportSize()!.width < 600;
    const button = dialog.getByRole("button", { name: sheet ? "Close" : "Cancel" });
    const required = dialog.getByText("Enter a name.");

    await open.click();
    await opened(dialog);
    const small = await boxOf(dialog);
    await press(page, way, await edge(button, sheet ? "bottom" : "top"));
    await expect(dialog).toHaveCount(0);

    await open.click();
    await opened(dialog);
    await name.press("Tab");
    await expect(required).toBeVisible();
    expect((await boxOf(dialog)).height - small.height, "px the error makes the dialog taller").toBeGreaterThan(16);
    await name.fill("Rainy days");
    await press(page, way, await edge(button, sheet ? "top" : "bottom"));
    await expect(dialog).toHaveCount(0);
  });
}

test("the error waits for the release, also of a press that ends somewhere else", async ({ page }) => {
  await openTranscoding(page);
  await processor(page).fill("0");
  await toMiddle(advanced(page));
  const from = await edge(advanced(page), "top");
  await page.mouse.move(from.x, from.y);
  await page.mouse.down();
  await expect(advanced(page)).toBeFocused();
  await idle(page);
  expect(await error(page).count(), "errors while the button is held").toBe(0);
  await page.mouse.move(from.x, from.y - 120, { steps: 4 });
  await idle(page);
  expect(await error(page).count(), "errors while it is dragged away").toBe(0);
  await page.mouse.up();
  await expect(error(page)).toBeVisible();
  await expect(advanced(page)).toHaveAttribute("aria-expanded", "false");
});

test("the error waits for a tap's mouse events, also when they come a frame after the finger", async ({ page }, info) => {
  needsTouch("tap", info);
  await openTranscoding(page);
  await processor(page).fill("0");
  await toMiddle(advanced(page));
  // On a busy device the browser draws between the finger's events and the mouse events: here it always does.
  await page.evaluate(() => {
    const due = new Map<number, FrameRequestCallback>();
    const request = window.requestAnimationFrame.bind(window);
    const cancel = window.cancelAnimationFrame.bind(window);
    window.requestAnimationFrame = (run) => {
      const id = request((at) => {
        if (due.delete(id)) run(at);
      });
      due.set(id, run);
      return id;
    };
    window.cancelAnimationFrame = (id) => {
      due.delete(id);
      cancel(id);
    };
    window.addEventListener("touchend", () => {
      for (const [id, run] of [...due]) if (due.delete(id)) run(performance.now());
    });
    window.addEventListener("mouseup", () => document.body.setAttribute("data-errors-at-release", String(document.querySelectorAll("[aria-invalid=true]").length)), true);
  });
  await press(page, "tap", await edge(advanced(page), "top"));
  await expect(advanced(page)).toHaveAttribute("aria-expanded", "true");
  await expect(error(page)).toBeVisible();
  await expect(page.locator("body"), "errors when the mouse went up").toHaveAttribute("data-errors-at-release", "0");
});

test("the error waits for a press that opens a list, which has no mouse events", async ({ page }) => {
  await openTranscoding(page);
  await processor(page).fill("0");
  const select = page.getByRole("combobox", { name: "Graphics card", exact: true });
  await toMiddle(select);
  const at = await edge(select, "top");
  await page.mouse.move(at.x, at.y);
  await page.mouse.down();
  await expect(page.getByRole("listbox")).toBeVisible();
  await expect(processor(page)).not.toBeFocused();
  await idle(page);
  expect(await error(page).count(), "errors while the button is held").toBe(0);
  await page.mouse.up();
  await expect(error(page)).toBeVisible();
  await expect(page.getByRole("listbox")).toBeVisible();
  await page.keyboard.press("Escape");
});

test("a press the browser takes over, or whose release it keeps to itself, still ends", async ({ page }) => {
  await openTranscoding(page);
  const learnMore = page.getByRole("link", { name: "Learn more about Conversions at once on the processor" });
  // A link that is pressed and moved is dragged: the page gets no release.
  await processor(page).fill("0");
  await toMiddle(learnMore);
  const link = await edge(learnMore, "top");
  await page.mouse.move(link.x, link.y);
  await page.mouse.down();
  await expect(learnMore).toBeFocused();
  await idle(page);
  expect(await error(page).count(), "errors while the link is held").toBe(0);
  await page.mouse.move(link.x + 40, link.y + 40, { steps: 6 });
  await expect(error(page)).toBeVisible();
  await page.mouse.up();

  // A menu of the system's swallows the release: the pointer comes back with no button down.
  await processor(page).fill("-1");
  await expect(error(page)).toHaveCount(0);
  await toMiddle(advanced(page));
  const cdp = await page.context().newCDPSession(page);
  const at = await edge(advanced(page), "top");
  await cdp.send("Input.dispatchMouseEvent", { type: "mousePressed", ...at, button: "right", buttons: 2, clickCount: 1 });
  await expect(processor(page)).not.toBeFocused();
  await idle(page);
  expect(await error(page).count(), "errors before the pointer is back").toBe(0);
  await cdp.send("Input.dispatchMouseEvent", { type: "mouseMoved", x: at.x + 5, y: at.y + 5, button: "none", buttons: 0 });
  await expect(error(page)).toBeVisible();
  await cdp.detach();
});

test("leaving by keys shows the error at once", async ({ page }, info) => {
  await openTranscoding(page);
  // A remote leaves with its arrows.
  const tab = { key: "Tab", value: "0" };
  for (const { key, value } of info.project.name === "tv" ? [tab, { key: "ArrowDown", value: "-1" }] : [tab]) {
    await processor(page).fill(value);
    expect(await error(page).count(), "errors while typing").toBe(0);
    await page.keyboard.press(key);
    expect(await error(page).count(), `errors right after ${key}`).toBe(1);
    await expect(processor(page)).not.toBeFocused();
    await expect(saveBar(page)).toContainText(NEEDS_FIXING);
  }
});

test("what the press does comes before the check: Discard leaves no error", async ({ page }) => {
  await openTranscoding(page);
  const before = await processor(page).inputValue();
  await processor(page).fill("0");
  await saveBar(page).getByRole("button", { name: "Discard" }).click();
  await expect(processor(page)).toHaveValue(before);
  await idle(page);
  expect(await error(page).count()).toBe(0);
  await expect(saveBar(page)).toHaveCount(0);
});

type Report = components["schemas"]["MetricsReport"];
const GB = 1024 ** 3;
const DAY_MS = 86_400_000;

test("a click below a graph reaches what it was aimed at when the graph's readout shrinks", async ({ page }, info) => {
  test.skip(info.project.name !== "xs", "a point's readout only takes a line of its own at a phone's width");
  // The narrowest phone, where that is so for the graph right above the settings.
  await page.setViewportSize({ width: 320, height: page.viewportSize()!.height });
  await signIn(page);
  const to = Date.UTC(2026, 11, 28, 12, 48);
  const from = to - 30 * DAY_MS;
  const point = { cpu: 50, memoryUsed: 2 * GB, memoryTotal: 8 * GB, gpuBusy: null, gpuMemoryUsed: null, gpuMemoryTotal: null, received: 111_100_000, sent: 1000 };
  const report: Report = {
    range: "month",
    from,
    to,
    stepSeconds: 7200,
    enabled: true,
    sampleSeconds: 10,
    retentionDays: 30,
    sources: { cpu: true, memory: true, memoryLimit: true, gpu: null, gpuUnavailable: "noCard" },
    points: Array.from({ length: 31 }, (_, i) => ({ at: from + i * DAY_MS, ...point })),
  };
  await page.route("**/api/v1/system/metrics*", (route) => route.fulfill({ json: report }));
  await page.goto("/admin/metrics?range=month");
  const graph = page.getByRole("slider", { name: "Data received" });
  await expect(graph).toBeVisible();
  await settled(page);
  const figure = page.getByRole("figure").filter({ has: graph });
  const { height } = await boxOf(figure);
  const record = page.getByRole("switch", { name: "Record system metrics" });
  const was = await record.getAttribute("aria-checked");
  await graph.focus();
  await page.keyboard.press("ArrowLeft");
  await expect.poll(async () => (await boxOf(figure)).height - height).toBeGreaterThan(16);
  // Both on screen, the readout too: the browser makes up for what changes above the window.
  await figure.evaluate((el) => el.scrollIntoView({ block: "start", behavior: "instant" }));

  await press(page, "click", await edge(record, "bottom"));
  await expect(record).toHaveAttribute("aria-checked", was === "true" ? "false" : "true");
  await expect.poll(async () => (await boxOf(figure)).height, "the readout is back to one line").toBe(height);
  await saveBar(page).getByRole("button", { name: "Discard" }).click();
});
