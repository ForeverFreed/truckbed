import { expect, type Page, type TestInfo } from "@playwright/test";
import { signInAs } from "./fixtures";
import { test } from "./test";
import { idle } from "./wait";

/** The numbers in a library's "More filters" (DESIGN.md §10): a field shows what filters the list. */

type Rule = { field: string; op: string; value: number | string };

const where = (rules: Rule[]) => new URLSearchParams({ more: "1", where: JSON.stringify({ match: "all", rules, groups: [] }) }).toString();

/** The rules in the address right now. */
function rulesOf(page: Page) {
  const group = JSON.parse(new URL(page.url()).searchParams.get("where") ?? "null") as { rules: Rule[] } | null;
  return group?.rules.map((r) => r.value) ?? [];
}

async function openFilters(page: Page, info: TestInfo, user: string, rules: Rule[]) {
  await signInAs(page, `${user}-${info.project.name}`);
  const libs = (await (await page.request.get("/api/v1/libraries")).json()) as { id: number; name: string }[];
  const path = `/library/${libs.find((l) => l.name === "Catalog")!.id}`;
  await page.goto(`${path}?${where(rules)}`);
  const panel = page.getByRole("region", { name: "More filters" });
  await expect(panel).toBeVisible();
  return { path, panel, values: panel.getByRole("spinbutton", { name: "Value" }) };
}

const after1980: Rule = { field: "year", op: "gt", value: 1980 };
const before1990: Rule = { field: "year", op: "lt", value: 1990 };

test("a number rule shows the number that filters, after a rule is removed and after Back", async ({ page }, info) => {
  const { path, panel, values } = await openFilters(page, info, "filter-remove", [after1980, before1990]);
  await expect(values).toHaveCount(2);
  await panel.getByRole("button", { name: "Remove rule 1" }).click();
  await expect(values).toHaveCount(1);
  await expect.poll(() => rulesOf(page)).toEqual([1990]);
  await expect(values).toHaveValue("1990");
  // An address that changes from outside, as Back does.
  await page.evaluate((to) => {
    history.pushState(null, "", to);
    window.dispatchEvent(new PopStateEvent("popstate"));
  }, `${path}?${where([{ ...before1990, value: 1970 }])}`);
  await expect.poll(() => rulesOf(page)).toEqual([1970]);
  await expect(values).toHaveValue("1970");
});

test("a number past the limit gives way to the one that applies, and typing isn't disturbed", async ({ page }, info) => {
  const { values } = await openFilters(page, info, "filter-limit", [{ field: "rating", op: "gt", value: 5 }, after1980]);
  const rating = values.first();
  await rating.fill("");
  await rating.pressSequentially("15");
  await expect.poll(() => rulesOf(page)).toEqual([10, 1980]);
  await idle(page);
  // Not while someone is still typing it.
  await expect(rating).toHaveValue("15");
  await rating.press("Tab");
  await expect(rating).toHaveValue("10");
  await rating.fill("");
  await rating.pressSequentially("7.05");
  await expect.poll(() => rulesOf(page)).toEqual([7.05, 1980]);
  await expect(rating).toHaveValue("7.05");
  // Fast typing, which the address lags behind.
  const year = values.nth(1);
  await year.fill("");
  await year.pressSequentially("1984");
  await expect.poll(() => rulesOf(page)).toEqual([7.05, 1984]);
  await idle(page);
  await expect(year).toHaveValue("1984");
});

test("an edit right after another keeps both, however far the page lags behind", async ({ page }, info) => {
  const { values } = await openFilters(page, info, "filter-both", [{ field: "rating", op: "gt", value: 5 }, after1980]);
  await expect(values).toHaveCount(2);
  // A device that draws slowly: the second edit arrives before the first has been drawn.
  const cdp = await page.context().newCDPSession(page);
  await cdp.send("Emulation.setCPUThrottlingRate", { rate: 20 });
  await values.first().fill("7");
  await values.nth(1).fill("1984");
  await cdp.send("Emulation.setCPUThrottlingRate", { rate: 1 });
  await cdp.detach();
  await expect.poll(() => rulesOf(page)).toEqual([7, 1984]);
  await idle(page);
  await expect(values.first()).toHaveValue("7");
  await expect(values.nth(1)).toHaveValue("1984");
  expect(rulesOf(page)).toEqual([7, 1984]);
});
