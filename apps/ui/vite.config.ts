import babel from "@rolldown/plugin-babel";
import react, { reactCompilerPreset } from "@vitejs/plugin-react";
import { defineConfig } from "vite";

// The oldest engine we support is Samsung Tizen 6.5 (2022 TVs, Chromium M85); LG webOS 22
// is Chromium 87. Everything is compiled down to that. See PLAN.md §0.
const TV_FLOOR = "chrome85";
const apiProxy = process.env.NITRATE_API_PROXY ?? "http://127.0.0.1:8420";

export default defineConfig({
  plugins: [
    react(),
    // React Compiler (stable Babel build): automatic memoization, so components don't
    // re-render needlessly on weak TV CPUs.
    babel({ presets: [reactCompilerPreset()] }),
  ],
  build: {
    target: TV_FLOOR,
    cssTarget: TV_FLOOR,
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
