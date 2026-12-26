import { expect } from "@playwright/test";
import { signInAs } from "./fixtures";
import { test } from "./test";
import { settled } from "./wait";

/** A shelf's arrow buttons (DESIGN.md §6.3) are for a mouse: elsewhere nobody sees them, so nobody may press them. */

test("a shelf's arrows take a press only while they show", async ({ page }, info) => {
  await signInAs(page, `shelf-${info.project.name}`);
  await page.goto("/");
  const shelf = page.getByRole("region", { name: "Recently added in Catalog" });
  await shelf.scrollIntoViewIfNeeded();
  await settled(page);
  const next = shelf.getByRole("button", { name: "Scroll forward" });
  await expect(next).toBeAttached();
  /** Whether a press in the middle of the button would reach it, and whether it can be seen. */
  const button = () =>
    next.evaluate((el) => {
      const r = el.getBoundingClientRect();
      const hit = document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2);
      return { shown: Number(getComputedStyle(el).opacity) > 0, pressed: el.contains(hit) };
    });
  await expect.poll(button).toEqual({ shown: false, pressed: false });

  const list = shelf.getByRole("list");
  const box = (await next.boundingBox())!;
  const middle = { x: box.x + box.width / 2, y: box.y + box.height / 2 };
  if (await page.evaluate(() => matchMedia("(hover: hover) and (pointer: fine)").matches)) {
    await page.mouse.move(middle.x, middle.y);
    await expect.poll(button).toEqual({ shown: true, pressed: true });
    await page.mouse.click(middle.x, middle.y);
    await expect.poll(() => list.evaluate((el) => el.scrollLeft)).toBeGreaterThan(0);
  } else {
    // A tap there opens the card under it.
    await page.touchscreen.tap(middle.x, middle.y);
    await expect(page).toHaveURL(/\/item\/\d+$/);
  }
});
