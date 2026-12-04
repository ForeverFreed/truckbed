import AxeBuilder from "@axe-core/playwright";
import { expect, test, type Page } from "@playwright/test";
import { WCAG_TAGS } from "./axe";
import { settled } from "./wait";

/**
 * 10-foot mode and remote control (DESIGN.md §12.4). The `tv` project
 * presents itself as an LG webOS TV (playwright.config.ts), so 10-foot mode switches on by
 * itself, and everything here is driven by arrow keys, Enter and the remotes' Back keys.
 */

// Playwright requires a destructuring pattern for the (unused) fixtures argument.
// eslint-disable-next-line no-empty-pattern
test.beforeEach(({}, info) => test.skip(info.project.name !== "tv", "remote control: tv tier"));

async function signIn(page: Page) {
  const res = await page.request.post("/api/v1/auth/login", {
    data: { username: process.env.E2E_USER, password: process.env.E2E_PASSWORD, client: "playwright" },
  });
  expect(res.ok()).toBeTruthy();
}

/** What has focus: tag, href, the region it's in, and where it is. */
const focused = (page: Page) =>
  page.evaluate(() => {
    const el = document.activeElement as HTMLElement | null;
    const r = el?.getBoundingClientRect();
    return {
      tag: el?.tagName ?? "",
      href: el?.getAttribute("href") ?? null,
      text: (el?.textContent ?? "").trim().slice(0, 40),
      section: el?.closest("section")?.getAttribute("aria-label") ?? null,
      inMain: Boolean(el?.closest("main")),
      inSidebar: Boolean(el?.closest("aside")),
      inDialog: Boolean(el?.closest("[role=dialog], [role=alertdialog]")),
      x: r?.left ?? 0,
      y: r?.top ?? 0,
      visible: r ? r.bottom > 0 && r.top < window.innerHeight && r.right > 0 && r.left < window.innerWidth : false,
    };
  });

/** A remote's Back key, as the TV delivers it (trusted, with its key code). */
async function remoteBack(page: Page, kind: "webos" | "tizen") {
  const cdp = await page.context().newCDPSession(page);
  const [key, code] = kind === "webos" ? ["GoBack", 461] : ["XF86Back", 10009];
  await cdp.send("Input.dispatchKeyEvent", { type: "rawKeyDown", key, windowsVirtualKeyCode: code, nativeVirtualKeyCode: code });
  await cdp.send("Input.dispatchKeyEvent", { type: "keyUp", key, windowsVirtualKeyCode: code, nativeVirtualKeyCode: code });
  await cdp.detach();
}

/** Review screenshots (DESIGN.md §19), not baselines. */
const SHOTS = "/state/screens/tv-touch";

const notOnBody = async (page: Page, where: string) =>
  expect(await page.evaluate(() => document.activeElement === document.body || document.activeElement === null), `${where}: focus on <body>`).toBe(false);

test("10-foot mode switches on for a TV, and the screens stay clean", async ({ page }) => {
  await signIn(page);
  await page.goto("/");
  await expect(page.getByRole("heading", { name: /Recently added/ }).first()).toBeVisible();
  expect(await page.evaluate(() => document.documentElement.hasAttribute("data-tv"))).toBe(true);
  // Text ×1.5 through the root size; overscan-safe margins on the shell.
  expect(await page.evaluate(() => getComputedStyle(document.documentElement).fontSize)).toBe("24px");
  const sidebar = await page.getByRole("complementary", { name: "Navigation" }).boundingBox();
  expect(sidebar!.x).toBeGreaterThanOrEqual(1920 * 0.05 - 1);
  const axe = await new AxeBuilder({ page }).withTags(WCAG_TAGS).analyze();
  expect(axe.violations.map((v) => v.id)).toEqual([]);
});

test("D-pad: rows, sidebar, details, player and Back with focus restored", async ({ page }) => {
  await signIn(page);
  await page.goto("/");
  await expect(page.getByRole("heading", { name: /Recently added/ }).first()).toBeVisible();
  await settled(page);

  // Nothing focused yet: Down enters the page at its first card.
  await page.keyboard.press("ArrowDown");
  let at = await focused(page);
  expect(at.inMain, JSON.stringify(at)).toBe(true);
  expect(at.href).toMatch(/^\/(item|play)\//);

  // Right moves along the row; Down moves to the next row.
  const first = at;
  await page.keyboard.press("ArrowRight");
  at = await focused(page);
  expect(at.section).toBe(first.section);
  expect(at.x).toBeGreaterThan(first.x);
  expect(at.href).not.toBe(first.href);
  await page.keyboard.press("ArrowDown");
  at = await focused(page);
  expect(at.section, JSON.stringify(at)).not.toBe(first.section);
  expect(at.y).toBeGreaterThan(first.y);
  expect(at.visible).toBe(true);
  await page.screenshot({ path: `${SHOTS}/tv-home-focus.png` });

  // Left past the first card reaches the sidebar; Right comes back into the page.
  for (let i = 0; i < 8 && !(await focused(page)).inSidebar; i++) await page.keyboard.press("ArrowLeft");
  expect((await focused(page)).inSidebar).toBe(true);
  await page.keyboard.press("ArrowRight");
  expect((await focused(page)).inMain).toBe(true);

  // Go down to the movies row and open its poster with OK.
  for (let i = 0; i < 8 && !/in Movies/.test((await focused(page)).section ?? ""); i++) await page.keyboard.press("ArrowDown");
  const card = await focused(page);
  expect(card.href).toMatch(/^\/item\//);
  await page.keyboard.press("Enter");
  await expect(page).toHaveURL(/\/item\/\d+$/);
  // (Not any /play/ link: the cards' hidden Play overlays count as visible on the old page.)
  await expect(page.locator("main [data-nav-entry]").first()).toBeVisible();
  // A new page starts with focus on <main> (never <body>); the first press enters it.
  await expect(page.locator("main")).toBeFocused();

  // The details page: Down reaches Play; OK starts the player.
  await page.keyboard.press("ArrowDown");
  expect((await focused(page)).text).toMatch(/^Play|^Resume/);
  await page.keyboard.press("Enter");
  await expect(page).toHaveURL(/\/play\/\d+/);

  // Player: any key shows the controls; Down focuses a control; Left/Right then move between
  // controls (not seek); Up/Down between the control rows.
  await expect(page.getByRole("slider", { name: "Seek" })).toBeVisible();
  await page.keyboard.press("ArrowDown");
  const control = await focused(page);
  expect(control.tag, JSON.stringify(control)).not.toBe("BODY");
  await page.keyboard.press("ArrowRight");
  const next = await focused(page);
  expect(next.x).toBeGreaterThan(control.x);
  await page.keyboard.press("ArrowUp");
  expect((await focused(page)).y).toBeLessThan(next.y);
  await page.screenshot({ path: `${SHOTS}/tv-player-focus.png` });

  // webOS Back leaves the player; Tizen Back leaves the details page, with focus back on
  // the card that opened it.
  await remoteBack(page, "webos");
  await expect(page).toHaveURL(/\/item\/\d+$/);
  await remoteBack(page, "tizen");
  await expect(page).toHaveURL(/\/$/);
  await expect.poll(async () => (await focused(page)).href).toBe(card.href);
});

/** Opens the Catalog library (260 titles, a virtualized grid) with focus on its first card. */
async function openCatalog(page: Page) {
  await signIn(page);
  const libs = (await (await page.request.get("/api/v1/libraries")).json()) as { id: number; name: string }[];
  const catalog = libs.find((l) => l.name === "Catalog")!;
  await page.goto(`/library/${catalog.id}`);
  await expect(page.locator("main a[href^='/item/']").first()).toBeVisible();
  await page.locator("main a[href^='/item/'][title]").first().focus();
  return focused(page);
}

test("D-pad: Down past the rendered rows of a virtualized grid", async ({ page }) => {
  const start = await openCatalog(page);
  // Each press moves one row down, also past the rows the virtualizer had rendered (it renders
  // more as focus scrolls the page). Wait while a neighbouring row still shows placeholders.
  const loaded = () =>
    page.evaluate(() => {
      const el = document.activeElement!.getBoundingClientRect();
      return ![...document.querySelectorAll("[data-nav-group=grid] > div > div[aria-hidden=true]")].some((s) => {
        const r = s.getBoundingClientRect();
        return Math.abs(r.top - el.top) > 1 && Math.abs(r.top - el.top) < el.height * 2.5;
      });
    });
  const path = [start];
  for (let i = 0; i < 14; i++) {
    await expect.poll(loaded, { timeout: 10_000 }).toBe(true);
    await page.keyboard.press("ArrowDown");
    // A card the virtualizer re-mounts hands focus back within a task (focus recovery).
    await expect.poll(async () => (await focused(page)).href, { message: `down ${i}` }).not.toBe(path[path.length - 1]!.href);
    await notOnBody(page, `grid down ${i}`);
    const at = await focused(page);
    expect(at.href, `down ${i}: ${JSON.stringify(at)}`).toMatch(/^\/item\//);
    expect(at.href, `down ${i}`).not.toBe(path[path.length - 1]!.href);
    // Same column.
    expect(Math.abs(at.x - start.x), `down ${i}`).toBeLessThan(2);
    expect(at.visible, JSON.stringify(at)).toBe(true);
    path.push(at);
  }
  expect(await page.evaluate(() => window.scrollY)).toBeGreaterThan(1500);
  await page.screenshot({ path: `${SHOTS}/tv-library-deep-focus.png` });
  // And back up the same way. On failure the whole focused element is shown, not just its href.
  for (let i = path.length - 2; i >= 0; i--) {
    await expect.poll(loaded, { timeout: 10_000 }).toBe(true);
    await page.keyboard.press("ArrowUp");
    await expect.poll(() => focused(page), { message: `up to ${i}` }).toMatchObject({ href: path[i]!.href });
  }
});

test("D-pad: presses that outrun a virtualized grid's rendering stay in the grid", async ({ page }) => {
  // A slow TV, a held key or a busy machine: the virtualizer hears about each scroll a frame or
  // more after the press that scrolled, so the next row may not be rendered yet. Spatial
  // navigation used to jump out of the grid to the toolbar (the "Watched" chip) then.
  // Simulate it deterministically: the page's scroll listeners run 150 ms late.
  await page.addInitScript(() => {
    const add = window.addEventListener.bind(window);
    window.addEventListener = ((type: string, fn: EventListenerOrEventListenerObject, opts?: boolean | AddEventListenerOptions) =>
      type === "scroll" && typeof fn === "function" ? add(type, (e: Event) => void setTimeout(() => fn(e), 150), opts) : add(type, fn, opts)) as typeof window.addEventListener;
    // Everything that gets focus from here on.
    const seen: string[] = [];
    (window as unknown as { focusSeen: string[] }).focusSeen = seen;
    document.addEventListener("focusin", (e) => {
      const el = e.target as HTMLElement;
      seen.push(el.closest("[data-nav-group=grid]") ? "grid" : `${el.tagName} ${el.getAttribute("href") ?? ""} ${(el.textContent ?? "").trim().slice(0, 20)}`);
    });
  });
  const start = await openCatalog(page);
  // Loading the page focuses <main>; only the D-pad moves count.
  await page.evaluate(() => void ((window as unknown as { focusSeen: string[] }).focusSeen.length = 0));
  for (let i = 0; i < 12; i++) {
    const before = (await focused(page)).href;
    await page.keyboard.press("ArrowDown");
    await expect.poll(async () => (await focused(page)).href, { message: `down ${i}` }).not.toBe(before);
  }
  const deep = await focused(page);
  // A burst of Up presses, as fast as the keyboard sends them.
  for (let i = 0; i < 10; i++) await page.keyboard.press("ArrowUp");
  // Each press is handled (synchronously) before the next is sent, so a jump out of the grid
  // would already be on record; moves waiting for a row only ever land in the grid.
  await expect.poll(async () => (await focused(page)).href).not.toBe(deep.href);
  const end = await focused(page);
  expect(end.href, JSON.stringify(end)).toMatch(/^\/item\//);
  expect(Math.abs(end.x - start.x), `same column: ${JSON.stringify(end)}`).toBeLessThan(2);
  expect(await page.evaluate(() => (window as unknown as { focusSeen: string[] }).focusSeen.filter((f) => f !== "grid"))).toEqual([]);
});

/**
 * Focuses Home's first card and returns it, pinned by its address. Home's rows load one by
 * one, so the first card can change: a row that loads later may land above it.
 */
async function focusFirstCard(page: Page) {
  await page.locator("main a[href^='/item/'][title]").first().focus();
  const at = await focused(page);
  expect(at.href, JSON.stringify(at)).toMatch(/^\/item\/\d+$/);
  return { card: page.locator(`main a[href='${at.href}'][title]`), at };
}

/** Holding OK (no right click on a remote) opens the card's menu instead of the card. */
async function holdOk(page: Page) {
  await page.keyboard.down("Enter");
  // How long the key is held: the press itself, not a wait for the page.
  await page.waitForTimeout(900);
  await page.keyboard.up("Enter");
}

test("D-pad: card menu by holding OK, dialogs keep focus, Back closes overlays first", async ({ page }) => {
  await signIn(page);
  await page.goto("/");
  await expect(page.getByRole("heading", { name: /Recently added/ }).first()).toBeVisible();
  const { card, at: opener } = await focusFirstCard(page);
  await holdOk(page);
  await expect(page.getByRole("menu")).toBeVisible();
  await expect(page).toHaveURL(/\/$/);
  await page.screenshot({ path: `${SHOTS}/tv-card-menu.png` });
  // Back (Backspace when not typing) closes the menu; focus goes back to the card. On failure,
  // the whole focused element is shown.
  await page.keyboard.press("Backspace");
  await expect(page.getByRole("menu")).toHaveCount(0);
  await expect.poll(() => focused(page), { message: `focus back on ${JSON.stringify(opener)}` }).toMatchObject({ href: opener.href, inMain: true });
  await expect(card).toBeFocused();

  // A dialog keeps arrow navigation inside it; Back closes it, and focus returns.
  await page.goto("/admin/about");
  // About's own button (a pending-restart notice may show another one). Marked: while the
  // dialog is open the page is aria-hidden, so a role query wouldn't find it.
  await page.locator("#setting-restart").getByRole("button", { name: "Restart now" }).evaluate((el) => el.setAttribute("data-trigger", ""));
  const restart = page.locator("[data-trigger]");
  await restart.focus();
  await page.keyboard.press("Enter");
  const dialog = page.getByRole("dialog");
  await expect(dialog).toBeVisible();
  for (const key of ["ArrowDown", "ArrowRight", "ArrowLeft", "ArrowUp", "ArrowDown", "ArrowLeft", "ArrowLeft"]) {
    await page.keyboard.press(key);
    expect((await focused(page)).inDialog, key).toBe(true);
  }
  await page.screenshot({ path: `${SHOTS}/tv-dialog.png` });
  await remoteBack(page, "webos");
  await expect(dialog).toHaveCount(0);

  await expect(page).toHaveURL(/\/admin\/about$/);
  await expect(restart).toBeFocused();
});

test("D-pad: a card menu returns focus to its card when a row loads above it meanwhile", async ({ page }) => {
  // A slow server or TV: the first row (Catalog's, by name) arrives only once the menu of a
  // card in a row below it is open, and pushes that row down.
  await signIn(page);
  const libs = (await (await page.request.get("/api/v1/libraries")).json()) as { id: number; name: string }[];
  const catalog = libs.find((l) => l.name === "Catalog")!;
  let release = () => {};
  const held = new Promise<void>((resolve) => (release = resolve));
  await page.route("**/api/v1/items/latest?*", async (route) => {
    if (new URL(route.request().url()).searchParams.get("libraryId") === String(catalog.id)) await held;
    await route.continue();
  });
  await page.goto("/");
  await expect(page.getByRole("heading", { name: "Recently added in Movies" })).toBeVisible();
  await expect(page.getByRole("heading", { name: "Recently added in Catalog" })).toHaveCount(0);
  const { card, at: opener } = await focusFirstCard(page);
  expect(opener.section).toBe("Recently added in Movies");
  await holdOk(page);
  await expect(page.getByRole("menu")).toBeVisible();
  release();
  await expect(page.getByRole("heading", { name: "Recently added in Catalog" })).toBeVisible();
  // Now a Catalog card is Home's first; the menu's card moved down with its row.
  expect((await page.locator("main a[href^='/item/'][title]").first().getAttribute("href")) === opener.href).toBe(false);
  await page.keyboard.press("Backspace");
  await expect(page.getByRole("menu")).toHaveCount(0);
  await expect.poll(() => focused(page), { message: `focus back on ${JSON.stringify(opener)}` }).toMatchObject({ href: opener.href, inMain: true });
  await expect(card).toBeFocused();
});

test("10-foot mode follows ?tv= and the Display setting, per device", async ({ page }) => {
  await signIn(page);
  await page.goto("/settings/display?tv=0");
  await expect(page.getByText("TV layout")).toBeVisible();
  expect(await page.evaluate(() => document.documentElement.hasAttribute("data-tv"))).toBe(false);
  await page.reload();
  expect(await page.evaluate(() => document.documentElement.hasAttribute("data-tv"))).toBe(false);
  await page.goto("/settings/display?tv=auto");
  expect(await page.evaluate(() => document.documentElement.hasAttribute("data-tv"))).toBe(true);
  expect(await page.evaluate(() => localStorage.getItem("truckbed.tv"))).toBeNull();
});
