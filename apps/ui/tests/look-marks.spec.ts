import { expect, type Locator, type Page } from "@playwright/test";
import { fakeLog, installDirectShell, leavePlayer } from "./fakePlayer";
import { openPlayer, showControls, signIn, signInAs } from "./fixtures";
import { contrast, drawn, expectContrast, MARK, paint, themed, token, type Rgb } from "./look";
import { test } from "./test";
import { settled } from "./wait";

/**
 * Marks that say what is on or current with more than a color (DESIGN.md §4.1): an icon button
 * that is on, on a page and over the picture, and the phone's current tab, in every theme.
 * Watched marks belong to accounts of the tests' own.
 */

/** Title and kind of a sample to its id. */
async function sample(page: Page, title: string, kind: string): Promise<number> {
  const found = (await (await page.request.get(`/api/v1/search?q=${encodeURIComponent(title)}&limit=20`)).json()) as { id: number; title: string; kind: string }[];
  const item = found.find((i) => i.title === title && i.kind === kind);
  expect(item, `sample ${kind} ${title} (dev/scripts/gen-media.sh)`).toBeTruthy();
  return item!.id;
}

/** On a page, the button that is on is filled in the text color and its icon is the page's color; the one that is off isn't. */
async function expectFilled(on: Locator, off: Locator, what: string) {
  const [lit, plain] = [await paint(on), await paint(off)];
  expect(lit.filled, `${what}: the button that is on has a fill`).toBe(true);
  expectContrast(lit.fill, lit.ground, MARK, `${what}: its fill against the page`);
  expectContrast(lit.fill, plain.fill, MARK, `${what}: its fill against a button that is off`);
  expectContrast(lit.color, lit.fill, MARK, `${what}: its icon on the fill`);
}

/** A button that is on still shows the pointer over it, and focus. */
async function expectAnswers(page: Page, on: Locator, what: string) {
  await page.mouse.move(0, 0);
  await drawn(page);
  const rest = await paint(on);
  await on.hover();
  await drawn(page);
  const under = await paint(on);
  expect(contrast(under.fill, rest.fill), `${what}: the pointer changes it`).toBeGreaterThan(1.1);
  expectContrast(under.color, under.fill, MARK, `${what}: its icon under the pointer`);
  await page.mouse.move(0, 0);
  await page.keyboard.press("Shift");
  await on.focus();
  await drawn(page);
  const focused = await paint(on);
  expect(focused.outline, `${what}: the focus ring`).toMatchObject({ drawn: true, width: 2 });
  expectContrast(focused.outline.color, focused.ground, MARK, `${what}: the focus ring against the page`);
  expect(focused.fill, `${what}: focused, still on`).toEqual(rest.fill);
}

test("Watched on a details page and on an episode's row is filled when it is on", async ({ page }, info) => {
  await signIn(page);
  const [movie, series] = [await sample(page, "Test Pattern One", "movie"), await sample(page, "Test Pattern Show", "series")];
  await signInAs(page, `look-watched-${info.project.name}`);
  const inEachTheme = await themed(page);
  const mark = async (id: number, on: boolean) => {
    const res = on ? await page.request.post(`/api/v1/items/${id}/played`) : await page.request.delete(`/api/v1/items/${id}/played`);
    expect(res.ok(), `mark ${id}`).toBe(true);
  };
  await mark(movie, false);
  await page.goto(`/item/${movie}`);
  const watched = page.getByRole("main").getByRole("button", { name: /^Mark (un)?watched$/ });
  await expect(watched).toHaveAttribute("aria-pressed", "false");
  await settled(page);
  const off: Record<string, Rgb> = {};
  await inEachTheme(async (theme) => void (off[theme] = (await paint(watched)).fill));
  await watched.click();
  await expect(watched).toHaveAttribute("aria-pressed", "true");
  await page.mouse.move(0, 0);
  await inEachTheme(async (theme) => {
    const on = await paint(watched);
    expectContrast(on.fill, off[theme]!, MARK, `details page in ${theme}: on against off`);
    await expectFilled(watched, page.getByRole("main").getByRole("button", { name: "More actions" }).first(), `details page in ${theme}`);
  });
  await expectAnswers(page, watched, "Watched");

  const seasons = (await (await page.request.get(`/api/v1/items/${series}/children`)).json()) as { id: number }[];
  const episodes = (await (await page.request.get(`/api/v1/items/${seasons[0]!.id}/children`)).json()) as { id: number }[];
  await mark(episodes[0]!.id, true);
  await mark(episodes[1]!.id, false);
  await page.goto(`/item/${series}?season=${seasons[0]!.id}`);
  const rows = page.getByRole("tabpanel").getByRole("listitem");
  const [on, plain] = [rows.nth(0).getByRole("button", { name: /^Mark .*watched/ }), rows.nth(1).getByRole("button", { name: /^Mark .*watched/ })];
  await expect(on).toHaveAttribute("aria-pressed", "true");
  await expect(plain).toHaveAttribute("aria-pressed", "false");
  await settled(page);
  await inEachTheme((theme) => expectFilled(on, plain, `episode row in ${theme}`));
  await expectAnswers(page, on, "an episode's Watched");
});

test("the grid and list buttons of a library show which view is on", async ({ page }, info) => {
  await signInAs(page, `look-view-${info.project.name}`);
  const inEachTheme = await themed(page);
  const libs = (await (await page.request.get("/api/v1/libraries")).json()) as { id: number; name: string }[];
  await page.goto(`/library/${libs.find((l) => l.name === "Movies")!.id}?view=grid`);
  const [grid, list] = [page.getByRole("button", { name: "Grid", exact: true }), page.getByRole("button", { name: "List", exact: true })];
  await expect(grid).toHaveAttribute("aria-pressed", "true");
  await settled(page);
  await inEachTheme((theme) => expectFilled(grid, list, `library in ${theme}`));
});

test("Subtitles and Playback info have a bar under the icon when they are on, over the picture", async ({ page }, info) => {
  await signIn(page);
  const movie = await sample(page, "Subtitle Test", "movie");
  await signInAs(page, `look-bar-${info.project.name}-${info.repeatEachIndex}`);
  await installDirectShell(page);
  const inEachTheme = await themed(page);
  await openPlayer(page, movie, { orResume: true });
  await expect.poll(async () => (await fakeLog(page)).loads.length).toBe(1);
  // Paused, the controls stay.
  await showControls(page);
  await page.getByRole("button", { name: "Pause", exact: true }).click();
  const subtitles = page.getByRole("button", { name: "Subtitles", exact: true });
  const details = page.getByRole("button", { name: "Playback information" });
  await details.click();
  await expect(details).toHaveAttribute("aria-pressed", "true");
  await expect(subtitles).toHaveAttribute("aria-pressed", "false");
  const box = (await subtitles.boundingBox())!;
  expect((await paint(subtitles, "::after")).exists, "no bar while subtitles are off").toBe(false);
  await page.keyboard.press("c");
  await expect(subtitles).toHaveAttribute("aria-pressed", "true");
  expect(await subtitles.boundingBox(), "the bar moves nothing").toEqual(box);
  await inEachTheme(async (theme) => {
    for (const [name, button] of [["Subtitles", subtitles], ["Playback info", details]] as const) {
      const bar = await paint(button, "::after");
      expect(bar.exists && bar.filled, `${name} in ${theme}: a bar`).toBe(true);
      expect(bar.width, `${name} in ${theme}: the bar's length`).toBeGreaterThanOrEqual(16);
      expect(bar.height, `${name} in ${theme}: the bar's height`).toBeGreaterThanOrEqual(3);
      expect(bar.width, `${name} in ${theme}: a short bar`).toBeLessThan(box.width);
      expect(bar.fill, `${name} in ${theme}: in the accent's text color`).toEqual(await overMedia(button));
    }
  });
  await details.click();
  await expect(details).toHaveAttribute("aria-pressed", "false");
  expect((await paint(details, "::after")).exists, "no bar once Playback info is off").toBe(false);
  await leavePlayer(page);
});

/** `--accent-text` where the video's own colors apply (`data-on-media`). */
const overMedia = (what: Locator): Promise<Rgb> =>
  what.evaluate((el) => {
    const probe = document.createElement("i");
    probe.style.color = "var(--accent-text)";
    el.parentElement!.append(probe);
    const [r, g, b] = getComputedStyle(probe).color.match(/[\d.]+/g)!.map(Number);
    probe.remove();
    return [r!, g!, b!] as [number, number, number];
  });

test("the phone's current tab has a bar at the tab bar's top edge", async ({ page }, info) => {
  test.skip(info.project.name !== "xs", "only phones have the tab bar");
  await signInAs(page, "look-tabs");
  const inEachTheme = await themed(page);
  await page.goto("/libraries");
  const tabs = page.getByRole("navigation", { name: "Main" });
  const [current, other] = [tabs.getByRole("link", { name: "Libraries" }), tabs.getByRole("link", { name: "Home" })];
  await expect(current).toHaveAttribute("aria-current", "page");
  await settled(page);
  await inEachTheme(async (theme) => {
    const bar = await paint(current, "::before");
    expect(bar.exists && bar.filled, `${theme}: a bar over the current tab`).toBe(true);
    expect(bar.width, `${theme}: the bar's length`).toBeGreaterThanOrEqual(24);
    expect(bar.height, `${theme}: the bar's height`).toBeGreaterThanOrEqual(3);
    expect(bar.fill, `${theme}: in the accent`).toEqual(await token(page, "--accent"));
    expectContrast(bar.fill, bar.ground, MARK, `${theme}: the bar against the tab bar`);
    expect((await paint(current)).color, `${theme}: the current tab's icon and label`).toEqual(await token(page, "--text-1"));
    expect((await paint(other)).color, `${theme}: another tab's`).toEqual(await token(page, "--text-2"));
    expect((await paint(other, "::before")).exists, `${theme}: no bar over another tab`).toBe(false);
  });
  // Centered, at the very top of the tab bar.
  const [link, nav] = [(await current.boundingBox())!, (await tabs.boundingBox())!];
  expect(link.y).toBe(nav.y);
  const at = await current.evaluate((el) => {
    const css = getComputedStyle(el, "::before");
    return { top: css.top, left: css.left, right: css.right };
  });
  expect(at.top).toBe("0px");
  expect(at.left).toBe(at.right);
});
