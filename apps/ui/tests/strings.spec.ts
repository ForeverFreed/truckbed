import { readFile } from "node:fs/promises";
import path from "node:path";
import { expect, test } from "@playwright/test";

// The locale files as text (their modules need a document): no page, so one tier is enough.
// Playwright requires a destructuring pattern for the (unused) fixtures argument.
// eslint-disable-next-line no-empty-pattern
test.beforeEach(({}, info) => test.skip(info.project.name !== "lg", "reads source files, tier-independent"));

// eslint-disable-next-line no-empty-pattern
test("every string is a whole phrase, not a fragment to glue onto other text", async ({}, info) => {
  const fragments: string[] = [];
  let values = 0;
  for (const file of ["en.ts", "admin.ts", "account.ts"]) {
    const source = await readFile(path.join(info.project.testDir, "../src/i18n", file), "utf8");
    for (const [index, line] of source.split("\n").entries()) {
      const value = /^\s*\w+: "((?:[^"\\]|\\.)*)",?$/.exec(line)?.[1];
      if (value === undefined) continue;
      values++;
      // A fragment starts or ends with a space, or starts with the punctuation that joins it on.
      if (/^[\s:;,.)]|\s$/.test(value)) fragments.push(`${file}:${index + 1} ${JSON.stringify(value)}`);
    }
  }
  expect(values, "strings found in src/i18n").toBeGreaterThan(500);
  expect(fragments).toEqual([]);
});
