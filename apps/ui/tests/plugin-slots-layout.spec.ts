import AxeBuilder from "@axe-core/playwright";
import { expect } from "@playwright/test";
import { WCAG_TAGS } from "./axe";
import { signIn } from "./fixtures";
import { DUNE, fakeExtensions, fakeSlot, HOSTILE, libraryResults, noDialogs, PNG, Q, region, results, toast } from "./plugin-slots";
import { test } from "./test";
import { settled } from "./wait";

/**
 * A plugin's section on the Search page at each layout tier (DESIGN.md §6.11): where it stands,
 * its actions by keyboard and remote, and long texts that stay inside it. The answers are faked,
 * as in plugin-slots.spec.ts, which covers what a section shows and does.
 */

test("a plugin's section shows under the library's results, with its heading and items", async ({ page }) => {
  await signIn(page);
  await fakeExtensions(page, [{ id: "seerr", title: "Seerr" }]);
  const calls = await fakeSlot(page, "seerr", { get: () => results([DUNE, { id: "2", title: "Arrival" }]) });
  await page.goto(`/search?q=${Q}`);
  await expect(libraryResults(page)).toBeVisible();
  const section = region(page, "Seerr");
  await expect(section.getByRole("heading", { level: 2, name: "Seerr" })).toBeVisible();
  await expect(section.getByText("Dune", { exact: true })).toBeVisible();
  await expect(section.getByText("2021 · Movie")).toBeVisible();
  await expect(section.getByText("Available")).toBeVisible();
  await expect(section.getByText("Arrival", { exact: true })).toBeVisible();
  await expect(section.getByRole("button", { name: "Request: Dune" })).toBeVisible();
  // Not library titles: no links, no card menu.
  await expect(section.getByRole("link")).toHaveCount(0);
  await expect(section.getByRole("button", { name: /More|menu/i })).toHaveCount(0);
  // Below the library's results, and after the page's h1 in the heading order.
  const libraryBox = await page.locator("main ul[data-nav-group='grid']").first().boundingBox();
  const sectionBox = await section.boundingBox();
  expect(sectionBox!.y).toBeGreaterThan(libraryBox!.y);
  expect(calls.get).toEqual([Q]);
});

test("the actions are reachable by keyboard and remote", async ({ page }, info) => {
  await signIn(page);
  await fakeExtensions(page, [{ id: "seerr", title: "Seerr" }]);
  await fakeSlot(page, "seerr", { get: () => results([DUNE]), post: () => ({ json: { message: "Requested Dune" } }) });
  await page.goto(`/search?q=${Q}`);
  const section = region(page, "Seerr");
  const button = section.getByRole("button", { name: "Request: Dune" });
  await expect(button).toBeVisible();
  const focused = (el: typeof section) => el.evaluate((e) => e === document.activeElement || e.contains(document.activeElement));
  // Tab from the search field reaches it.
  await page.getByRole("searchbox", { name: "Search titles" }).focus();
  for (let i = 0; i < 200 && !(await focused(button)); i++) await page.keyboard.press("Tab");
  await expect(button).toBeFocused();
  await page.keyboard.press("Enter");
  await expect(toast(page, "Requested Dune")).toBeVisible();
  if (info.project.name === "tv") {
    // A remote: Down from the library's last result reaches the section's actions, and they move between each other.
    await page.locator("main ul[data-nav-group='grid'] a[href^='/item/'][title]").last().focus();
    for (let i = 0; i < 20 && !(await focused(section)); i++) await page.keyboard.press("ArrowDown");
    await expect(section.locator("button:focus")).toHaveCount(1);
    await section.getByRole("button", { name: "Watch later: Dune" }).focus();
    await page.keyboard.press("ArrowLeft");
    await expect(button).toBeFocused();
  }
});

test("accessibility and layout with long and hostile texts", async ({ page }, info) => {
  await signIn(page);
  const dialogs = noDialogs(page);
  await fakeExtensions(page, [{ id: "long", title: "A plugin with a rather long section title that keeps going", imageHosts: ["img.allowed.test"] }]);
  await page.route("https://img.allowed.test/**", (route) => route.fulfill({ status: 200, contentType: "image/png", body: PNG }));
  const word = "Supercalifragilisticexpialidocious".repeat(4);
  await fakeSlot(page, "long", {
    get: () =>
      results([
        { ...DUNE, image: "https://img.allowed.test/poster.png" },
        {
          id: "long",
          title: `${word} ${"A very long title ".repeat(10)}`,
          subtitle: "1984 · Movie · ".repeat(12),
          status: "Partially available in 4K",
          actions: [
            { id: "a", label: "Request in 4K and HD both" },
            { id: "b", label: word.slice(0, 40) },
            { id: "c", label: "Report an issue" },
          ],
        },
        { id: "hostile", title: HOSTILE, status: "Pending" },
      ]),
  });
  await page.goto(`/search?q=${Q}`);
  const section = region(page, "A plugin with a rather long section title that keeps going");
  await expect(section.getByRole("listitem")).toHaveCount(3);
  await section.scrollIntoViewIfNeeded();
  await settled(page);
  const overflow = await page.evaluate(() => document.documentElement.scrollWidth - window.innerWidth);
  expect(overflow, `the page scrolls sideways by ${overflow}px`).toBeLessThanOrEqual(0);
  // Every row stays inside the section.
  const sectionBox = (await section.boundingBox())!;
  for (const row of await section.getByRole("listitem").all()) {
    const box = (await row.boundingBox())!;
    expect(box.x + box.width).toBeLessThanOrEqual(sectionBox.x + sectionBox.width + 0.5);
  }
  const axe = await new AxeBuilder({ page }).withTags(WCAG_TAGS).analyze();
  const violations = axe.violations.map((v) => `${v.id} (${v.impact}): ${v.nodes.map((n) => n.target.join(" ")).slice(0, 3).join(", ")}`);
  expect(violations).toEqual([]);
  expect(dialogs).toEqual([]);
  await section.screenshot({ path: `/state/screens/e2e/pw-${info.project.name}-plugin-slots.png` });
});
