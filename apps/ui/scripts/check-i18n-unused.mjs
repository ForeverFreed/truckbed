// Unused i18n keys (AGENTS.md "Dead code"). Runs in `pnpm lint`, so in `dev/truckbed check`.
//
// Every key in `src/i18n/en.ts` and the lazy bundles must be named somewhere under `src/`
// outside `src/i18n/`. Keys are found the way the bundles check finds them
// (check-i18n-bundles.mjs):
//
// - A string literal equal to a key names it (so `t("a.b")`, `i18n.t`, key tables and
//   `as const` maps all count). A plural form (`count_one`) is named by its base key (`count`).
// - A key built at run time counts every key it could build. A template literal names every
//   key its fixed parts fit (`filters.op.${field}.${op}` → every `filters.op.<x>.<y>`); a
//   string literal ending in `.` (`"problems." + code`) names every key under it.
//
// It can't catch a key whose only use is such a dynamic one that never builds it (an enum
// value the code no longer has), nor one whose name appears in some other string. A template
// counts only when its fixed parts hold a dotted word (`.title`, `filters.`): `${a}.${b}` or
// `${height}p` would fit any key.
import { relative } from "node:path";
import ts from "typescript";
import { baseKey, definedKeys, parse, root, sourceFiles, stringModules } from "./i18n-keys.mjs";

const modules = stringModules();
/** Key → where it's defined. */
const defined = new Map();
for (const file of [modules.eager, ...modules.lazy]) {
  for (const [key, line] of definedKeys(parse(file))) defined.set(key, `${relative(root, file)}:${line}`);
}

const named = new Set();
/** Patterns of keys built at run time. */
const built = [];
const escape = (s) => s.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");

for (const file of sourceFiles()) {
  const visit = (node) => {
    if (ts.isStringLiteral(node) || ts.isNoSubstitutionTemplateLiteral(node)) {
      named.add(node.text);
      if (node.text.endsWith(".") && node.text.length > 1) built.push(new RegExp(`^${escape(node.text)}`));
    } else if (ts.isTemplateExpression(node)) {
      const fixed = [node.head.text, ...node.templateSpans.map((s) => s.literal.text)];
      if (/[A-Za-z]\.|\.[A-Za-z]/.test(fixed.join(""))) built.push(new RegExp(`^${fixed.map(escape).join(".+")}$`));
    }
    ts.forEachChild(node, visit);
  };
  visit(parse(file));
}

const used = (key) => named.has(key) || named.has(baseKey(key)) || built.some((re) => re.test(key) || re.test(baseKey(key)));
const unused = [...defined].filter(([key]) => !used(key));

if (unused.length > 0) {
  console.error(unused.map(([key, at]) => `${at}  "${key}" is never used: remove it, or use it`).join("\n"));
  console.error(`\n${unused.length} unused i18n key(s) (scripts/check-i18n-unused.mjs)`);
  process.exit(1);
}
console.log(`i18n: all ${defined.size} keys are used`);
