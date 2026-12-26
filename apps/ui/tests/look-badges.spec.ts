import { expect, type Locator } from "@playwright/test";
import { signIn, signInAs } from "./fixtures";
import { expectContrast, MARK, paint, TEXT, themed, token } from "./look";
import { test } from "./test";
import { idle, opened, settled } from "./wait";

/**
 * Small text that says how something is can be read, and says it with more than a color
 * (DESIGN.md §6.6, §6.9): status badges, the offline banner and shortcut hints, in every theme.
 * What the server would have to be in a bad way for is made up in the browser.
 */

/** A playback on Activity, made up. */
const playback = (state: string, slow: boolean) => ({
  id: `made-up-${state}`,
  itemId: 1,
  itemTitle: "Test Pattern One",
  username: `viewer-${state}`,
  state,
  remote: true,
  device: "Den",
  client: "TruckBed Web",
  address: "192.0.2.7",
  startedAt: Date.now() - 300_000,
  mode: "transcode",
  encoder: "h264_vaapi",
  renditions: [{ id: "a", height: 720, slow }],
  rendition: "a",
  speed: 0.7,
  throttled: false,
  positionMs: 60_000,
  runtimeMs: 3_600_000,
});

const plugin = (id: string, state: string, error: string | null) => ({
  id,
  name: `Plugin ${id}`,
  version: "1.0.0",
  description: "Does one small thing.",
  author: "Someone",
  homepage: null,
  provides: ["events"],
  state,
  capabilities: { network: [], storage: false, events: ["item_added"], routes: false, ui: false, scripts: false },
  granted: { network: [], storage: false, events: ["item_added"], routes: false, ui: false, scripts: false },
  error,
  file: `${id}.wasm`,
  size: 1000,
  installedAt: 0,
  updatedAt: 0,
  tasks: [],
  routes: [],
  ui: { slots: [], pages: [], scripts: [] },
  hasSettings: false,
});

/** The badge's words are main text, and its status is on a dot before them, or on its icon. */
async function expectBadge(badge: Locator, status: string, what: string) {
  const at = await paint(badge);
  const page = badge.page();
  expect(at.color, `${what}: the words are main text`).toEqual(await token(page, "--text-1"));
  expectContrast(at.color, at.fill, TEXT, `${what}: the words`);
  const icon = badge.locator("svg");
  if (await icon.count()) {
    expect((await paint(badge, "::before")).exists, `${what}: an icon needs no dot`).toBe(false);
    const { color } = await paint(icon);
    expect(color, `${what}: the icon has the status color`).toEqual(await token(page, status));
    expectContrast(color, at.fill, MARK, `${what}: the icon`);
    return;
  }
  const dot = await paint(badge, "::before");
  expect(dot.exists && dot.filled, `${what}: a dot`).toBe(true);
  expect(dot.width, `${what}: the dot's size`).toBeGreaterThanOrEqual(8);
  expect(dot.height, `${what}: the dot is round`).toBe(dot.width);
  expect(dot.fill, `${what}: the dot has the status color`).toEqual(await token(page, status));
  expectContrast(dot.fill, at.fill, MARK, `${what}: the dot`);
}

test("a playback's status badge is main text, with a dot or an icon in its color", async ({ page }, info) => {
  test.skip(info.project.name === "xs", "a phone starts with two columns; the badges are in the others");
  await signIn(page);
  const inEachTheme = await themed(page);
  await page.route("**/api/v1/events*", (route) => route.fulfill({ status: 503, body: "" }));
  await page.route("**/api/v1/playback", (route) => route.fulfill({ json: [playback("playing", true), playback("buffering", false)] }));
  await page.goto("/admin/activity");
  const table = page.getByRole("table", { name: "Playing now" });
  await expect(table.getByRole("row").filter({ hasText: "viewer-playing" })).toBeVisible();
  await settled(page);
  const [playing, buffering] = [table.getByText("Playing", { exact: true }), table.getByText("Buffering", { exact: true })];
  await inEachTheme(async (theme) => {
    await expectBadge(playing, "--success", `Playing in ${theme}`);
    await expectBadge(buffering, "--info", `Buffering in ${theme}`);
  });
  // The dot takes room before the words, which are whole.
  for (const badge of [playing, buffering]) {
    const [cell, own] = [(await badge.locator("xpath=..").boundingBox())!, (await badge.boundingBox())!];
    expect(own.x + own.width, "the badge fits its column").toBeLessThanOrEqual(cell.x + cell.width);
  }
});

test("a plugin's status badge is main text, with a dot or an icon in its color", async ({ page }) => {
  await signIn(page);
  const inEachTheme = await themed(page);
  const plugins = [plugin("a", "enabled", null), plugin("b", "needs_approval", null), plugin("c", "disabled", "task failed")];
  await page.route("**/api/v1/plugins", (route) => route.fulfill({ json: { enabled: true, allowScripts: false, directory: "/config/data/plugins", plugins, broken: [] } }));
  await page.goto("/admin/plugins");
  await expect(page.getByText("Plugin a", { exact: true })).toBeVisible();
  await settled(page);
  const stateOf = (name: string) => page.getByRole("listitem").filter({ hasText: `Plugin ${name}` }).locator("span:has(> svg)").first();
  await inEachTheme(async (theme) => {
    await expectBadge(stateOf("a"), "--success", `a plugin that is on in ${theme}`);
    await expectBadge(stateOf("b"), "--warning", `a plugin to approve in ${theme}`);
    await expectBadge(stateOf("c"), "--danger", `a plugin that stopped in ${theme}`);
  });
});

test("the badge of the device in use is main text, with a dot or an icon in its color", async ({ page }) => {
  await signIn(page);
  const inEachTheme = await themed(page);
  await page.goto("/settings/devices");
  const here = page.getByText("This device", { exact: true });
  await expect(here).toBeVisible();
  await inEachTheme((theme) => expectBadge(here, "--accent-text", `This device in ${theme}`));
});

test("the offline banner is main text, with the warning color on its icon", async ({ page }) => {
  await signIn(page);
  const inEachTheme = await themed(page);
  await page.goto("/libraries");
  await settled(page);
  await page.route("**/health", (route) => route.abort("connectionrefused"));
  await page.evaluate(() => window.dispatchEvent(new Event("offline")));
  const banner = page.locator("header ~ [role=status]");
  await expect(banner).toHaveText("Can't reach the server. Retrying…");
  await inEachTheme(async (theme) => {
    const at = await paint(banner);
    expectContrast(at.color, at.fill, TEXT, `${theme}: the words`);
    expect(at.color, `${theme}: the words are main text`).toEqual(await token(page, "--text-1"));
    const icon = await paint(banner.locator("svg"));
    expect(icon.color, `${theme}: the icon says it is a warning`).toEqual(await token(page, "--warning"));
    expectContrast(icon.color, at.fill, MARK, `${theme}: the icon`);
  });
});

test("shortcut hints can be read, in a menu and in the command palette", async ({ page }, info) => {
  test.skip(info.project.name === "xs", "a phone's menus are sheets, without shortcuts");
  await signInAs(page, `look-hints-${info.project.name}`);
  const inEachTheme = await themed(page);
  const libs = (await (await page.request.get("/api/v1/libraries")).json()) as { id: number; name: string }[];
  await page.goto(`/library/${libs.find((l) => l.name === "Movies")!.id}?view=grid`);
  const card = page.locator("main a[href^='/item/'][title]").first();
  await expect(card).toBeVisible();
  await settled(page);
  await card.focus();
  await page.keyboard.press("Shift+F10");
  const menu = page.getByRole("menu");
  await opened(menu);
  const readable = async (hint: Locator, what: string) => {
    const at = await paint(hint);
    expectContrast(at.color, at.fill, TEXT, what);
  };
  await inEachTheme((theme) => readable(menu.locator("kbd").first(), `a menu's hint in ${theme}`));
  await page.keyboard.press("Escape");
  await expect(menu).toHaveCount(0);
  await page.keyboard.press("Control+k");
  const palette = page.getByRole("dialog", { name: "Command palette" });
  await opened(palette);
  await idle(page);
  await inEachTheme((theme) => readable(palette.locator("kbd").last(), `the palette's hint in ${theme}`));
});
