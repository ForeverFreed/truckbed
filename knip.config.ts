import type { KnipConfig } from "knip";

// Unused files, exports and dependencies in the web UI, the Android shell and the API client.
// Runs in the UI's lint (`pnpm --filter @truckbed/ui lint`).
const config: KnipConfig = {
  workspaces: {
    // The root holds tooling only (the desktop spike under spikes/ is kept as written).
    ".": { entry: [], project: [] },
    "apps/ui": {
      entry: [
        // Run by `node` from package.json and dev/scripts (license notices).
        "scripts/*.{mjs,ts}",
        // The Chromium 85 smoke test, run by dev/scripts/ui-e2e.sh under Puppeteer.
        "tests/chromium85.cjs",
      ],
      // Vite loads the CSS transformer by name (vite.config.ts `css.transformer`).
      ignoreDependencies: ["lightningcss"],
    },
    "apps/capacitor": {
      entry: [
        // The server picker's script and stylesheet (www/index.html loads them).
        "www/picker.js",
        "www/shell.css",
        // Injected by the Android shell into the server's pages (android/app/build.gradle).
        "assets/shell.js",
      ],
      // Gradle builds the Capacitor Android library from node_modules, and build.sh runs
      // `cap sync`, which needs the core package next to the CLI.
      ignoreDependencies: ["@capacitor/android", "@capacitor/core", "@capacitor/cli"],
    },
  },
  // The fonts are bundled from CSS: `url("@fontsource/…")` and `@import` count as imports.
  compilers: {
    css: (text: string) =>
      [...text.matchAll(/@import\s+["']([^"']+)["']|url\(["']?(@[^"')]+)["']?\)/g)].map((m) => `import "${m[1] ?? m[2]}";`).join("\n"),
  },
};

export default config;
