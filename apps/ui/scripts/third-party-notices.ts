// Vite plugin: writes dist/licenses/third-party-ui.html, the license notices of every npm
// package whose code ends up in the built JS. Server → About links to it. The fonts have their
// own files in public/licenses/; the server's crates get theirs from dev/scripts/notices.sh.
import { existsSync, readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import type { Plugin } from "vite";

const LICENCE_FILE = /^(licen[sc]e|copying|notice)/i;
const escapeHtml = (text: string) => text.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;");

/** The folder of the npm package a module belongs to, or null for the app's own code. */
function packageDir(id: string): string | null {
  const at = id.lastIndexOf("/node_modules/");
  if (at < 0) return null;
  const name = /^(@[^/]+\/[^/]+|[^/]+)/.exec(id.slice(at + "/node_modules/".length))?.[0];
  return name ? join(id.slice(0, at), "node_modules", name) : null;
}

export function thirdPartyNotices(): Plugin {
  return {
    name: "truckbed:third-party-notices",
    apply: "build",
    generateBundle(_options, bundle) {
      const dirs = new Set<string>();
      for (const chunk of Object.values(bundle)) {
        if (chunk.type !== "chunk") continue;
        for (const id of chunk.moduleIds) {
          const dir = packageDir(id.replace(/^\0/, "").replace(/\?.*$/, ""));
          if (dir && existsSync(join(dir, "package.json"))) dirs.add(dir);
        }
      }
      const packages = [...dirs]
        .map((dir) => {
          const pkg = JSON.parse(readFileSync(join(dir, "package.json"), "utf8")) as {
            name: string;
            version: string;
            license?: unknown;
            repository?: string | { url?: string };
          };
          // A package without a license can't be shipped: stop the build rather than leave it out.
          if (typeof pkg.license !== "string") this.error(`${pkg.name}: no license in its package.json`);
          const texts = readdirSync(dir)
            .filter((file) => LICENCE_FILE.test(file))
            .sort()
            .map((file) => readFileSync(join(dir, file), "utf8").trim());
          const repository = typeof pkg.repository === "string" ? pkg.repository : (pkg.repository?.url ?? "");
          return { name: pkg.name, version: pkg.version, license: pkg.license, repository, texts };
        })
        .sort((a, b) => a.name.localeCompare(b.name) || a.version.localeCompare(b.version));
      if (packages.length === 0) this.error("no npm packages found in the bundle: the notices would be empty");
      const body = packages
        .map((p) => {
          const head = `== ${p.name} ${p.version} (${p.license})${p.repository ? `\n${p.repository}` : ""}`;
          return `${head}\n\n${p.texts.length > 0 ? p.texts.join("\n\n") : "(The package ships no license file.)"}`;
        })
        .join("\n\n\n");
      const title = "TruckBed web UI: third-party licenses";
      const intro = "The TruckBed web UI includes code from these npm packages.";
      this.emitFile({
        type: "asset",
        fileName: "licenses/third-party-ui.html",
        source: `<!doctype html>\n<meta charset="utf-8">\n<title>${title}</title>\n<pre>\n${escapeHtml(`${intro}\n\n${body}`)}\n</pre>\n`,
      });
    },
  };
}
