import { expect, test, type Locator, type Page } from "@playwright/test";
import { fakeLog, installDirectShell, leavePlayer } from "./fakePlayer";
import { openPlayer, setUp, signIn } from "./fixtures";
import { idle, settled } from "./wait";

/**
 * Touch (DESIGN.md §12.2) on a phone (the xs tier: touch, coarse pointer): pull-to-refresh,
 * press feedback, long-press menus as bottom sheets, taps on the player's picture, and 44×44
 * touch targets on the main screens.
 */

type Point = { x: number; y: number };

/** A finger: down at `from`, optionally held, then moved to `to` and lifted (CDP touch events). */
async function touch(page: Page, from: Point, to: Point = from, holdMs = 0) {
  const cdp = await page.context().newCDPSession(page);
  await cdp.send("Input.dispatchTouchEvent", { type: "touchStart", touchPoints: [from] });
  // How long the finger stays down: the press itself, not a wait for the page.
  if (holdMs) await page.waitForTimeout(holdMs);
  const steps = to.x === from.x && to.y === from.y ? 0 : 10;
  for (let i = 1; i <= steps; i++)
    await cdp.send("Input.dispatchTouchEvent", {
      type: "touchMove",
      touchPoints: [{ x: from.x + ((to.x - from.x) * i) / steps, y: from.y + ((to.y - from.y) * i) / steps }],
    });
  await cdp.send("Input.dispatchTouchEvent", { type: "touchEnd", touchPoints: [] });
  await cdp.detach();
}

const isLibraries = (url: string) => new URL(url).pathname === "/api/v1/libraries";

test("pull-to-refresh refetches the page; a mouse drag doesn't", async ({ page }) => {
  await signIn(page);
  await page.goto("/");
  await expect(page.getByRole("heading", { name: /Recently added/ }).first()).toBeVisible();
  await settled(page);

  let fetched = 0;
  page.on("request", (r) => {
    if (isLibraries(r.url())) fetched++;
  });
  const pull = async () => {
    const refetch = page.waitForRequest((r) => isLibraries(r.url()));
    await touch(page, { x: 195, y: 150 }, { x: 195, y: 450 });
    await refetch;
    await settled(page);
  };

  // A mouse dragging down from the top does nothing.
  await page.mouse.move(195, 150);
  await page.mouse.down();
  await page.mouse.move(195, 500, { steps: 10 });
  await page.mouse.up();
  await settled(page);
  // A finger pulling down past the distance refetches the page's queries.
  await pull();
  expect(fetched, "the mouse drag fetched nothing; the pull fetched once").toBe(1);
  // A short pull doesn't: after it, the next real pull's request is still only the second.
  await touch(page, { x: 195, y: 150 }, { x: 195, y: 190 });
  await settled(page);
  await pull();
  expect(fetched, "the short pull fetched nothing").toBe(2);
});

test("long-press on a card opens its menu as a bottom sheet", async ({ page }) => {
  await signIn(page);
  await page.goto("/");
  await expect(page.getByRole("heading", { name: /Recently added/ }).first()).toBeVisible();
  // Pinned by its address: Home's rows load one by one, and one loading late may land above.
  const href = await page.locator("main a[href^='/item/'][title]").first().getAttribute("href");
  const card = page.locator(`main a[href='${href}'][title]`);
  const title = await card.getAttribute("title");
  const box = (await card.boundingBox())!;
  await touch(page, { x: box.x + box.width / 2, y: box.y + box.height / 3 }, undefined, 800);
  const sheet = page.getByRole("dialog", { name: `More actions for ${title}` });
  await expect(sheet).toBeVisible();
  await expect(page).toHaveURL(/\/$/);
  // A bottom sheet: full width, flush with the bottom of the screen.
  const viewport = page.viewportSize()!;
  const at = (await sheet.boundingBox())!;
  expect(Math.abs(at.y + at.height - viewport.height)).toBeLessThan(2);
  expect(at.width).toBeGreaterThan(viewport.width - 2);
  await page.screenshot({ path: "/state/screens/tv-touch/xs-card-sheet.png" });
  // Choosing an item closes the sheet, then acts.
  await sheet.getByRole("button", { name: "Go to details" }).tap();
  await expect(page).toHaveURL(/\/item\/\d+$/);
  await expect(sheet).toHaveCount(0);
  // Back returns to Home (the sheet left no history entry behind).
  await page.goBack();
  await expect(page).toHaveURL(/\/$/);
});

/** Interactive elements on screen smaller than 44×44 (DESIGN.md §6.1, §12.2). */
const smallTargets = (page: Page) =>
  page.evaluate(() => {
    const MIN = 44 - 0.5;
    const SEL =
      "a[href], button, input:not([type=hidden]), select, textarea, [role=button], [role=checkbox], [role=switch], [role=radio], [role=slider], [role=tab], [role=combobox]";
    const out: string[] = [];
    for (const el of Array.from(document.querySelectorAll<HTMLElement>(SEL))) {
      if (el.closest("[aria-hidden=true]")) continue; // duplicates of a bigger target (card captions)
      const style = getComputedStyle(el);
      if (style.visibility === "hidden" || style.pointerEvents === "none") continue;
      if (el.tagName === "A" && el.closest("p")) continue; // links inside a sentence (WCAG 2.5.8 inline)
      let r = el.getBoundingClientRect();
      if (r.width === 0 || r.height === 0 || r.bottom <= 0 || r.top >= innerHeight || r.right <= 0 || r.left >= innerWidth) continue;
      // A control with its own <label>: the label is part of the target.
      const label = el.id ? document.querySelector(`label[for="${CSS.escape(el.id)}"]`) : null;
      if (label) {
        const l = label.getBoundingClientRect();
        const left = Math.min(r.left, l.left), top = Math.min(r.top, l.top);
        r = new DOMRect(left, top, Math.max(r.right, l.right) - left, Math.max(r.bottom, l.bottom) - top);
      }
      if (r.width < MIN || r.height < MIN) {
        const name = el.getAttribute("aria-label") || el.textContent?.trim().slice(0, 30) || el.getAttribute("title") || "";
        out.push(`${el.tagName.toLowerCase()}${el.getAttribute("role") ? `[${el.getAttribute("role")}]` : ""} "${name}" ${Math.round(r.width)}×${Math.round(r.height)}`);
      }
    }
    return out;
  });

test("a finger on a control shows press feedback over it; a mouse doesn't", async ({ page }) => {
  await signIn(page);
  await page.goto("/libraries");
  const row = page.locator("main a[href^='/library/']").first();
  await expect(row).toBeVisible();
  await settled(page);
  const layer = page.locator(".press-layer");
  const box = (await row.boundingBox())!;

  // A mouse press: hover and focus are its feedback.
  await page.mouse.move(box.x + 20, box.y + box.height / 2);
  await page.mouse.down();
  await idle(page);
  await expect(page.locator(".press-layer[data-on]")).toHaveCount(0);
  await page.mouse.move(0, 0);
  await page.mouse.up();

  // A finger resting on the row: the layer covers exactly that row, ink under the finger.
  const cdp = await page.context().newCDPSession(page);
  const point = { x: Math.round(box.x + 40), y: Math.round(box.y + box.height / 2) };
  await cdp.send("Input.dispatchTouchEvent", { type: "touchStart", touchPoints: [point] });
  await expect(layer).toHaveAttribute("data-on", "");
  const over = (await layer.boundingBox())!;
  for (const side of ["x", "y", "width", "height"] as const) expect(Math.abs(over[side] - box[side]), side).toBeLessThan(1);
  await expect(layer).toHaveAttribute("aria-hidden", "true");
  // Lifting the finger is the tap: the feedback goes and the row opens.
  await cdp.send("Input.dispatchTouchEvent", { type: "touchEnd", touchPoints: [] });
  await cdp.detach();
  await expect(page).toHaveURL(/\/library\/\d+$/);
  await expect(page.locator(".press-layer[data-on]")).toHaveCount(0);
});

test("a tap in the middle of a poster opens the title, not the Play button that focus brings up", async ({ page }) => {
  await signIn(page);
  await page.goto("/library/1");
  // A movie: its card has the center Play button for hover and focus.
  const card = page.locator("main a[href^='/item/']").first();
  await expect(card).toBeVisible();
  await settled(page);
  const box = (await card.boundingBox())!;
  await touch(page, { x: Math.round(box.x + box.width / 2), y: Math.round(box.y + box.height / 2) });
  await expect(page).toHaveURL(/\/item\/\d+$/);
});

test("every player control is on screen at a phone's width", async ({ page }) => {
  await signIn(page);
  // The title with the most buttons in the row: subtitles, audio and quality.
  const found = (await (await page.request.get("/api/v1/search?q=Subtitle%20Test&limit=5")).json()) as { id: number; title: string }[];
  const movie = found.find((i) => i.title === "Subtitle Test");
  expect(movie, "sample movie (dev/scripts/gen-media.sh)").toBeTruthy();
  // From the details page, so leaving the player has somewhere in the app to go back to.
  await page.goto(`/item/${movie!.id}`);
  await page.getByRole("link", { name: "Play", exact: true }).click();
  await expect(page).toHaveURL(/\/play\/\d+/);
  for (const name of ["Subtitles", "Audio", "Quality", "Full screen"]) await expect(page.getByRole("button", { name, exact: true })).toBeVisible();
  const outside = await page.evaluate(() =>
    [...document.querySelectorAll<HTMLElement>("[data-nav-manual] button")]
      .map((b) => ({ name: b.getAttribute("aria-label") ?? b.textContent ?? "", r: b.getBoundingClientRect() }))
      .filter(({ r }) => r.width > 0 && (r.left < 0 || r.right > innerWidth || r.top < 0 || r.bottom > innerHeight))
      .map(({ name, r }) => `${name} ${Math.round(r.left)}–${Math.round(r.right)} of ${innerWidth}`),
  );
  expect(outside).toEqual([]);
  // Leave in the app, so the playback session ends now.
  await expect(async () => {
    await page.keyboard.press("Escape");
    await expect(page).toHaveURL(/\/item\/\d+$/, { timeout: 500 });
  }).toPass();
});

type Fake = { currentTime: number; paused: boolean };
const engine = (page: Page) =>
  page.evaluate(() => {
    const { currentTime, paused } = (window as unknown as { __fakePlayer: Fake }).__fakePlayer;
    return { currentTime, paused };
  });

/** The player on direct play in the fake engine, signed in as a viewer of the test's own. */
async function openTouchPlayer(page: Page, username: string) {
  const movie = await setUp(page, username);
  await installDirectShell(page);
  await openPlayer(page, movie, { orResume: true });
  await expect.poll(async () => (await fakeLog(page)).loads.length).toBe(1);
  const seek = page.getByRole("slider", { name: "Seek" });
  const back = page.getByRole("button", { name: "Back", exact: true });
  const view = page.viewportSize()!;
  const center = async (what: Locator) => {
    const box = (await what.boundingBox())!;
    return { x: box.x + box.width / 2, y: box.y + box.height / 2 };
  };
  // What the viewer sees: the controls and the top bar fade as a whole (their opacity, not their own buttons').
  const opacities = () =>
    Promise.all(
      [seek, back].map((what) =>
        what.evaluate((el) => {
          let opacity = 1;
          for (let e: Element | null = el; e; e = e.parentElement) opacity *= Number(getComputedStyle(e).opacity);
          return opacity;
        }),
      ),
    );
  return {
    seek,
    back,
    center,
    middle: { x: view.width / 2, y: view.height / 2 },
    shown: () => expect.poll(opacities).toEqual([1, 1]),
    hidden: () => expect.poll(opacities).toEqual([0, 0]),
  };
}

test("a tap where a hidden control is only shows the controls, and the next tap on the picture hides them", async ({ page }, info) => {
  const { seek, back, center, middle, shown, hidden } = await openTouchPlayer(page, `touch-hidden-${info.repeatEachIndex}`);
  const bar = await center(seek.locator("xpath=ancestor::*[@data-orientation][last()]"));
  const arrow = await center(back);
  const before = await engine(page);
  expect(before.paused, "playing").toBe(false);

  // Left alone, they hide by themselves.
  await hidden();
  await touch(page, bar);
  await shown();
  expect(await engine(page), "nothing seeked, nothing paused").toEqual(before);
  await touch(page, middle);
  await hidden();
  expect(await engine(page)).toEqual(before);
  // The top bar's Back is as far out of reach.
  await touch(page, arrow);
  await shown();
  await expect(page).toHaveURL(/\/play\/\d+/);
  // Shown, a control takes the tap: the middle of the bar is half of the fake engine's minute.
  await touch(page, bar);
  await expect.poll(async () => Math.round((await engine(page)).currentTime)).toBe(30);
  // Two quick taps on the picture are two taps, not full screen.
  await touch(page, middle);
  await hidden();
  await touch(page, middle);
  await touch(page, middle);
  await hidden();
  expect(await page.evaluate(() => document.fullscreenElement)).toBeNull();
  expect((await engine(page)).paused).toBe(false);
  await leavePlayer(page);
});

test("a tap on the picture plays and pauses nothing; a mouse click on it does", async ({ page }, info) => {
  const { center, middle, shown } = await openTouchPlayer(page, `touch-picture-${info.repeatEachIndex}`);
  const playing = async () => !(await engine(page)).paused;

  // A panel over the picture takes its own taps.
  await page.getByRole("button", { name: "Playback information" }).tap();
  const panel = page.getByRole("complementary", { name: "Playback information" });
  await touch(page, await center(panel));
  await idle(page);
  await shown();
  expect(await playing()).toBe(true);
  await page.keyboard.press("i");
  await expect(panel).toHaveCount(0);

  // A tap beside an open menu closes the menu and nothing else.
  await page.getByRole("button", { name: "Quality" }).tap();
  const sheet = page.getByRole("dialog", { name: "Quality" });
  await expect(sheet).toBeVisible();
  await touch(page, { x: middle.x, y: 150 });
  await expect(sheet).toHaveCount(0);
  await shown();
  expect(await playing()).toBe(true);

  // Paused with the button, the controls stay whatever is tapped, and Play is the way on.
  await page.getByRole("button", { name: "Pause", exact: true }).tap();
  await expect.poll(playing).toBe(false);
  await touch(page, middle);
  await idle(page);
  await shown();
  expect(await playing()).toBe(false);

  await page.mouse.click(middle.x, middle.y);
  await expect.poll(playing).toBe(true);
  await page.mouse.click(middle.x, middle.y);
  await expect.poll(playing).toBe(false);
  await leavePlayer(page);
});

const SCREENS: { name: string; path: string; ready: (page: Page) => Promise<void> }[] = [
  { name: "home", path: "/", ready: (p) => expect(p.getByRole("heading", { name: /Recently added/ }).first()).toBeVisible() },
  { name: "library", path: "/library/1", ready: (p) => expect(p.locator("main a[href^='/item/']").first()).toBeVisible() },
  { name: "library-list", path: "/library/1?view=list", ready: (p) => expect(p.getByRole("row").nth(1)).toBeVisible() },
  { name: "item", path: "/item/1", ready: (p) => expect(p.getByRole("heading", { level: 1 })).toBeVisible() },
  { name: "search", path: "/search?q=test", ready: (p) => expect(p.locator("main a[href^='/item/']").first()).toBeVisible() },
  { name: "settings", path: "/settings", ready: (p) => expect(p.getByRole("heading", { level: 1 })).toBeVisible() },
  { name: "settings-display", path: "/settings/display", ready: (p) => expect(p.getByText("TV layout")).toBeVisible() },
  { name: "settings-subtitles", path: "/settings/subtitles", ready: (p) => expect(p.getByText("Subtitle size")).toBeVisible() },
];

for (const screen of SCREENS) {
  test(`touch targets ≥ 44×44: ${screen.name}`, async ({ page }) => {
    await signIn(page);
    await page.goto(screen.path);
    await screen.ready(page);
    await settled(page);
    expect(await page.evaluate(() => matchMedia("(pointer: coarse)").matches), "a coarse pointer").toBe(true);
    // Whole page, a screen at a time.
    const found = new Set<string>();
    const height = await page.evaluate(() => document.documentElement.scrollHeight);
    for (let y = 0; y < Math.min(height, 6000); y += 700) {
      await page.evaluate((top) => window.scrollTo(0, top), y);
      await idle(page);
      for (const t of await smallTargets(page)) found.add(t);
    }
    expect([...found]).toEqual([]);
  });
}
