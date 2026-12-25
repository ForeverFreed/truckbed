import { expect, type Locator, type Page } from "@playwright/test";

/**
 * Waits for the page instead of for a fixed time, so the tests neither waste time on a fast
 * machine nor race a slow one. (Not Playwright's "networkidle": the live event stream keeps a
 * request open for as long as the page is.)
 */

/**
 * The page has finished loading what it asked for: nothing is being fetched or saved (the top
 * progress line carries `data-busy` while anything is), no skeleton is showing, the fonts are
 * in, the pictures on screen are loaded, and that held for three frames in a row (rows start
 * their own requests a frame after the page's first answer arrives).
 */
export async function settled(page: Page) {
  await page.waitForLoadState("load");
  await page.evaluate(() => ((window as unknown as { __quietFrames: number }).__quietFrames = 0));
  await page.waitForFunction(
    () => {
      const w = window as unknown as { __quietFrames: number };
      const onScreen = (img: HTMLImageElement) => {
        const r = img.getBoundingClientRect();
        return r.width > 0 && r.bottom > 0 && r.top < innerHeight && r.right > 0 && r.left < innerWidth;
      };
      const quiet =
        !document.querySelector("[data-busy], [data-skeleton]") &&
        document.fonts.status === "loaded" &&
        Array.from(document.images).every((img) => img.complete || !onScreen(img));
      w.__quietFrames = quiet ? w.__quietFrames + 1 : 0;
      return w.__quietFrames >= 3;
    },
    undefined,
    { polling: "raf" },
  );
}

/**
 * The page has drawn twice and then had nothing left to do: whatever the last key, pointer
 * move or scroll set off has been rendered. The event to wait for before asserting that
 * something did not happen.
 */
export async function idle(page: Page) {
  await page.evaluate(
    () =>
      new Promise<void>((resolve) => {
        requestAnimationFrame(() => requestAnimationFrame(() => requestIdleCallback(() => resolve())));
      }),
  );
}

/**
 * A dialog, sheet or menu is open, has taken focus and has drawn: from then on Esc, Back and a
 * press outside are its own. A key pressed in the frame it appears closes what is under it
 * instead, and it only starts to listen for presses outside a moment after it has focus.
 */
export async function opened(overlay: Locator) {
  await expect(overlay).toBeVisible();
  await expect.poll(() => overlay.evaluate((el) => el.contains(document.activeElement))).toBe(true);
  await idle(overlay.page());
}
