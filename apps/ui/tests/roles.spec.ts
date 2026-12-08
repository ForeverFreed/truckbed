import AxeBuilder from "@axe-core/playwright";
import { expect, request, test, type APIRequestContext, type Browser, type Locator, type Page, type TestInfo } from "@playwright/test";
import { WCAG_TAGS } from "./axe";
import { idle, settled } from "./wait";

/**
 * Roles and permissions (DESIGN.md §2.4, §11): the Roles page, the role and library controls
 * on the user form, navigation and pages that follow the signed-in user's permissions, and
 * what a role without file details doesn't get to see. The tiers share one server, so every
 * test makes roles and users of its own (named after its tier and repeat) and removes them;
 * the tests that work through the admin forms run on one tier.
 */

const BASE = process.env.E2E_BASE ?? "http://127.0.0.1:8431";
const PASSWORD = process.env.E2E_PASSWORD ?? "";

type Role = { id: number; name: string; builtin: string | null; allLibraries: boolean; libraryIds: number[]; fileDetails: boolean; permissions: string[]; userCount: number };
type User = {
  id: number;
  username: string;
  roleId: number;
  roleName: string;
  permissions: string[];
  fileDetails: boolean;
  libraryAccess: string;
  allLibraries: boolean;
  libraryIds: number[];
  ownLibraryIds: number[];
};
type Libraries = Record<"Movies" | "Shows" | "Catalog", number>;

const lgOnly = (info: TestInfo) => test.skip(info.project.name !== "lg", "the tiers share one server: one tier works through the admin forms");
const isPhone = (page: Page) => page.viewportSize()!.width < 900;
/** A name no other tier, repeat or earlier run has used. */
const unique = (info: TestInfo, base: string) => `${base}-${info.project.name}-${info.repeatEachIndex}-${Date.now().toString(36)}`;

/** The admin's side of a test: an API session, and everything made through it, removed at the end. */
class Admin {
  private users: number[] = [];
  private roles: number[] = [];
  private invites: number[] = [];
  private constructor(
    readonly api: APIRequestContext,
    readonly libraries: Libraries,
  ) {}

  static async open(): Promise<Admin> {
    const api = await request.newContext({ baseURL: BASE });
    const res = await api.post("/api/v1/auth/login", { data: { username: process.env.E2E_USER, password: PASSWORD, client: "playwright" } });
    expect(res.status(), "admin sign-in").toBe(200);
    const libs = await api.get("/api/v1/libraries");
    expect(libs.status(), "libraries").toBe(200);
    const byName = Object.fromEntries(((await libs.json()) as { id: number; name: string }[]).map((l) => [l.name, l.id]));
    for (const name of ["Movies", "Shows", "Catalog"]) expect(byName[name], `${name} library (dev/scripts/ui-e2e.sh)`).toBeTruthy();
    return new Admin(api, byName as Libraries);
  }

  async role(body: { name: string; allLibraries?: boolean; libraryIds?: number[]; fileDetails?: boolean; permissions?: string[] }): Promise<Role> {
    const res = await this.api.post("/api/v1/roles", { data: body });
    expect(res.status(), `create role ${body.name}`).toBe(201);
    const role = (await res.json()) as Role;
    this.roles.push(role.id);
    return role;
  }

  async user(username: string, roleId: number): Promise<User> {
    const res = await this.api.post("/api/v1/users", { data: { username, password: PASSWORD, roleId } });
    expect(res.status(), `create user ${username}`).toBe(201);
    const user = (await res.json()) as User;
    this.users.push(user.id);
    return user;
  }

  /** Remember something made through the UI, to remove it with the rest. */
  track(kind: "users" | "roles" | "invites", id: number) {
    this[kind].push(id);
  }

  /** Stop tracking a role the test deleted itself: the server may give its id to another test's role. */
  forget(kind: "roles", id: number) {
    this[kind] = this[kind].filter((tracked) => tracked !== id);
  }

  async listRoles(): Promise<Role[]> {
    const res = await this.api.get("/api/v1/roles");
    expect(res.status(), "roles").toBe(200);
    return (await res.json()) as Role[];
  }

  async listUsers(): Promise<User[]> {
    const res = await this.api.get("/api/v1/users");
    expect(res.status(), "users").toBe(200);
    return (await res.json()) as User[];
  }

  async userNamed(username: string): Promise<User> {
    const user = (await this.listUsers()).find((u) => u.username === username);
    expect(user, `user ${username}`).toBeTruthy();
    return user!;
  }

  /** Invites and users go first: a role with either can't be deleted. */
  async close() {
    for (const id of this.invites) expect([204, 404], `delete invite ${id}`).toContain((await this.api.delete(`/api/v1/invites/${id}`)).status());
    for (const id of this.users) expect([204, 404], `delete user ${id}`).toContain((await this.api.delete(`/api/v1/users/${id}`)).status());
    for (const id of this.roles) expect([204, 404], `delete role ${id}`).toContain((await this.api.delete(`/api/v1/roles/${id}`)).status());
    await this.api.dispose();
  }
}

async function signIn(page: Page, username = process.env.E2E_USER) {
  const res = await page.request.post("/api/v1/auth/login", { data: { username, password: PASSWORD, client: "playwright" } });
  expect(res.status(), `sign in as ${username}`).toBe(200);
}

/** Every 403 the page's own requests get, as "GET /api/v1/users". */
function forbidden(page: Page): string[] {
  const seen: string[] = [];
  page.on("response", (r) => {
    if (r.status() === 403) seen.push(`${r.request().method()} ${new URL(r.url()).pathname}${new URL(r.url()).search}`);
  });
  return seen;
}

/** The Server area's page links: the sub-nav from tablets up, the area's list on phones. */
const serverNav = (page: Page) => page.getByRole("navigation", { name: "Server pages" });
const row = (page: Page, name: string) => page.locator("li").filter({ has: page.getByRole("heading", { name, exact: true }) });
const noAccess = (page: Page) => page.getByRole("heading", { name: "You don't have access to this" });
const cards = (page: Page) => page.locator("main a[href^='/item/'][title]");

/** Pick an option of one of our selects (a Radix listbox). */
async function choose(page: Page, select: Locator, option: string) {
  await select.click();
  await page.getByRole("option", { name: option, exact: true }).click();
}

/** Open the account menu (tablets up) or the phone's settings list: where the Server area's link lives. */
async function openAccountPlaces(page: Page): Promise<Locator> {
  if (isPhone(page)) {
    await page.goto("/settings");
    await expect(page.getByRole("link", { name: "Profile" })).toBeVisible();
    return page.locator("main");
  }
  await page.goto("/");
  await page.getByRole("button", { name: /^Account: / }).click();
  const menu = page.getByRole("menu");
  await expect(menu.getByRole("menuitem", { name: "My settings" })).toBeVisible();
  return menu;
}
const place = (page: Page, where: Locator, name: string) => where.getByRole(isPhone(page) ? "link" : "menuitem", { name });

/** The open dialog at this tier: no accessibility violations, nothing wider than the screen, and a screenshot for review. */
async function auditDialog(page: Page, name: string, info: TestInfo) {
  await settled(page);
  const overflow = await page.evaluate(() => document.documentElement.scrollWidth - window.innerWidth);
  expect(overflow, `${name}: page scrolls sideways by ${overflow}px`).toBeLessThanOrEqual(0);
  const axe = await new AxeBuilder({ page }).withTags(WCAG_TAGS).analyze();
  expect(
    axe.violations.map((v) => `${v.id} (${v.impact}): ${v.nodes.map((n) => n.target.join(" ")).slice(0, 3).join(", ")}`),
    `${name}: axe`,
  ).toEqual([]);
  await page.screenshot({ path: `/state/screens/account/${name}-${info.project.name}.png` });
}

test("the role form and the user form's role and library fields, at every tier", async ({ page }, info) => {
  await signIn(page);
  await page.goto("/admin/roles");
  await page.getByRole("button", { name: "Add role" }).click();
  const role = page.getByRole("dialog", { name: "Add role" });
  await role.getByRole("radio", { name: "Only the libraries chosen below" }).click();
  await expect(role.getByRole("checkbox", { name: "Movies" })).toBeVisible();
  await auditDialog(page, "role-form", info);
  await role.getByRole("button", { name: "Cancel" }).click();

  await page.goto("/admin/users");
  await page.getByRole("button", { name: "Add user" }).click();
  const user = page.getByRole("dialog", { name: "Add user" });
  // A new account starts in the default role, with the role's libraries.
  await expect(user.getByRole("radio", { name: "The role's libraries", exact: true })).toBeChecked();
  await expect(user.locator("[data-access-summary]")).toHaveText("Sees every library, including ones added later.");
  await user.getByRole("radio", { name: "Only these" }).click();
  await expect(user.locator("[data-access-summary]")).toHaveText("Sees no libraries.");
  await auditDialog(page, "user-form-role", info);
  // The role list opens above the dialog.
  await user.getByRole("combobox", { name: "Role" }).click();
  await expect(page.getByRole("option", { name: /^Admin/ })).toBeVisible();
  await page.screenshot({ path: `/state/screens/account/user-form-roles-${info.project.name}.png` });
  await page.getByRole("option", { name: /^Admin/ }).click();
  await expect(user.locator("[data-access-summary]")).toHaveText("This role always sees every library, including ones added later.");
  await user.getByRole("button", { name: "Cancel" }).click();
});

test("a role with one library, no file details and no permissions: only that library, nothing about files, no Server area", async ({ page }, info) => {
  test.setTimeout(60_000);
  const admin = await Admin.open();
  try {
    const role = await admin.role({ name: unique(info, "Guests"), allLibraries: false, libraryIds: [admin.libraries.Movies], fileDetails: false });
    const user = await admin.user(unique(info, "guest"), role.id);
    expect(user).toMatchObject({ fileDetails: false, permissions: [], allLibraries: false, libraryIds: [admin.libraries.Movies] });
    const refused = forbidden(page);
    await signIn(page, user.username);

    // Only the role's library.
    await page.goto("/libraries");
    const main = page.locator("main");
    await expect(main.getByRole("link", { name: /Movies/ })).toBeVisible();
    await expect(main.getByRole("link", { name: /Shows|Catalog/ })).toHaveCount(0);

    // The library view: no sorting, columns or filter fields about the files.
    const library = `/library/${admin.libraries.Movies}`;
    await page.goto(library);
    await expect(cards(page).first()).toBeVisible();
    await page.getByRole("combobox", { name: "Sort by" }).click();
    await expect(page.getByRole("option", { name: "Title", exact: true })).toBeVisible();
    await expect(page.getByRole("option", { name: "Size", exact: true }), "the sort menu offers Size to a role without file details").toHaveCount(0);
    await page.keyboard.press("Escape");
    await page.getByRole("button", { name: "More filters" }).click();
    const panel = page.getByRole("region", { name: "More filters" });
    await panel.getByRole("button", { name: "Add rule" }).click();
    await panel.getByRole("combobox", { name: "Field" }).click();
    await expect(page.getByRole("option", { name: "Year", exact: true })).toBeVisible();
    await expect(page.getByRole("option", { name: /^(Resolution|Video codec|HDR|Size)$/ }), "More filters offers file-detail fields").toHaveCount(0);
    await page.keyboard.press("Escape");
    await page.goto(`${library}?view=list`);
    const table = page.getByRole("table", { name: "Titles" });
    await expect(table.getByRole("columnheader", { name: /Title/ })).toBeVisible();
    await expect(table.getByRole("columnheader", { name: /Resolution|Codec|Size|HDR/ }), "the list shows file-detail columns").toHaveCount(0);

    // A URL (or a saved view) that sorts and filters by file details opens without them.
    const where = encodeURIComponent(JSON.stringify({ match: "all", rules: [{ field: "size", op: "gt", value: 1 }], groups: [] }));
    await page.goto(`${library}?sort=size&res=uhd&hdr=1&codec=hevc&where=${where}`);
    await expect(cards(page).first(), "a view sorted and filtered by file details shows the library's titles").toBeVisible();
    await expect(page.getByText("4 items", { exact: true })).toBeVisible();
    // The same for a remembered view.
    const prefs = await page.request.get("/api/v1/me/preferences");
    expect(prefs.status()).toBe(200);
    const filters = { played: null, resolutions: [], codecs: [], hdr: null, addedWithinDays: null, missingMetadata: null };
    const remembered = { view: "list", sort: "size", order: "desc", filters, columns: ["title", "year", "size", "codec"] };
    const saved = await page.request.put("/api/v1/me/preferences", { data: { ...((await prefs.json()) as object), libraries: { [String(admin.libraries.Movies)]: remembered } } });
    expect(saved.status()).toBe(200);
    await page.goto(library);
    await expect(table.getByRole("columnheader", { name: /Year/ }), "a remembered view sorted by size opens as a list").toBeVisible();
    await expect(table.getByRole("columnheader", { name: /Size|Codec/ })).toHaveCount(0);

    // The details page: playable, without the technical panel.
    const items = await page.request.get(`/api/v1/libraries/${admin.libraries.Movies}/items?limit=1`);
    expect(items.status()).toBe(200);
    const itemId = ((await items.json()) as { items: { id: number }[] }).items[0]!.id;
    await page.goto(`/item/${itemId}`);
    await expect(page.getByRole("main").getByRole("link", { name: /^(Play|Resume from)/ })).toBeVisible();
    await expect(page.getByRole("button", { name: "Technical details" }), "the details page shows the technical panel").toHaveCount(0);
    await expect(page.getByText("Container")).toHaveCount(0);

    // No badges option (there is nothing they could show), no Server area.
    await page.goto("/settings/display");
    await expect(page.getByText("Single-key shortcuts")).toBeVisible();
    await expect(page.getByText("Show 4K and HDR badges"), "Display offers the 4K and HDR badges").toHaveCount(0);
    const places = await openAccountPlaces(page);
    await expect(place(page, places, "Server settings")).toHaveCount(0);
    await expect(place(page, places, "Activity")).toHaveCount(0);
    await page.goto("/admin");
    await expect(noAccess(page)).toBeVisible();

    await settled(page);
    expect(refused, "requests the server refused").toEqual([]);
  } finally {
    await admin.close();
  }
});

test("a role that only manages libraries: the Server area has Libraries and Activity, and nothing asks for more", async ({ page }, info) => {
  test.setTimeout(60_000);
  const admin = await Admin.open();
  try {
    const role = await admin.role({ name: unique(info, "Librarians"), permissions: ["manage_libraries"] });
    const user = await admin.user(unique(info, "librarian"), role.id);
    expect(user.permissions).toEqual(["manage_libraries"]);
    const refused = forbidden(page);
    await signIn(page, user.username);

    const places = await openAccountPlaces(page);
    await expect(place(page, places, "Server settings"), "someone who manages libraries has the Server area").toBeVisible();
    await place(page, places, "Server settings").click();
    // Tablets up open the first page they have; phones list the pages.
    await expect(page).toHaveURL(isPhone(page) ? /\/admin$/ : /\/admin\/libraries$/);
    await expect(serverNav(page).getByRole("link")).toHaveText(["Libraries", "Activity"]);

    await page.goto("/admin/libraries");
    await expect(page.getByRole("heading", { name: "Movies", exact: true })).toBeVisible();
    await expect(page.getByRole("button", { name: "Add library" })).toBeVisible();
    await expect(page.getByRole("heading", { name: "Library settings" })).toHaveCount(0);

    await page.goto("/admin/activity");
    await expect(page.getByRole("heading", { name: "Library scans" })).toBeVisible();
    await expect(page.getByRole("heading", { name: "Full library index" })).toBeVisible();
    // What's playing belongs to whoever manages users: not shown, and not asked for.
    await settled(page);
    expect(refused, "requests the Activity page made that the server refused").toEqual([]);
    await expect(page.getByRole("heading", { name: "Playing now" })).toHaveCount(0);

    // Pages for other permissions say so instead of trying.
    for (const path of ["/admin/users", "/admin/roles", "/admin/general", "/admin/plugins", "/admin/logs", "/admin/about"]) {
      await page.goto(path);
      await expect(noAccess(page), path).toBeVisible();
    }
    await page.goto("/admin/no-such-page");
    await expect(page.getByRole("heading", { name: "There's nothing here" })).toBeVisible();

    // Everyday pages, with the library actions this role has.
    await page.goto("/");
    await expect(page.getByRole("heading", { name: /Recently added/ }).first()).toBeVisible();
    await page.goto("/item/1");
    await expect(page.getByRole("heading", { level: 1 })).toBeVisible();
    await page.getByRole("button", { name: "More actions" }).click();
    await expect(page.getByRole(page.viewportSize()!.width < 600 ? "button" : "menuitem", { name: "Refresh metadata" })).toBeVisible();
    await page.keyboard.press("Escape");

    await settled(page);
    expect(refused, "requests the server refused").toEqual([]);
  } finally {
    await admin.close();
  }
});

test("someone who manages users but isn't an admin can't reach past their own role", async ({ page }, info) => {
  lgOnly(info);
  test.setTimeout(60_000);
  const admin = await Admin.open();
  try {
    const role = await admin.role({ name: unique(info, "Hosts"), permissions: ["manage_users"] });
    const user = await admin.user(unique(info, "host"), role.id);
    const refused = forbidden(page);
    await signIn(page, user.username);

    await page.goto("/admin");
    await expect(page).toHaveURL(/\/admin\/users$/);
    await expect(serverNav(page).getByRole("link")).toHaveText(["Users", "Roles", "Activity", "Statistics"]);
    // The account settings below the users belong to whoever manages settings.
    await expect(row(page, user.username)).toBeVisible();
    await expect(page.getByRole("heading", { name: "Account settings" })).toHaveCount(0);

    // An admin's account: listed, not theirs to change.
    const adminRow = row(page, "E2E Admin");
    await expect(adminRow.getByRole("button", { name: "Edit" })).toBeDisabled();
    await expect(adminRow.getByRole("button", { name: /^More actions for/ })).toBeDisabled();
    await expect(adminRow).toContainText("Their role can do more than yours, so you can't change this account.");
    // Their own account: everything but the role.
    await row(page, user.username).getByRole("button", { name: "Edit" }).click();
    const own = page.getByRole("dialog", { name: `Edit ${user.username}` });
    await expect(own.getByRole("combobox", { name: "Role" })).toBeDisabled();
    await expect(own).toContainText("You can't change your own role.");
    await own.getByRole("button", { name: "Cancel" }).click();
    // A new account: the Admin role is listed, not on offer.
    await page.getByRole("button", { name: "Add user" }).click();
    const adding = page.getByRole("dialog", { name: "Add user" });
    await adding.getByRole("combobox", { name: "Role" }).click();
    await expect(page.getByRole("option", { name: /^Admin/ })).toHaveAttribute("aria-disabled", "true");
    await expect(page.getByRole("option", { name: role.name })).not.toHaveAttribute("aria-disabled", "true");
    await page.keyboard.press("Escape");
    await adding.getByRole("button", { name: "Cancel" }).click();

    await page.goto("/admin/roles");
    const adminRole = row(page, "Admin");
    await expect(adminRole.getByRole("button", { name: "Edit Admin" })).toBeDisabled();
    await expect(adminRole).toContainText("This role can do more than yours, so you can't change it.");
    await page.getByRole("button", { name: "Add role" }).click();
    const dialog = page.getByRole("dialog", { name: "Add role" });
    await expect(dialog.getByRole("checkbox", { name: "Manage users" })).toBeEnabled();
    for (const name of ["Manage libraries", "Manage server settings", "Manage plugins"]) await expect(dialog.getByRole("checkbox", { name }), name).toBeDisabled();
    await expect(dialog.getByText("Your own role doesn't have this, so you can't give it.")).toHaveCount(3);
    await dialog.getByRole("button", { name: "Cancel" }).click();

    await page.goto("/admin/activity");
    await expect(page.getByRole("heading", { name: "Playing now" })).toBeVisible();
    await expect(page.getByRole("heading", { name: "Library scans" })).toHaveCount(0);
    await expect(page.getByRole("button", { name: "Scan all" })).toHaveCount(0);

    await settled(page);
    expect(refused, "requests the server refused").toEqual([]);
  } finally {
    await admin.close();
  }
});

test("Roles page: make a role, give it to a new user, and delete only what's unused", async ({ page }, info) => {
  lgOnly(info);
  test.setTimeout(90_000);
  const admin = await Admin.open();
  try {
    await signIn(page);
    await page.goto("/admin/roles");
    // The built-in roles: Admin takes a new name and nothing else; neither can be deleted.
    const adminRole = row(page, "Admin");
    await expect(adminRole).toContainText("Built in");
    await expect(adminRole).toContainText("Manages users, libraries, settings, plugins");
    await expect(adminRole.getByRole("button", { name: "Delete Admin" })).toBeDisabled();
    await expect(adminRole).toContainText("Built-in roles can't be deleted.");
    await expect(page.locator("li").filter({ hasText: "Default for new users" }).getByRole("button", { name: /^Delete / })).toBeDisabled();
    await adminRole.getByRole("button", { name: "Edit Admin" }).click();
    const editAdmin = page.getByRole("dialog", { name: "Edit Admin" });
    await expect(editAdmin.getByLabel("Name")).toHaveValue("Admin");
    await expect(editAdmin).toContainText("This role always has full access");
    await expect(editAdmin.getByRole("checkbox")).toHaveCount(0);
    await expect(editAdmin.getByRole("switch")).toHaveCount(0);
    await expect(editAdmin.getByRole("radio")).toHaveCount(0);
    await expect(editAdmin.getByRole("spinbutton")).toHaveCount(0);
    await expect(editAdmin).toContainText("No limit");
    await editAdmin.getByRole("button", { name: "Save" }).click();
    await expect(editAdmin).toBeHidden();
    expect((await admin.listRoles()).find((r) => r.builtin === "admin")).toMatchObject({ name: "Admin", allLibraries: true, fileDetails: true });

    // A role with one library, no file details and nothing to manage.
    const name = unique(info, "Kids");
    await page.getByRole("button", { name: "Add role" }).click();
    const dialog = page.getByRole("dialog", { name: "Add role" });
    await dialog.getByRole("button", { name: "Create role" }).click();
    await expect(dialog.getByText("Give the role a name.")).toBeVisible();
    await dialog.getByLabel("Name").fill(name);
    // Managing libraries means every library: the list isn't on offer while it's ticked.
    await dialog.getByRole("checkbox", { name: "Manage libraries" }).click();
    await expect(dialog.getByRole("radio", { name: "Only the libraries chosen below" })).toBeDisabled();
    await dialog.getByRole("checkbox", { name: "Manage libraries" }).click();
    await dialog.getByRole("radio", { name: "Only the libraries chosen below" }).click();
    await dialog.getByRole("checkbox", { name: "Movies" }).click();
    await dialog.getByRole("switch", { name: "Show file details (size, bitrate, codecs)" }).click();
    // Remote streams per user: a whole number up to 100, checked in the form.
    const remote = dialog.getByRole("spinbutton", { name: "Remote streams per user" });
    await expect(remote).toHaveValue("0");
    await remote.fill("101");
    await dialog.getByRole("button", { name: "Create role" }).click();
    await expect(dialog.getByText("Enter a whole number from 0 to 100.")).toBeVisible();
    await expect(remote).toHaveAttribute("aria-invalid", "true");
    await remote.fill("2");
    await dialog.getByRole("button", { name: "Create role" }).click();
    await expect(dialog).toBeHidden();
    const kids = row(page, name);
    await expect(kids).toContainText("Movies · File details hidden · 2 remote streams per user · Manages nothing · 0 users");
    const made = (await admin.listRoles()).find((r) => r.name === name);
    expect(made, "the new role").toBeTruthy();
    admin.track("roles", made!.id);
    expect(made).toMatchObject({ allLibraries: false, libraryIds: [admin.libraries.Movies], fileDetails: false, permissions: [], builtin: null, remoteStreams: 2 });

    // The same name again is refused in the form, input kept.
    await page.getByRole("button", { name: "Add role" }).click();
    await dialog.getByLabel("Name").fill(name);
    await dialog.getByRole("button", { name: "Create role" }).click();
    await expect(dialog.getByText("Another role already has that name.")).toBeVisible();
    await expect(dialog.getByLabel("Name")).toHaveValue(name);
    await dialog.getByRole("button", { name: "Cancel" }).click();

    // A new user in that role.
    const username = unique(info, "kid");
    await page.goto("/admin/users");
    await page.getByRole("button", { name: "Add user" }).click();
    const adding = page.getByRole("dialog", { name: "Add user" });
    await adding.getByLabel("Username").fill(username);
    await adding.getByLabel("Password").fill(PASSWORD);
    await choose(page, adding.getByRole("combobox", { name: "Role" }), name);
    await expect(adding.locator("[data-access-summary]")).toHaveText("Sees: Movies.");
    await adding.getByRole("button", { name: "Create user" }).click();
    await expect(adding).toBeHidden();
    await expect(row(page, username)).toContainText(name);
    const kid = await admin.userNamed(username);
    admin.track("users", kid.id);
    expect(kid).toMatchObject({ roleId: made!.id, roleName: name, libraryAccess: "role", fileDetails: false, permissions: [], allLibraries: false, libraryIds: [admin.libraries.Movies] });

    // In use: Delete is off and says why.
    await page.goto("/admin/roles");
    await expect(kids).toContainText("1 user");
    await expect(kids.getByRole("button", { name: `Delete ${name}` })).toBeDisabled();
    await expect(kids).toContainText("1 user has this role. Give them another role before deleting it.");

    // A role only an invite uses has no users to count: the server refuses, and the dialog says why.
    const invited = await admin.role({ name: unique(info, "Invited") });
    const invite = await admin.api.post("/api/v1/invites", { data: { roleId: invited.id, note: "roles.spec" } });
    expect(invite.status(), "create invite").toBe(201);
    admin.track("invites", ((await invite.json()) as { invite: { id: number } }).invite.id);
    const unused = await admin.role({ name: unique(info, "Unused") });
    await page.reload();
    await row(page, invited.name).getByRole("button", { name: `Delete ${invited.name}` }).click();
    const confirm = page.getByRole("dialog", { name: `Delete the role \u201c${invited.name}\u201d?` });
    await confirm.getByRole("button", { name: "Delete" }).click();
    await expect(confirm.getByRole("alert")).toHaveText("This role still has users or invites. Give the users another role and remove the invites, then delete it.");
    await confirm.getByRole("button", { name: "Cancel" }).click();
    await expect(row(page, invited.name)).toBeVisible();

    // An unused role goes.
    await row(page, unused.name).getByRole("button", { name: `Delete ${unused.name}` }).click();
    await page.getByRole("dialog", { name: `Delete the role \u201c${unused.name}\u201d?` }).getByRole("button", { name: "Delete" }).click();
    await expect(row(page, unused.name)).toHaveCount(0);
    admin.forget("roles", unused.id);
    // By name: a role another test makes meanwhile can take the freed id.
    await expect.poll(async () => (await admin.listRoles()).some((r) => r.name === unused.name)).toBe(false);
  } finally {
    await admin.close();
  }
});

test("the user form's three library choices give the libraries they say, and a full-access role takes none", async ({ page }, info) => {
  lgOnly(info);
  test.setTimeout(90_000);
  const admin = await Admin.open();
  const { Movies, Shows, Catalog } = admin.libraries;
  try {
    const role = await admin.role({ name: unique(info, "Family"), allLibraries: false, libraryIds: [Movies] });
    const full = await admin.role({ name: unique(info, "Curators"), permissions: ["manage_libraries"] });
    const user = await admin.user(unique(info, "member"), role.id);
    await signIn(page);
    await page.goto("/admin/users");
    const dialog = page.getByRole("dialog", { name: `Edit ${user.username}` });
    const summary = dialog.locator("[data-access-summary]");
    const edit = async () => {
      await row(page, user.username).getByRole("button", { name: "Edit" }).click();
      await expect(dialog).toBeVisible();
    };
    const save = async () => {
      await dialog.getByRole("button", { name: "Save" }).click();
      await expect(dialog).toBeHidden();
      return admin.userNamed(user.username);
    };
    const sorted = (ids: number[]) => [...ids].sort((a, b) => a - b);

    await edit();
    await expect(dialog.getByRole("radio", { name: "The role's libraries", exact: true })).toBeChecked();
    await expect(summary).toHaveText("Sees: Movies.");
    await dialog.getByRole("radio", { name: "The role's libraries, plus these" }).click();
    await dialog.getByRole("checkbox", { name: "Shows" }).click();
    await expect(summary).toHaveText("Sees: Movies, Shows.");
    let saved = await save();
    expect(saved).toMatchObject({ libraryAccess: "role_plus", allLibraries: false, ownLibraryIds: [Shows] });
    expect(sorted(saved.libraryIds)).toEqual(sorted([Movies, Shows]));
    await expect(row(page, user.username)).toContainText("2 libraries");

    await edit();
    await dialog.getByRole("radio", { name: "Only these" }).click();
    await dialog.getByRole("checkbox", { name: "Shows" }).click();
    await dialog.getByRole("checkbox", { name: "Catalog" }).click();
    await expect(summary).toHaveText("Sees: Catalog.");
    saved = await save();
    expect(saved).toMatchObject({ libraryAccess: "own", allLibraries: false, libraryIds: [Catalog], ownLibraryIds: [Catalog] });

    // Back to the role's: the account's own list is kept for later, and counts for nothing.
    await edit();
    await dialog.getByRole("radio", { name: "The role's libraries", exact: true }).click();
    await expect(dialog.getByRole("checkbox", { name: "Catalog" })).toHaveCount(0);
    await expect(summary).toHaveText("Sees: Movies.");
    saved = await save();
    expect(saved).toMatchObject({ libraryAccess: "role", allLibraries: false, libraryIds: [Movies], ownLibraryIds: [Catalog] });

    // A role that manages libraries sees them all: the other two choices are off.
    await edit();
    await dialog.getByRole("radio", { name: "Only these" }).click();
    await choose(page, dialog.getByRole("combobox", { name: "Role" }), full.name);
    await expect(dialog.getByRole("radio", { name: "The role's libraries", exact: true })).toBeChecked();
    await expect(dialog.getByRole("radio", { name: "The role's libraries, plus these" })).toBeDisabled();
    await expect(dialog.getByRole("radio", { name: "Only these" })).toBeDisabled();
    await expect(dialog.getByRole("checkbox", { name: "Catalog" })).toHaveCount(0);
    await expect(summary).toHaveText("This role always sees every library, including ones added later.");
    saved = await save();
    expect(saved).toMatchObject({ roleId: full.id, libraryAccess: "role", allLibraries: true, permissions: ["manage_libraries"] });
    await expect(row(page, user.username)).toContainText("All libraries");
  } finally {
    await admin.close();
  }
});

test("an invite carries a role and its library choice", async ({ page }, info) => {
  lgOnly(info);
  const admin = await Admin.open();
  try {
    const role = await admin.role({ name: unique(info, "Friends"), allLibraries: false, libraryIds: [admin.libraries.Movies] });
    const note = unique(info, "invite");
    await signIn(page);
    await page.goto("/admin/users");
    await page.getByRole("button", { name: "Invite", exact: true }).click();
    const dialog = page.getByRole("dialog", { name: "Invite" });
    await dialog.getByLabel("Note").fill(note);
    await choose(page, dialog.getByRole("combobox", { name: "Role" }), role.name);
    await dialog.getByRole("radio", { name: "The role's libraries, plus these" }).click();
    await dialog.getByRole("checkbox", { name: "Shows" }).click();
    await expect(dialog.locator("[data-access-summary]")).toHaveText("Sees: Movies, Shows.");
    await dialog.getByRole("button", { name: "Create invite" }).click();
    await page.getByRole("dialog", { name: "Invite created" }).getByRole("button", { name: "Done" }).click();
    await expect(row(page, note)).toContainText(`Role: ${role.name}`);
    await expect(row(page, note)).toContainText("2 libraries");
    const list = await admin.api.get("/api/v1/invites");
    expect(list.status()).toBe(200);
    const invite = ((await list.json()) as { id: number; note: string; roleId: number; libraryAccess: string; ownLibraryIds: number[] }[]).find((i) => i.note === note);
    expect(invite, "the invite").toBeTruthy();
    admin.track("invites", invite!.id);
    expect(invite).toMatchObject({ roleId: role.id, libraryAccess: "role_plus", ownLibraryIds: [admin.libraries.Shows] });
  } finally {
    await admin.close();
  }
});

/** A second signed-in page, at this tier's size. */
async function secondPage(browser: Browser, page: Page) {
  const context = await browser.newContext({ baseURL: BASE, locale: "en-US", colorScheme: "dark", reducedMotion: "reduce", viewport: page.viewportSize()! });
  return { context, page: await context.newPage() };
}

test("an open page follows a change to its user's role without a reload", async ({ page, browser }, info) => {
  test.setTimeout(60_000);
  const admin = await Admin.open();
  try {
    const role = await admin.role({ name: unique(info, "Changing"), allLibraries: false, libraryIds: [admin.libraries.Movies] });
    const user = await admin.user(unique(info, "changing"), role.id);
    const refused = forbidden(page);
    await signIn(page, user.username);
    // The live stream opens after first paint; the changes below end it, and the page has to notice.
    const stream = page.waitForResponse((r) => new URL(r.url()).pathname === "/api/v1/events");
    // Where the libraries are listed: the sidebar, or the Libraries tab on phones.
    await page.goto(isPhone(page) ? "/libraries" : "/");
    const libraries = isPhone(page) ? page.locator("main") : page.getByRole("complementary", { name: "Navigation" });
    await expect(libraries.getByRole("link", { name: /Movies/ })).toBeVisible();
    await expect(libraries.getByRole("link", { name: /Shows/ })).toHaveCount(0);
    expect((await stream).status(), "the live event stream").toBe(200);
    await idle(page);
    let loads = 0;
    page.on("load", () => loads++);

    const wider = await admin.api.patch(`/api/v1/roles/${role.id}`, { data: { libraryIds: [admin.libraries.Movies, admin.libraries.Shows] } });
    expect(wider.status(), "widen the role").toBe(200);
    await expect(libraries.getByRole("link", { name: /Shows/ }), "the role's new library shows up in the open page").toBeVisible({ timeout: 20_000 });

    // A permission added to the role opens the Server area, one taken away closes it again.
    const promoted = await admin.api.patch(`/api/v1/roles/${role.id}`, { data: { allLibraries: true, permissions: ["manage_libraries"] } });
    expect(promoted.status(), "give the role a permission").toBe(200);
    await expect(libraries.getByRole("link", { name: /Catalog/ })).toBeVisible({ timeout: 20_000 });
    // In-app navigation (a link), not a load.
    await page.evaluate(() => {
      history.pushState(null, "", "/admin/activity");
      dispatchEvent(new PopStateEvent("popstate"));
    });
    await expect(page.getByRole("heading", { name: "Library scans" })).toBeVisible({ timeout: 20_000 });
    const demoted = await admin.api.patch(`/api/v1/roles/${role.id}`, { data: { permissions: [] } });
    expect(demoted.status(), "take the permission away").toBe(200);
    await expect(noAccess(page), "the Server page goes away with the permission").toBeVisible({ timeout: 20_000 });
    await expect(page.getByRole("heading", { name: "Library scans" })).toHaveCount(0);

    await settled(page);
    expect(loads, "page loads since the role changed").toBe(0);
    expect(refused, "requests the server refused").toEqual([]);
    // Another device of the same user sees the same.
    const other = await secondPage(browser, page);
    try {
      await signIn(other.page, user.username);
      await other.page.goto("/admin/activity");
      await expect(noAccess(other.page)).toBeVisible();
    } finally {
      await other.context.close();
    }
  } finally {
    await admin.close();
  }
});
