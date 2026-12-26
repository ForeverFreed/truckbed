import { expect, type Page, type Route } from "@playwright/test";
import { signIn } from "./fixtures";
import { test } from "./test";

/**
 * Branding (DESIGN.md §5.1, §11.1): the app shell, the signed-out pages and the browser tab show
 * the server's name, and its logo instead of TruckBed's mark. Every spec shares one server and
 * the shell has pixel baselines, so nothing here renames the server or uploads a logo:
 * `/system/info` and the logo are faked per test with `page.route`
 * (crates/api/tests/api/branding.rs uploads real ones).
 */

const NAME = "Riverside Media";
/** A 64 × 16 PNG: a logo four times as wide as it is tall. */
const PNG =
  "iVBORw0KGgoAAAANSUhEUgAAAEAAAAAQCAYAAACm53kpAAABK0lEQVR42u3WwUcfcBzG8f6SiBERsUNExBijQ8SIiOgQI8b4ETuMMUZEdBh5IiJihxERY0wdIsaIGPtHnr3+j30P78tzfB0+3+/U9OS2M3qmWc1NbjOvBT3Xom1Jy1rRC9tLvdKq1mzreq0Nbdq2tK0d7dreaE9v9c420b7e64Ptoz7psw5shzrSsb7YTnSqM53bLnSpr/pmu9K1bvTd9kM/dad724N+6bcebU/6o7+aGgADYAAEQAAEQAAUQAEUQAEEQAAEQAAUQAEUQAEEQAAEQAAUQAEUQAEEQAAEQAAUQAEUQAEEQAAEQAAUQAEUQAEEQAAEQAAUQAEUQAEEQAAEQAAUQAEUQAEEQAAEQAAUQAEUQAfAABgA4wgOgAEw/gHjFRgAA+A/BfgHtR8+lxAjxdQAAAAASUVORK5CYII=";
const LOGO = "/api/v1/system/logo?v=e2e-fake";

/** `/system/info` as the server answers it, under another name, with a logo while `state.logo`. */
async function fakeBrand(page: Page, state: { logo: boolean }) {
  await page.route("**/api/v1/system/info", async (route) => {
    const response = await route.fetch();
    expect(response.status(), "system info").toBe(200);
    const body = (await response.json()) as Record<string, unknown>;
    await route.fulfill({ response, json: { ...body, name: NAME, logoUrl: state.logo ? LOGO : null } });
  });
  await page.route(
    (url) => url.pathname === "/api/v1/system/logo",
    (route) => route.fulfill({ status: 200, contentType: "image/png", body: Buffer.from(PNG, "base64") }),
  );
}

/** The logo's box: as tall as `height`, its shape kept (never stretched), no wider than `maxWidth`. */
async function expectLogoFits(page: Page, selector: string, height: number, maxWidth: number) {
  const img = page.locator(selector);
  await expect(img).toBeVisible();
  await expect.poll(() => img.evaluate((el: HTMLImageElement) => el.complete && el.naturalWidth)).toBe(64);
  const box = await img.evaluate((el: HTMLImageElement) => {
    const r = el.getBoundingClientRect();
    return { width: r.width, height: r.height, fit: getComputedStyle(el).objectFit };
  });
  expect(box.height).toBeCloseTo(height, 0);
  expect(box.width).toBeLessThanOrEqual(maxWidth + 0.5);
  // Shown at its own shape: four times as wide as tall where there's room, else letterboxed.
  if (box.width < maxWidth - 0.5) expect(box.width).toBeCloseTo(height * 4, 0);
  expect(box.fit).toBe("contain");
}

/** A CSS length (`var(--icon-lg)`, `7rem`) in pixels, as the page resolves it. */
const px = (page: Page, length: string) =>
  page.evaluate((css) => {
    const probe = document.createElement("div");
    probe.style.blockSize = css;
    document.body.append(probe);
    const pixels = probe.getBoundingClientRect().height;
    probe.remove();
    return pixels;
  }, length);

test("signed out: the server's logo stands for its name, and the tab says it", async ({ page }) => {
  await fakeBrand(page, { logo: true });
  await page.goto("/");
  await expect(page.getByRole("heading", { name: "Sign in" })).toBeVisible();
  const logo = page.getByRole("img", { name: NAME });
  await expect(logo).toHaveAttribute("src", LOGO);
  await expectLogoFits(page, `main img[src="${LOGO}"]`, await px(page, "var(--control-lg)"), Number.POSITIVE_INFINITY);
  await expect(page).toHaveTitle(`Sign in · ${NAME}`);
  await expect(page.getByText("TruckBed")).toHaveCount(0);
});

test("signed out without a logo: TruckBed's whole mark with the server's name beside it", async ({ page }) => {
  await fakeBrand(page, { logo: false });
  await page.goto("/forgot-password");
  await expect(page.getByRole("heading", { level: 1 })).toBeVisible();
  await expect(page.getByText(NAME, { exact: true })).toBeVisible();
  const mark = page.locator('main img[src="/logo.svg"]');
  await expect(mark).toBeVisible();
  await expect.poll(() => mark.evaluate((el: HTMLImageElement) => el.complete && el.naturalWidth > 0)).toBe(true);
  // As tall as a large control, at the drawing's own shape (158 by 107).
  const box = await mark.evaluate((el) => el.getBoundingClientRect().toJSON() as { width: number; height: number });
  const height = await px(page, "var(--control-lg)");
  expect(box.height).toBeCloseTo(height, 0);
  expect(Math.abs(box.width - (height * 158) / 107)).toBeLessThan(1);
  await expect(page).toHaveTitle(new RegExp(`· ${NAME}$`));
});

test("the app shell shows the server's name and logo", async ({ page }) => {
  await fakeBrand(page, { logo: true });
  await signIn(page);
  await page.goto("/");
  const home = page.getByRole("link", { name: NAME, exact: true });
  await expect(home).toBeVisible();
  await expect(home.locator("img")).toHaveAttribute("src", LOGO);
  // Beside the visible name (or under the collapsed link's label), the picture adds no text.
  await expect(home.locator("img")).toHaveAttribute("alt", "");
  const width = page.viewportSize()!.width;
  const wide = width < 900 || width >= 1200;
  await expectLogoFits(page, `a[href="/"] img[src="${LOGO}"]`, await px(page, "var(--icon-lg)"), await px(page, wide ? "7rem" : "var(--control-lg)"));
  await expect(page).toHaveTitle(new RegExp(`· ${NAME}$`));
  await expect(page.getByText("TruckBed", { exact: true })).toHaveCount(0);
});

test("an open app picks up a new logo when the server announces it", async ({ page }) => {
  const state = { logo: false };
  await fakeBrand(page, state);
  // The live event stream, held until the test announces the change, then ended.
  let announce: () => void = () => {};
  const announced = new Promise<void>((resolve) => (announce = resolve));
  await page.route("**/api/v1/events", async (route: Route) => {
    await announced;
    await route.fulfill({
      status: 200,
      contentType: "text/event-stream",
      body: 'retry: 60000\nevent: ready\ndata: {}\n\nevent: server\ndata: {"type":"appearance_changed"}\n\n',
    });
  });
  await signIn(page);
  await page.goto("/");
  const home = page.getByRole("link", { name: NAME, exact: true });
  await expect(home.locator("img")).toHaveAttribute("src", "/favicon.svg");
  state.logo = true;
  announce();
  await expect(home.locator("img")).toHaveAttribute("src", LOGO, { timeout: 10_000 });
});
