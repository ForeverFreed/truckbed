import { expect, type Locator, type Page } from "@playwright/test";
import { signIn, signInAs } from "./fixtures";
import { contrast, drawn, expectContrast, MARK, paint, themed, token } from "./look";
import { saveBar } from "./settings";
import { test } from "./test";
import { settled } from "./wait";

/**
 * Controls one types in or picks from, at rest (DESIGN.md §6.5): where they are and which way a
 * switch or a radio is set can be seen, at 3:1, on the page and in a dialog, in every theme.
 * Nothing here saves anything.
 */

const FIELDS = "input:not([type=checkbox]):not([type=radio]):not([type=file]), textarea, [role=combobox]";

/** Every field and select showing in `where` has the same edge, told from the ground and from its own fill. */
async function expectEdges(where: Locator, what: string, least: number) {
  const fields = await where.locator(FIELDS).filter({ visible: true }).all();
  expect(fields.length, `${what}: fields and selects`).toBeGreaterThanOrEqual(least);
  for (const field of fields) {
    const name = await field.evaluate((el) => el.getAttribute("aria-label") ?? (el as HTMLInputElement).labels?.[0]?.textContent ?? el.tagName);
    const at = await paint(field);
    for (const edge of at.edges) {
      expect(edge.drawn, `${what}: "${name}" has an edge on every side`).toBe(true);
      expectContrast(edge.color, at.ground, MARK, `${what}: the edge of "${name}" against what is around it`);
      expectContrast(edge.color, at.fill, MARK, `${what}: the edge of "${name}" against its fill`);
    }
  }
}

async function openTranscoding(page: Page) {
  await signIn(page);
  const inEachTheme = await themed(page);
  await page.goto("/admin/transcoding");
  await expect(page.getByLabel("Conversions at once on the processor")).toBeVisible();
  await settled(page);
  return inEachTheme;
}

test("a field and a select at rest show where they are, on a page", async ({ page }) => {
  const inEachTheme = await openTranscoding(page);
  await expect(page.getByRole("main").getByRole("combobox").first()).toBeVisible();
  await inEachTheme((theme) => expectEdges(page.getByRole("main"), `Transcoding in ${theme}`, 2));
});

test("the color wells of the theme configurator have a field's edge", async ({ page }) => {
  await signIn(page);
  const inEachTheme = await themed(page);
  await page.goto("/admin/appearance/new");
  await expect(page.locator("input[type=color]")).toHaveCount(17);
  await settled(page);
  await inEachTheme((theme) => expectEdges(page.getByRole("main").getByRole("group", { name: "Accent" }), `Accent colors in ${theme}`, 8));
});

test("a field and a select at rest show where they are, in a dialog", async ({ page }) => {
  await signIn(page);
  const inEachTheme = await themed(page);
  await page.goto("/admin/users");
  await page.getByRole("button", { name: "Add user" }).click();
  const dialog = page.getByRole("dialog", { name: "Add user" });
  await expect(dialog.getByRole("combobox", { name: "Role" })).toBeVisible();
  // The dialog puts focus in its first field, which then shows the focus ring instead.
  await dialog.getByRole("radio", { checked: true }).first().focus();
  await inEachTheme((theme) => expectEdges(dialog, `Add user in ${theme}`, 3));
});

test("a field's edge under the pointer, focused, wrong and set by the environment", async ({ page }) => {
  await openTranscoding(page);
  const field = page.getByLabel("Conversions at once on the processor");
  const edge = async (what: Locator) => (await drawn(page), (await paint(what)).edges[0]!);

  await field.scrollIntoViewIfNeeded();
  await page.mouse.move(0, 0);
  expect((await edge(field)).color, "at rest").toEqual(await token(page, "--text-2"));
  await field.hover();
  expect((await edge(field)).color, "under the pointer").toEqual(await token(page, "--text-1"));

  // The ring is the one mark of focus: no second line inside it, with or without the pointer.
  await field.focus();
  expect((await edge(field)).drawn, "focused, under the pointer").toBe(false);
  await page.mouse.move(0, 0);
  expect((await edge(field)).drawn, "focused").toBe(false);
  expect((await paint(field)).outline).toMatchObject({ drawn: true, width: 2 });

  await field.fill("0");
  await field.blur();
  await expect(page.getByText("Enter 1 or more.")).toBeVisible();
  const danger = await token(page, "--danger");
  expect((await edge(field)).color, "wrong").toEqual(danger);
  await field.hover();
  expect((await edge(field)).color, "wrong, under the pointer").toEqual(danger);
  await field.focus();
  expect((await edge(field)).color, "wrong and focused").toEqual(danger);
  await saveBar(page).getByRole("button", { name: "Discard" }).click();

  // The e2e server's history setting comes from an environment variable (dev/scripts/ui-e2e.sh).
  await page.goto("/admin/playback?field=playback.history_min_seconds");
  const fixed = page.locator("#setting-playback\\.history_min_seconds").getByRole("spinbutton");
  await expect(fixed).toBeDisabled();
  expect(await edge(fixed), "can't be changed: the same edge, as faded as the field").toMatchObject({ drawn: true, color: await token(page, "--text-2") });
  expect(Number(await fixed.evaluate((el) => getComputedStyle(el).opacity))).toBeLessThan(1);
});

test("a select picked with the mouse keeps an edge while it has focus", async ({ page }) => {
  await openTranscoding(page);
  const select = page.getByRole("main").getByRole("combobox").first();
  await select.click();
  await expect(page.getByRole("listbox")).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(select).toBeFocused();
  await drawn(page);
  const at = await paint(select);
  expect(at.edges[0]!.drawn || at.outline.drawn, "an edge or the focus ring").toBe(true);
});

/** The ring and the thumb of a switch that is off, and the ring and the dot of the picked radio. */
async function expectSwitchAndRadio(where: Locator, what: string) {
  const off = where.getByRole("switch", { checked: false }).first();
  const ring = await paint(off);
  expect(ring.filled, `${what}: an off switch has no fill`).toBe(false);
  for (const edge of ring.edges) {
    expect(edge.drawn, `${what}: an off switch is a ring`).toBe(true);
    expectContrast(edge.color, ring.ground, MARK, `${what}: an off switch's ring`);
  }
  const thumb = await paint(off.locator("span"));
  expectContrast(thumb.fill, ring.ground, MARK, `${what}: an off switch's thumb`);
  const picked = where.getByRole("radio", { checked: true }).first();
  const outer = await paint(picked);
  expectContrast(outer.edges[0]!.color, outer.ground, MARK, `${what}: a picked radio's ring`);
  const dot = await paint(picked.locator("span"));
  expectContrast(dot.fill, outer.ground, MARK, `${what}: a picked radio's dot`);
}

test("an off switch and a picked radio show their state, in a dialog", async ({ page }) => {
  await signIn(page);
  const inEachTheme = await themed(page);
  await page.goto("/admin/roles");
  await page.getByRole("button", { name: "Add role" }).click();
  const dialog = page.getByRole("dialog", { name: "Add role" });
  await dialog.getByRole("switch", { name: "Playlists" }).click();
  await expect(dialog.getByRole("switch", { name: "Playlists" })).not.toBeChecked();
  await inEachTheme((theme) => expectSwitchAndRadio(dialog, `Add role in ${theme}`));
});

test("an off switch and a picked radio show their state, on a page", async ({ page }, info) => {
  await signInAs(page, `look-switch-${info.project.name}`);
  const inEachTheme = await themed(page);
  await page.goto("/settings/display");
  await expect(page.getByText("TV layout")).toBeVisible();
  await settled(page);
  await inEachTheme((theme) => expectSwitchAndRadio(page.getByRole("main"), `Display settings in ${theme}`));
});

test("a group in the filter builder has a line around it and no fill, so its fields show", async ({ page }, info) => {
  await signInAs(page, `look-group-${info.project.name}`);
  const inEachTheme = await themed(page);
  const libs = (await (await page.request.get("/api/v1/libraries")).json()) as { id: number; name: string }[];
  const rule = { field: "year", op: "gt", value: 1980 };
  const where = JSON.stringify({ match: "all", rules: [rule], groups: [{ match: "any", rules: [rule, { ...rule, op: "lt", value: 1990 }], groups: [] }] });
  await page.goto(`/library/${libs.find((l) => l.name === "Catalog")!.id}?${new URLSearchParams({ more: "1", where }).toString()}`);
  const panel = page.getByRole("region", { name: "More filters" });
  await expect(panel.getByRole("spinbutton", { name: "Value" })).toHaveCount(3);
  await settled(page);
  const nested = panel.getByRole("group", { name: "Group of rules" });
  await inEachTheme(async (theme) => {
    const at = await paint(nested);
    expect(at.filled, `${theme}: the group has no fill of its own`).toBe(false);
    for (const edge of at.edges) expect(edge, `${theme}: a line around the group`).toMatchObject({ drawn: true, width: 1, color: await token(page, "--border") });
    // What the fill was for: a field in the group is told from the group.
    const field = await paint(nested.getByRole("spinbutton").first());
    expect(contrast(field.fill, field.ground), `${theme}: a field's fill differs from the group`).toBeGreaterThan(1);
    await expectEdges(nested, `the group in ${theme}`, 4);
  });
});

test("the configurator says when a mark of a theme can't be seen in a dialog", async ({ page }) => {
  await signIn(page);
  await page.goto("/admin/appearance/new");
  await expect(page.locator("[data-contrast-issues]")).toHaveAttribute("data-contrast-issues", "0");
  // On a dialog's surface: a picked radio, and the dot of a status badge. #727272 is 3:1 on the
  // surfaces under it and 2.9:1 there.
  for (const mark of ["accentText", "success", "warning", "danger", "info"]) {
    const color = page.locator(`[data-color="${mark}"]`);
    const own = await color.inputValue();
    await color.fill("#727272");
    await expect(page.locator("[data-contrast-issues] li").filter({ hasText: "below the 3:1" }), mark).toHaveCount(1);
    await color.fill(own);
    await expect(page.locator("[data-contrast-issues]"), mark).toHaveAttribute("data-contrast-issues", "0");
  }
});
