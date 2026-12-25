import type { Page } from "@playwright/test";

/** What the Add library specs share: add-library.spec.ts and add-library-back.spec.ts. */

export const dialogOf = (page: Page) => page.getByRole("dialog", { name: "Add library" });
export const main = (page: Page) => page.getByRole("main");
export const LIBRARIES = /\/api\/v1\/libraries$/;
