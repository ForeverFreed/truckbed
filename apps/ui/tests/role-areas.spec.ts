import { expect, test, type Page } from "@playwright/test";
import { audit, signIn } from "./fixtures";
import { Admin, row, unique } from "./roles";
import { smallTargets } from "./targets";
import { idle, settled } from "./wait";

/**
 * The settings areas in the role editor (DESIGN.md §11): a checkbox per area, the marks on the
 * four that reach further, exactly what a save sends, and that nobody ticks an area their own
 * role lacks, whatever they press. Roles and accounts are the tests' own, made and removed on the
 * shared server.
 */

/** The areas in the contract's order, with the name each one's checkbox has. */
const AREAS = {
  server: "Server",
  sign_in: "Sign-in",
  email: "Email",
  library: "Library",
  metadata: "Metadata",
  transcoding: "Transcoding",
  playback: "Playback",
  plugins: "Plugins",
  metrics: "Metrics",
  logs: "Logs",
  notifications: "Notifications",
  appearance: "Appearance",
} as const;
type Area = keyof typeof AREAS;
const AREA_IDS = Object.keys(AREAS) as Area[];
const NOT_YOURS = "Your own role doesn't have this, so you can't give it.";

const dialog = (page: Page, name: string) => page.getByRole("dialog", { name });
const group = (page: Page) => page.getByRole("dialog").getByRole("group", { name: "Settings", exact: true });
const box = (page: Page, area: Area) => group(page).getByRole("checkbox", { name: AREAS[area], exact: true });
const ticked = (page: Page) =>
  group(page)
    .getByRole("checkbox")
    .evaluateAll((all) => all.map((el) => el.getAttribute("aria-checked") === "true"))
    .then((on) => AREA_IDS.filter((_, i) => on[i]));

type RoleBody = { name: string; permissions?: string[]; settingsAreas?: string[] };
/** Every body the page sends to make or change a role, as it was sent. */
function sentRoles(page: Page): RoleBody[] {
  const sent: RoleBody[] = [];
  page.on("request", (r) => {
    if (/\/api\/v1\/roles(\/\d+)?$/.test(new URL(r.url()).pathname) && ["POST", "PATCH"].includes(r.method())) sent.push(r.postDataJSON() as RoleBody);
  });
  return sent;
}

async function editRole(page: Page, name: string) {
  await page.goto("/admin/roles");
  await row(page, name).getByRole("button", { name: `Edit ${name}` }).click();
  await expect(dialog(page, `Edit ${name}`)).toBeVisible();
}
async function save(page: Page) {
  await page.getByRole("dialog").getByRole("button", { name: "Save changes", exact: true }).click();
  await expect(page.getByRole("dialog")).toHaveCount(0);
}

test("a role's settings are a checkbox per area, and four say how they reach further", async ({ page }, info) => {
  const admin = await Admin.open();
  try {
    const role = await admin.role({ name: unique(info, "Helpers"), settingsAreas: ["email", "transcoding", "logs"] });
    await signIn(page);
    await editRole(page, role.name);
    await expect(group(page).getByRole("checkbox")).toHaveCount(AREA_IDS.length);
    for (const [i, area] of AREA_IDS.entries()) await expect(group(page).getByRole("checkbox").nth(i), area).toHaveAccessibleName(AREAS[area]);
    // The old switch for everything is gone.
    await expect(page.getByRole("checkbox", { name: "Manage server settings" })).toHaveCount(0);
    expect(await ticked(page)).toEqual(["email", "transcoding", "logs"]);

    // The mark is read with its checkbox and is on screen without hovering; the others have none.
    const marks: Partial<Record<Area, string>> = {
      server: "Reaches further: it sets the public address that emailed links lead to, and the proxies the server trusts.",
      sign_in: "Reaches further: whoever has this can get a password reset link for any account.",
      email: "Reaches further: whoever has this can get a password reset link for any account.",
      transcoding: "Reaches further: it sets the program the server runs as ffmpeg.",
    };
    for (const area of AREA_IDS) {
      await expect(box(page, area), area).toBeEnabled();
      const mark = marks[area];
      if (mark) await expect(box(page, area), area).toHaveAccessibleDescription(new RegExp(`^[A-Z].+\\. ?${mark}$`));
      else await expect(box(page, area), area).toHaveAccessibleDescription(/^(?!.*Reaches further)[A-Z].+\.$/);
    }
    await expect(group(page).getByText(/^Reaches further/)).toHaveCount(4);

    if (info.project.name === "xs") {
      const small = new Set<string>();
      for (const area of AREA_IDS) {
        await box(page, area).scrollIntoViewIfNeeded();
        await idle(page);
        for (const target of await smallTargets(page)) small.add(target);
      }
      expect([...small], "touch targets under 44×44").toEqual([]);
    }
    await box(page, "server").scrollIntoViewIfNeeded();
    await audit(page, "role editor", { path: `/state/screens/settings-areas/role-editor-${info.project.name}.png`, fullPage: false });
  } finally {
    await admin.close();
  }
});

test("saving a role sends the areas ticked, no more and no fewer", async ({ page }, info) => {
  const admin = await Admin.open();
  try {
    const sent = sentRoles(page);
    await signIn(page);
    // A new role: nothing is ticked until someone does.
    const name = unique(info, "Mailers");
    await page.goto("/admin/roles");
    await page.getByRole("button", { name: "Add role" }).click();
    await dialog(page, "Add role").getByLabel("Name").fill(name);
    expect(await ticked(page)).toEqual([]);
    await box(page, "email").click();
    await expect(box(page, "email")).toBeChecked();
    await dialog(page, "Add role").getByRole("button", { name: "Create role" }).click();
    await expect(page.getByRole("dialog")).toHaveCount(0);
    const made = (await admin.listRoles()).find((r) => r.name === name);
    expect(made, "the new role").toBeTruthy();
    admin.track("roles", made!.id);
    expect(made).toMatchObject({ permissions: [], settingsAreas: ["email"] });
    await expect(row(page, name)).toContainText("Settings: 1 of 12 areas");
    await expect(row(page, name)).not.toContainText("Manages nothing");

    // Opened and saved untouched: the areas it had.
    await editRole(page, name);
    await save(page);
    // One more, clicked before the ones it comes after: sent in the contract's order.
    await editRole(page, name);
    await box(page, "logs").click();
    await box(page, "server").click();
    await box(page, "email").click();
    await dialog(page, `Edit ${name}`).getByRole("checkbox", { name: "Manage users" }).click();
    await save(page);
    await expect(row(page, name)).toContainText("Manages users · Settings: 2 of 12 areas");
    // And none.
    await editRole(page, name);
    expect(await ticked(page)).toEqual(["server", "logs"]);
    await box(page, "logs").click();
    await box(page, "server").click();
    await dialog(page, `Edit ${name}`).getByRole("checkbox", { name: "Manage users" }).click();
    await save(page);
    await expect(row(page, name)).toContainText("Manages nothing");

    expect(sent.map(({ permissions, settingsAreas }) => ({ permissions, settingsAreas }))).toEqual([
      { permissions: [], settingsAreas: ["email"] },
      { permissions: [], settingsAreas: ["email"] },
      { permissions: ["manage_users"], settingsAreas: ["server", "logs"] },
      { permissions: [], settingsAreas: [] },
    ]);
  } finally {
    await admin.close();
  }
});

test("a role from before settings had areas holds all of them or none, and stays that way", async ({ page }, info) => {
  const admin = await Admin.open();
  try {
    // As an older client makes them: one switch, on or off.
    const all = await admin.role({ name: unique(info, "Deputies"), permissions: ["manage_users", "manage_settings"] });
    const none = await admin.role({ name: unique(info, "Watchers"), permissions: [] });
    const sent = sentRoles(page);
    await signIn(page);
    await page.goto("/admin/roles");
    await expect(row(page, all.name)).toContainText("Manages users, settings");
    await expect(row(page, all.name)).not.toContainText("of 12 areas");
    await expect(row(page, none.name)).toContainText("Manages nothing");
    await editRole(page, all.name);
    expect(await ticked(page)).toEqual(AREA_IDS);
    await save(page);
    await editRole(page, none.name);
    expect(await ticked(page)).toEqual([]);
    await save(page);
    expect(sent.map(({ permissions, settingsAreas }) => ({ permissions, settingsAreas }))).toEqual([
      { permissions: ["manage_users"], settingsAreas: AREA_IDS },
      { permissions: [], settingsAreas: [] },
    ]);
    const after = await admin.listRoles();
    expect(after.find((r) => r.id === all.id)!.settingsAreas).toEqual(AREA_IDS);
    expect(after.find((r) => r.id === none.id)!.settingsAreas).toEqual([]);
  } finally {
    await admin.close();
  }
});

test("the Admin role shows every area ticked and fixed", async ({ page }, info) => {
  await signIn(page);
  // Answered here: the shared server's Admin role isn't saved.
  let sent: unknown = null;
  await page.route(/\/api\/v1\/roles\/\d+$/, (route) => {
    sent = route.request().postDataJSON();
    return route.fulfill({ status: 409, json: { code: "conflict", message: "not in this test" } });
  });
  await editRole(page, "Admin");
  expect(await ticked(page)).toEqual(AREA_IDS);
  for (const area of AREA_IDS) await expect(box(page, area), area).toBeDisabled();
  await box(page, "logs").scrollIntoViewIfNeeded();
  await audit(page, "admin role", { path: `/state/screens/settings-areas/role-admin-${info.project.name}.png`, fullPage: false });
  await page.getByRole("dialog").getByRole("button", { name: "Save changes", exact: true }).click();
  await expect.poll(() => sent).toEqual({ name: "Admin" });
});

test("an area your own role lacks can't be ticked, whatever is pressed", async ({ page }, info) => {
  test.setTimeout(60_000);
  const admin = await Admin.open();
  try {
    const own = await admin.role({ name: unique(info, "Hosts"), permissions: ["manage_users"], settingsAreas: ["email", "appearance"] });
    const beyond = await admin.role({ name: unique(info, "Loggers"), settingsAreas: ["email", "logs"] });
    const host = await admin.user(unique(info, "host"), own.id);
    const logger = await admin.user(unique(info, "logger"), beyond.id);
    const sent = sentRoles(page);
    await signIn(page, host.username);

    // A role with an area they lack: not theirs to change, nor is an account in it.
    await page.goto("/admin/roles");
    await expect(row(page, beyond.name).getByRole("button", { name: `Edit ${beyond.name}` })).toBeDisabled();
    await expect(row(page, beyond.name)).toContainText("This role can do more than yours, so you can't change it.");
    await page.goto("/admin/users");
    await expect(row(page, logger.username).getByRole("button", { name: "Edit" })).toBeDisabled();
    await page.getByRole("button", { name: "Add user" }).click();
    await dialog(page, "Add user").getByRole("combobox", { name: "Role" }).click();
    await expect(page.getByRole("option", { name: beyond.name })).toHaveAttribute("aria-disabled", "true");
    await expect(page.getByRole("option", { name: own.name })).not.toHaveAttribute("aria-disabled", "true");
    await page.keyboard.press("Escape");
    await expect(page.getByRole("option")).toHaveCount(0);

    const name = unique(info, "Greeters");
    await page.goto("/admin/roles");
    await page.getByRole("button", { name: "Add role" }).click();
    await dialog(page, "Add role").getByLabel("Name").fill(name);
    for (const area of AREA_IDS) {
      if (area === "email" || area === "appearance") await expect(box(page, area), area).toBeEnabled();
      else {
        await expect(box(page, area), area).toBeDisabled();
        await expect(box(page, area), area).toHaveAccessibleDescription(NOT_YOURS);
      }
    }

    const logs = box(page, "logs");
    const label = group(page).getByText(AREAS.logs, { exact: true });
    await logs.scrollIntoViewIfNeeded();
    // The pointer, on the box and on its label.
    for (const target of [logs, label]) {
      const at = (await target.boundingBox())!;
      const point = { x: at.x + at.width / 2, y: at.y + at.height / 2 };
      await page.mouse.click(point.x, point.y);
      if (info.project.use.hasTouch) await page.touchscreen.tap(point.x, point.y);
    }
    // The keyboard: Tab and a remote's arrows go past it, between the two they may tick.
    const passed = async (key: string, from: Area, to: Area) => {
      await box(page, from).focus();
      for (let i = 0; i < 4 && !(await box(page, to).evaluate((el) => el === document.activeElement)); i++) {
        await page.keyboard.press(key);
        await expect(logs, `${key} stops at an area that can't be ticked`).not.toBeFocused();
      }
      await expect(box(page, to), `${key} from ${from}`).toBeFocused();
    };
    await passed("Tab", "email", "appearance");
    if (info.project.name === "tv") {
      await passed("ArrowDown", "email", "appearance");
      await passed("ArrowUp", "appearance", "email");
    }
    await logs.evaluate((el: HTMLElement) => el.focus());
    await page.keyboard.press("Space");
    await page.keyboard.press("Enter");
    await idle(page);
    // Space went to whichever box had focus, never to one of these.
    for (const area of AREA_IDS) if (area !== "email" && area !== "appearance") await expect(box(page, area), area).not.toBeChecked();

    if (!(await box(page, "appearance").isChecked())) await box(page, "appearance").click();
    if (await box(page, "email").isChecked()) await box(page, "email").click();
    await dialog(page, "Add role").getByRole("button", { name: "Create role" }).click();
    await expect(page.getByRole("dialog")).toHaveCount(0);
    expect(sent.map((r) => r.settingsAreas)).toEqual([["appearance"]]);
    const made = (await admin.listRoles()).find((r) => r.name === name);
    expect(made?.settingsAreas).toEqual(["appearance"]);
    admin.track("roles", made!.id);
  } finally {
    await admin.close();
  }
});

test("a remote's arrows reach every area, and OK ticks it", async ({ page }, info) => {
  test.skip(info.project.name !== "tv", "a remote: the tv tier");
  await signIn(page);
  await page.goto("/admin/roles");
  await page.getByRole("button", { name: "Add role" }).click();
  await settled(page);
  await box(page, "server").focus();
  for (const [i, area] of AREA_IDS.entries()) {
    if (i > 0) await page.keyboard.press("ArrowDown");
    await expect(box(page, area), `ArrowDown to ${area}`).toBeFocused();
    await expect(box(page, area)).toBeInViewport();
    await page.keyboard.press("Enter");
    await expect(box(page, area), `OK on ${area}`).toBeChecked();
  }
  await page.keyboard.press("Enter");
  await expect(box(page, "appearance")).not.toBeChecked();
});
