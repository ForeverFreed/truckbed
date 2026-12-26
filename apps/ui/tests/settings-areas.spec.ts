import { expect, type Locator, type Page } from "@playwright/test";
import { audit, signIn } from "./fixtures";
import { Admin, forbidden, isPhone, noAccess, openAccountPlaces, place, serverNav, unique } from "./roles";
import { test } from "./test";
import { idle, settled } from "./wait";

/**
 * Settings areas (DESIGN.md §2.4, §11): what an account sees of the Server area for the areas its
 * role holds, against the real server. Each case makes a role and an account in it, and looks at
 * the way in, the page list, the settings search, the command palette, and every Server page
 * opened by its address. What isn't shown must say so instead of trying: the server refuses none
 * of the requests a page makes. No setting is saved.
 */

/** The Server pages, in the sub-nav's order. */
const PAGES = {
  general: "General",
  appearance: "Appearance",
  libraries: "Libraries",
  users: "Users",
  roles: "Roles",
  transcoding: "Transcoding",
  playback: "Playback",
  networking: "Networking",
  plugins: "Plugins",
  notifications: "Notifications",
  activity: "Activity",
  statistics: "Statistics",
  metrics: "Metrics",
  logs: "Logs",
  about: "About",
} as const;
type PageId = keyof typeof PAGES;
const PAGE_IDS = Object.keys(PAGES) as PageId[];

const AREAS = ["server", "sign_in", "email", "library", "metadata", "transcoding", "playback", "plugins", "metrics", "logs", "notifications", "appearance"] as const;
type Area = (typeof AREAS)[number];

/** Something the settings search and the palette can find, what finds it, and the area it takes. */
const FINDS: { title: string; query: string; area: Area | "any" }[] = [
  { title: "Server name", query: "TRUCKBED__SERVER__NAME", area: "server" },
  { title: "Restart now", query: "Restart now", area: "server" },
  { title: "Anyone can create an account", query: "TRUCKBED__AUTH__OPEN_SIGNUP", area: "sign_in" },
  { title: "HTTPS-only sign-in cookie", query: "TRUCKBED__AUTH__SECURE_COOKIES", area: "sign_in" },
  { title: "Mail server", query: "TRUCKBED__EMAIL__SMTP_HOST", area: "email" },
  { title: "Scan every", query: "TRUCKBED__LIBRARY__SCAN_INTERVAL_MINUTES", area: "library" },
  { title: "Metadata language", query: "TRUCKBED__METADATA__LANGUAGE", area: "metadata" },
  { title: "Highest quality", query: "TRUCKBED__TRANSCODING__MAX_HEIGHT", area: "transcoding" },
  { title: "Bitrate limit for remote streams", query: "TRUCKBED__PLAYBACK__REMOTE_MAX_BITRATE_MBPS", area: "playback" },
  { title: "Allow plugin scripts", query: "TRUCKBED__PLUGINS__ALLOW_SCRIPTS", area: "plugins" },
  { title: "Record system metrics", query: "TRUCKBED__METRICS__ENABLED", area: "metrics" },
  { title: "Log detail", query: "TRUCKBED__LOGGING__LEVEL", area: "logs" },
  { title: "Add destination", query: "Add destination", area: "notifications" },
  { title: "Custom themes", query: "Custom themes", area: "appearance" },
  { title: "Export settings", query: "Export settings", area: "any" },
];

type Case = { name: string; areas: readonly Area[]; permissions?: string[]; pages: readonly PageId[] };
const CASES: Case[] = [
  { name: "no area", areas: [], pages: [] },
  { name: "only email", areas: ["email"], pages: ["users", "about"] },
  // The sign-in settings are on two pages.
  { name: "only sign_in", areas: ["sign_in"], pages: ["users", "networking", "about"] },
  { name: "only logs", areas: ["logs"], pages: ["logs", "about"] },
  { name: "only notifications", areas: ["notifications"], pages: ["notifications", "about"] },
  { name: "only appearance", areas: ["appearance"], pages: ["appearance", "about"] },
  {
    name: "every area but server",
    areas: AREAS.filter((a) => a !== "server"),
    pages: ["appearance", "libraries", "users", "transcoding", "playback", "networking", "plugins", "notifications", "metrics", "logs", "about"],
  },
  {
    name: "every area",
    areas: AREAS,
    pages: ["general", "appearance", "libraries", "users", "transcoding", "playback", "networking", "plugins", "notifications", "metrics", "logs", "about"],
  },
  { name: "every area and permission", areas: AREAS, permissions: ["manage_users", "manage_libraries", "manage_plugins"], pages: PAGE_IDS },
];

/** The command palette, open and with everything it lists loaded. */
async function openPalette(page: Page): Promise<Locator> {
  await settled(page);
  await page.keyboard.press("Control+k");
  const palette = page.getByRole("dialog", { name: "Command palette" });
  await expect(palette.getByRole("combobox")).toBeFocused();
  await settled(page);
  return palette;
}
/** Options with exactly this label, and `hint` in the line under it. */
const option = (page: Page, palette: Locator, label: string, hint: string) =>
  palette.getByRole("option").filter({ has: page.getByText(label, { exact: true }) }).filter({ hasText: hint });

for (const { name, areas, permissions = [], pages } of CASES) {
  test(`${name}: the Server area shows what the role holds, and nothing else`, async ({ page }, info) => {
    test.setTimeout(120_000);
    const holds = (area: Area | "any") => (area === "any" ? areas.length > 0 : areas.includes(area));
    const admin = await Admin.open();
    try {
      const role = await admin.role({ name: unique(info, "Areas"), permissions, settingsAreas: [...areas] });
      const user = await admin.user(unique(info, "areas"), role.id);
      expect(user.settingsAreas, "the contract's areas, in its order").toEqual([...areas]);
      const refused = forbidden(page);
      const asked: string[] = [];
      page.on("request", (r) => asked.push(new URL(r.url()).pathname));
      await signIn(page, user.username);

      await test.step("the way in, and the page list", async () => {
        const places = await openAccountPlaces(page);
        await expect(place(page, places, "Server settings")).toHaveCount(pages.length > 0 ? 1 : 0);
        await page.goto("/admin");
        if (pages.length === 0) return expect(noAccess(page)).toBeVisible();
        await expect(serverNav(page).getByRole("link")).toHaveText(pages.map((id) => PAGES[id]));
        // Tablets up open the first page; phones list them.
        await expect(page).toHaveURL(isPhone(page) ? /\/admin$/ : new RegExp(`/admin/${pages[0]}$`));
      });

      if (pages.length > 0)
        await test.step("the settings search", async () => {
          const search = page.getByRole("searchbox", { name: "Search Server" });
          for (const { title, query, area } of FINDS) {
            await search.fill(query);
            await expect(page.getByRole("heading", { name: `Settings matching “${query}”` })).toBeVisible();
            await expect(page.getByRole("main").getByRole("link").filter({ has: page.getByText(title, { exact: true }) }), `searching for ${title}`).toHaveCount(holds(area) ? 1 : 0);
          }
        });

      await test.step("the command palette", async () => {
        await page.goto("/");
        const palette = await openPalette(page);
        const input = palette.getByRole("combobox");
        for (const id of PAGE_IDS) {
          await input.fill(`${PAGES[id]} Server settings`);
          await idle(page);
          await expect(option(page, palette, PAGES[id], "Server settings"), `${PAGES[id]} in the palette`).toHaveCount(pages.includes(id) ? 1 : 0);
        }
        for (const { title, query, area } of FINDS) {
          await input.fill(query);
          await idle(page);
          await expect(option(page, palette, title, "Server ›"), `${title} in the palette`).toHaveCount(holds(area) ? 1 : 0);
        }
        await input.fill("Restart the server");
        await idle(page);
        await expect(palette.getByRole("option", { name: "Restart the server" })).toHaveCount(holds("server") ? 1 : 0);
      });

      await test.step("every page by its address", async () => {
        for (const id of PAGE_IDS) {
          await page.goto(`/admin/${id}`);
          if (pages.includes(id)) {
            await expect(page.getByRole("heading", { level: 1, name: PAGES[id], exact: true }), `/admin/${id}`).toBeVisible();
            await settled(page);
            await expect(page.getByRole("main").getByRole("alert").filter({ hasText: /\S/ }), `an error on /admin/${id}`).toHaveCount(0);
          } else await expect(noAccess(page), `/admin/${id}`).toBeVisible();
        }
      });

      await settled(page);
      expect(refused, "requests the server refused").toEqual([]);
      if (areas.length === 0) expect(asked.filter((path) => /^\/api\/v1\/(settings|system\/(problems|logs|transcoding))/.test(path)), "requests that need an area").toEqual([]);
    } finally {
      await admin.close();
    }
  });
}

/** Signs in as a new account whose role holds just these areas. */
async function signInHolding(admin: Admin, page: Page, base: string, settingsAreas: Area[], permissions: string[] = []) {
  const role = await admin.role({ name: base, settingsAreas, permissions });
  const user = await admin.user(base.toLowerCase(), role.id);
  await signIn(page, user.username);
  return role;
}

test("the page the email and sign-in settings share shows the part the account holds", async ({ page }, info) => {
  const admin = await Admin.open();
  try {
    await signInHolding(admin, page, unique(info, "Mailer"), ["email"]);
    await page.goto("/admin/users");
    await expect(page.getByRole("heading", { name: "Email", exact: true })).toBeVisible();
    await expect(page.getByLabel("Mail server")).toBeVisible();
    await expect(page.getByRole("button", { name: "Send test email" })).toBeVisible();
    await expect(page.getByRole("heading", { name: "Accounts & sign-in" })).toHaveCount(0);
    await expect(page.getByRole("switch", { name: "Anyone can create an account" })).toHaveCount(0);
    await expect(page.getByRole("button", { name: "Add user" })).toHaveCount(0);

    await signInHolding(admin, page, unique(info, "Doorman"), ["sign_in"]);
    await page.goto("/admin/users");
    await expect(page.getByRole("heading", { name: "Accounts & sign-in", exact: true })).toBeVisible();
    await expect(page.getByRole("switch", { name: "Anyone can create an account" })).toBeVisible();
    await expect(page.getByLabel("Mail server")).toHaveCount(0);
    await expect(page.getByRole("button", { name: "Send test email" })).toHaveCount(0);
    // The networking page, with the one sign-in setting there and none of the server's.
    await page.goto("/admin/networking");
    await page.getByRole("main").getByRole("button", { name: "Advanced", exact: true }).click();
    await expect(page.getByRole("switch", { name: "HTTPS-only sign-in cookie" })).toBeVisible();
    await expect(page.getByLabel("Public address")).toHaveCount(0);
    await expect(page.getByLabel("Trusted proxies")).toHaveCount(0);
  } finally {
    await admin.close();
  }
});

test("two areas together: the Server menu has the pages of both", async ({ page }, info) => {
  const admin = await Admin.open();
  try {
    await signInHolding(admin, page, unique(info, "Helpdesk"), ["email", "logs"]);
    await page.goto("/admin");
    await expect(serverNav(page).getByRole("link")).toHaveText(["Users", "Logs", "About"]);
    await audit(page, "the Server menu of two areas", { path: `/state/screens/settings-areas/server-menu-${info.project.name}.png`, fullPage: false });
  } finally {
    await admin.close();
  }
});

test("restarting takes the Server area; who can't is told who can", async ({ page }, info) => {
  const admin = await Admin.open();
  try {
    // A setting waits for a restart: answered here, the shared server's settings stay as they are.
    await page.route("**/api/v1/settings", async (route) => {
      const response = await route.fetch();
      await route.fulfill({ response, json: { ...((await response.json()) as object), restartRequired: true } });
    });
    const waiting = page.getByRole("status").filter({ hasText: "Some saved settings apply after the server restarts." });
    const restart = page.getByRole("button", { name: "Restart now" });

    await signInHolding(admin, page, unique(info, "Converter"), ["transcoding"]);
    await page.goto("/admin/about");
    await expect(waiting).toContainText("Someone whose role has the Server settings can restart it.");
    await expect(page.getByRole("button", { name: "Import settings" })).toBeVisible();
    await expect(restart).toHaveCount(0);

    // None of the email settings needs a restart: nothing to say.
    await signInHolding(admin, page, unique(info, "Mailer"), ["email"]);
    await page.goto("/admin/about");
    await expect(page.getByRole("button", { name: "Import settings" })).toBeVisible();
    await settled(page);
    await expect(waiting).toHaveCount(0);

    await signInHolding(admin, page, unique(info, "Operator"), ["server"]);
    await page.goto("/admin/about");
    // The notice's and the page's own.
    await expect(waiting).toBeVisible();
    await expect(restart).toHaveCount(2);
  } finally {
    await admin.close();
  }
});

test("a server problem links to where it's fixed only for a role that opens that place", async ({ page }, info) => {
  const admin = await Admin.open();
  try {
    await page.route("**/api/v1/system/problems", (route) =>
      route.fulfill({
        json: [
          { code: "ffmpeg_missing", severity: "error", params: { path: "/usr/bin/ffmpeg" } },
          { code: "errors_logged", severity: "warning", params: { count: "2" } },
          { code: "email_links_unavailable", severity: "warning", params: { missing: "smtp,publicUrl" } },
          { code: "library_folder_missing", severity: "warning", params: { library: "Movies", path: "/media" } },
          { code: "notification_failing", severity: "warning", params: { destination: "Phone" } },
          { code: "setting_unknown", severity: "warning", params: { setting: "transcoding.old_key", place: "/config/truckbed.toml" } },
        ],
      }),
    );
    const links = async () => {
      await page.goto("/admin/about");
      await page.getByRole("button", { name: "6 server problems" }).click();
      const panel = page.getByRole("dialog", { name: "Server problems" });
      await expect(panel.getByRole("listitem")).toHaveCount(6);
      // Fixed outside the dashboard: it says where, and links nowhere.
      await expect(panel.getByText("This server has no setting transcoding.old_key")).toContainText("It comes from /config/truckbed.toml:");
      await settled(page);
      return panel.getByRole("link").evaluateAll((all) => all.map((a) => a.getAttribute("href")));
    };
    await signInHolding(admin, page, unique(info, "Reader"), ["logs"]);
    expect(await links()).toEqual(["/admin/logs?level=error"]);
    // Without the email settings, the other half of what's missing.
    await signInHolding(admin, page, unique(info, "Operator"), ["server", "transcoding"]);
    expect(await links()).toEqual(["/admin/transcoding", "/admin/networking?field=server.public_url"]);
    await signInHolding(admin, page, unique(info, "Mailer"), ["email", "notifications"]);
    expect(await links()).toEqual(["/admin/users?field=email.smtp_host", "/admin/notifications"]);
  } finally {
    await admin.close();
  }
});

test("the palette doesn't offer a remembered page the account can't open", async ({ page }, info) => {
  const admin = await Admin.open();
  try {
    await signInHolding(admin, page, unique(info, "Mailer"), ["email"]);
    // As the admin's visits in the same browser left it.
    await page.addInitScript(() =>
      localStorage.setItem(
        "truckbed.palette.recent",
        JSON.stringify([
          { id: "go:admin:general", label: "General", hint: "Server settings", to: "/admin/general" },
          { id: "go:admin:users", label: "Users", hint: "Server settings", to: "/admin/users" },
          { id: "item:1", label: "A remembered title", to: "/item/1", kind: "movie" },
        ]),
      ),
    );
    await page.goto("/");
    const palette = await openPalette(page);
    await expect(palette.getByRole("group", { name: "Recent" }).getByRole("option")).toHaveText([/^Users/, /^A remembered title/]);
  } finally {
    await admin.close();
  }
});

test("settings that can't be loaded say so, with a retry, not that the account has no access", async ({ page }, info) => {
  const admin = await Admin.open();
  try {
    await signInHolding(admin, page, unique(info, "Mailer"), ["email"]);
    let broken = true;
    await page.route("**/api/v1/settings", (route) =>
      broken ? route.fulfill({ status: 400, json: { code: "invalid_settings", message: "the config file isn't valid TOML" } }) : route.fallback(),
    );
    await page.goto("/admin/users");
    const failed = page.getByRole("main").getByRole("alert").filter({ has: page.getByRole("button", { name: "Try again" }) });
    await expect(failed).toBeVisible();
    await expect(noAccess(page)).toHaveCount(0);
    broken = false;
    await failed.getByRole("button", { name: "Try again" }).click();
    await expect(page.getByLabel("Mail server")).toBeVisible();
  } finally {
    await admin.close();
  }
});

test("an open Server page follows a change of the role's areas without a reload", async ({ page }, info) => {
  test.setTimeout(60_000);
  const admin = await Admin.open();
  try {
    const refused = forbidden(page);
    const role = await signInHolding(admin, page, unique(info, "Changing"), ["email"]);
    const stream = page.waitForResponse((r) => new URL(r.url()).pathname === "/api/v1/events");
    await page.goto("/admin/users");
    await expect(page.getByLabel("Mail server")).toBeVisible();
    expect((await stream).status(), "the live event stream").toBe(200);
    await settled(page);
    const areas = async (settingsAreas: Area[]) => expect((await admin.api.patch(`/api/v1/roles/${role.id}`, { data: { settingsAreas } })).status(), "change the role").toBe(200);
    // On the same page: from one of its two parts to the other.
    await areas(["sign_in"]);
    await expect(page.getByRole("switch", { name: "Anyone can create an account" })).toBeVisible({ timeout: 20_000 });
    await expect(page.getByLabel("Mail server")).toHaveCount(0);
    await areas(["logs"]);
    await expect(noAccess(page)).toBeVisible({ timeout: 20_000 });
    await areas([]);
    await expect(page.getByRole("navigation", { name: "Server pages" })).toHaveCount(0, { timeout: 20_000 });
    await expect(noAccess(page)).toBeVisible();
    await settled(page);
    expect(refused, "requests the server refused").toEqual([]);
  } finally {
    await admin.close();
  }
});
