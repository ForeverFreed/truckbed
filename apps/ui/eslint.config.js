// UI lint (PLAN.md Track D1). Runs in `dev/nitrate check`.
import js from "@eslint/js";
import i18next from "eslint-plugin-i18next";
import jsxA11y from "eslint-plugin-jsx-a11y";
import reactHooks from "eslint-plugin-react-hooks";
import globals from "globals";
import tseslint from "typescript-eslint";

export default tseslint.config(
  { ignores: ["dist", "storybook-static", "node_modules", "src/hls-light.d.ts"] },
  js.configs.recommended,
  ...tseslint.configs.recommended,
  {
    files: ["src/**/*.{ts,tsx}"],
    languageOptions: { globals: globals.browser },
    plugins: { "react-hooks": reactHooks, "jsx-a11y": jsxA11y, i18next },
    rules: {
      ...reactHooks.configs.recommended.rules,
      ...jsxA11y.flatConfigs.recommended.rules,
      // Every user-facing string comes from i18n (DESIGN.md §14).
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
      // Talk to the server only through @nitrate/api-client (AGENTS.md), via the hooks in src/api.
      "no-restricted-globals": ["error", { name: "fetch", message: "Use @nitrate/api-client through src/api." }],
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
    files: ["src/**/*.stories.tsx", "tests/**", "scripts/**", "*.config.{js,ts}", ".storybook/**"],
    languageOptions: { globals: { ...globals.node, ...globals.browser } },
    rules: { "i18next/no-literal-string": "off" },
  },
  {
    // CommonJS: puppeteer-core 5 (the Chromium 85 driver) predates ESM.
    files: ["**/*.cjs"],
    languageOptions: { sourceType: "commonjs" },
    rules: { "@typescript-eslint/no-require-imports": "off" },
  },
);