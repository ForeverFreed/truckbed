import { expect, type Locator, type Page } from "@playwright/test";
import { fakeLog, installDirectShell, leavePlayer } from "./fakePlayer";
import { openPlayer, showControls, signIn, signInAs } from "./fixtures";
import { drawn, expectContrast, MARK, paint, themed, token, type Rgb } from "./look";
import { test } from "./test";
import { opened, settled } from "./wait";

/**
 * The two contrast modes a device can ask for (DESIGN.md §13). More contrast: edges and secondary
 * text are as strong as the main text, and a card or panel set apart by its tone has a line
 * around it. Forced colors (Windows' contrast themes): fills and shadows are gone, so whatever
 * only they drew has an edge or a fill in the system's colors.
 */

/** A system color as it is now. */
const system = (page: Page, name: "Canvas" | "CanvasText" | "Highlight" | "HighlightText"): Promise<Rgb> =>
  page.evaluate((color) => {
    const probe = document.createElement("i");
    probe.style.color = color;
    document.body.append(probe);
    const [r, g, b] = getComputedStyle(probe).color.match(/[\d.]+/g)!.map(Number);
    probe.remove();
    return [r!, g!, b!] as [number, number, number];
  }, name);

async function sample(page: Page, title: string, kind: string): Promise<number> {
  const found = (await (await page.request.get(`/api/v1/search?q=${encodeURIComponent(title)}&limit=20`)).json()) as { id: number; title: string; kind: string }[];
  const item = found.find((i) => i.title === title && i.kind === kind);
  expect(item, `sample ${kind} ${title} (dev/scripts/gen-media.sh)`).toBeTruthy();
  return item!.id;
}

const libraryPath = async (page: Page, name: string) =>
  `/library/${((await (await page.request.get("/api/v1/libraries")).json()) as { id: number; name: string }[]).find((l) => l.name === name)!.id}`;

/** `what` has a line on every side, in `color`. */
async function expectLine(what: Locator, color: Rgb, name: string) {
  const { edges } = await paint(what);
  for (const edge of edges) expect(edge, `${name}: a line around it`).toMatchObject({ drawn: true, color });
}

test("more contrast: edges, secondary text and panels stand out in every theme", async ({ page }, info) => {
  await signIn(page);
  await page.emulateMedia({ contrast: "more" });
  const inEachTheme = await themed(page);
  await page.goto("/admin/transcoding");
  const field = page.getByLabel("Conversions at once on the processor");
  await expect(field).toBeVisible();
  await settled(page);
  const card = page.locator("[id='setting-transcoding.max_cpu_transcodes']");
  await inEachTheme(async (theme) => {
    const text = await token(page, "--text-1");
    await expectLine(field, text, `a field in ${theme}`);
    await expectLine(card, text, `a setting's panel in ${theme}`);
    expect((await paint(card.getByText(/^Default/))).color, `secondary text in ${theme}`).toEqual(text);
    // Every page's name is as strong as the current one's in the settings' list.
    const here = page.getByRole("link", { name: "Transcoding", exact: true });
    if (info.project.name !== "xs") expect((await paint(here)).shadow, `the current page's edge in ${theme}`).toContain(`rgb(${text.join(", ")})`);
  });

  // A custom theme's colors are set on <html> itself: they give way too.
  await page.evaluate(() => {
    document.documentElement.style.setProperty("--text-1", "#fafafa");
    document.documentElement.style.setProperty("--text-2", "#888888");
  });
  await drawn(page);
  expect((await paint(card.getByText(/^Default/))).color, "secondary text in a custom theme").toEqual([250, 250, 250]);

  // Floating layers have the line as well.
  await page.getByRole("main").getByRole("combobox").first().click();
  await expect(page.getByRole("listbox")).toBeVisible();
  await expectLine(page.getByRole("listbox"), [250, 250, 250], "an open select");
});

test("the profile picture's initial can be read under the pointer in both modes", async ({ page }, info) => {
  test.skip(info.project.name === "xs", "phones have no profile button");
  await signIn(page);
  await page.goto("/libraries");
  const button = page.getByRole("button", { name: /^Account:/ });
  await expect(button).toBeVisible();
  for (const mode of [{ contrast: "more" }, { contrast: "no-preference", forcedColors: "active" }] as const) {
    await page.emulateMedia(mode);
    await button.hover();
    await drawn(page);
    const at = await paint(button.locator("span"));
    expectContrast(at.color, at.fill, 4.5, `with ${JSON.stringify(mode)}`);
    await page.mouse.move(0, 0);
  }
});

test("a theme copied in the configurator has its own colors, whatever the mode", async ({ page }) => {
  await signIn(page);
  for (const mode of [{ contrast: "more" }, { contrast: "no-preference", forcedColors: "active" }] as const) {
    await page.emulateMedia(mode);
    await page.goto("/admin/appearance/new");
    await expect(page.getByLabel("Name", { exact: true })).toBeVisible();
    await expect(page.locator('[data-color="text2"]')).toHaveValue("#a1a4aa");
    await expect(page.locator('[data-color="accent"]')).toHaveValue("#d40000");
  }
});

test("forced colors: switches, radios, fields and panels on a settings page", async ({ page }, info) => {
  await signInAs(page, `look-forced-${info.project.name}`);
  await page.emulateMedia({ forcedColors: "active" });
  await page.goto("/settings/display");
  await expect(page.getByText("TV layout")).toBeVisible();
  await settled(page);
  const main = page.getByRole("main");
  const [canvas, text, highlight] = [await system(page, "Canvas"), await system(page, "CanvasText"), await system(page, "Highlight")];

  const off = main.getByRole("switch", { checked: false }).first();
  await expectLine(off, text, "an off switch");
  expectContrast((await paint(off.locator("span"))).fill, canvas, MARK, "an off switch's thumb");
  const on = main.getByRole("switch", { checked: true }).first();
  const track = await paint(on);
  expect(track.fill, "an on switch's track").toEqual(highlight);
  expectContrast((await paint(on.locator("span"))).fill, track.fill, MARK, "an on switch's thumb");

  const picked = main.getByRole("radio", { checked: true }).first();
  expectContrast((await paint(picked.locator("span"))).fill, canvas, MARK, "a picked radio's dot");

  if (info.project.name !== "xs") {
    const here = page.getByRole("link", { name: "Display", exact: true });
    const current = await paint(here);
    expect(current.fill, "the page shown, in the settings' list").toEqual(highlight);
    expectContrast(current.color, current.fill, 4.5, "its name");
  }
});

test("forced colors: the player's sliders and the marks of what is on", async ({ page }, info) => {
  await signIn(page);
  const movie = await sample(page, "Subtitle Test", "movie");
  await signInAs(page, `look-forced-player-${info.project.name}-${info.repeatEachIndex}`);
  await page.emulateMedia({ forcedColors: "active" });
  await installDirectShell(page);
  await openPlayer(page, movie, { orResume: true });
  await expect.poll(async () => (await fakeLog(page)).loads.length).toBe(1);
  await showControls(page);
  await page.getByRole("button", { name: "Pause", exact: true }).click();
  await page.keyboard.press("5");
  await expect(page.getByText("0:30 / 1:00")).toBeVisible();
  const [canvas, text, highlight] = [await system(page, "Canvas"), await system(page, "CanvasText"), await system(page, "Highlight")];
  for (const name of info.project.name === "xs" ? ["Seek"] : ["Seek", "Volume"]) {
    const thumb = page.getByRole("slider", { name });
    const track = thumb.locator("xpath=ancestor::*[@data-orientation][last()]/*[1]");
    const line = (await paint(track)).outline;
    expect(line, `${name}: an edge around the track`).toMatchObject({ drawn: true, color: text });
    const range = await paint(track.locator("[data-orientation]"));
    expect(range.fill, `${name}: how far it is`).toEqual(highlight);
    expect(range.width, `${name}: how far it is`).toBeGreaterThan(0);
    expectContrast((await paint(thumb)).fill, canvas, MARK, `${name}: the thumb`);
  }
  const details = page.getByRole("button", { name: "Playback information" });
  await details.click();
  const bar = await paint(details, "::after");
  expect(bar.exists, "a bar under a button that is on").toBe(true);
  expectContrast(bar.fill, canvas, MARK, "the bar");
  await expectLine(page.getByRole("complementary", { name: "Playback information" }), text, "the panel");
  // The scrim is a gradient, which forced colors drop: the controls and the top bar have a ground of their own.
  for (const inside of [page.getByRole("slider", { name: "Seek" }), page.getByRole("heading", { level: 1 })]) {
    const ground = await inside.evaluate((el) => {
      const root = el.closest("[data-nav-manual]")!;
      for (let e = el.parentElement!; e !== root; e = e.parentElement!) if (getComputedStyle(e).backgroundColor !== "rgba(0, 0, 0, 0)") return getComputedStyle(e).backgroundColor;
      return "the picture";
    });
    expect(ground, "behind the controls and the title").toBe(`rgb(${canvas.join(", ")})`);
  }
  await leavePlayer(page);
});

test("forced colors: progress, the season tab, Watched and the phone's tab", async ({ page }, info) => {
  await signIn(page);
  const [movie, series] = [await sample(page, "Test Pattern One", "movie"), await sample(page, "Test Pattern Show", "series")];
  await signInAs(page, `look-forced-item-${info.project.name}`);
  const started = await page.request.post(`/api/v1/items/${movie}/progress`, { data: { positionMs: 600_000, durationMs: 3_600_000, state: "paused" } });
  expect(started.ok(), "a started title").toBe(true);
  await page.emulateMedia({ forcedColors: "active" });
  await page.goto(`/item/${movie}`);
  const played = page.getByRole("main").getByRole("progressbar").first();
  await expect(played).toBeVisible();
  await settled(page);
  const [canvas, text, highlight] = [await system(page, "Canvas"), await system(page, "CanvasText"), await system(page, "Highlight")];
  expect((await paint(played)).outline, "an edge around a progress bar").toMatchObject({ drawn: true, color: text });
  expect((await paint(played.locator("span"))).fill, "how much has been played").toEqual(highlight);

  await page.goto(`/item/${series}`);
  const tab = page.getByRole("tab", { selected: true });
  await expect(tab).toBeVisible();
  await settled(page);
  const under = await paint(tab, "::after");
  expect(under.exists && under.filled, "a bar under the active tab").toBe(true);
  expectContrast(under.fill, canvas, MARK, "the active tab's bar");

  const watched = page.getByRole("main").getByRole("button", { name: /^Mark (un)?watched$/ });
  if ((await watched.getAttribute("aria-pressed")) === "false") await watched.click();
  await expect(watched).toHaveAttribute("aria-pressed", "true");
  await page.mouse.move(0, 0);
  await drawn(page);
  const on = await paint(watched);
  expectContrast(on.fill, canvas, MARK, "Watched, on");
  expectContrast(on.color, on.fill, MARK, "its icon");

  if (info.project.name === "xs") {
    await page.goto("/libraries");
    const bar = await paint(page.getByRole("navigation", { name: "Main" }).getByRole("link", { name: "Libraries" }), "::before");
    expect(bar.exists, "a bar over the phone's current tab").toBe(true);
    expectContrast(bar.fill, canvas, MARK, "the phone's current tab");
  }
});

test("forced colors: what is highlighted or selected", async ({ page }, info) => {
  await signInAs(page, `look-forced-select-${info.project.name}`);
  await page.emulateMedia({ forcedColors: "active" });
  const path = await libraryPath(page, "Movies");
  await page.goto(`${path}?view=grid`);
  const cards = page.locator("main a[href^='/item/'][aria-keyshortcuts]");
  await expect(cards.nth(1)).toBeVisible();
  await settled(page);
  const [text, highlight] = [await system(page, "CanvasText"), await system(page, "Highlight")];
  await cards.first().focus();
  await page.keyboard.press("x");
  await expect(page.getByRole("region", { name: "Selection" })).toContainText("1 selected");
  await expectLine(page.getByRole("region", { name: "Selection" }), text, "the selection's bar");
  const art = await cards.first().locator("xpath=..").elementHandle();
  const ring = await art!.evaluate((el) => {
    const css = getComputedStyle(el);
    return `${css.outlineStyle} ${css.outlineWidth} ${css.outlineColor}`;
  });
  expect(ring, "a selected card's ring").toBe(`solid 3px rgb(${highlight.join(", ")})`);
  await page.keyboard.press("Escape");

  await page.goto(`${path}?view=list`);
  const row = page.getByRole("row").nth(1);
  await expect(row).toBeVisible();
  await settled(page);
  await row.focus();
  await page.keyboard.press("x");
  await expect(row).toHaveAttribute("aria-selected", "true");
  const edge = await paint(row, "::before");
  expect(edge.exists, "a mark on a selected row").toBe(true);
  expect(edge.fill, "a selected row's mark").toEqual(highlight);
  expect(edge.width).toBeGreaterThanOrEqual(3);
  await page.keyboard.press("Escape");

  await page.goto("/libraries");
  await expect(page.locator("main a[href^='/library/']").first()).toBeVisible();
  await page.keyboard.press("Control+k");
  const palette = page.getByRole("dialog", { name: "Command palette" });
  await opened(palette);
  await expectLine(palette, text, "the palette");
  const active = await paint(palette.getByRole("option", { selected: true }));
  expect(active.outline, "the highlighted option").toMatchObject({ drawn: true, color: highlight });
});
