import { expect, type Page } from "@playwright/test";
import { fakeLog, installDirectShell, leavePlayer } from "./fakePlayer";
import { openPlayer, showControls, signIn, signInAs } from "./fixtures";
import { test } from "./test";
import { idle, opened, settled } from "./wait";

/**
 * Touch targets (DESIGN.md §6.1, §12.2): everything a finger can press is at least 44×44. The
 * phone's spec and the tablet's (touch.spec.ts, touch-tablet.spec.ts) run the same tests.
 */

/** Interactive elements on screen smaller than 44×44. */
export const smallTargets = (page: Page) =>
  page.evaluate(() => {
    const MIN = 44 - 0.5;
    const SEL =
      "a[href], button, input:not([type=hidden]), select, textarea, [role=button], [role=checkbox], [role=switch], [role=radio], [role=slider], [role=tab], [role=combobox], [role=option], [role^=menuitem]";
    const out: string[] = [];
    for (const el of Array.from(document.querySelectorAll<HTMLElement>(SEL))) {
      if (el.closest("[aria-hidden=true]")) continue; // duplicates of a bigger target (card captions)
      const style = getComputedStyle(el);
      if (style.visibility === "hidden" || style.pointerEvents === "none") continue;
      if (el.tagName === "A" && el.closest("p")) continue; // links inside a sentence (WCAG 2.5.8 inline)
      // A slider is pressed anywhere on it: its target is the whole of it, not the thumb.
      const slider = el.getAttribute("role") === "slider" ? el.parentElement?.closest("[data-orientation]") : null;
      let r = (slider ?? el).getBoundingClientRect();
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

const nothingSmall = async (page: Page, what: string) => expect(await smallTargets(page), what).toEqual([]);

/** What is too small on the whole page, a screen at a time. */
async function smallOnPage(page: Page) {
  expect(await page.evaluate(() => matchMedia("(pointer: coarse)").matches), "a coarse pointer").toBe(true);
  const found = new Set<string>();
  const height = await page.evaluate(() => document.documentElement.scrollHeight);
  for (let y = 0; y < Math.min(height, 6000); y += 700) {
    await page.evaluate((top) => window.scrollTo(0, top), y);
    await idle(page);
    for (const t of await smallTargets(page)) found.add(t);
  }
  return [...found];
}

async function sample(page: Page, title: string, kind: string): Promise<number> {
  const found = (await (await page.request.get(`/api/v1/search?q=${encodeURIComponent(title)}&limit=20`)).json()) as { id: number; title: string; kind: string }[];
  const item = found.find((i) => i.title === title && i.kind === kind);
  expect(item, `sample ${kind} ${title} (dev/scripts/gen-media.sh)`).toBeTruthy();
  return item!.id;
}

export function touchTargetTests() {
  for (const screen of SCREENS) {
    test(`touch targets ≥ 44×44: ${screen.name}`, async ({ page }) => {
      await signIn(page);
      await page.goto(screen.path);
      await screen.ready(page);
      await settled(page);
      expect(await smallOnPage(page)).toEqual([]);
    });
  }

  test("touch targets ≥ 44×44: a series' season tabs", async ({ page }) => {
    await signIn(page);
    await page.goto(`/item/${await sample(page, "Test Pattern Show", "series")}`);
    await expect(page.getByRole("tab").first()).toBeVisible();
    await settled(page);
    expect(await smallOnPage(page)).toEqual([]);
  });

  test("touch targets ≥ 44×44: a file's details, with its path to copy", async ({ page }, info) => {
    await signIn(page);
    const movie = await sample(page, "Test Pattern One", "movie");
    // Whether the panel is open is remembered with the account: this one is the test's own.
    await signInAs(page, `targets-details-${info.project.name}-${info.repeatEachIndex}`);
    await page.goto(`/item/${movie}`);
    const details = page.getByRole("button", { name: "Technical details" });
    await expect(details).toBeVisible();
    if ((await details.getAttribute("aria-expanded")) === "false") await details.tap();
    await expect(page.getByRole("button", { name: /^Copy / }).first()).toBeVisible();
    await settled(page);
    expect(await smallOnPage(page)).toEqual([]);
  });

  test("touch targets ≥ 44×44: the player, its panel and its menus", async ({ page }, info) => {
    await signIn(page);
    const movie = await sample(page, "Subtitle Test", "movie");
    await signInAs(page, `targets-${info.project.name}-${info.repeatEachIndex}`);
    await installDirectShell(page);
    await openPlayer(page, movie, { orResume: true });
    await expect.poll(async () => (await fakeLog(page)).loads.length).toBe(1);
    // Paused, the controls stay.
    await showControls(page);
    await page.getByRole("button", { name: "Pause", exact: true }).tap();
    await expect(page.getByRole("slider", { name: "Seek" })).toBeVisible();
    await nothingSmall(page, "the controls");
    if (info.project.name !== "xs") {
      // The volume slider shows with focus near it; phones have only the icon.
      await page.getByRole("button", { name: "Mute" }).focus();
      await expect(page.getByRole("slider", { name: "Volume" })).toBeVisible();
      await expect.poll(() => page.getByRole("slider", { name: "Volume" }).evaluate((el) => getComputedStyle(el).pointerEvents)).toBe("auto");
      await nothingSmall(page, "the volume slider");
    }
    await page.getByRole("button", { name: "Subtitles", exact: true }).tap();
    const menu = page.getByRole(info.project.name === "xs" ? "dialog" : "menu", { name: "Subtitles" });
    await opened(menu);
    await nothingSmall(page, "the subtitles menu");
    await page.keyboard.press("Escape");
    await expect(menu).toHaveCount(0);
    await leavePlayer(page);
  });

  test("touch targets ≥ 44×44: a toast with Undo", async ({ page }) => {
    await signIn(page);
    // The mark is answered here, so the shared server's watched state doesn't change.
    await page.route(/\/api\/v1\/items\/\d+\/played$/, (route) => route.fulfill({ status: 204 }));
    await page.goto("/library/1");
    const card = page.locator("main a[href^='/item/'][title]").first();
    await expect(card).toBeVisible();
    await settled(page);
    await card.focus();
    await page.keyboard.press("w");
    await expect(page.getByRole("button", { name: "Undo" })).toBeVisible();
    await nothingSmall(page, "a toast");
  });

  test("touch targets ≥ 44×44: the command palette", async ({ page }) => {
    await signIn(page);
    await page.goto("/libraries");
    await expect(page.locator("main a[href^='/library/']").first()).toBeVisible();
    await page.keyboard.press("Control+k");
    const palette = page.getByRole("dialog", { name: "Command palette" });
    await opened(palette);
    await expect(palette.getByRole("option").first()).toBeVisible();
    await nothingSmall(page, "the palette");
  });

  test("touch targets ≥ 44×44: the problems indicator and its panel", async ({ page }) => {
    await signIn(page);
    await page.route("**/api/v1/system/problems", (route) =>
      route.fulfill({ json: [{ code: "plugin_stopped", severity: "error", detail: "error while executing at wasm backtrace: 0: 0x1f2a", params: { plugin: "fake_1", name: "Notifier" } }] }),
    );
    await page.goto("/libraries");
    const problems = page.getByRole("button", { name: /problem/ });
    await expect(problems).toBeVisible();
    await settled(page);
    await nothingSmall(page, "the indicator");
    await problems.tap();
    await opened(page.getByRole("dialog", { name: "Server problems" }));
    await nothingSmall(page, "its panel");
  });
}
