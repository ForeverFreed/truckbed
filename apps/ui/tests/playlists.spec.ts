import AxeBuilder from "@axe-core/playwright";
import { expect, request, test, type APIRequestContext, type Locator, type Page, type TestInfo } from "@playwright/test";
import { WCAG_TAGS } from "./axe";
import { fakeLog, installDirectShell } from "./fakePlayer";
import { idle, settled } from "./wait";

/**
 * Playlists (docs/decisions.md#playlists, DESIGN.md §5.1, §6.4, §8): reached from the sidebar
 * or the Libraries tab, filled from the card menu, the details menu and a selection, reordered
 * by menu, keys and drag, played down in order by the player, and switched off per role. The
 * tiers share one server: each test signs in as an account of its own, and playlist names
 * carry the tier, the repeat and the time.
 */

const BASE = process.env.E2E_BASE ?? "http://127.0.0.1:8431";
const PASSWORD = process.env.E2E_PASSWORD ?? "";

const lgOnly = (info: TestInfo) => test.skip(info.project.name !== "lg", "the flows run on one tier; the navigation test covers the others");
const isPhone = (page: Page) => page.viewportSize()!.width < 900;
/** A name no other tier, repeat or earlier run has used. */
const unique = (info: TestInfo, base: string) => `${base}-${info.project.name}-${info.repeatEachIndex}-${Date.now().toString(36)}`;

type Entry = { item: { id: number; title: string } };

/** Signs the page in as an account of its own (made on first use). */
async function signInAs(page: Page, username: string) {
  const admin = await page.request.post("/api/v1/auth/login", { data: { username: process.env.E2E_USER, password: PASSWORD, client: "playwright" } });
  expect(admin.status(), "admin sign-in").toBe(200);
  const created = await page.request.post("/api/v1/users", { data: { username, password: PASSWORD } });
  expect([201, 409], `create ${username}`).toContain(created.status());
  const res = await page.request.post("/api/v1/auth/login", { data: { username, password: PASSWORD, client: "playwright" } });
  expect(res.status(), `sign in as ${username}`).toBe(200);
}

/** A sample title's id (dev/scripts/gen-media.sh). */
async function itemId(page: Page, title: string, kind?: string): Promise<number> {
  const res = await page.request.get(`/api/v1/search?q=${encodeURIComponent(title)}&limit=20`);
  expect(res.status(), `search ${title}`).toBe(200);
  const found = ((await res.json()) as { id: number; title: string; kind: string }[]).find((i) => i.title === title && (!kind || i.kind === kind));
  expect(found, `sample title ${title}`).toBeTruthy();
  return found!.id;
}

/** The sample show's two episodes, in order. */
async function episodes(page: Page): Promise<number[]> {
  const show = await itemId(page, "Test Pattern Show", "series");
  const seasons = (await (await page.request.get(`/api/v1/items/${show}/children`)).json()) as { id: number }[];
  expect(seasons.length, "the sample show's season").toBeGreaterThan(0);
  const eps = (await (await page.request.get(`/api/v1/items/${seasons[0]!.id}/children`)).json()) as { id: number }[];
  expect(eps, "the sample show's episodes").toHaveLength(2);
  return eps.map((e) => e.id);
}

async function makePlaylist(api: APIRequestContext, name: string, itemIds: number[]): Promise<number> {
  const made = await api.post("/api/v1/playlists", { data: { name } });
  expect(made.status(), `create playlist ${name}`).toBe(201);
  const id = ((await made.json()) as { id: number }).id;
  if (itemIds.length) {
    const added = await api.post(`/api/v1/playlists/${id}/items`, { data: { itemIds } });
    expect(added.status(), `fill playlist ${name}`).toBe(200);
  }
  return id;
}

/** The playlist's entries as the server keeps them. */
async function order(api: APIRequestContext, id: number): Promise<number[]> {
  const res = await api.get(`/api/v1/playlists/${id}`);
  expect(res.status(), `playlist ${id}`).toBe(200);
  return ((await res.json()) as { entries: Entry[] }).entries.map((e) => e.item.id);
}

/** The row of the entry at `position` (1-based): the list is virtualized, so rows say where they are. */
const rowAt = (page: Page, position: number): Locator => page.locator(`main li[aria-posinset="${position}"]`);

async function axe(page: Page, what: string) {
  await settled(page);
  const result = await new AxeBuilder({ page }).withTags(WCAG_TAGS).analyze();
  expect(result.violations.map((v) => `${v.id}: ${v.nodes.map((n) => n.target.join(" ")).join(", ")}`), `axe on ${what}`).toEqual([]);
}

test("playlists are reached from the sidebar or the Libraries tab, and a playlist's page leads back up", async ({ page }, info) => {
  await signInAs(page, `pl-nav-${info.project.name}`);
  const name = unique(info, "Nav");
  const one = await itemId(page, "Test Pattern One");
  const [first] = await episodes(page);
  await makePlaylist(page.request, name, [one, first!]);

  await page.goto("/");
  if (isPhone(page)) {
    await page.getByRole("navigation", { name: "Main" }).getByRole("link", { name: "Libraries" }).click();
    await page.getByRole("link", { name: "Playlists" }).click();
    // The Libraries tab stays current on the pages below it.
    await expect(page.getByRole("navigation", { name: "Main" }).getByRole("link", { name: "Libraries" })).toHaveAttribute("aria-current", "page");
  } else {
    await page.getByRole("complementary", { name: "Navigation" }).getByRole("link", { name: "Playlists" }).click();
  }
  await expect(page).toHaveURL(/\/playlists$/);
  await expect(page.getByRole("heading", { level: 1, name: "Playlists" })).toBeVisible();
  const row = page.getByRole("link", { name: new RegExp(`^${name}`) });
  await expect(row).toContainText("2 titles");
  await axe(page, "Playlists");

  await row.click();
  await expect(page.getByRole("heading", { level: 1, name })).toBeVisible();
  await expect(rowAt(page, 1)).toContainText("Test Pattern One");
  await expect(rowAt(page, 2)).toContainText("Test Pattern Show");
  await axe(page, "a playlist");
  if (isPhone(page)) {
    await page.getByRole("link", { name: "Back to Playlists" }).click();
    await expect(page).toHaveURL(/\/playlists$/);
    await page.getByRole("link", { name: "Back to Libraries" }).click();
    await expect(page).toHaveURL(/\/libraries$/);
  }
});

test("titles are added from the card menu, the details menu and a selection, a series as its episodes", async ({ page }, info) => {
  lgOnly(info);
  await signInAs(page, `pl-add-${info.repeatEachIndex}`);
  const name = unique(info, "Adding");
  const libraries = (await (await page.request.get("/api/v1/libraries")).json()) as { id: number; name: string }[];
  const libraryId = (n: string) => libraries.find((l) => l.name === n)!.id;
  const one = await itemId(page, "Test Pattern One");
  const hdr = await itemId(page, "HDR Test Pattern");
  const [e1, e2] = await episodes(page);
  const dialog = page.getByRole("dialog", { name: "Add to playlist" });

  // A card's menu, making the playlist on the way.
  await page.goto(`/library/${libraryId("Movies")}`);
  const card = page.locator("main a[href^='/item/'][aria-keyshortcuts]").filter({ hasText: "Test Pattern One" });
  await card.focus();
  await page.keyboard.press("Shift+F10");
  await page.getByRole("menuitem", { name: "Add to playlist…" }).click();
  await expect(dialog).toContainText("Add “Test Pattern One” to a playlist");
  await dialog.getByRole("button", { name: "Create and add" }).click();
  await expect(dialog.getByText("Enter a name.")).toBeVisible();
  await dialog.getByLabel("New playlist").fill(name);
  await dialog.getByRole("button", { name: "Create and add" }).click();
  await expect(page.getByText(`Added 1 title to “${name}”`, { exact: true })).toBeVisible();
  await expect(dialog).toBeHidden();
  const list = (await (await page.request.get("/api/v1/playlists")).json()) as { id: number; name: string }[];
  const id = list.find((p) => p.name === name)!.id;

  // The details page's menu, picking it.
  await page.goto(`/item/${hdr}`);
  await page.getByRole("button", { name: "More actions" }).click();
  await page.getByRole("menuitem", { name: "Add to playlist…" }).click();
  await dialog.getByRole("button", { name: new RegExp(`^${name}`) }).click();
  await expect(page.getByText(`Added 1 title to “${name}”`, { exact: true })).toBeVisible();

  // A selection in the Shows library: the series goes in as its episodes, once.
  await page.goto(`/library/${libraryId("Shows")}`);
  const show = page.locator("main a[href^='/item/'][aria-keyshortcuts]").filter({ hasText: "Test Pattern Show" });
  for (const expected of [`Added 2 titles to “${name}”`, `Those titles are in “${name}” already`]) {
    await show.focus();
    await page.keyboard.press("x");
    const bar = page.getByRole("region", { name: "Selection" });
    await expect(bar).toContainText("1 selected");
    await bar.getByRole("button", { name: "Add to playlist" }).click();
    await expect(dialog).toContainText("Add 1 title to a playlist");
    await dialog.getByRole("button", { name: new RegExp(`^${name}`) }).click();
    await expect(page.getByText(expected, { exact: true })).toBeVisible();
    await expect(bar).toBeHidden();
  }
  expect(await order(page.request, id)).toEqual([one, hdr, e1, e2]);
});

test("entries move by menu, keys and drag, go with Undo, and the playlist is renamed and deleted", async ({ page }, info) => {
  lgOnly(info);
  await signInAs(page, `pl-order-${info.repeatEachIndex}`);
  const name = unique(info, "Order");
  const one = await itemId(page, "Test Pattern One");
  const hdr = await itemId(page, "HDR Test Pattern");
  const [e1, e2] = await episodes(page);
  const id = await makePlaylist(page.request, name, [one, hdr, e1!, e2!]);
  const serverOrder = () => order(page.request, id);
  await page.goto(`/playlist/${id}`);
  await expect(rowAt(page, 4)).toBeVisible();

  // From the entry's menu.
  await rowAt(page, 1).getByRole("button", { name: /^Actions for / }).click();
  await page.getByRole("menuitem", { name: "Move down" }).click();
  await expect.poll(serverOrder).toEqual([hdr, one, e1, e2]);
  await expect(rowAt(page, 2)).toContainText("Test Pattern One");
  await expect(page.locator("main [aria-live]")).toHaveText(/^Test Pattern One moved to place 2 of 4$/);

  // Alt+↑ on a focused entry; focus stays with it.
  const last = rowAt(page, 4).locator("a[href^='/item/']");
  await last.focus();
  await page.keyboard.press("Alt+ArrowUp");
  await expect.poll(serverOrder).toEqual([hdr, one, e2, e1]);
  await expect(rowAt(page, 3).locator("a[href^='/item/']")).toBeFocused();

  // Dragging the last entry's handle to the top.
  const handle = rowAt(page, 4).locator("[title^='Drag to move']");
  const from = (await handle.boundingBox())!;
  const top = (await rowAt(page, 1).boundingBox())!;
  await page.mouse.move(from.x + from.width / 2, from.y + from.height / 2);
  await page.mouse.down();
  for (let step = 1; step <= 10; step += 1) await page.mouse.move(from.x + from.width / 2, from.y + from.height / 2 + ((top.y + 4 - from.y) * step) / 10);
  await page.mouse.up();
  await expect.poll(serverOrder).toEqual([e1, hdr, one, e2]);

  // Remove, then Undo puts it back where it was.
  await rowAt(page, 2).getByRole("button", { name: /^Actions for / }).click();
  await page.getByRole("menuitem", { name: "Remove from playlist" }).click();
  await expect.poll(serverOrder).toEqual([e1, one, e2]);
  await expect(page.getByText("Removed “HDR Test Pattern”", { exact: true })).toBeVisible();
  await page.getByRole("button", { name: "Undo" }).first().click();
  await expect.poll(serverOrder).toEqual([e1, hdr, one, e2]);
  await expect(rowAt(page, 2)).toContainText("HDR Test Pattern");

  // Rename and delete from the page's menu.
  const renamed = `${name}-renamed`;
  await page.getByRole("button", { name: `Actions for playlist ${name}` }).click();
  await page.getByRole("menuitem", { name: "Rename…" }).click();
  const dialog = page.getByRole("dialog", { name: "Rename playlist" });
  await dialog.getByLabel("Name").fill(renamed);
  await dialog.getByRole("button", { name: "Rename" }).click();
  await expect(page.getByRole("heading", { level: 1, name: renamed })).toBeVisible();
  await page.getByRole("button", { name: `Actions for playlist ${renamed}` }).click();
  await page.getByRole("menuitem", { name: "Delete playlist" }).click();
  const confirm = page.getByRole("dialog", { name: `Delete playlist “${renamed}”?` });
  await expect(confirm).toContainText("Its titles stay in your library.");
  await confirm.getByRole("button", { name: "Delete playlist" }).click();
  await expect(page).toHaveURL(/\/playlists$/);
  await expect(page.getByText(`Deleted “${renamed}”`, { exact: true })).toBeVisible();
  expect((await page.request.get(`/api/v1/playlists/${id}`)).status()).toBe(404);
});

test("the player plays down the playlist: its next entry beats the series' next episode, and its end ends it", async ({ page }, info) => {
  lgOnly(info);
  await installDirectShell(page);
  await signInAs(page, `pl-queue-${info.repeatEachIndex}`);
  const name = unique(info, "Queue");
  const one = await itemId(page, "Test Pattern One");
  const [e1] = await episodes(page);
  const id = await makePlaylist(page.request, name, [e1!, one]);
  const finish = () => page.evaluate(() => (window as unknown as { __fakePlayer: { finish(): void } }).__fakePlayer.finish());
  const prompt = page.getByRole("complementary", { name: "Up next" });

  // In from the playlist's page, so leaving the player lands back on it.
  await page.goto(`/playlist/${id}`);
  await page.getByRole("link", { name: "Play", exact: true }).click();
  await expect(page).toHaveURL(new RegExp(`/play/${e1}\\?t=0&playlist=${id}$`));
  await expect.poll(async () => (await fakeLog(page)).loads.length).toBe(1);

  // After the episode: the playlist's movie, not the show's second episode.
  await finish();
  await expect(prompt).toContainText("Test Pattern One");
  await prompt.getByRole("button", { name: "Play next" }).click();
  await expect(page).toHaveURL(new RegExp(`/play/${one}\\?t=0&playlist=${id}$`));
  await expect.poll(async () => (await fakeLog(page)).loads.length).toBe(2);

  // The last entry: nothing comes next.
  await expect(page.getByRole("button", { name: "Pause" })).toBeVisible();
  await finish();
  await expect(page.getByRole("button", { name: "Play", exact: true })).toBeVisible();
  await idle(page);
  await expect(prompt).toHaveCount(0);
  await expect(page.getByRole("button", { name: "Next", exact: true })).toHaveCount(0);

  // Leave inside the app, so the session ends now.
  await expect(async () => {
    await page.keyboard.press("Escape");
    await expect(page).toHaveURL(new RegExp(`/playlist/${id}$`), { timeout: 500 });
  }).toPass();
});

test("a role without playlists shows none of them, and the switch reaches an open page", async ({ page }, info) => {
  lgOnly(info);
  const admin = await request.newContext({ baseURL: BASE });
  const made: { role?: number; user?: number } = {};
  try {
    const res = await admin.post("/api/v1/auth/login", { data: { username: process.env.E2E_USER, password: PASSWORD, client: "playwright" } });
    expect(res.status(), "admin sign-in").toBe(200);
    const roleName = unique(info, "NoLists");
    const role = await admin.post("/api/v1/roles", { data: { name: roleName, playlists: false } });
    expect(role.status(), "create role").toBe(201);
    made.role = ((await role.json()) as { id: number }).id;
    const username = unique(info, "nolists").toLowerCase();
    const user = await admin.post("/api/v1/users", { data: { username, password: PASSWORD, roleId: made.role } });
    expect(user.status(), "create user").toBe(201);
    made.user = ((await user.json()) as { id: number }).id;
    const signedIn = await page.request.post("/api/v1/auth/login", { data: { username, password: PASSWORD, client: "playwright" } });
    expect(signedIn.status(), "sign in").toBe(200);

    // Nothing about playlists: no sidebar entry, no menu item, and a deep link says so.
    await page.goto(`/item/${await itemId(page, "Test Pattern One")}`);
    await expect(page.getByRole("heading", { level: 1, name: "Test Pattern One" })).toBeVisible();
    const sidebarLink = page.getByRole("complementary", { name: "Navigation" }).getByRole("link", { name: "Playlists" });
    await expect(sidebarLink).toHaveCount(0);
    await expect(page.getByRole("button", { name: "More actions" })).toHaveCount(0);
    // The live stream opens after first paint; the switch below ends it, and the page has to notice.
    const stream = page.waitForResponse((r) => new URL(r.url()).pathname === "/api/v1/events");
    await page.goto("/playlists");
    await expect(page.getByRole("heading", { name: "You don't have access to this" })).toBeVisible();
    expect((await stream).status(), "the live event stream").toBe(200);
    await idle(page);
    let loads = 0;
    page.on("load", () => loads++);

    // Switched on while the page is open: the page follows without a reload.
    const on = await admin.patch(`/api/v1/roles/${made.role}`, { data: { playlists: true } });
    expect(on.status(), "switch on").toBe(200);
    await expect(sidebarLink).toBeVisible({ timeout: 20_000 });
    await expect(page.getByRole("heading", { level: 1, name: "Playlists" })).toBeVisible();
    const off = await admin.patch(`/api/v1/roles/${made.role}`, { data: { playlists: false } });
    expect(off.status(), "switch off").toBe(200);
    await expect(sidebarLink).toHaveCount(0, { timeout: 20_000 });
    await expect(page.getByRole("heading", { name: "You don't have access to this" })).toBeVisible();
    expect(loads, "page loads since the role changed").toBe(0);
  } finally {
    if (made.user) expect([204, 404]).toContain((await admin.delete(`/api/v1/users/${made.user}`)).status());
    if (made.role) expect([204, 404]).toContain((await admin.delete(`/api/v1/roles/${made.role}`)).status());
    await admin.dispose();
  }
});

test("the role dialog's Playlists switch saves", async ({ page }, info) => {
  lgOnly(info);
  const admin = await request.newContext({ baseURL: BASE });
  let roleId: number | undefined;
  try {
    const res = await admin.post("/api/v1/auth/login", { data: { username: process.env.E2E_USER, password: PASSWORD, client: "playwright" } });
    expect(res.status(), "admin sign-in").toBe(200);
    const roleName = unique(info, "Switch");
    const role = await admin.post("/api/v1/roles", { data: { name: roleName } });
    expect(role.status(), "create role").toBe(201);
    roleId = ((await role.json()) as { id: number }).id;
    const signedIn = await page.request.post("/api/v1/auth/login", { data: { username: process.env.E2E_USER, password: PASSWORD, client: "playwright" } });
    expect(signedIn.status(), "sign in").toBe(200);

    await page.goto("/admin/roles");
    const row = page.locator("li").filter({ has: page.getByRole("heading", { name: roleName }) });
    await row.getByRole("button", { name: `Edit ${roleName}` }).click();
    const dialog = page.getByRole("dialog", { name: `Edit ${roleName}` });
    const toggle = dialog.getByRole("switch", { name: "Playlists" });
    await expect(toggle).toBeChecked();
    await toggle.click();
    await dialog.getByRole("button", { name: "Save" }).click();
    await expect(dialog).toBeHidden();
    await expect(row).toContainText("No playlists");
    const saved = (await (await admin.get("/api/v1/roles")).json()) as { id: number; playlists: boolean }[];
    expect(saved.find((r) => r.id === roleId)?.playlists).toBe(false);
  } finally {
    if (roleId) expect([204, 404]).toContain((await admin.delete(`/api/v1/roles/${roleId}`)).status());
    await admin.dispose();
  }
});
