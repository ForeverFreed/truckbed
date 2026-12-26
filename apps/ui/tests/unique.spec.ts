import { expect } from "@playwright/test";
import { test } from "./test";
import { unique } from "./unique";

/** The names tests give what they make on the server they share. No page: the `logic` project. */

test("two workers that ask in the same millisecond get different names", ({}, info) => {
  const clock = Date.now;
  Date.now = () => 1_700_000_000_000;
  try {
    const names = [0, 1].map((workerIndex) => unique({ project: info.project, repeatEachIndex: 0, workerIndex }, "Kids"));
    expect(new Set(names).size, names.join(", ")).toBe(2);
  } finally {
    Date.now = clock;
  }
});
