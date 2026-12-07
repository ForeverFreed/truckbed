import { expect, test, type Page } from "@playwright/test";
import { idle, settled } from "./wait";

/**
 * Touch (DESIGN.md §12.2) on a phone (the xs tier: touch, coarse pointer): pull-to-refresh,
 * press feedback, long-press menus as bottom sheets, and 44×44 touch targets on the main screens.
 */

// eslint-disable-next-line no-empty-pattern
test.beforeEach(({}, info) => test.skip(info.project.name !== "xs", "touch: phone tier"));

async function signIn(page: Page) {
  const res = await page.request.post("/api/v1/auth/login", {
    data: { username: process.env.E2E_USER, password: process.env.E2E_PASSWORD, client: "playwright" },
  });
  expect(res.ok()).toBeTruthy();
}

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
  expect(await layer.getAttribute("aria-hidden")).toBe("true");
  // Lifting the finger is the tap: the feedback goes and the row opens.
  await cdp.send("Input.dispatchTouchEvent", { type: "touchEnd", touchPoints: [] });
  await cdp.detach();
  await expect(page).toHaveURL(/\/library\/\d+$/);
  await expect(page.locator(".press-layer[data-on]")).toHaveCount(0);
});

test("a tap in the middle of a poster opens the title, not the Play button that focus brings up", async ({ page }) => {
  await signIn(page);
  await page.goto("/library/1");
  // A movie: its card has the centre Play button for hover and focus.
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
