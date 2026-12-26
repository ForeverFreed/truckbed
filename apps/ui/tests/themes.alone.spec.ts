import { expect } from "@playwright/test";
import { signIn } from "./fixtures";
import { test } from "./test";
import { Admin, expectNoViolations, unique } from "./themes";
import { settled } from "./wait";

/**
 * The theme configurator (DESIGN.md §4.2, §11): a custom theme made, previewed, offered and
 * deleted. A custom theme is offered to every user (My settings → Display, which has pixel
 * baselines), so this runs alone, after the tiers (`*.alone.spec.ts`, playwright.config.ts), and
 * removes the theme even when it fails.
 */

test.describe("custom themes", () => {
  test("a custom theme is made in the configurator, previewed, offered and deleted", async ({ page }, info) => {
    const admin = await Admin.open();
    await signIn(page);
    const name = unique(info, "Sand");
    try {
      await page.goto("/admin/appearance");
      await settled(page);
      await page.getByRole("link", { name: "New theme" }).click();
      await expect(page).toHaveURL(/\/admin\/appearance\/new$/);
      await settled(page);

      const preview = page.locator("[data-theme-preview]");
      const issues = page.locator("[data-contrast-issues]");
      await expect(issues).toHaveAttribute("data-contrast-issues", "0");

      // A light background under the light text of the theme it started from: unreadable.
      await page.getByLabel("Name", { exact: true }).fill(name);
      await page.locator('[data-color="bg"]').fill("#f0e6d2");
      await expect(preview).toHaveCSS("background-color", "rgb(240, 230, 210)");
      await expect(issues).not.toHaveAttribute("data-contrast-issues", "0");
      await page.getByRole("button", { name: "Create theme" }).click();
      await expect(page.getByRole("alert").filter({ hasText: "The main text can't be read" })).toBeVisible();
      await expect(page).toHaveURL(/\/admin\/appearance\/new$/);

      for (const [color, value] of [
        ["surface1", "#faf3e4"],
        ["surface2", "#e6dbc4"],
        ["surface3", "#d9ccb0"],
        ["text1", "#2a2418"],
      ] as const)
        await page.locator(`[data-color="${color}"]`).fill(value);
      await page.getByRole("button", { name: "Create theme" }).click();
      await expect(page).toHaveURL(/\/admin\/appearance$/);
      const row = page.locator(`[data-custom-theme="${name}"]`);
      await expect(row).toBeVisible();
      await expect(row).toContainText("Light");

      const made = (await admin.themes_()).find((theme) => theme.name === name);
      expect(made, "the theme the configurator made").toBeTruthy();
      admin.track(made!.id);
      expect(made!.scheme).toBe("light");
      // It is offered like a built-in one.
      await expect(page.getByRole("region", { name: "Server theme" }).locator(`[data-theme-card="${made!.id}"]`)).toBeVisible();
      await expectNoViolations(page, "Appearance with a custom theme");

      await row.getByRole("button", { name: `Delete ${name}` }).click();
      await page.getByRole("dialog").getByRole("button", { name: "Delete", exact: true }).click();
      await expect(row).toHaveCount(0);
      expect((await admin.themes_()).some((theme) => theme.name === name)).toBe(false);
    } finally {
      // A theme the configurator made before the test stopped is removed too: every user is offered it.
      for (const theme of await admin.themes_()) if (theme.name === name) admin.track(theme.id);
      await admin.close();
    }
  });
});
