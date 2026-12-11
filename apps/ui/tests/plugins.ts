import type { Page } from "@playwright/test";
import { audit, trackErrors } from "./fixtures";

/** What the plugin specs share: plugins.spec.ts (faked answers) and plugins.alone.spec.ts (the real probe). */

/** Screenshots of the plugin screens, for review. */
const SHOTS = "/state/screens/p6d";

/** `trackErrors`, passing over any 4xx answer and the probe page's blocked request. */
export function trackPluginErrors(page: Page) {
  return trackErrors(page, (text) => {
    // The probe's page tries example.com on purpose: the browser reports the policy stopping it.
    const blockedProbe = /example\.com/.test(text) && /Content Security Policy/.test(text);
    return /40[0-9]/.test(text) || blockedProbe;
  });
}

/** `audit` at this tier, with the whole page saved for review. */
export async function auditPlugin(page: Page, name: string, tier: string) {
  await audit(page, `${name} (${tier})`, { path: `${SHOTS}/${name}-${tier}.png`, fullPage: true });
}
