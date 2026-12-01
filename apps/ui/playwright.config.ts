import { defineConfig } from "@playwright/test";

// UI checks against a real server started by dev/scripts/ui-e2e.sh (E2E_BASE). One project
// per DESIGN.md layout tier; each runs the same screens (axe, overflow, screenshots).
// Chromium 85 has its own smoke test (tests/chromium85.cjs): Playwright can't drive it.
export default defineConfig({
  testDir: "tests",
  testMatch: "*.spec.ts",
  outputDir: "/state/playwright-results",
  fullyParallel: true,
  workers: 4,
  reporter: [["list"]],
  use: {
    baseURL: process.env.E2E_BASE ?? "http://127.0.0.1:8431",
    locale: "en-US",
    colorScheme: "dark",
    reducedMotion: "reduce",
  },
  projects: [
    { name: "xs", use: { viewport: { width: 390, height: 844 }, isMobile: true, hasTouch: true, deviceScaleFactor: 2 } },
    // DESIGN.md §3 tiers: xs < 600, md from 900 (tablet landscape), lg from 1200.
    { name: "md", use: { viewport: { width: 1024, height: 768 }, hasTouch: true } },
    { name: "lg", use: { viewport: { width: 1440, height: 900 } } },
    { name: "tv", use: { viewport: { width: 1920, height: 1080 } } },
  ],
});