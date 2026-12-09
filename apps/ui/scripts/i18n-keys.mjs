// Shared by the i18n checks (check-i18n-bundles.mjs, check-i18n-unused.mjs): the string
// modules in `src/i18n/`, the keys they define, and the app's source files.
import { readdirSync, readFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import ts from "typescript";

export const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
export const src = join(root, "src");
export const i18nDir = join(src, "i18n");

export const parse = (file) => ts.createSourceFile(file, readFileSync(file, "utf8"), ts.ScriptTarget.Latest, true);

const unwrap = (node) => {
  while (ts.isAsExpression(node) || ts.isSatisfiesExpression(node) || ts.isParenthesizedExpression(node)) node = node.expression;
  return node;
};

/** Plural forms (`count_one`, `count_other`) are asked for by their base key (`count`). */
export const baseKey = (key) => key.replace(/_(zero|one|two|few|many|other)$/, "");

/**
 * Dotted keys of every string in the module's exported object literals, each with its line.
 * Plural forms are listed as they are written (`media.unwatched_one`).
 */
export function definedKeys(source) {
  const keys = new Map();
  const walk = (object, prefix) => {
    for (const p of object.properties) {
      if (!ts.isPropertyAssignment(p)) throw new Error(`${source.fileName}: only plain properties are supported in a strings object`);
      const name = ts.isIdentifier(p.name) || ts.isStringLiteral(p.name) ? p.name.text : null;
      if (name === null) throw new Error(`${source.fileName}: unsupported property name in a strings object`);
      const value = unwrap(p.initializer);
      if (ts.isObjectLiteralExpression(value)) walk(value, `${prefix}${name}.`);
      else keys.set(`${prefix}${name}`, source.getLineAndCharacterOfPosition(p.getStart()).line + 1);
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

/** The keys `t()` takes for a module's strings: each as written, and plural forms by their base key too. */
export function keysOf(source) {
  const keys = new Set();
  for (const key of definedKeys(source).keys()) {
    keys.add(key);
    keys.add(baseKey(key));
  }
  return keys;
}

/** The string modules: `en.ts` (loads with the app) and the lazy bundles (call `addResourceBundle`). */
export function stringModules() {
  const lazy = [];
  for (const name of readdirSync(i18nDir)) {
    const file = join(i18nDir, name);
    if (!/\.ts$/.test(name) || name.endsWith(".d.ts") || !readFileSync(file, "utf8").includes("addResourceBundle(")) continue;
    lazy.push(file);
  }
  if (lazy.length === 0) throw new Error("no lazy bundle found in src/i18n: the i18n checks look for `addResourceBundle(`");
  return { eager: join(i18nDir, "en.ts"), lazy };
}

/** Every TypeScript module under `dir`, `src/i18n` left out unless `withI18n`. */
export function* sourceFiles(dir = src, withI18n = false) {
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    const path = join(dir, entry.name);
    if (entry.isDirectory()) {
      if (withI18n || path !== i18nDir) yield* sourceFiles(path, withI18n);
    } else if (/\.tsx?$/.test(entry.name) && !entry.name.endsWith(".d.ts")) yield path;
  }
}
