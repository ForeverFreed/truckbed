// Lazy i18n bundles (DESIGN.md §15, AGENTS.md "i18n strings"). Runs in `pnpm lint`, so in
// `dev/truckbed check`.
//
// `src/i18n/en.ts` loads with the app; every other module in `src/i18n/` that calls
// `addResourceBundle` (account.ts, admin.ts, themes.ts, languages.ts) loads only with the pages that import it. All of
// them are typed into one namespace, so `t()` accepts a lazy key anywhere, and a module that
// uses one without loading its bundle shows the raw key. This fails when a module under `src/`
// names a key that exists only in a lazy bundle and doesn't import that bundle itself.
//
// - A use is any string literal equal to such a key (so key tables and `i18n.t` count), or a
//   template literal whose fixed start matches some (`admin.plugins.state.${s}`).
// - Only the module's own static import counts (`import "@/i18n/admin"`). A bundle that
//   arrives through another module's imports isn't counted: that holds only until the other
//   module changes, and an importer loading the bundle first says nothing about the next one.
import { dirname, join, relative, resolve } from "node:path";
import ts from "typescript";
import { keysOf, parse, root, sourceFiles, src, stringModules } from "./i18n-keys.mjs";

const modules = stringModules();
const eager = keysOf(parse(modules.eager));
/** Lazy bundle file → the keys only it has. */
const bundles = new Map();
for (const file of modules.lazy) bundles.set(file, new Set([...keysOf(parse(file))].filter((k) => !eager.has(k))));

/** The file a module specifier names, for the two forms that can reach `src/i18n`. */
function resolveImport(from, specifier) {
  const base = specifier.startsWith("@/") ? join(src, specifier.slice(2)) : specifier.startsWith(".") ? resolve(dirname(from), specifier) : null;
  return base && `${base}.ts`;
}

const problems = [];
for (const file of sourceFiles(src)) {
  const source = parse(file);
  const imported = new Set();
  for (const statement of source.statements) {
    if (ts.isImportDeclaration(statement) && !statement.importClause?.isTypeOnly) imported.add(resolveImport(file, statement.moduleSpecifier.text));
  }
  const visit = (node) => {
    const exact = ts.isStringLiteral(node) || ts.isNoSubstitutionTemplateLiteral(node) ? node.text : null;
    const start = ts.isTemplateExpression(node) && node.head.text.includes(".") ? node.head.text : null;
    if (exact !== null || start !== null) {
      for (const [bundle, keys] of bundles) {
        if (imported.has(bundle)) continue;
        const hit = exact !== null ? keys.has(exact) : [...keys].some((k) => k.startsWith(start));
        if (!hit) continue;
        const { line } = source.getLineAndCharacterOfPosition(node.getStart());
        const bundlePath = relative(root, bundle);
        problems.push(
          `${relative(root, file)}:${line + 1}  "${exact ?? `${start}…`}" is only in ${bundlePath}: import "@/i18n/${bundlePath.replace(/^.*\/|\.ts$/g, "")}" here, or move the key to src/i18n/en.ts`,
        );
      }
    }
    ts.forEachChild(node, visit);
  };
  visit(source);
}

if (problems.length > 0) {
  console.error(problems.join("\n"));
  console.error(`\n${problems.length} use(s) of a lazy i18n key without its bundle (scripts/check-i18n-bundles.mjs)`);
  process.exit(1);
}
