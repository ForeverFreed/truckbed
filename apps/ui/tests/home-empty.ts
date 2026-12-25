import type { Page } from "@playwright/test";

/** What the empty Home specs share: home-empty.spec.ts and home-empty-layout.spec.ts. */

export const LATEST = /\/api\/v1\/items\/latest\?/;
export const RESUME = "**/api/v1/items/resume";

export const nothing = (page: Page, url: string | RegExp) => page.route(url, (route) => route.fulfill({ json: [] }));
export const empty = (page: Page) => page.getByRole("main").getByRole("heading", { name: "Nothing here yet" });
