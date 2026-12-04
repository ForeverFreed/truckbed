import babel from "@rolldown/plugin-babel";
import react, { reactCompilerPreset } from "@vitejs/plugin-react";
import { fileURLToPath } from "node:url";
import { defineConfig } from "vite";
import { thirdPartyNotices } from "./scripts/third-party-notices";

// The oldest engine we support is Samsung Tizen 6.5 (2022 TVs, Chromium M85); LG webOS 22
// is Chromium 87. JS and CSS are compiled down to that (DESIGN.md §18.1, docs/decisions.md).
const TV_FLOOR = "chrome85";
/** Lightning CSS's version encoding: major << 16. */
const LIGHTNING_TARGETS = { chrome: 85 << 16 };
const apiProxy = process.env.TRUCKBED_API_PROXY ?? "http://127.0.0.1:8420";

export default defineConfig({
  plugins: [
    react(),
    // React Compiler (stable Babel build): automatic memoization, so components don't
    // re-render needlessly on weak TV CPUs.
    babel({ presets: [reactCompilerPreset()] }),
    thirdPartyNotices(),
  ],
  resolve: {
    // `@/components`, `@/api`… (DESIGN.md §6, §18).
    alias: { "@": fileURLToPath(new URL("./src", import.meta.url)) },
  },
  css: {
    // CSS Modules and the token file go through Lightning CSS, which lowers logical
    // shorthands, `inset` and nesting for Chromium 85.
    transformer: "lightningcss",
    lightningcss: { targets: LIGHTNING_TARGETS },
  },
  build: {
    target: TV_FLOOR,
    cssTarget: TV_FLOOR,
    cssMinify: "lightningcss",
    sourcemap: true,
    // dist/.vite/manifest.json: scripts/check-budget.mjs uses it to tell the initial
    // (entry + static imports) JS apart from lazily loaded chunks.
    manifest: true,
  },
  server: {
    proxy: {
      "/api": apiProxy,
      "/health": apiProxy,
    },
  },
});
