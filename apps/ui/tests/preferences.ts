import type { UpdatePreferencesRequest, UserPreferences } from "@truckbed/api-client";
import { expect, type Page } from "@playwright/test";

/**
 * Answers the signed-in user's preferences here, with these panels open or closed whenever a page
 * loads. A panel the page opens or closes is answered as the server would and not saved.
 */
export async function fakePanels(page: Page, disclosure: Record<string, boolean>) {
  const res = await page.request.get("/api/v1/me/preferences");
  expect(res.status(), "preferences").toBe(200);
  const loaded = { ...((await res.json()) as UserPreferences), disclosure };
  let shown = loaded;
  await page.route("**/api/v1/me/preferences", async (route) => {
    if (route.request().method() === "GET") shown = loaded;
    else {
      const { disclosure: panels, ...rest } = route.request().postDataJSON() as UpdatePreferencesRequest;
      expect(rest, "only panels can be changed here").toEqual({});
      const states = Object.entries({ ...shown.disclosure, ...panels });
      shown = { ...shown, disclosure: Object.fromEntries(states.filter((state): state is [string, boolean] => state[1] !== null)) };
    }
    await route.fulfill({ json: shown });
  });
}
