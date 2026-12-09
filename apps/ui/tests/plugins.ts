import AxeBuilder from "@axe-core/playwright";
import { expect, type Page } from "@playwright/test";
import { WCAG_TAGS } from "./axe";
import { settled } from "./wait";

/** What the plugin specs share: plugins.spec.ts (faked answers) and plugins.alone.spec.ts (the real probe). */

/** Screenshots of the plugin screens, for review. */
export const SHOTS = "/state/screens/p6d";

export async function signIn(page: Page) {
  const res = await page.request.post("/api/v1/auth/login", {
    data: { username: process.env.E2E_USER, password: process.env.E2E_PASSWORD, client: "playwright" },
  });
  expect(res.ok()).toBeTruthy();
}

export function trackErrors(page: Page) {
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(e.message));
  page.on("console", (m) => {
    // The probe's page tries example.com on purpose: the browser reports the policy stopping it.
    const blockedProbe = /example\.com/.test(m.text()) && /Content Security Policy/.test(m.text());
    if (m.type() === "error" && !/40[0-9]/.test(m.text()) && !blockedProbe) errors.push(m.text());
  });
  return errors;
}

/** No sideways scrolling, no axe violations, a screenshot for review. */
export async function audit(page: Page, name: string, tier: string) {
  await settled(page);
  const overflow = await page.evaluate(() => document.documentElement.scrollWidth - window.innerWidth);
  expect(overflow, `${name} (${tier}): page scrolls sideways by ${overflow}px`).toBeLessThanOrEqual(0);
  const axe = await new AxeBuilder({ page }).withTags(WCAG_TAGS).analyze();
  const violations = axe.violations.map((v) => `${v.id} (${v.impact}): ${v.nodes.map((n) => n.target.join(" ")).slice(0, 3).join(", ")}`);
  expect(violations, `${name} (${tier}): axe`).toEqual([]);
  await page.screenshot({ path: `${SHOTS}/${name}-${tier}.png`, fullPage: true });
}
