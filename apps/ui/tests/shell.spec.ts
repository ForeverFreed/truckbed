import { expect, test, type Page } from "@playwright/test";
import { signIn } from "./fixtures";

/**
 * App shell and navigation behavior (DESIGN.md §5): Back closes overlays
 * first, scroll comes back on Back, the sidebar remembers its state, search lives in the URL.
 * Runs at every tier; tests that need a sidebar or a long page skip where they don't apply.
 */

/** The 260-title Catalog library (gen-media many/). */
async function catalogPath(page: Page) {
  const libs = (await (await page.request.get("/api/v1/libraries")).json()) as { id: number; name: string }[];
  const catalog = libs.find((l) => l.name === "Catalog");
  expect(catalog, "Catalog library (dev/scripts/ui-e2e.sh)").toBeTruthy();
  return `/library/${catalog!.id}`;
}

const isPhone = (page: Page) => page.viewportSize()!.width < 900;

test("a missing library or page names itself in the browser tab", async ({ page }) => {
  await signIn(page);
  await page.goto("/library/999999");
  await expect(page.getByRole("heading", { name: "This library no longer exists" })).toBeVisible();
  await expect(page).toHaveTitle(/^This library no longer exists/);
  await page.goto("/no-such-page");
  await expect(page.getByRole("heading", { name: "There's nothing here" })).toBeVisible();
  await expect(page).toHaveTitle(/^There's nothing here/);
});

test("a library is a page while your preferences load, not a blank screen", async ({ page }) => {
  await signIn(page);
  // The preferences answer only once the page has been looked at.
  let release = () => {};
  const held = new Promise<void>((resolve) => (release = resolve));
  await page.route("**/api/v1/me/preferences", async (route) => {
    if (route.request().method() === "GET") await held;
    await route.fallback();
  });
  await page.goto(await catalogPath(page));
  await expect(page.getByRole("heading", { level: 1, name: "Catalog" })).toBeVisible();
  release();
  await expect(page.locator("main a[href^='/item/']").first()).toBeVisible();
});

test("with no libraries, the Libraries page offers to add one to someone who can", async ({ page }) => {
  await signIn(page);
  await page.route("**/api/v1/libraries", (route) => (route.request().method() === "GET" ? route.fulfill({ json: [] }) : route.fallback()));
  await page.goto("/libraries");
  const main = page.getByRole("main");
  await expect(main.getByRole("heading", { name: "No libraries yet" })).toBeVisible();
  await expect(main.getByText("Add a folder of movies or shows to get started.")).toBeVisible();
  await expect(main.getByRole("link", { name: "Add library" })).toHaveAttribute("href", "/admin/libraries?add=1");
});

test("Back closes a dialog before leaving the page", async ({ page }) => {
  await signIn(page);
  await page.goto("/");
  await page.goto("/settings/profile");
  await page.getByRole("button", { name: "Change password" }).click();
  const dialog = page.getByRole("dialog", { name: "Change password" });
  await expect(dialog).toBeVisible();
  await page.goBack();
  await expect(dialog).toBeHidden();
  await expect(page).toHaveURL(/\/settings\/profile$/);
  // Closing with Esc leaves no stray history entry: one Back now leaves the page.
  await page.getByRole("button", { name: "Change password" }).click();
  await expect(dialog).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(dialog).toBeHidden();
  await page.goBack();
  await expect(page).not.toHaveURL(/\/settings\/profile$/);
});

test("Back closes a dialog on a page reloaded while one was open", async ({ page }) => {
  await signIn(page);
  await page.goto("/");
  await page.goto("/settings/profile");
  const open = page.getByRole("button", { name: "Change password" });
  const dialog = page.getByRole("dialog", { name: "Change password" });
  await open.click();
  await expect(dialog).toBeVisible();
  // The history entry of the open dialog outlives the reload; the dialog doesn't.
  await page.reload();
  await expect(open).toBeVisible();
  await expect(dialog).toBeHidden();
  await open.click();
  await expect(dialog).toBeVisible();
  await page.goBack();
  await expect(dialog).toBeHidden();

  // The same for a dialog's entry the viewer comes back to with Forward, after a reload below it.
  await page.goBack();
  await expect(page).toHaveURL(/\/settings\/profile$/);
  await page.reload();
  await page.goForward();
  await open.click();
  await expect(dialog).toBeVisible();
  await page.goBack();
  await expect(dialog).toBeHidden();
  await expect(page).toHaveURL(/\/settings\/profile$/);
});

test("Back restores the library scroll position", async ({ page }) => {
  await signIn(page);
  await page.goto(await catalogPath(page));
  await expect(page.locator("main a[href^='/item/']").first()).toBeVisible();
  // Programmatic, not mouse.wheel: wheel scrolling animates and would still be running
  // after the click below, fighting the new page's reset to the top.
  await page.evaluate(() => window.scrollTo(0, 2400));
  await expect.poll(() => page.evaluate(() => window.scrollY)).toBeGreaterThan(1500);
  const before = await page.evaluate(() => window.scrollY);
  // Click a card inside the viewport, from the page: Playwright's click would first scroll
  // to its target, and virtualized overscan rows above the fold also count as "visible".
  // Polled: after a programmatic scroll the virtual rows move on the next render.
  await expect
    .poll(() =>
      page.evaluate(() => {
        if (!location.pathname.startsWith("/library/")) return true;
        const card = [...document.querySelectorAll<HTMLAnchorElement>("main a[href^='/item/']")].find((a) => {
          const r = a.getBoundingClientRect();
          return r.top > 100 && r.bottom < window.innerHeight;
        });
        card?.click();
        return Boolean(card);
      }),
    )
    .toBe(true);
  // (The library page has an h1 too: wait for the URL, not just a heading.)
  await expect(page).toHaveURL(/\/item\//);
  await expect(page.getByRole("heading", { level: 1 })).toBeVisible();
  await expect.poll(() => page.evaluate(() => window.scrollY)).toBeLessThan(50);
  await page.goBack();
  await expect(page).toHaveURL(/\/library\//);
  await expect.poll(() => page.evaluate(() => window.scrollY)).toBeGreaterThan(before - 50);
  expect(await page.evaluate(() => window.scrollY)).toBeLessThan(before + 50);
});

test("phones: the top bar leads back from a library, a title and the settings pages", async ({ page }) => {
  test.skip(!isPhone(page), "the top bar's back link: phones");
  await signIn(page);
  const library = await catalogPath(page);
  const topBar = page.getByRole("banner");

  // The tabs' own pages have the logo there instead.
  await page.goto("/libraries");
  await expect(topBar.getByRole("link", { name: "TruckBed" })).toBeVisible();
  await expect(topBar.getByRole("link", { name: /^Back/ })).toHaveCount(0);

  // Libraries → a library → a title, and back up; the library returns where it was left.
  await page.locator(`main a[href='${library}']`).click();
  await expect(page).toHaveURL(new RegExp(`${library}$`));
  await expect(topBar.getByRole("link", { name: "Back to Libraries" })).toBeVisible();
  // The library belongs to the Libraries tab.
  await expect(page.getByRole("navigation", { name: "Main" }).getByRole("link", { name: "Libraries" })).toHaveAttribute("aria-current", "page");
  await expect(page.locator("main a[href^='/item/']").first()).toBeVisible();
  await page.evaluate(() => window.scrollTo(0, 1600));
  await expect.poll(() => page.evaluate(() => window.scrollY)).toBeGreaterThan(1000);
  const before = await page.evaluate(() => window.scrollY);
  await expect
    .poll(() =>
      page.evaluate(() => {
        if (!location.pathname.startsWith("/library/")) return true;
        const card = [...document.querySelectorAll<HTMLAnchorElement>("main a[href^='/item/']")].find((a) => {
          const r = a.getBoundingClientRect();
          return r.top > 100 && r.bottom < window.innerHeight;
        });
        card?.click();
        return Boolean(card);
      }),
    )
    .toBe(true);
  await expect(page).toHaveURL(/\/item\//);
  await topBar.getByRole("link", { name: "Back", exact: true }).click();
  await expect(page).toHaveURL(new RegExp(`${library}$`));
  await expect.poll(() => page.evaluate(() => window.scrollY)).toBeGreaterThan(before - 50);
  await topBar.getByRole("link", { name: "Back to Libraries" }).click();
  await expect(page).toHaveURL(/\/libraries$/);

  // Profile → Server settings → a page, and back up one step at a time.
  await page.goto("/settings");
  await expect(page.getByRole("heading", { level: 1, name: "My settings" })).toBeVisible();
  await expect(topBar.getByRole("link", { name: /^Back/ })).toHaveCount(0);
  await page.getByRole("link", { name: "Server settings" }).click();
  await expect(page).toHaveURL(/\/admin$/);
  await expect(topBar.getByRole("link", { name: "Back to My settings" })).toBeVisible();
  await page.getByRole("link", { name: "Networking" }).click();
  await expect(page).toHaveURL(/\/admin\/networking$/);
  await topBar.getByRole("link", { name: "Back to Server settings" }).click();
  await expect(page).toHaveURL(/\/admin$/);
  await topBar.getByRole("link", { name: "Back to My settings" }).click();
  await expect(page).toHaveURL(/\/settings$/);
  await page.getByRole("link", { name: "Display" }).click();
  await expect(page).toHaveURL(/\/settings\/display$/);
  await topBar.getByRole("link", { name: "Back to My settings" }).click();
  await expect(page).toHaveURL(/\/settings$/);
});

test("phones: a tab's own tap goes to its first page, then to the top of it", async ({ page }) => {
  test.skip(!isPhone(page), "the tab bar: phones");
  await signIn(page);
  const tab = page.getByRole("navigation", { name: "Main" }).getByRole("link", { name: "Libraries" });
  await page.goto(await catalogPath(page));
  await expect(page.locator("main a[href^='/item/']").first()).toBeVisible();
  await tab.click();
  await expect(page).toHaveURL(/\/libraries$/);
  await expect(page.locator("main a[href^='/library/']").first()).toBeVisible();
  // On the first page already: the same tap stays there, at the top. A short screen makes the list scroll.
  await page.setViewportSize({ width: page.viewportSize()!.width, height: 320 });
  await page.evaluate(() => window.scrollTo(0, 10_000));
  await expect.poll(() => page.evaluate(() => window.scrollY)).toBeGreaterThan(0);
  const entries = await page.evaluate(() => history.length);
  await tab.click();
  await expect.poll(() => page.evaluate(() => window.scrollY)).toBe(0);
  await expect(page).toHaveURL(/\/libraries$/);
  expect(await page.evaluate(() => history.length)).toBe(entries);
});

test("a deep library page loads its items (virtualized paging)", async ({ page }) => {
  await signIn(page);
  await page.goto(await catalogPath(page));
  await expect(page.locator("main a[href^='/item/']").first()).toBeVisible();
  await page.keyboard.press("End");
  // The last titles alphabetically come from the final page of results.
  await expect(page.getByRole("link", { name: /Winter Voyage/ })).toBeVisible({ timeout: 10000 });
});

test("sidebar collapse is remembered", async ({ page }) => {
  test.skip(isPhone(page), "phones use the tab bar");
  await signIn(page);
  await page.goto("/");
  const sidebar = page.getByRole("complementary", { name: "Navigation" });
  const toggle = sidebar.getByRole("button", { name: /Collapse sidebar|Expand sidebar/ });
  const before = (await sidebar.boundingBox())!.width;
  await toggle.click();
  await expect.poll(async () => (await sidebar.boundingBox())?.width).not.toBe(before);
  const after = (await sidebar.boundingBox())!.width;
  await page.reload();
  // Auth/bootstrap can briefly render nothing after the reload; wait for the shell first.
  // The poll reads the box optionally: it can vanish for a frame while the shell re-mounts.
  await expect(sidebar).toBeVisible();
  await expect.poll(async () => (await sidebar.boundingBox())?.width).toBe(after);
  // Put it back for other tests sharing this browser storage.
  await sidebar.getByRole("button", { name: /Collapse sidebar|Expand sidebar/ }).click();
});

test("search query lives in the URL", async ({ page }) => {
  await signIn(page);
  await page.goto("/search");
  const box = page.getByRole("searchbox", { name: "Search titles" });
  // The results count is a live region that is there before the first query, so it's announced.
  const count = page.locator("main p[aria-live=polite]");
  await expect(count).toHaveCount(1);
  await expect(count).toBeEmpty();
  await box.fill("winter");
  await expect(page).toHaveURL(/q=winter/);
  await expect(page.getByRole("link", { name: /Winter Atlas/ })).toBeVisible();
  await expect(count).toHaveText(/^\d+ results?$/);
  await page.reload();
  await expect(box).toHaveValue("winter");
  await expect(page.getByRole("link", { name: /Winter Atlas/ })).toBeVisible();
  await box.fill("zzzz-nothing");
  await expect(page.getByText(/No results for/)).toBeVisible();
});

test("typing in a search box that updates the URL keeps focus", async ({ page }) => {
  await signIn(page);
  // Slower than the title search's debounce, so every keystroke rewrites the URL.
  await page.goto("/search");
  const titles = page.getByRole("searchbox", { name: "Search titles" });
  await titles.click();
  await titles.pressSequentially("wint", { delay: 350 });
  await expect(page).toHaveURL(/q=wint/);
  await expect(titles).toBeFocused();
  await expect(titles).toHaveValue("wint");

  // Settings search rewrites the URL on every keystroke; phones search from the page list.
  const phone = page.viewportSize()!.width < 900;
  await page.goto(phone ? "/admin" : "/admin/general");
  const settings = page.getByRole("searchbox", { name: "Search Server" });
  await settings.click();
  await settings.pressSequentially("segm", { delay: 50 });
  await expect(settings).toBeFocused();
  await expect(settings).toHaveValue("segm");
  await expect(page).toHaveURL(/q=segm/);
});

test("a search box follows the URL when something else changes it", async ({ page }) => {
  await signIn(page);
  // Title search: the Search link drops the query, and the box empties with it.
  await page.goto("/search?q=winter");
  const titles = page.getByRole("searchbox", { name: "Search titles" });
  await expect(titles).toHaveValue("winter");
  await expect(page.getByRole("link", { name: /Winter Atlas/ })).toBeVisible();
  await page.getByRole("navigation", { name: "Main" }).last().getByRole("link", { name: "Search", exact: true }).click();
  await expect(titles).toHaveValue("");
  await expect(page.getByRole("link", { name: /Winter Atlas/ })).toHaveCount(0);
  // Typing still reaches the URL afterwards, and nothing puts the old query back.
  await titles.fill("atlas");
  await expect(page).toHaveURL(/\/search\?q=atlas$/);
  await expect(titles).toHaveValue("atlas");

  // A library's filter box, when the query leaves the URL without the page being left.
  const catalog = await catalogPath(page);
  await page.goto(`${catalog}?q=winter`);
  const filter = page.getByRole("searchbox", { name: "Filter Catalog" });
  await expect(filter).toHaveValue("winter");
  await page.evaluate((to) => {
    history.pushState(null, "", to);
    window.dispatchEvent(new PopStateEvent("popstate"));
  }, catalog);
  await expect(page).toHaveURL(new RegExp(`${catalog}$`));
  await expect(filter).toHaveValue("");
});

test("shelf arrows only show where the row can scroll", async ({ page }) => {
  await signIn(page);
  await page.goto("/");
  // The small Movies library fits on one line at most tiers; the 260-title Catalog never does.
  const rows = page.locator("main section[aria-label]").filter({ has: page.locator("ul") });
  await expect(rows.filter({ hasText: "Catalog" }).locator("ul li").first()).toBeVisible();
  for (const row of await rows.all()) {
    const list = row.locator("ul").first();
    await expect(list.locator("li").first()).toBeVisible();
    const overflows = await list.evaluate((el) => el.scrollWidth > el.clientWidth + 1);
    await expect(row.getByRole("button", { name: "Scroll back" })).toHaveCount(0);
    await expect(row.getByRole("button", { name: "Scroll forward" })).toHaveCount(overflows ? 1 : 0);
  }
  // Scrolled to its end, an overflowing row offers only the way back.
  const catalog = rows.filter({ hasText: "Catalog" }).first();
  await catalog.locator("ul").first().evaluate((el) => el.scrollTo({ left: el.scrollWidth }));
  await expect(catalog.getByRole("button", { name: "Scroll back" })).toHaveCount(1);
  await expect(catalog.getByRole("button", { name: "Scroll forward" })).toHaveCount(0);
});

/** A status bar and a gesture bar, as a native shell reports them (`--shell-safe-*` on <html>). */
const setSafeArea = (page: Page, top: number, bottom: number) =>
  page.evaluate(
    ([t, b]) => {
      document.documentElement.style.setProperty("--shell-safe-top", `${t}px`);
      document.documentElement.style.setProperty("--shell-safe-bottom", `${b}px`);
    },
    [top, bottom],
  );

test("a list's header sticks right below the top bar, whatever the bar keeps clear of", async ({ page }, info) => {
  await signIn(page);
  await page.goto(`${await catalogPath(page)}?view=list&sort=title&order=asc`);
  const head = page.getByRole("grid").getByRole("rowgroup").first();
  await expect(head).toBeVisible();
  // TVs have an overscan margin above the bar instead of a safe-area inset.
  if (info.project.name !== "tv") await setSafeArea(page, 24, 0);
  await page.evaluate(() => window.scrollTo(0, 3000));
  await expect.poll(() => page.evaluate(() => window.scrollY)).toBeGreaterThan(1500);
  const gap = async () => {
    const bar = await page.locator("header").first().boundingBox();
    const box = await head.boundingBox();
    return bar && box ? Math.round(box.y - (bar.y + bar.height)) : null;
  };
  await expect.poll(gap, "gap between the top bar's bottom edge and the stuck table header").toBe(0);
});

test("offline: the banner sticks under the top bar, with the list's header under it", async ({ page }, info) => {
  await signIn(page);
  await page.goto(`${await catalogPath(page)}?view=list&sort=title&order=asc`);
  const head = page.getByRole("grid").getByRole("rowgroup").first();
  await expect(head).toBeVisible();
  if (info.project.name !== "tv") await setSafeArea(page, 24, 0);
  // The server stops answering: the health probe would otherwise bring the page back online.
  await page.route("**/health", (route) => route.abort("connectionrefused"));
  await page.evaluate(() => window.dispatchEvent(new Event("offline")));
  const banner = page.getByRole("status").filter({ hasText: "Can't reach the server" });
  await expect(banner).toBeVisible();
  await page.evaluate(() => window.scrollTo(0, 3000));
  await expect.poll(() => page.evaluate(() => window.scrollY)).toBeGreaterThan(1500);
  const edges = async () => {
    const bar = await page.locator("header").first().boundingBox();
    const mid = await banner.boundingBox();
    const box = await head.boundingBox();
    if (!bar || !mid || !box) return null;
    return { bannerBelowBar: Math.round(mid.y - (bar.y + bar.height)), headerBelowBanner: Math.round(box.y - (mid.y + mid.height)), bannerHeight: Math.round(mid.height) > 0 };
  };
  await expect.poll(edges, "gaps between the top bar, the offline banner and the stuck table header").toEqual({ bannerBelowBar: 0, headerBelowBanner: 0, bannerHeight: true });
});

test("the top progress line keeps clear of the status bar and the overscan margin", async ({ page }, info) => {
  await signIn(page);
  await page.goto("/");
  await expect(page.locator("#main")).toBeVisible();
  const tv = info.project.name === "tv";
  if (!tv) await setSafeArea(page, 24, 0);
  const view = page.viewportSize()!;
  const line = () =>
    page.evaluate(() => {
      const el = Array.from(document.querySelectorAll<HTMLElement>("#root > [aria-hidden='true'], body > [aria-hidden='true']")).find((e) => getComputedStyle(e).position === "fixed");
      if (!el) return null;
      const css = getComputedStyle(el);
      return { top: parseFloat(css.top), left: parseFloat(css.left), right: parseFloat(css.right) };
    });
  const x = tv ? view.width * 0.05 : 0;
  await expect.poll(line, "the top progress line's offsets").toEqual({ top: tv ? view.height * 0.05 : 24, left: x, right: x });
});

test("layers at the bottom edge stay above the tab bar, the overscan margin and the gesture bar", async ({ page }, info) => {
  await signIn(page);
  await page.goto("/admin/general");
  const name = page.getByLabel("Server name");
  await expect(name).toBeVisible();
  const tv = info.project.name === "tv";
  const phone = isPhone(page);
  if (!tv) await setSafeArea(page, 0, 20);
  const view = page.viewportSize()!;
  // What the bottom edge holds: the phone tab bar with the gesture bar under it, a TV's
  // overscan margin, or the gesture bar alone.
  const edge = phone ? Math.round((await page.getByRole("navigation", { name: "Main" }).last().boundingBox())!.height) : tv ? view.height * 0.05 : 20;
  if (phone) expect(edge).toBe(64 + 20);

  // The toast viewport: 12px above the tab bar on phones, 24px in from the corner elsewhere.
  const toasts = page.getByRole("region", { name: /^Notifications/ }).locator("ol");
  await expect(toasts).toHaveCSS("bottom", `${edge + (phone ? 12 : 24)}px`);
  if (!phone) await expect(toasts).toHaveCSS("left", `${(tv ? view.width * 0.05 : 0) + 24}px`);

  // The sticky save bar. The screen is cut off a little above where the bar would sit at the
  // end of its form, so it has to stick, with the form's top still on screen.
  await name.fill(`${await name.inputValue()} (edited)`);
  const bar = page.getByRole("region", { name: "Unsaved changes" });
  await expect(bar).toBeVisible();
  await page.evaluate(() => window.scrollTo(0, 0));
  const short = Math.floor((await bar.boundingBox())!.y) - 60;
  await page.setViewportSize({ width: view.width, height: short });
  await expect
    .poll(async () => {
      const box = await bar.boundingBox();
      return box ? Math.round(short - (box.y + box.height)) : null;
    }, `space between the save bar and the bottom of a ${short}px high screen`)
    .toBe(tv ? Math.round(short * 0.05) : edge);
  await bar.getByRole("button", { name: "Discard" }).click();
  await expect(bar).toHaveCount(0);
});
