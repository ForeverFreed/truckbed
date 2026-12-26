import { readdir } from "node:fs/promises";
import path from "node:path";
import { expect } from "@playwright/test";
import config, { LOGIC, ROUTED } from "../playwright.config";
import { test } from "./test";

/**
 * Where each spec runs (playwright.config.ts): a name that no file has would send a renamed spec
 * back to every tier unnoticed, and a spec no project takes would never run. No page, so it runs
 * once, in the `logic` project.
 */

const specFiles = async (testDir: string) => (await readdir(testDir, { recursive: true })).filter((file) => file.endsWith(".spec.ts")).map((file) => path.basename(file));

/** Whether a file has one of these names; `*` stands for the start of one, as in `*.alone.spec.ts`. */
function named(file: string, patterns: unknown): boolean {
  return [patterns ?? []].flat().some((pattern) => {
    if (typeof pattern !== "string" || pattern.lastIndexOf("*") > 0) throw new Error(`a pattern this test can't read: ${String(pattern)}`);
    return pattern.startsWith("*") ? file.endsWith(pattern.slice(1)) : file === pattern;
  });
}

/** The projects that run a file. */
const projectsOf = (file: string) =>
  (config.projects ?? []).filter((project) => named(file, project.testMatch ?? config.testMatch) && !named(file, project.testIgnore)).map((project) => project.name);

test("every spec named in the routing exists, and is named once", async ({}, info) => {
  const files = await specFiles(info.project.testDir);
  const routed = [...ROUTED.flatMap(({ specs }) => specs), ...LOGIC];
  expect(routed.filter((name) => !files.includes(name)), "routed, but no such file").toEqual([]);
  expect(routed.filter((name, i) => routed.indexOf(name) !== i), "routed twice").toEqual([]);
});

test("every spec runs in the projects it is routed to, and in at least one", async ({}, info) => {
  const files = await specFiles(info.project.testDir);
  expect(files.length, "spec files found").toBeGreaterThan(50);
  expect(files.filter((file) => projectsOf(file).length === 0), "in no project").toEqual([]);
  for (const { tiers, specs } of ROUTED) for (const spec of specs) expect(projectsOf(spec), spec).toEqual([...tiers]);
  for (const spec of LOGIC) expect(projectsOf(spec), spec).toEqual(["logic"]);
});
