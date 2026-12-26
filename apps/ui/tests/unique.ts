import type { TestInfo } from "@playwright/test";

/**
 * A name for something a test makes on the shared server, which no other tier, repeat, parallel
 * test or earlier run has used. Two workers can ask in the same millisecond, so the worker's
 * index is part of it.
 */
export const unique = (info: Pick<TestInfo, "project" | "repeatEachIndex" | "workerIndex">, base: string) =>
  `${base}-${info.project.name}-${info.repeatEachIndex}-${info.workerIndex}-${Date.now().toString(36)}`;
