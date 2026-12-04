import { expect, test, type Page } from "@playwright/test";
import { idle, settled } from "./wait";

/**
 * DESIGN.md §16: moving focus or hovering one card MUST NOT re-render its row or grid (weak TV
 * CPUs). Measured in 10-foot mode on the production build, through the React DevTools hook:
 * React reports every commit to `__REACT_DEVTOOLS_GLOBAL_HOOK__` (production builds too), so a
 * tiny hook installed before the app loads counts which components rendered. Nothing is added
 * to the app's bundle. Components are told apart by the DOM they render (names are minified):
 * a row is the component whose first element is a shelf's <section>, the grid is
 * `[data-nav-group=grid]`, a card is the element holding the card link.
 */

// eslint-disable-next-line no-empty-pattern
test.beforeEach(({}, info) => test.skip(info.project.name !== "tv", "TV-mode profiling: tv tier"));

async function signIn(page: Page) {
  const res = await page.request.post("/api/v1/auth/login", {
    data: { username: process.env.E2E_USER, password: process.env.E2E_PASSWORD, client: "playwright" },
  });
  expect(res.ok()).toBeTruthy();
}

/** Runs in the page before any script: the hook, and render counts by kind on `window.__renders`. */
function installHook() {
  type Fiber = { tag: number; type: unknown; flags: number; child: Fiber | null; sibling: Fiber | null; alternate: Fiber | null; stateNode: unknown };
  const counts: Record<string, number> = { row: 0, grid: 0, card: 0, other: 0 };
  const w = window as unknown as Record<string, unknown>;
  w.__renders = counts;
  // React's fiber tags for components that run user code, and its "this fiber rendered" flag.
  const COMPONENT_TAGS = new Set([0, 1, 11, 14, 15]);
  const PERFORMED_WORK = 1;
  const HOST = 5;
  const firstElement = (f: Fiber): Element | null => {
    for (let c: Fiber | null = f; c; c = c.child) if (c.tag === HOST) return c.stateNode as Element;
    return null;
  };
  const kind = (f: Fiber) => {
    const el = firstElement(f);
    if (!el) return "other";
    if (el.tagName === "SECTION" && el.querySelector("[data-nav-group=row]")) return "row";
    if (el.getAttribute("data-nav-group") === "grid") return "grid";
    if (el.tagName === "DIV" && el.querySelector(":scope > div > a[aria-keyshortcuts]")) return "card";
    return "other";
  };
  // Walk only what this commit touched: a subtree whose child list wasn't cloned didn't render.
  const visit = (f: Fiber) => {
    if (COMPONENT_TAGS.has(f.tag) && f.flags & PERFORMED_WORK) counts[kind(f)]!++;
    if (f.alternate && f.child === f.alternate.child) return;
    for (let c = f.child; c; c = c.sibling) visit(c);
  };
  const renderers = new Map();
  w.__REACT_DEVTOOLS_GLOBAL_HOOK__ = {
    supportsFiber: true,
    isDisabled: false,
    renderers,
    inject(r: unknown) {
      renderers.set(renderers.size + 1, r);
      return renderers.size;
    },
    checkDCE() {},
    onScheduleFiberRoot() {},
    onCommitFiberUnmount() {},
    onPostCommitFiberRoot() {},
    onCommitFiberRoot(_id: number, root: { current: Fiber }) {
      visit(root.current);
    },
  };
}

const counts = (page: Page) => page.evaluate(() => ({ ...(window as unknown as { __renders: Record<string, number> }).__renders }));
const reset = (page: Page) => page.evaluate(() => Object.keys((window as unknown as { __renders: Record<string, number> }).__renders).forEach((k) => ((window as unknown as { __renders: Record<string, number> }).__renders[k] = 0)));

test("hovering and focusing cards re-renders neither the row nor the cards (home)", async ({ page }) => {
  await page.addInitScript(installHook);
  await signIn(page);
  await page.goto("/");
  // Every row (each loads on its own; one arriving late would count as renders below).
  for (const library of ["Catalog", "Movies", "Shows"]) await expect(page.getByRole("heading", { name: `Recently added in ${library}` })).toBeVisible();
  await settled(page);
  // The hook sees the app: rows and cards rendered while it loaded.
  const loaded = await counts(page);
  expect(loaded.row, JSON.stringify(loaded)).toBeGreaterThan(0);
  expect(loaded.card, JSON.stringify(loaded)).toBeGreaterThan(0);

  await reset(page);
  const cards = page.locator("main section a[aria-keyshortcuts]");
  for (let i = 0; i < 3; i++) {
    const box = (await cards.nth(i).boundingBox())!;
    await page.mouse.move(box.x + box.width / 2, box.y + box.height / 3);
    await idle(page);
  }
  await page.mouse.move(5, 5);
  await cards.first().focus();
  await page.keyboard.press("ArrowRight");
  await page.keyboard.press("ArrowRight");
  await page.keyboard.press("ArrowLeft");
  // Anything the hovers and key presses set off has been rendered by now.
  await idle(page);
  const after = await counts(page);
  console.log("home renders after hover and focus:", JSON.stringify(after));
  expect(after.card, JSON.stringify(after)).toBe(0);
  expect(after.row, JSON.stringify(after)).toBe(0);
});

test("hovering and focusing cards doesn't re-render the library grid", async ({ page }) => {
  await page.addInitScript(installHook);
  await signIn(page);
  await page.goto("/library/1");
  await expect(page.locator("main a[aria-keyshortcuts]").first()).toBeVisible();
  await settled(page);
  expect((await counts(page)).grid).toBeGreaterThan(0);

  await reset(page);
  const cards = page.locator("main a[aria-keyshortcuts]");
  for (let i = 0; i < 3; i++) {
    const box = (await cards.nth(i).boundingBox())!;
    await page.mouse.move(box.x + box.width / 2, box.y + box.height / 3);
    await idle(page);
  }
  await page.mouse.move(5, 5);
  await cards.first().focus();
  await page.keyboard.press("ArrowRight");
  await page.keyboard.press("ArrowLeft");
  // Anything the hovers and key presses set off has been rendered by now.
  await idle(page);
  const after = await counts(page);
  console.log("library renders after hover and focus:", JSON.stringify(after));
  expect(after.card, JSON.stringify(after)).toBe(0);
  expect(after.grid, JSON.stringify(after)).toBe(0);
});
