import { expect, request, type APIRequestContext, type Locator, type Page, type TestInfo } from "@playwright/test";

/**
 * What the specs about roles share: the admin's side (roles, users and invites made through the
 * API and removed at the end), and where a role's Server pages show. The tiers share one server,
 * so everything a test makes is named after its tier and repeat (`unique`).
 */

export const BASE = process.env.E2E_BASE ?? "http://127.0.0.1:8431";
export const PASSWORD = process.env.E2E_PASSWORD ?? "";

type Role = { id: number; name: string; builtin: string | null; allLibraries: boolean; libraryIds: number[]; fileDetails: boolean; permissions: string[]; settingsAreas: string[]; userCount: number };
type User = {
  id: number;
  username: string;
  roleId: number;
  roleName: string;
  permissions: string[];
  settingsAreas: string[];
  fileDetails: boolean;
  libraryAccess: string;
  allLibraries: boolean;
  libraryIds: number[];
  ownLibraryIds: number[];
};
type Libraries = Record<"Movies" | "Shows" | "Catalog", number>;

export const isPhone = (page: Page) => page.viewportSize()!.width < 900;
/** A name no other tier, repeat, parallel test or earlier run has used. */
export const unique = (info: TestInfo, base: string) => `${base}-${info.project.name}-${info.repeatEachIndex}-${info.workerIndex}-${Date.now().toString(36)}`;

/** The admin's side of a test: an API session, and everything made through it, removed at the end. */
export class Admin {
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

  async role(body: { name: string; allLibraries?: boolean; libraryIds?: number[]; fileDetails?: boolean; permissions?: string[]; settingsAreas?: string[] }): Promise<Role> {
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

/** Every 403 the page's own requests get, as "GET /api/v1/users". */
export function forbidden(page: Page): string[] {
  const seen: string[] = [];
  page.on("response", (r) => {
    if (r.status() === 403) seen.push(`${r.request().method()} ${new URL(r.url()).pathname}${new URL(r.url()).search}`);
  });
  return seen;
}

/** The Server area's page links: the sub-nav from tablets up, the area's list on phones. */
export const serverNav = (page: Page) => page.getByRole("navigation", { name: "Server pages" });
export const row = (page: Page, name: string) => page.locator("li").filter({ has: page.getByRole("heading", { name, exact: true }) });
export const noAccess = (page: Page) => page.getByRole("heading", { name: "You don't have access to this" });

/** Open the account menu (tablets up) or the phone's settings list: where the Server area's link lives. */
export async function openAccountPlaces(page: Page): Promise<Locator> {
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
export const place = (page: Page, where: Locator, name: string) => where.getByRole(isPhone(page) ? "link" : "menuitem", { name });
