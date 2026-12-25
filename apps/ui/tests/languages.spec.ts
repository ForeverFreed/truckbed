import AxeBuilder from "@axe-core/playwright";
import { expect, request, test, type APIRequestContext, type Page, type TestInfo } from "@playwright/test";
import { WCAG_TAGS } from "./axe";
import { signIn } from "./fixtures";
import { settled } from "./wait";

/**
 * Default audio and subtitle languages (DESIGN.md §11): an account's own on My settings →
 * Playback, naming its role's, and a role's in the role dialog. Every spec shares one server,
 * so each test makes a role and a user of its own and removes them at the end. Which tracks the
 * defaults pick is in `series-playback.spec.ts` (the rules) and `player.spec.ts` (a title).
 */

const BASE = process.env.E2E_BASE ?? "http://127.0.0.1:8431";
const PASSWORD = process.env.E2E_PASSWORD ?? "";

type Languages = { audioLanguage: string | null; subtitleLanguage: string | null; subtitleMode: string | null };

const lgOnly = (info: TestInfo) => test.skip(info.project.name !== "lg", "the tiers share one server: one tier works through the admin forms");
const unique = (info: TestInfo, base: string) => `${base}-${info.project.name}-${info.repeatEachIndex}-${Date.now().toString(36)}`;

/** The admin's side of a test: an API session, and the roles and users made through it, removed at the end. */
class Admin {
  private users: number[] = [];
  private roles: number[] = [];
  private constructor(readonly api: APIRequestContext) {}

  static async open(): Promise<Admin> {
    const api = await request.newContext({ baseURL: BASE });
    const res = await api.post("/api/v1/auth/login", { data: { username: process.env.E2E_USER, password: PASSWORD, client: "playwright" } });
    expect(res.status(), "admin sign-in").toBe(200);
    return new Admin(api);
  }

  /** A user in a role of its own with these default languages. */
  async viewer(info: TestInfo, languages: Partial<Languages>): Promise<string> {
    const name = unique(info, "lang");
    const role = await this.api.post("/api/v1/roles", { data: { name, languages } });
    expect(role.status(), `create role ${name}`).toBe(201);
    const roleId = ((await role.json()) as { id: number }).id;
    this.roles.push(roleId);
    const user = await this.api.post("/api/v1/users", { data: { username: name, password: PASSWORD, roleId } });
    expect(user.status(), `create user ${name}`).toBe(201);
    this.users.push(((await user.json()) as { id: number }).id);
    return name;
  }

  /** Remember a role made through the UI, to remove it with the rest. */
  track(roleId: number) {
    this.roles.push(roleId);
  }

  async close() {
    for (const id of this.users) expect([204, 404], `delete user ${id}`).toContain((await this.api.delete(`/api/v1/users/${id}`)).status());
    for (const id of this.roles) expect([204, 404], `delete role ${id}`).toContain((await this.api.delete(`/api/v1/roles/${id}`)).status());
    await this.api.dispose();
  }
}

/** The signed-in user's saved language fields. */
async function ownLanguages(page: Page): Promise<Languages | string> {
  const res = await page.request.get("/api/v1/me/preferences");
  if (res.status() !== 200) return `status ${res.status()}`;
  const p = (await res.json()) as Languages;
  return { audioLanguage: p.audioLanguage, subtitleLanguage: p.subtitleLanguage, subtitleMode: p.subtitleMode };
}

/** Picks an option of the select labeled `label`. */
async function choose(page: Page, label: string, option: string) {
  await page.getByRole("combobox", { name: label }).click();
  await page.getByRole("option", { name: option, exact: true }).click();
  await expect(page.getByRole("combobox", { name: label })).toHaveText(option);
}

test("My settings → Playback: own default languages save, and the role's are named", async ({ page }, info) => {
  const admin = await Admin.open();
  try {
    await signIn(page, await admin.viewer(info, { audioLanguage: "ger", subtitleMode: "always" }));
    await page.goto("/settings/playback");
    await settled(page);

    // Nothing of their own: each field names what the role sets.
    await expect(page.getByRole("combobox", { name: "Audio language" })).toHaveText("My role's default (German)");
    await expect(page.getByRole("combobox", { name: "Subtitle language" })).toHaveText("My role's default (none)");
    const mode = page.locator("#setting-subtitle-mode");
    await expect(mode.getByRole("radio", { name: "My role's default (Always)" })).toBeChecked();
    const axe = await new AxeBuilder({ page }).withTags(WCAG_TAGS).analyze();
    expect(axe.violations.map((v) => `${v.id}: ${v.nodes.map((n) => n.target.join(" ")).join(", ")}`)).toEqual([]);

    await choose(page, "Audio language", "Japanese");
    await expect.poll(() => ownLanguages(page)).toEqual({ audioLanguage: "jpn", subtitleLanguage: null, subtitleMode: null });

    // This mode needs a subtitle language, and says so until it has one.
    await mode.getByRole("radio", { name: "Only when the audio isn't in the subtitle language" }).click();
    await expect(mode.getByText("Choose a subtitle language below, or no subtitles show.")).toBeVisible();
    // An option's description is read with that option.
    await expect(mode.getByRole("radio", { name: "Only when the audio isn't in the subtitle language" })).toHaveAccessibleDescription(
      "Choose a subtitle language below, or no subtitles show.",
    );
    await choose(page, "Subtitle language", "English");
    await expect(mode.getByText("Choose a subtitle language below, or no subtitles show.")).toHaveCount(0);
    await expect.poll(() => ownLanguages(page)).toEqual({ audioLanguage: "jpn", subtitleLanguage: "eng", subtitleMode: "audio_differs" });

    // What the player reads: their own, else the role's.
    await expect
      .poll(async () => {
        const res = await page.request.get("/api/v1/auth/me");
        return res.status() === 200 ? ((await res.json()) as { languageDefaults: Languages }).languageDefaults : `status ${res.status()}`;
      })
      .toEqual({ audioLanguage: "jpn", subtitleLanguage: "eng", subtitleMode: "audio_differs" });

    await page.reload();
    await settled(page);
    await expect(page.getByRole("combobox", { name: "Audio language" })).toHaveText("Japanese");
    await expect(mode.getByRole("radio", { name: "Only when the audio isn't in the subtitle language" })).toBeChecked();

    await page.screenshot({ path: `/state/screens/languages/settings-playback-${info.project.name}.png`, fullPage: true });

    // A save replaces the whole document: another preference's keeps the languages.
    const autoplay = async () => ((await (await page.request.get("/api/v1/me/preferences")).json()) as { autoplayNext: boolean }).autoplayNext;
    const before = await autoplay();
    await page.getByRole("switch", { name: "Play the next episode automatically" }).click();
    await expect.poll(autoplay).toBe(!before);
    expect(await ownLanguages(page)).toEqual({ audioLanguage: "jpn", subtitleLanguage: "eng", subtitleMode: "audio_differs" });

    // Back to the role's.
    await choose(page, "Audio language", "My role's default (German)");
    await expect.poll(() => ownLanguages(page)).toEqual({ audioLanguage: null, subtitleLanguage: "eng", subtitleMode: "audio_differs" });
  } finally {
    await admin.close();
  }
});

test("Server → Roles: a role's default languages save and show again in its dialog", async ({ page }, info) => {
  lgOnly(info);
  const admin = await Admin.open();
  try {
    await signIn(page);
    await page.goto("/admin/roles");
    await page.getByRole("button", { name: "Add role" }).click();
    const dialog = page.getByRole("dialog", { name: "Add role" });
    const name = unique(info, "lang-role");
    await dialog.getByLabel("Name").fill(name);
    const languages = dialog.locator("[data-role-languages]");
    await expect(languages.getByRole("combobox", { name: "Audio language" })).toHaveText("No default");
    await expect(languages.getByRole("radio", { name: "No default" })).toBeChecked();
    await choose(page, "Audio language", "Spanish");
    await languages.getByRole("radio", { name: "Always", exact: true }).click();
    await choose(page, "Subtitle language", "French");
    const created = page.waitForResponse((r) => r.request().method() === "POST" && r.url().endsWith("/api/v1/roles"));
    await dialog.getByRole("button", { name: "Create role" }).click();
    const res = await created;
    expect(res.status(), "create role").toBe(201);
    const role = (await res.json()) as { id: number; languages: Languages };
    admin.track(role.id);
    expect(role.languages).toEqual({ audioLanguage: "spa", subtitleLanguage: "fre", subtitleMode: "always" });
    await expect(dialog).toHaveCount(0);

    // The dialog shows them again, and a change saves.
    await page.getByRole("button", { name: `Edit ${name}` }).click();
    const edit = page.getByRole("dialog", { name: `Edit ${name}` });
    await expect(edit.getByRole("combobox", { name: "Audio language" })).toHaveText("Spanish");
    await expect(edit.getByRole("combobox", { name: "Subtitle language" })).toHaveText("French");
    await expect(edit.getByRole("radio", { name: "Always", exact: true })).toBeChecked();
    await edit.locator("[data-role-languages]").scrollIntoViewIfNeeded();
    await page.screenshot({ path: `/state/screens/languages/role-dialog-${info.project.name}.png` });
    await edit.getByRole("radio", { name: "Off", exact: true }).click();
    await choose(page, "Audio language", "No default");
    await edit.getByRole("button", { name: "Save" }).click();
    await expect(edit).toHaveCount(0);
    await expect
      .poll(async () => {
        const r = await admin.api.get("/api/v1/roles");
        return r.status() === 200 ? ((await r.json()) as { id: number; languages: Languages }[]).find((x) => x.id === role.id)?.languages : `status ${r.status()}`;
      })
      .toEqual({ audioLanguage: null, subtitleLanguage: "fre", subtitleMode: "off" });
  } finally {
    await admin.close();
  }
});
