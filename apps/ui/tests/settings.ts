import type { Page } from "@playwright/test";

/** What the settings specs share: settings.spec.ts and settings.alone.spec.ts. */

/** The sticky bar of a settings page with unsaved edits. */
export const saveBar = (page: Page) => page.getByRole("region", { name: "Unsaved changes" });
