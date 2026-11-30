import react from "@vitejs/plugin-react";
import { defineConfig } from "vite";

// Split each library into its own chunk so its gzip cost can be read off directly.
const libs = ["react-dom", "react-router", "@tanstack", "i18next", "react-i18next", "radix-ui", "@radix-ui", "@floating-ui", "lucide-react", "react"];

export default defineConfig({
  plugins: [react()],
  css: {
    transformer: "lightningcss",
    lightningcss: { targets: { chrome: 85 << 16 } },
  },
  build: {
    target: "chrome85",
    cssTarget: "chrome85",
    cssMinify: "lightningcss",
    modulePreload: { polyfill: false },
    rollupOptions: {
      output: {
        manualChunks(id: string) {
          const m = id.match(/node_modules\/\.pnpm\/[^/]+\/node_modules\/((?:@[^/]+\/)?[^/]+)/);
          if (!m) return undefined;
          const pkg = m[1];
          const lib = libs.find((l) => pkg === l || pkg.startsWith(l + "/") || (l.startsWith("@") && pkg.startsWith(l)));
          return "lib-" + (lib ?? pkg).replace(/[@/]/g, "_");
        },
      },
    },
  },
});
