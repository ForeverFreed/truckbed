import AxeBuilder from "@axe-core/playwright";
import { expect, request, type APIRequestContext, type Page, type TestInfo } from "@playwright/test";
import { WCAG_TAGS } from "./axe";

/** What the theme specs share: themes.spec.ts and themes.alone.spec.ts. */

const BASE = process.env.E2E_BASE ?? "http://127.0.0.1:8431";
const PASSWORD = process.env.E2E_PASSWORD ?? "";

type Theme = { id: string; name: string; builtin: boolean; scheme: string };

/** A name no other tier, repeat or earlier run has used. */
export const unique = (info: TestInfo, base: string) => `${base}-${info.project.name}-${info.repeatEachIndex}-${Date.now().toString(36)}`;

/** The admin's side of a test: an API session, and what was made through it, removed at the end. */
export class Admin {
  private users: number[] = [];
  private roles: number[] = [];
  private themes: string[] = [];
  private constructor(readonly api: APIRequestContext) {}

  static async open(): Promise<Admin> {
    const api = await request.newContext({ baseURL: BASE });
    const res = await api.post("/api/v1/auth/login", { data: { username: process.env.E2E_USER, password: PASSWORD, client: "playwright" } });
    expect(res.status(), "admin sign-in").toBe(200);
    return new Admin(api);
  }

  /** A user in a role of its own with the given theme rule. */
  async viewer(info: TestInfo, rule: { chooseTheme: boolean; allThemes?: boolean; themeIds?: string[] }): Promise<string> {
    const name = unique(info, "theme");
    const role = await this.api.post("/api/v1/roles", { data: { name, ...rule } });
    expect(role.status(), `create role ${name}`).toBe(201);
    const roleId = ((await role.json()) as { id: number }).id;
    this.roles.push(roleId);
    const user = await this.api.post("/api/v1/users", { data: { username: name, password: PASSWORD, roleId } });
    expect(user.status(), `create user ${name}`).toBe(201);
    this.users.push(((await user.json()) as { id: number }).id);
    return name;
  }

  async themes_(): Promise<Theme[]> {
    const res = await this.api.get("/api/v1/themes");
    expect(res.status(), "themes").toBe(200);
    return ((await res.json()) as { themes: Theme[] }).themes;
  }

  /** Remember a theme made through the UI, to remove it with the rest. */
  track(id: string) {
    this.themes.push(id);
  }

  async close() {
    for (const id of this.users) expect([204, 404], `delete user ${id}`).toContain((await this.api.delete(`/api/v1/users/${id}`)).status());
    for (const id of this.roles) expect([204, 404], `delete role ${id}`).toContain((await this.api.delete(`/api/v1/roles/${id}`)).status());
    for (const id of this.themes) expect([204, 404], `delete theme ${id}`).toContain((await this.api.delete(`/api/v1/themes/${id}`)).status());
    await this.api.dispose();
  }
}

export async function signIn(page: Page, username = process.env.E2E_USER) {
  const res = await page.request.post("/api/v1/auth/login", { data: { username, password: PASSWORD, client: "playwright" } });
  expect(res.status(), `sign in as ${username}`).toBe(200);
}

export async function expectNoViolations(page: Page, what: string) {
  const results = await new AxeBuilder({ page }).withTags(WCAG_TAGS).analyze();
  expect(
    results.violations.map((v) => `${v.id}: ${v.nodes.map((n) => n.target.join(" ")).join(", ")}`),
    what,
  ).toEqual([]);
}
