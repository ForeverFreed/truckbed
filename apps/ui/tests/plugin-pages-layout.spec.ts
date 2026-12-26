import AxeBuilder from "@axe-core/playwright";
import { expect, type Page } from "@playwright/test";
import { WCAG_TAGS } from "./axe";
import { signIn } from "./fixtures";
import { type Bridge, fake, ID, inFrame, isPhone, navTo, openFromNav, pageFrame, SHOTS } from "./plugin-pages";
import { test } from "./test";
import { idle, settled } from "./wait";

/**
 * What a plugin's page is at each layout tier (docs/plugins.md, Pages; DESIGN.md §5.1): its entry
 * in the sidebar or on the Libraries tab, its frame on the screen, the tokens it gets, and how the
 * keyboard and a remote get in and out. What it may do is in plugin-pages.spec.ts.
 */

/** Whether this tier is the TV's (10-foot mode on). */
const isTvTier = (page: Page) => page.viewportSize()!.width >= 1920;

test("a plugin page has a navigation entry that opens it in a sandboxed frame", async ({ page }, info) => {
  await fake(page);
  await openFromNav(page, "Fake page");
  await expect(page).toHaveURL(`/plugin/${ID}/main`);
  const frame = await pageFrame(page, "Fake page");
  await expect(page.frameLocator('iframe[title="Fake page"]').getByRole("heading", { name: "Fake page heading" })).toBeVisible();
  await expect(page.getByRole("heading", { level: 1, name: "Fake page" })).toBeVisible();
  await expect(page).toHaveTitle(/^Fake page · /);
  if (isPhone(page)) {
    // Reached through the Libraries tab, which stays current; the top bar leads back to it.
    await expect(page.getByRole("navigation", { name: "Main" }).getByRole("link", { name: "Libraries" })).toHaveAttribute("aria-current", "page");
    await expect(page.getByRole("link", { name: "Back to Libraries" })).toBeVisible();
  } else {
    await expect(page.getByRole("navigation", { name: "Main" }).getByRole("link", { name: "Fake page", exact: true })).toHaveAttribute("aria-current", "page");
  }
  // The frame: exactly these permissions, no referrer, no features, named by the page's title.
  const iframe = page.locator('iframe[title="Fake page"]');
  await expect(iframe).toHaveAttribute("sandbox", "allow-scripts allow-forms");
  await expect(iframe).toHaveAttribute("referrerpolicy", "no-referrer");
  expect(await iframe.getAttribute("allow")).toBeNull();
  expect(await iframe.getAttribute("src")).toBeNull();
  // The app's policy and the bridge come before the plugin's markup; the plugin's <html> attributes survive.
  expect(await frame.evaluate(() => document.querySelector('meta[http-equiv="Content-Security-Policy"]')?.getAttribute("content"))).toBe(
    "default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; img-src data: blob: https://images.example.org; media-src data: blob:; font-src data:; connect-src 'none'; form-action 'none'; base-uri 'none'",
  );
  expect(await frame.evaluate(() => document.head.firstElementChild?.getAttribute("http-equiv"))).toBe("Content-Security-Policy");
  expect(await frame.evaluate(() => [document.compatMode, document.documentElement.lang, document.documentElement.className, document.title])).toEqual([
    "CSS1Compat",
    "en",
    "from-plugin",
    "Plugin's own title",
  ]);
  // Its origin is opaque: no cookies, no storage, nothing of the app's.
  expect(await frame.evaluate(() => window.origin)).toBe("null");
  // The picture from its own route, through the bridge.
  const pic = page.frameLocator('iframe[title="Fake page"]').getByRole("img", { name: "Fake picture" });
  await expect(pic).toHaveAttribute("src", /^blob:/);
  await expect.poll(() => pic.evaluate((img: HTMLImageElement) => img.complete && img.naturalWidth)).toBe(2);
  await settled(page);
  const axe = await new AxeBuilder({ page }).withTags(WCAG_TAGS).analyze();
  expect(axe.violations.map((v) => `${v.id}: ${v.nodes.map((n) => n.target.join(" ")).join(", ")}`)).toEqual([]);
  expect(await page.evaluate(() => document.documentElement.scrollWidth - window.innerWidth)).toBeLessThanOrEqual(0);
  // The frame fills the page: the window itself doesn't scroll.
  expect(await page.evaluate(() => document.documentElement.scrollHeight - window.innerHeight)).toBeLessThanOrEqual(0);
  await page.mouse.move(0, 0);
  await page.screenshot({ path: `${SHOTS}/page-${info.project.name}.png` });
});

test("without plugin pages there's no entry for them", async ({ page }) => {
  await signIn(page);
  await page.route("**/api/v1/ui/extensions", (route) => route.fulfill({ json: { plugins: [] } }));
  await page.goto(isPhone(page) ? "/libraries" : "/");
  await settled(page);
  await expect(page.getByRole("list", { name: "Plugin pages" })).toHaveCount(0);
  await expect(page.getByRole("heading", { name: "Plugin pages" })).toHaveCount(0);
});

test("the theme's tokens reach the page and follow the app's theme", async ({ page }) => {
  await fake(page);
  await page.goto(`/plugin/${ID}/main`);
  const frame = await pageFrame(page, "Fake page");
  const appToken = (name: string) => page.evaluate((n) => getComputedStyle(document.documentElement).getPropertyValue(n).trim(), name);
  const frameToken = (name: string) => frame.evaluate((n) => getComputedStyle(document.documentElement).getPropertyValue(n).trim(), name);
  for (const name of ["--bg", "--text-1", "--accent", "--space-4", "--radius-md", "--font-ui"]) expect(await frameToken(name), name).toBe(await appToken(name));
  expect(await frameToken("--text-body")).toContain("Atkinson Hyperlegible Next");
  // Layout tokens aren't part of it.
  expect(await frameToken("--sidebar-w")).toBe("");
  expect(await inFrame(frame, `return [truckbed.theme.colorScheme, truckbed.locale, truckbed.tv];`)).toEqual(["dark", "en", isTvTier(page)]);
  expect(await frame.evaluate(() => document.documentElement.style.getPropertyValue("color-scheme"))).toBe("dark");
  await frame.evaluate(() => {
    const w = window as unknown as { schemes: string[]; truckbed: Bridge };
    w.schemes = [];
    w.truckbed.onTheme((t) => w.schemes.push(t.colorScheme));
  });
  // The app wears another theme (what lib/theme.ts does): the page follows.
  const before = await appToken("--bg");
  await page.evaluate(() => {
    document.documentElement.setAttribute("data-theme", "light");
    document.documentElement.setAttribute("data-scheme", "light");
  });
  const light = await appToken("--bg");
  expect(light).not.toBe(before);
  await expect.poll(() => frameToken("--bg")).toBe(light);
  expect(await frame.evaluate(() => (window as unknown as { schemes: string[] }).schemes)).toEqual(["light"]);
  expect(await frame.evaluate(() => document.documentElement.style.getPropertyValue("color-scheme"))).toBe("light");
  await page.screenshot({ path: `${SHOTS}/page-light-${test.info().project.name}.png` });
});

test("Escape inside the page goes back, unless the page used it", async ({ page }) => {
  await fake(page);
  await page.goto("/search");
  await expect(page.getByRole("navigation", { name: "Main" })).toBeVisible();
  // In the app's own history, so there's somewhere to go back to.
  await navTo(page, "Fake page");
  const from = isPhone(page) ? "/libraries" : "/search";
  const frame = await pageFrame(page, "Fake page");
  await page.frameLocator('iframe[title="Fake page"]').getByRole("heading", { name: "Fake page heading" }).click();
  // The page keeps Escape for itself: nothing happens (a later message round trip shows the frame's handlers ran).
  await frame.evaluate(() => window.addEventListener("keydown", (e) => e.key === "Escape" && e.preventDefault(), { once: true }));
  await page.keyboard.press("Escape");
  await inFrame(frame, `return (await truckbed.fetch("/echo")).status;`);
  await idle(page);
  await expect(page).toHaveURL(`/plugin/${ID}/main`);
  await page.keyboard.press("Escape");
  await expect(page).toHaveURL(from);
});

test("Tab and the D-pad move into the page; Back leaves it", async ({ page }, info) => {
  await fake(page);
  await page.goto("/search");
  await expect(page.getByRole("navigation", { name: "Main" })).toBeVisible();
  await navTo(page, "Fake page");
  const from = isPhone(page) ? "/libraries" : "/search";
  const frame = await pageFrame(page, "Fake page");
  const inFrameFocus = () => frame.evaluate(() => [document.hasFocus(), document.activeElement?.id ?? ""]);
  if (info.project.name === "tv") {
    // A new page focuses <main>; the D-pad's first press enters the page's frame (its way in).
    await page.evaluate(() => document.getElementById("main")?.focus());
    await page.keyboard.press("ArrowDown");
    await expect.poll(() => page.evaluate(() => document.activeElement?.tagName)).toBe("IFRAME");
    expect((await inFrameFocus())[0]).toBe(true);
    // From here the keys are the page's own: the app's spatial navigation doesn't reach in.
    await page.keyboard.press("ArrowLeft");
    await idle(page);
    expect(await page.evaluate(() => document.activeElement?.tagName)).toBe("IFRAME");
  } else {
    // Tab goes from the page's title straight to the first control inside the frame.
    await page.getByRole("heading", { level: 1, name: "Fake page" }).click();
    await page.keyboard.press("Tab");
    await expect.poll(inFrameFocus).toEqual([true, "inside"]);
  }
  // Back (Escape inside the page) leaves it.
  await page.keyboard.press("Escape");
  await expect(page).toHaveURL(from);
});
