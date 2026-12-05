import { defineConfig } from "@playwright/test";

// UI checks against a real server started by dev/scripts/ui-e2e.sh (E2E_BASE). One project
// per DESIGN.md layout tier; each runs the same screens (axe, overflow, screenshots).
// Chromium 85 has its own smoke test (tests/chromium85.cjs): Playwright can't drive it.

/** An LG webOS 22 TV's browser, as it identifies itself. */
const TV_USER_AGENT =
  "Mozilla/5.0 (Web0S; Linux/SmartTV) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/87.0.4280.88 Safari/537.36 WebAppManager";
export default defineConfig({
  testDir: "tests",
  testMatch: "*.spec.ts",
  outputDir: "/state/playwright-results",
  // Pixel baselines (tests/pixels.spec.ts), committed. A missing one is written and fails the
  // test, so it can't go unnoticed: commit the PNG. Update on purpose with --update-snapshots
  // and review the PNGs.
  snapshotPathTemplate: "{testDir}/__screenshots__/{arg}-{projectName}{ext}",
  expect: { toHaveScreenshot: { maxDiffPixelRatio: 0.002 } },
  fullyParallel: true,
  // Hosted CI runners have four cores; a development machine has more to give.
  workers: process.env.CI ? 4 : 8,
  reporter: [["list"]],
  use: {
    baseURL: process.env.E2E_BASE ?? "http://127.0.0.1:8431",
    locale: "en-US",
    colorScheme: "dark",
    reducedMotion: "reduce",
    // A failure keeps its trace (DOM snapshots, console, actions): an intermittent one can't be rerun to look.
    trace: "retain-on-failure",
  },
  projects: [
    { name: "xs", use: { viewport: { width: 390, height: 844 }, isMobile: true, hasTouch: true, deviceScaleFactor: 2 } },
    // DESIGN.md §3 tiers: xs < 600, md from 900 (tablet landscape), lg from 1200.
    { name: "md", use: { viewport: { width: 1024, height: 768 }, hasTouch: true } },
    { name: "lg", use: { viewport: { width: 1440, height: 900 } } },
    // A TV: an LG webOS user agent, so 10-foot mode switches on by itself (DESIGN.md §12.4).
    { name: "tv", use: { viewport: { width: 1920, height: 1080 }, userAgent: TV_USER_AGENT } },
  ],
});