import { expect, test, type Page } from "@playwright/test";
import { signIn, signInAs } from "./fixtures";
import { saveBar } from "./settings";
import { settled } from "./wait";

/**
 * Settings areas and admin operations (DESIGN.md §11, §6.5): the explicit
 * save flow with its sticky bar, the unsaved-changes guard, settings search, the live log and
 * activity pages, and that non-admins never see the Server area. Runs at every tier. Nothing
 * here saves a server setting: the tiers share the server, so the tests that do (and the one
 * that pauses the library index) are in settings.alone.spec.ts.
 */

const isPhone = (page: Page) => page.viewportSize()!.width < 900;

test("an edit shows the save bar; Discard puts the value back", async ({ page }) => {
  await signIn(page);
  await page.goto("/admin/general");
  const name = page.getByLabel("Server name");
  await expect(name).toBeVisible();
  const before = await name.inputValue();
  await expect(saveBar(page)).toHaveCount(0);
  await name.fill(`${before} (edited)`);
  await expect(saveBar(page)).toContainText("1 unsaved change");
  await expect(saveBar(page)).toContainText("Some of these apply after a restart.");
  await saveBar(page).getByRole("button", { name: "Discard" }).click();
  await expect(saveBar(page)).toHaveCount(0);
  await expect(name).toHaveValue(before);
});

test("numbers are checked on blur and on save", async ({ page }) => {
  await signIn(page);
  await page.goto("/admin/transcoding");
  const conversions = page.getByLabel("Conversions at once on the processor");
  await conversions.fill("0");
  await conversions.blur();
  await expect(page.getByText("Enter 1 or more.")).toBeVisible();
  // Saving with an invalid value doesn't send anything and keeps the input.
  await saveBar(page).getByRole("button", { name: "Save changes" }).click();
  await expect(conversions).toHaveValue("0");
  await expect(saveBar(page)).toBeVisible();
  await saveBar(page).getByRole("button", { name: "Discard" }).click();
});

test("leaving with unsaved changes asks first", async ({ page }) => {
  await signIn(page);
  await page.goto("/admin/general");
  await page.getByLabel("Server name").fill("Guard test");
  const leave = page.getByRole("dialog", { name: "Leave without saving?" });
  const go = () =>
    isPhone(page) ? page.getByRole("navigation", { name: "Main" }).getByRole("link", { name: "Home" }).click() : page.getByRole("link", { name: "Activity" }).first().click();
  await go();
  await expect(leave).toBeVisible();
  await leave.getByRole("button", { name: "Keep editing" }).click();
  await expect(leave).toBeHidden();
  await expect(page).toHaveURL(/\/admin\/general$/);
  await expect(page.getByLabel("Server name")).toHaveValue("Guard test");
  // Browser Back asks too.
  await page.goBack();
  await expect(leave).toBeVisible();
  await leave.getByRole("button", { name: "Keep editing" }).click();
  await expect(page).toHaveURL(/\/admin\/general$/);
  await go();
  await leave.getByRole("button", { name: "Leave page" }).click();
  await expect(page).not.toHaveURL(/\/admin\/general/);
});

test("Back asks about unsaved changes on a page reloaded while something was open over it", async ({ page }) => {
  await signIn(page);
  await page.goto("/admin/general");
  const name = page.getByLabel("Server name");
  await expect(name).toBeVisible();
  // The palette's history entry outlives the reload.
  await page.keyboard.press("Control+k");
  await expect(page.getByRole("combobox")).toBeFocused();
  await page.reload();
  await name.fill("Guard test");
  const leave = page.getByRole("dialog", { name: "Leave without saving?" });
  // Every time, so Keep editing puts the guard back.
  for (const time of ["first", "second"]) {
    await page.goBack();
    await expect(leave, `the ${time} Back asks`).toBeVisible();
    await leave.getByRole("button", { name: "Keep editing" }).click();
    await expect(leave).toBeHidden();
    await expect(name).toHaveValue("Guard test");
  }
  await saveBar(page).getByRole("button", { name: "Discard" }).click();
});

test("search finds a setting and focuses it", async ({ page }) => {
  await signIn(page);
  // Phones search from the area's page list; wider screens from the sub-nav.
  await page.goto(isPhone(page) ? "/admin" : "/admin/general");
  await page.getByRole("searchbox", { name: "Search Server" }).fill("qualities");
  await expect(page).toHaveURL(/q=qualities/);
  await page.getByRole("link", { name: /Qualities per playback/ }).click();
  await expect(page).toHaveURL(/\/admin\/transcoding\?field=transcoding\.abr_renditions/);
  // An advanced setting: the Advanced section opened for it.
  await expect(page.getByLabel("Qualities per playback")).toBeFocused();
  // The setting is marked by a layer behind it that fades in: only its opacity changes (DESIGN.md §4.7).
  const setting = page.locator("#setting-transcoding\\.abr_renditions");
  await expect(setting).toHaveAttribute("data-highlight", "");
  const layer = () => setting.evaluate((el) => `${getComputedStyle(el, "::before").content} ${getComputedStyle(el, "::before").opacity}`);
  await expect.poll(layer).toBe('"" 1');
  await page.goto("/admin/general?q=zzzz-nothing");
  await expect(page.getByText("No settings match “zzzz-nothing”")).toBeVisible();
});

/** The focused element's outline, with what it is (DESIGN.md §12.3: 2px `--accent-text`, solid). */
const focusRing = (page: Page) =>
  page.evaluate(() => {
    const el = document.activeElement;
    if (!el) return "nothing focused";
    const css = getComputedStyle(el);
    const accent = getComputedStyle(document.documentElement).getPropertyValue("--accent-text").trim();
    const probe = document.createElement("i");
    probe.style.color = accent;
    document.body.append(probe);
    const accentRgb = getComputedStyle(probe).color;
    probe.remove();
    const what = `${el.tagName.toLowerCase()}[role=${el.getAttribute("role")}][aria-invalid=${el.getAttribute("aria-invalid")}]`;
    return `${what} ${css.outlineStyle} ${css.outlineWidth} ${css.outlineColor === accentRgb ? "accent" : css.outlineColor}`;
  });

test("a focused text field shows the focus ring, valid or not", async ({ page }) => {
  await signIn(page);
  await page.goto("/admin/transcoding");
  const conversions = page.getByLabel("Conversions at once on the processor");
  await conversions.focus();
  await expect.poll(() => focusRing(page)).toBe("input[role=null][aria-invalid=null] solid 2px accent");
  await conversions.fill("0");
  await conversions.blur();
  await expect(page.getByText("Enter 1 or more.")).toBeVisible();
  await conversions.focus();
  await expect.poll(() => focusRing(page)).toBe("input[role=null][aria-invalid=true] solid 2px accent");
  await saveBar(page).getByRole("button", { name: "Discard" }).click();
});

test("the highlighted option of a Select shows the focus ring", async ({ page }) => {
  await signIn(page);
  await page.goto("/admin/logs");
  await page.getByRole("combobox", { name: "Show", exact: true }).focus();
  await page.keyboard.press("Enter");
  await expect(page.getByRole("listbox")).toBeVisible();
  await page.keyboard.press("ArrowDown");
  await expect.poll(() => focusRing(page)).toBe("div[role=option][aria-invalid=null] solid 2px accent");
  await page.keyboard.press("Escape");
});

test("logs page shows lines and filters by level", async ({ page }) => {
  await signIn(page);
  await page.goto("/admin/logs");
  const log = page.getByRole("region", { name: "Server log" });
  await expect(log.getByRole("button").first()).toBeVisible();
  await expect(page.getByText(/lines?, live/)).toBeVisible();
  // The running count isn't announced (it changes with every line); Pause and Resume are.
  await expect(page.getByRole("status").filter({ hasText: /lines?, live/ })).toHaveCount(0);
  const state = page.getByRole("status").filter({ hasText: /^Log / });
  await page.getByRole("button", { name: "Pause", exact: true }).click();
  await expect(state).toHaveText("Log paused");
  await page.getByRole("button", { name: "Resume", exact: true }).click();
  await expect(state).toHaveText("Log is live again");
  await page.goto("/admin/logs?level=error&text=zzzz-nothing");
  await expect(page.getByText("No log lines match these filters")).toBeVisible();
});

test("activity page renders scans and playback", async ({ page }) => {
  await signIn(page);
  await page.goto("/admin/activity");
  await expect(page.getByRole("heading", { name: "Library scans" })).toBeVisible();
  await expect(page.getByRole("heading", { name: "Playing now" })).toBeVisible();
});

test("About credits TMDB and links to license files that exist", async ({ page }) => {
  await signIn(page);
  await page.goto("/admin/about");
  const credits = page.getByRole("region", { name: "Credits and licenses" });
  await expect(credits.getByText("not endorsed, certified, or otherwise approved by TMDB")).toBeVisible();
  const logo = credits.getByRole("img", { name: "TMDB" });
  await expect.poll(() => logo.evaluate((img: HTMLImageElement) => img.complete && img.naturalWidth > 0)).toBe(true);
  // The notices are written by the build (Vite and dev/scripts/notices.sh), the font licenses
  // come from public/: a link to a file the build didn't produce would be a 404.
  const files = await credits.locator('a[href^="/licenses/"]').evaluateAll((links) => links.map((a) => a.getAttribute("href")!));
  expect(files).toHaveLength(4);
  for (const href of files) {
    const res = await page.request.get(href);
    expect(res.status(), href).toBe(200);
    expect((await res.text()).length, href).toBeGreaterThan(1000);
  }
});

/** A 1×1 PNG: enough for the browser to shrink and the server to re-encode. */
const PNG_1PX = Buffer.from("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8DwHwAFBQIAX8jx0gAAAABJRU5ErkJggg==", "base64");

test("you can change your display name and profile picture", async ({ page }, info) => {
  const username = `viewer-${info.project.name}`;
  await signIn(page, username);
  await page.goto("/settings/profile");
  const nameField = page.getByLabel("Display name", { exact: true });
  await expect(nameField).toHaveValue(/.+/);
  const original = await nameField.inputValue();
  await nameField.fill("   ");
  await page.getByRole("button", { name: "Save name" }).click();
  await expect(page.getByText("Enter a name.")).toBeVisible();
  // The field takes no more than the server accepts (64 characters).
  await nameField.fill("x".repeat(80));
  await expect(nameField).toHaveValue("x".repeat(64));
  await nameField.fill(`Viewer ${info.project.name}`);
  await page.getByRole("button", { name: "Save name" }).click();
  await expect(page.getByRole("status").filter({ hasText: "Saved" })).toBeVisible();
  const me = async () => (await (await page.request.get("/api/v1/auth/me")).json()) as { displayName: string; avatarUrl: string | null };
  expect((await me()).displayName).toBe(`Viewer ${info.project.name}`);

  await page.getByLabel("Choose a profile picture").setInputFiles({ name: "me.png", mimeType: "image/png", buffer: PNG_1PX });
  await expect(page.getByRole("status").filter({ hasText: "Picture saved" })).toBeVisible();
  const url = (await me()).avatarUrl;
  expect(url).toMatch(/^\/api\/v1\/users\/\d+\/avatar\?v=/);
  await expect(page.locator(`img[src="${url}"]`).first()).toBeVisible();
  await page.getByRole("button", { name: "Remove picture" }).click();
  await expect(page.getByRole("status").filter({ hasText: "Picture removed" })).toBeVisible();
  expect((await me()).avatarUrl).toBeNull();

  // Put the name back for the other tests.
  await nameField.fill(original);
  await page.getByRole("button", { name: "Save name" }).click();
  await expect.poll(async () => (await me()).displayName).toBe(original);
});

test("Server and Activity live in the profile menu, not the sidebar", async ({ page }) => {
  test.skip(isPhone(page), "phones have the Profile tab instead of the menu");
  await signIn(page);
  await page.goto("/");
  await expect(page.getByRole("complementary", { name: "Navigation" }).getByRole("link", { name: /Server settings|Activity/ })).toHaveCount(0);
  await page.getByRole("button", { name: /^Account: / }).click();
  const menu = page.getByRole("menu");
  await expect(menu.getByRole("menuitem", { name: "My settings" })).toBeVisible();
  await expect(menu.getByRole("menuitem", { name: "Change password" })).toHaveCount(0);
  await menu.getByRole("menuitem", { name: "Activity" }).click();
  await expect(page).toHaveURL(/\/admin\/activity$/);
});

test("subtitle color and edges save and show in the preview", async ({ page }, info) => {
  // An account of its own: other tests rewrite the viewers' preferences in parallel.
  await signIn(page);
  const username = `subtitles-${info.project.name}`;
  const created = await page.request.post("/api/v1/users", { data: { username, password: process.env.E2E_PASSWORD, allLibraries: true } });
  expect(created.ok() || created.status() === 409).toBeTruthy();
  await signIn(page, username);
  await page.goto("/settings/subtitles");
  const preview = page.getByText("This is how subtitles look.");
  await expect(preview).toHaveAttribute("data-color", "white");
  await expect(preview).toHaveAttribute("data-edge", "outline");
  await page.getByRole("radio", { name: "Yellow" }).click();
  await page.getByRole("radio", { name: "Raised" }).click();
  await expect(preview).toHaveAttribute("data-color", "yellow");
  await expect(preview).toHaveAttribute("data-edge", "raised");
  const prefs = async () => (await (await page.request.get("/api/v1/me/preferences")).json()) as { subtitleColor: string; subtitleEdge: string };
  await expect.poll(async () => `${(await prefs()).subtitleColor} ${(await prefs()).subtitleEdge}`).toBe("yellow raised");
  // Back to the defaults for the other tests.
  await page.getByRole("radio", { name: "White" }).click();
  await page.getByRole("radio", { name: "Outline" }).click();
  await expect.poll(async () => `${(await prefs()).subtitleColor} ${(await prefs()).subtitleEdge}`).toBe("white outline");
});

test("quick preference changes are saved one after the other, and an earlier answer doesn't undo a later change", async ({ page }, info) => {
  await signIn(page);
  const username = `prefs-order-${info.project.name}`;
  const created = await page.request.post("/api/v1/users", { data: { username, password: process.env.E2E_PASSWORD, allLibraries: true } });
  expect(created.ok() || created.status() === 409).toBeTruthy();
  await signIn(page, username);
  await page.goto("/settings/subtitles");
  const preview = page.getByText("This is how subtitles look.");
  await expect(preview).toHaveAttribute("data-edge", "outline");
  // Every save's body, in the order sent; the first save's answer is held until released.
  const saves: { subtitleColor: string; subtitleEdge: string }[] = [];
  let release = () => {};
  const held = new Promise<void>((resolve) => (release = resolve));
  await page.route("**/api/v1/me/preferences", async (route) => {
    if (route.request().method() !== "PUT") return route.fallback();
    const first = saves.length === 0;
    saves.push(route.request().postDataJSON() as (typeof saves)[number]);
    const response = await route.fetch();
    if (first) await held;
    await route.fulfill({ response });
  });
  await page.getByRole("radio", { name: "Yellow" }).click();
  await expect.poll(() => saves.length).toBe(1);
  await page.getByRole("radio", { name: "Raised" }).click();
  await expect(preview).toHaveAttribute("data-edge", "raised");
  // Every edge style the preview shows from here on.
  await preview.evaluate((el) => {
    const seen: string[] = [];
    (window as unknown as { edgesSeen: string[] }).edgesSeen = seen;
    new MutationObserver(() => seen.push(el.getAttribute("data-edge") ?? "")).observe(el, { attributes: true });
  });
  // A request made after the click: once it is answered, a second save sent at the click
  // would have been seen.
  expect(await page.evaluate(() => fetch("/health").then((r) => r.ok))).toBe(true);
  expect(saves, "the second save waits for the first one's answer").toHaveLength(1);
  release();
  await expect.poll(() => saves.length).toBe(2);
  expect(saves[1]).toMatchObject({ subtitleColor: "yellow", subtitleEdge: "raised" });
  const stored = async () => {
    const res = await page.request.get("/api/v1/me/preferences");
    expect(res.ok()).toBeTruthy();
    const prefs = (await res.json()) as { subtitleColor: string; subtitleEdge: string };
    return `${prefs.subtitleColor} ${prefs.subtitleEdge}`;
  };
  await expect.poll(stored).toBe("yellow raised");
  // The second save is answered: the first answer (yellow, outline) never showed.
  await page.getByRole("radio", { name: "White" }).click();
  await expect.poll(() => saves.length).toBe(3);
  await expect.poll(stored).toBe("white raised");
  expect(await page.evaluate(() => (window as unknown as { edgesSeen: string[] }).edgesSeen)).not.toContain("outline");
  await page.getByRole("radio", { name: "Outline" }).click();
  await expect.poll(stored).toBe("white outline");
});

test("changing one preference keeps what was changed on another device meanwhile", async ({ page }, info) => {
  await signInAs(page, `prefs-elsewhere-${info.project.name}-${info.repeatEachIndex}`);
  await page.goto("/settings/playback");
  const autoplay = page.getByRole("switch", { name: "Play the next episode automatically" });
  await expect(autoplay).toBeVisible();
  await settled(page);
  type Prefs = { autoplayNext: boolean; audioLanguage: string | null; subtitleLanguage: string | null; subtitleSize: string; libraries: Record<string, { sort: string }> };
  const saved = async () => (await (await page.request.get("/api/v1/me/preferences")).json()) as Prefs;
  /** What the phone saves, while this page stays open. */
  const elsewhere = async (change: object) => expect((await page.request.put("/api/v1/me/preferences", { data: { ...(await saved()), ...change } })).status()).toBe(200);
  const before = await saved();

  await elsewhere({ subtitleSize: "large", libraries: { "1": { sort: "release_date" } } });
  await autoplay.click();
  await expect.poll(async () => (await saved()).autoplayNext).toBe(!before.autoplayNext);
  expect(await saved()).toMatchObject({ subtitleSize: "large", libraries: { "1": { sort: "release_date" } } });

  // One that the page saves together with the one changed here.
  await elsewhere({ subtitleLanguage: "ger" });
  await page.getByRole("combobox", { name: "Audio language" }).click();
  await page.getByRole("option", { name: "French", exact: true }).click();
  await expect.poll(async () => (await saved()).audioLanguage).toBe("fre");
  expect((await saved()).subtitleLanguage).toBe("ger");
  // The page shows what is saved now.
  await expect(page.getByRole("combobox", { name: "Subtitle language" })).toHaveText("German");
});

test("metadata settings say existing titles need a refresh", async ({ page }) => {
  await signIn(page);
  await page.goto("/admin/libraries");
  const language = page.locator("#setting-metadata\\.language");
  await expect(language).toContainText("Existing titles change after a metadata refresh");
  await expect(page.locator("#setting-library\\.scan_interval_minutes")).not.toContainText("metadata refresh");
});

test("a preferences page says when your preferences can't load, with Try again", async ({ page }) => {
  await signIn(page);
  await page.route("**/api/v1/me/preferences", (route) =>
    route.request().method() === "GET" ? route.fulfill({ status: 404, json: { code: "not_found", message: "test" } }) : route.fallback(),
  );
  await page.goto("/settings/playback");
  await expect(page.getByRole("main").getByRole("button", { name: "Try again" })).toBeVisible();
});

test("a server failure points at the server log only for someone who can read it", async ({ page }, info) => {
  await page.route("**/api/v1/me", (route) =>
    route.request().method() === "PATCH" ? route.fulfill({ status: 500, json: { code: "internal", message: "test" } }) : route.fallback(),
  );
  const tryName = async () => {
    await page.goto("/settings/profile");
    const nameField = page.getByLabel("Display name", { exact: true });
    await expect(nameField).toHaveValue(/.+/);
    await nameField.fill(`Failing ${info.project.name}`);
    await page.getByRole("button", { name: "Save name" }).click();
  };
  await signIn(page, `viewer-${info.project.name}`);
  await tryName();
  await expect(page.getByText("The server ran into a problem. Try again in a moment.", { exact: true })).toBeVisible();
  await signIn(page);
  await tryName();
  await expect(page.getByText("The server ran into a problem. Try again in a moment, or check the server log.", { exact: true })).toBeVisible();
});

test("enum settings show their options' titles, and the graphics card device is picked from a list", async ({ page }) => {
  await signIn(page);
  await page.goto("/admin/transcoding");
  const card = page.locator("#setting-transcoding\\.hardware_acceleration");
  await expect(card).toContainText("Default: Automatic");
  await expect(card.getByRole("combobox")).toHaveText(/Automatic/);
  await card.getByRole("combobox").click();
  await expect(page.getByRole("option", { name: /VAAPI \(AMD and Intel\)/ })).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(page.locator("#setting-transcoding\\.vaapi_device").getByRole("combobox")).toHaveText(/Automatic \(first one found\)/);
});

test("non-admins have no Server area", async ({ page }, info) => {
  await signIn(page, `viewer-${info.project.name}`);
  await page.goto("/settings/display");
  await expect(page.getByText("Show 4K and HDR badges")).toBeVisible();
  await expect(page.getByRole("link", { name: /Server settings/ })).toHaveCount(0);
  await page.goto("/admin/general");
  await expect(page.getByRole("heading", { name: "You don't have access to this" })).toBeVisible();
  await expect(page.getByLabel("Server name")).toHaveCount(0);
});

test("a user's menu offers Sign out everywhere, behind a confirmation", async ({ page }, info) => {
  await signIn(page);
  await page.goto("/admin/users");
  await page.getByRole("button", { name: `More actions for viewer-${info.project.name}` }).click();
  // Phones get the menu as a bottom sheet (DESIGN.md §12.2): a dialog of buttons.
  const phone = page.viewportSize()!.width < 600;
  await page.getByRole(phone ? "button" : "menuitem", { name: "Sign out everywhere" }).click();
  const dialog = page.getByRole("dialog", { name: `Sign viewer-${info.project.name} out everywhere?` });
  await expect(dialog).toBeVisible();
  // Not confirmed here: the viewer accounts are in use by other tests.
  await dialog.getByRole("button", { name: "Cancel" }).click();
  await expect(dialog).toBeHidden();
});
