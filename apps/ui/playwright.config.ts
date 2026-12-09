import { defineConfig } from "@playwright/test";

// UI checks against a real server started by dev/scripts/ui-e2e.sh (E2E_BASE). One project
// per DESIGN.md layout tier; each runs the same screens (axe, overflow, screenshots).
// Chromium 85 has its own smoke test (tests/chromium85.cjs): Playwright can't drive it.
//
// The run's shape comes from the script, not from where it runs. A full run (ui-e2e.sh with
// no arguments, locally or in CI) sets E2E_FULL_RUN=1 and is shaped like a hosted CI runner:
// 4 workers, a 15 s expect timeout, and the script confines the server and Playwright to 4 CPUs.
// A narrowed run (arguments or E2E_PW_ARGS) uses 8 workers and the 5 s default, for quick
// iteration on a development machine.
//
// Two phases against the same server (E2E_PHASE, set by the script): `tiers` runs the tier
// projects in parallel, then `alone` runs the `*.alone.spec.ts` files one test at a time. Those
// change the shared server in a way other tests' pages can see (a server setting, an installed
// plugin, a paused worker, a theme offered to everyone), and put it back when they finish.

/** An LG webOS 22 TV's browser, as it identifies itself. */
const TV_USER_AGENT =
  "Mozilla/5.0 (Web0S; Linux/SmartTV) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/87.0.4280.88 Safari/537.36 WebAppManager";
const FULL_RUN = process.env.E2E_FULL_RUN === "1";
/** Each phase keeps its own results and report: the second would otherwise clear the first's. */
const PHASE = process.env.E2E_PHASE ?? "all";
const ALONE = "*.alone.spec.ts";
const LG = { viewport: { width: 1440, height: 900 } };

export default defineConfig({
  testDir: "tests",
  testMatch: "*.spec.ts",
  outputDir: PHASE === "alone" ? "/state/playwright-results-alone" : "/state/playwright-results",
  // Pixel baselines (tests/pixels.spec.ts), committed. A missing one is written and fails the
  // test, so it can't go unnoticed: commit the PNG. Update on purpose with --update-snapshots
  // and review the PNGs.
  snapshotPathTemplate: "{testDir}/__screenshots__/{arg}-{projectName}{ext}",
  // A runner-shaped run waits longer: a busy 4-CPU machine is slower to first paint or segment.
  expect: { timeout: FULL_RUN ? 15_000 : 5_000, toHaveScreenshot: { maxDiffPixelRatio: 0.002 } },
  fullyParallel: true,
  // Hosted CI runners have four cores; a full run matches them, a narrowed one uses more.
  workers: FULL_RUN ? 4 : 8,
  // The JSON report records every test's outcome per project (ran, skipped, failed), so two
  // runs can be compared, and the script counts the tests a narrowed run matched.
  reporter: [["list"], ["json", { outputFile: `/state/playwright-report-${PHASE}.json` }]],
  use: {
    baseURL: process.env.E2E_BASE ?? "http://127.0.0.1:8431",
    locale: "en-US",
    colorScheme: "dark",
    reducedMotion: "reduce",
    // A failure keeps its trace (DOM snapshots, console, actions): an intermittent one can't be rerun to look.
    trace: "retain-on-failure",
  },
  projects: [
    { name: "xs", testIgnore: ALONE, use: { viewport: { width: 390, height: 844 }, isMobile: true, hasTouch: true, deviceScaleFactor: 2 } },
    // DESIGN.md §3 tiers: xs < 600, md from 900 (tablet landscape), lg from 1200.
    { name: "md", testIgnore: ALONE, use: { viewport: { width: 1024, height: 768 }, hasTouch: true } },
    { name: "lg", testIgnore: ALONE, use: LG },
    // A TV: an LG webOS user agent, so 10-foot mode switches on by itself (DESIGN.md §12.4).
    { name: "tv", testIgnore: ALONE, use: { viewport: { width: 1920, height: 1080 }, userAgent: TV_USER_AGENT } },
    // Tests that change the shared server for everyone: at the lg size, one at a time, after the tiers.
    { name: "alone", testMatch: ALONE, use: LG, fullyParallel: false, workers: 1 },
  ],
});
