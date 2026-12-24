import { expect, test, type Locator, type Page } from "@playwright/test";
import { signIn } from "./fixtures";

/**
 * Search fields have one clear button, the app's own (DESIGN.md §6.5): the browser's is hidden,
 * and every field with one has the app's, which a remote and the keyboard reach.
 */

/** Whether the browser draws its own clear button in the field: it lives in the input's internals. */
async function nativeClearShown(page: Page, field: Locator) {
  await field.evaluate((el) => el.setAttribute("data-asked", ""));
  const cdp = await page.context().newCDPSession(page);
  const { root } = await cdp.send("DOM.getDocument", { depth: 0 });
  const { nodeId } = await cdp.send("DOM.querySelector", { nodeId: root.nodeId, selector: "[data-asked]" });
  const { node } = await cdp.send("DOM.describeNode", { nodeId, depth: -1, pierce: true });
  type Node = { backendNodeId: number; pseudoType?: string; attributes?: string[]; children?: Node[]; shadowRoots?: Node[] };
  const all = (n: Node): Node[] => [n, ...[...(n.children ?? []), ...(n.shadowRoots ?? [])].flatMap(all)];
  const button = all(node as Node).find((n) => n.attributes?.includes("search-clear"));
  expect(button, "the browser's clear button, in its internals").toBeTruthy();
  const shown = await cdp.send("DOM.getBoxModel", { backendNodeId: button!.backendNodeId }).then(
    ({ model }) => model.width > 0 && model.height > 0,
    () => false,
  );
  await cdp.detach();
  return shown;
}

async function catalogPath(page: Page) {
  const libs = (await (await page.request.get("/api/v1/libraries")).json()) as { id: number; name: string }[];
  return `/library/${libs.find((l) => l.name === "Catalog")!.id}?view=grid&sort=title&order=asc`;
}

for (const { where, open, name, param } of [
  { where: "Search", open: () => Promise.resolve("/search"), name: "Search titles", param: "q" },
  { where: "a library's filter", open: catalogPath, name: "Filter Catalog", param: "q" },
  { where: "the log search", open: () => Promise.resolve("/admin/logs"), name: /search/i, param: "text" },
  { where: "the settings search", open: () => Promise.resolve("/admin"), name: "Search Server", param: "q" },
])
  test(`one clear button in ${where}`, async ({ page }, info) => {
    await signIn(page);
    await page.goto(await open(page));
    const main = page.getByRole("main");
    // The log search shares its page with the settings search.
    const field = where === "the log search" ? main.getByRole("searchbox").last() : main.getByRole("searchbox", { name });
    const clear = field.locator("xpath=..").getByRole("button", { name: "Clear search" });
    await expect(clear).toHaveCount(0);
    await field.fill("pattern");
    await expect(clear).toBeVisible();
    await expect(page).toHaveURL(new RegExp(`[?&]${param}=pattern`));
    expect(await nativeClearShown(page, field)).toBe(false);
    // Over the field's end, clear of the text.
    const [box, button] = [(await field.boundingBox())!, (await clear.boundingBox())!];
    expect(button.x + button.width).toBeLessThanOrEqual(box.x + box.width);
    expect(button.y).toBeGreaterThanOrEqual(box.y - 1);
    await page.screenshot({ path: `/state/screens/search-clear/${info.project.name}-${param}-${where.replace(/\W+/g, "-")}.png` });
    await clear.focus();
    await page.keyboard.press("Enter");
    await expect(field).toHaveValue("");
    await expect(page).not.toHaveURL(new RegExp(`[?&]${param}=`));
    await expect(clear).toHaveCount(0);
    await expect.poll(() => page.evaluate(() => document.activeElement?.closest("main") !== null)).toBe(true);
  });
