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
import { readdirSync, readFileSync } from "node:fs";
import { dirname, join, relative, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import ts from "typescript";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const src = join(root, "src");
const i18nDir = join(src, "i18n");

const parse = (file) => ts.createSourceFile(file, readFileSync(file, "utf8"), ts.ScriptTarget.Latest, true);

const unwrap = (node) => {
  while (ts.isAsExpression(node) || ts.isSatisfiesExpression(node) || ts.isParenthesizedExpression(node)) node = node.expression;
  return node;
};

/** Dotted keys of every string in the module's exported object literals. */
function keysOf(source) {
  const keys = new Set();
  const walk = (object, prefix) => {
    for (const p of object.properties) {
      if (!ts.isPropertyAssignment(p)) throw new Error(`${source.fileName}: only plain properties are supported in a strings object`);
      const name = ts.isIdentifier(p.name) || ts.isStringLiteral(p.name) ? p.name.text : null;
      if (name === null) throw new Error(`${source.fileName}: unsupported property name in a strings object`);
      const value = unwrap(p.initializer);
      if (ts.isObjectLiteralExpression(value)) walk(value, `${prefix}${name}.`);
      else {
        keys.add(`${prefix}${name}`);
        // Plural forms are asked for by their base key.
        keys.add(`${prefix}${name.replace(/_(zero|one|two|few|many|other)$/, "")}`);
      }
    }
  };
  for (const statement of source.statements) {
    if (!ts.isVariableStatement(statement) || !statement.modifiers?.some((m) => m.kind === ts.SyntaxKind.ExportKeyword)) continue;
    for (const d of statement.declarationList.declarations) {
      const value = d.initializer && unwrap(d.initializer);
      if (value && ts.isObjectLiteralExpression(value)) walk(value, "");
    }
  }
  return keys;
}

const eager = keysOf(parse(join(i18nDir, "en.ts")));
/** Lazy bundle file → the keys only it has. */
const bundles = new Map();
for (const name of readdirSync(i18nDir)) {
  const file = join(i18nDir, name);
  if (!/\.ts$/.test(name) || name.endsWith(".d.ts") || !readFileSync(file, "utf8").includes("addResourceBundle(")) continue;
  bundles.set(file, new Set([...keysOf(parse(file))].filter((k) => !eager.has(k))));
}
if (bundles.size === 0) throw new Error("no lazy bundle found in src/i18n: this check looks for `addResourceBundle(`");

function* sourceFiles(dir) {
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    const path = join(dir, entry.name);
    if (entry.isDirectory()) {
      if (path !== i18nDir) yield* sourceFiles(path);
    } else if (/\.tsx?$/.test(entry.name) && !entry.name.endsWith(".d.ts")) yield path;
  }
}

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
