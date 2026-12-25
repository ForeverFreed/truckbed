import type { SettingsView } from "@truckbed/api-client";
import { expect, type Page } from "@playwright/test";
import { signIn } from "./fixtures";

/** What the settings specs share. */

/** The sticky bar of a settings page with unsaved edits. */
export const saveBar = (page: Page) => page.getByRole("region", { name: "Unsaved changes" });

/** What the bar adds for one invalid value. */
export const NEEDS_FIXING = "1 value needs fixing before you can save.";

/** Answers the settings with no description for one of them: then its error is a line of its own, which pushes what is below down. */
export async function withoutDescription(page: Page, section: string, key: string) {
  await page.route("**/api/v1/settings", async (route) => {
    const response = await route.fetch();
    const view = (await response.json()) as SettingsView;
    const { properties } = view.schema as { properties?: Record<string, { properties: Record<string, { description?: string }> }> };
    delete properties![section]!.properties[key]!.description;
    return route.fulfill({ response, json: view });
  });
}

/**
 * A page of the Server area that has an Advanced section (`transcoding`, `networking`), with that
 * section closed; every save the page sends. No setting is saved, and the admin's preferences
 * (which remember whether Advanced is open) are answered here.
 */
export async function openServerPage(page: Page, id: string) {
  await signIn(page);
  await page.route("**/api/v1/me/preferences", async (route) => {
    if (route.request().method() === "PUT") return route.fulfill({ json: route.request().postDataJSON() as object });
    const response = await route.fetch();
    return route.fulfill({ response, json: { ...((await response.json()) as object), disclosure: {} } });
  });
  const saves: unknown[] = [];
  await page.route(/\/api\/v1\/settings\/\w+$/, (route) => {
    if (route.request().method() === "GET") return route.fallback();
    saves.push(route.request().postDataJSON());
    return route.fulfill({ status: 500, json: { code: "internal", message: "not in this test" } });
  });
  await page.goto(`/admin/${id}`);
  await expect(page.getByRole("main").getByRole("button", { name: "Advanced", exact: true })).toHaveAttribute("aria-expanded", "false");
  return saves;
}
