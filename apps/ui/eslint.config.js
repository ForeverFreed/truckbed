// UI lint. Runs in `dev/truckbed check`.
import js from "@eslint/js";
import i18next from "eslint-plugin-i18next";
import playwright from "eslint-plugin-playwright";
import jsxA11y from "eslint-plugin-jsx-a11y";
import reactHooks from "eslint-plugin-react-hooks";
import globals from "globals";
import tseslint from "typescript-eslint";

export default tseslint.config(
  { ignores: ["dist", "node_modules", "src/hls-light.d.ts"] },
  js.configs.recommended,
  ...tseslint.configs.recommended,
  {
    // One import per module: a type next to values from the same module is an inline `type`.
    rules: { "no-duplicate-imports": "error" },
  },
  {
    // Type-aware rules for the app's own source.
    files: ["src/**/*.{ts,tsx}"],
    extends: [tseslint.configs.recommendedTypeChecked],
    languageOptions: { parserOptions: { projectService: true, tsconfigRootDir: import.meta.dirname } },
  },
  {
    files: ["src/**/*.{ts,tsx}"],
    languageOptions: { globals: globals.browser },
    plugins: { "react-hooks": reactHooks, "jsx-a11y": jsxA11y, i18next },
    rules: {
      ...reactHooks.configs.recommended.rules,
      ...jsxA11y.flatConfigs.recommended.rules,
      // Every user-facing string comes from i18n (DESIGN.md §15).
      // Only JSX text and the attributes people read or hear are checked; props like
      // variant="primary" or autoComplete="off" aren't copy.
      "i18next/no-literal-string": [
        "error",
        {
          mode: "jsx-only",
          "jsx-attributes": { include: ["^(aria-label|aria-description|aria-valuetext|title|alt|placeholder|label|description|helper)$"] },
          words: { exclude: ["^[\\s\\d·•–—/:,.()+×%-]*$"] },
        },
      ],
      // Dialogs and first-run forms deliberately focus their first field (DESIGN.md §6.6–6.7);
      // our components decide that, raw DOM elements may not.
      "jsx-a11y/no-autofocus": ["error", { ignoreNonDOM: true }],
      "@typescript-eslint/no-unused-vars": ["error", { argsIgnorePattern: "^_", varsIgnorePattern: "^_" }],
      // Talk to the server only through @truckbed/api-client (AGENTS.md), via the hooks in src/api.
      "no-restricted-globals": ["error", { name: "fetch", message: "Use @truckbed/api-client through src/api." }],
      "no-restricted-imports": [
        "error",
        {
          paths: [
            { name: "wouter", message: "React Router is the router (DESIGN.md §18)." },
            { name: "lucide-react", importNames: ["default"], message: "Import named icons." },
          ],
        },
      ],
    },
  },
  {
    // The API layer is the one place that talks to the network.
    files: ["src/api/**"],
    rules: { "no-restricted-globals": "off" },
  },
  {
    // Keeps the router's own push and replace to put them back, and calls them with `.call(nav)`.
    files: ["src/lib/useBackToClose.ts"],
    rules: { "@typescript-eslint/unbound-method": "off" },
  },
  {
    files: ["tests/**", "scripts/**", "*.config.{js,ts}"],
    languageOptions: { globals: { ...globals.node, ...globals.browser } },
    rules: { "i18next/no-literal-string": "off" },
  },
  {
    files: ["tests/**/*.ts"],
    ...playwright.configs["flat/recommended"],
    rules: {
      ...playwright.configs["flat/recommended"].rules,
      // Tier skips name a condition and a reason, and show up as skipped.
      "playwright/no-skipped-test": ["warn", { allowConditional: true }],
      // The tiers lay screens out differently (a tab bar on phones, a sidebar elsewhere, TV
      // overscan), so one test checks each tier's own layout; key-press loops and cleanup branch too.
      "playwright/no-conditional-in-test": "off",
      "playwright/no-conditional-expect": "off",
      // `expect(await x.count()).toBe(0)` asserts that nothing is there now, before a later event;
      // toHaveCount(0) would wait for it to go away instead.
      "playwright/prefer-to-have-count": "off",
    },
  },
  {
    // Playwright's own `test` leaves what a test plays on the shared server.
    files: ["tests/**/*.ts"],
    ignores: ["tests/test.ts"],
    rules: {
      "no-restricted-imports": [
        "error",
        { paths: [{ name: "@playwright/test", importNames: ["test"], message: 'Take it from "./test" (tests/test.ts): there, what a test plays ends with the test.' }] },
      ],
    },
  },
  {
    // Holding a key or a finger down for a set time is the input itself, not a wait for the page.
    files: ["tests/dpad.spec.ts", "tests/touch.spec.ts"],
    rules: { "playwright/no-wait-for-timeout": "off" },
  },
  {
    // CommonJS: puppeteer-core 5 (the Chromium 85 driver) predates ESM.
    files: ["**/*.cjs"],
    languageOptions: { sourceType: "commonjs" },
    rules: { "@typescript-eslint/no-require-imports": "off" },
  },
);