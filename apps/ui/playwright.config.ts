import { defineConfig } from "@playwright/test";

// UI checks against a real server started by dev/scripts/ui-e2e.sh (E2E_BASE). One project
// per DESIGN.md layout tier; each runs the same screens (axe, overflow, screenshots), except the
// specs routed below to one tier or to the `logic` project.
// Chromium 85 has its own smoke test (tests/chromium85.cjs): Playwright can't drive it.
//
// The run's size and shape come from the script. A full run (ui-e2e.sh with no arguments) sets
// E2E_FULL_RUN=1 and gets a 15 s expect timeout; a narrowed one (arguments or E2E_PW_ARGS) the
// 5 s default, for quick iteration. The shape is the development machine's, 8 workers on every
// CPU, unless the script sets E2E_RUNNER_SHAPE=1 (in CI, and for `dev/truckbed check push`):
// then it is a hosted CI runner's, 4 workers, with the server and Playwright confined to 4 CPUs.
//
// Three phases (E2E_PHASE, set by the script). Two share one server: `tiers` runs the tier
// projects and `logic` in parallel, then `alone` runs the `*.alone.spec.ts` files one test at a
// time. Those change the shared server in a way other tests' pages can see (a server setting,
// an installed plugin, a paused worker, a theme offered to everyone), and put it back when they
// finish. Then `firstrun` runs the `*.firstrun.spec.ts` files, which set a new server up: once at
// the lg size and once at the phone's, each on a server of its own that nobody has set up.

/** An LG webOS 22 TV's browser, as it identifies itself. */
const TV_USER_AGENT =
  "Mozilla/5.0 (Web0S; Linux/SmartTV) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/87.0.4280.88 Safari/537.36 WebAppManager";
const FULL_RUN = process.env.E2E_FULL_RUN === "1";
const RUNNER_SHAPE = process.env.E2E_RUNNER_SHAPE === "1";
/** Each phase keeps its own results and report: a later one would otherwise clear an earlier one's. */
const PHASE = process.env.E2E_PHASE ?? "all";
const LG = { viewport: { width: 1440, height: 900 } };
const XS = { viewport: { width: 390, height: 844 }, isMobile: true, hasTouch: true, deviceScaleFactor: 2 };

// Where each spec runs. A spec in none of these lists runs at every tier.
/** Specs that run at one tier only. */
const ONLY: Record<"xs" | "md" | "lg" | "tv", string[]> = {
  // Touch input: a phone.
  xs: ["touch.spec.ts"],
  // The same touch targets, on a tablet.
  md: ["touch-tablet.spec.ts"],
  // The player's engine and messages to players: the same at every tier.
  lg: ["abr-switch.spec.ts", "messages.spec.ts", "player.spec.ts"],
  // Remote control and TV-mode render profiling.
  tv: ["dpad.spec.ts", "perf.spec.ts"],
};
/** Pure logic, no page and no server: the `logic` project runs these once, in the tier phase. */
const LOGIC = ["api-logic.spec.ts", "player-logic.spec.ts", "plugin-slots-logic.spec.ts", "series-playback.spec.ts", "strings.spec.ts"];
/** Tests that change the shared server for everyone: the `alone` project, after the tiers. */
const ALONE = "*.alone.spec.ts";
/** Tests that set a new server up: the `firstrun` projects, last. */
const FIRST_RUN = "*.firstrun.spec.ts";
/** What a tier project leaves out: the alone, first-run and logic specs, and other tiers' own specs. */
const notAt = (tier: keyof typeof ONLY) => [ALONE, FIRST_RUN, ...LOGIC, ...Object.entries(ONLY).flatMap(([t, files]) => (t === tier ? [] : files))];

export default defineConfig({
  testDir: "tests",
  testMatch: "*.spec.ts",
  outputDir: PHASE === "alone" || PHASE === "firstrun" ? `/state/playwright-results-${PHASE}` : "/state/playwright-results",
  // Pixel baselines (tests/pixels.spec.ts), committed. A missing one is written and fails the
  // test, so it can't go unnoticed: commit the PNG. Update on purpose with --update-snapshots
  // and review the PNGs.
  snapshotPathTemplate: "{testDir}/__screenshots__/{arg}-{projectName}{ext}",
  // A full run and a runner-shaped one wait longer: a machine that runs every test at once, or
  // has 4 CPUs for them, is slower to first paint or segment.
  expect: {
    timeout: FULL_RUN || RUNNER_SHAPE ? 15_000 : 5_000,
    // `threshold`: how far a pixel's color may be off before it counts as different. Playwright's
    // 0.2 takes #404040 for this dark theme's background; at 0.01 three steps of 255 count. The
    // dev image repeats these screens pixel for pixel, so nothing needs more room (tests/pixels.spec.ts
    // shows what is caught). `maxDiffPixelRatio`: how much of the picture may be different.
    toHaveScreenshot: { threshold: 0.01, maxDiffPixelRatio: 0.002 },
  },
  fullyParallel: true,
  // A stray `test.only` would quietly narrow a full run to one test.
  forbidOnly: FULL_RUN,
  // Hosted CI runners have four cores; a runner-shaped run matches them.
  workers: RUNNER_SHAPE ? 4 : 8,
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
    { name: "xs", testIgnore: notAt("xs"), use: XS },
    // DESIGN.md §3 tiers: xs < 600, md from 900 (tablet landscape), lg from 1200.
    { name: "md", testIgnore: notAt("md"), use: { viewport: { width: 1024, height: 768 }, hasTouch: true } },
    { name: "lg", testIgnore: notAt("lg"), use: LG },
    // A TV: an LG webOS user agent, so 10-foot mode switches on by itself (DESIGN.md §12.4).
    { name: "tv", testIgnore: notAt("tv"), use: { viewport: { width: 1920, height: 1080 }, userAgent: TV_USER_AGENT } },
    { name: "logic", testMatch: LOGIC },
    // Tests that change the shared server for everyone: at the lg size, one at a time, after the tiers.
    { name: "alone", testMatch: ALONE, use: LG, fullyParallel: false, workers: 1 },
    // The first run of a server, which happens once: each project has its own (dev/scripts/ui-e2e.sh).
    { name: "firstrun", testMatch: FIRST_RUN, use: { ...LG, baseURL: process.env.E2E_FIRSTRUN_BASE }, fullyParallel: false, workers: 1 },
    { name: "firstrun-xs", testMatch: FIRST_RUN, use: { ...XS, baseURL: process.env.E2E_FIRSTRUN_XS_BASE }, fullyParallel: false, workers: 1 },
  ],
});
