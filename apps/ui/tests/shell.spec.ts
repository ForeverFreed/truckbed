import { expect, test, type Page } from "@playwright/test";

/**
 * App shell and navigation behaviour (DESIGN.md §5, PLAN.md Track D2): Back closes overlays
 * first, scroll comes back on Back, the sidebar remembers its state, search lives in the URL.
 * Runs at every tier; tests that need a sidebar or a long page skip where they don't apply.
 */

async function signIn(page: Page) {
  const res = await page.request.post("/api/v1/auth/login", {
    data: { username: process.env.E2E_USER, password: process.env.E2E_PASSWORD, client: "playwright" },
  });
  expect(res.ok()).toBeTruthy();
}

/** The 260-title Catalog library (gen-media many/). */
async function catalogPath(page: Page) {
  const libs = (await (await page.request.get("/api/v1/libraries")).json()) as { id: number; name: string }[];
  const catalog = libs.find((l) => l.name === "Catalog");
  expect(catalog, "Catalog library (dev/scripts/ui-e2e.sh)").toBeTruthy();
  return `/library/${catalog!.id}`;
}

const isPhone = (page: Page) => page.viewportSize()!.width < 900;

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
  await box.fill("winter");
  await expect(page).toHaveURL(/q=winter/);
  await expect(page.getByRole("link", { name: /Winter Atlas/ })).toBeVisible();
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
