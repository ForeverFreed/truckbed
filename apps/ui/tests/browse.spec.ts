import { expect, test, type Page, type TestInfo } from "@playwright/test";

/**
 * Browse and details (DESIGN.md §6.2, §6.4, §7): filter chips and sort in
 * the URL, the grid/list toggle remembered per library, the list's sortable headers, card
 * keys, and the details page. Each tier signs in as its own viewer (dev/scripts/ui-e2e.sh)
 * and the tests run in order, because they change that user's remembered preferences.
 */
test.describe.configure({ mode: "serial" });

async function signIn(page: Page, info: TestInfo) {
  const res = await page.request.post("/api/v1/auth/login", {
    data: { username: `viewer-${info.project.name}`, password: process.env.E2E_PASSWORD, client: "playwright" },
  });
  expect(res.ok()).toBeTruthy();
}

async function libraryId(page: Page, name: string) {
  const libs = (await (await page.request.get("/api/v1/libraries")).json()) as { id: number; name: string }[];
  const lib = libs.find((l) => l.name === name);
  expect(lib, `${name} library`).toBeTruthy();
  return lib!.id;
}

/** Each card's main link (the caption link and the Play overlay are hidden from AT). */
const cards = (page: Page) => page.locator("main a[href^='/item/'][title]");

/** Open a card as a keyboard or remote user does (a click at its centre hits Play). */
async function open(page: Page, index = 0) {
  await cards(page).nth(index).focus();
  await page.keyboard.press("Enter");
}

test.beforeEach(async ({ page }, info) => {
  await signIn(page, info);
  // Start from no remembered views.
  const prefs = (await (await page.request.get("/api/v1/me/preferences")).json()) as Record<string, unknown>;
  await page.request.put("/api/v1/me/preferences", { data: { ...prefs, libraries: {} } });
});

test("filter chips narrow the grid and live in the URL", async ({ page }) => {
  const id = await libraryId(page, "Movies");
  await page.goto(`/library/${id}`);
  await expect(cards(page).first()).toBeVisible();
  const all = await cards(page).count();
  await page.getByRole("button", { name: "1080p", exact: true }).click();
  await expect(page).toHaveURL(/res=fhd/);
  await expect.poll(() => cards(page).count()).toBeLessThan(all);
  await page.reload();
  await expect(page.getByRole("button", { name: "1080p", exact: true })).toHaveAttribute("aria-pressed", "true");
  await page.getByRole("button", { name: "Clear filters" }).click();
  await expect(page).not.toHaveURL(/res=/);
  await expect.poll(() => cards(page).count()).toBe(all);
});

test("list view sorts by header and is remembered for the library", async ({ page }) => {
  const id = await libraryId(page, "Catalog");
  await page.goto(`/library/${id}`);
  await page.getByRole("button", { name: "List" }).click();
  await expect(page).toHaveURL(/view=list/);
  // A grid: its rows can be selected, and say so.
  const table = page.getByRole("grid", { name: "Titles" });
  await expect(table).toBeVisible();
  await expect(table).toHaveAttribute("aria-multiselectable", "true");
  // Virtualized: far fewer rows in the DOM than the 260 titles.
  const rows = table.locator("[role=row][aria-rowindex]");
  await expect(rows.first()).toBeVisible();
  expect(await rows.count()).toBeLessThan(100);
  await table.getByRole("button", { name: "Year" }).click();
  await expect(page).toHaveURL(/sort=release_date/);
  await expect(table.getByRole("columnheader", { name: /Year/ })).toHaveAttribute("aria-sort", "descending");
  // A column's width stops at the most its resize slider says it can take (touch screens have no handles).
  if (!(await page.evaluate(() => matchMedia("(pointer: coarse)").matches))) {
    const resize = table.getByRole("slider", { name: /Year/ });
    await resize.focus();
    for (let i = 0; i < 32; i++) await page.keyboard.press("Shift+ArrowRight");
    await expect(resize).toHaveAttribute("aria-valuenow", String(await resize.getAttribute("aria-valuemax")));
  }
  // Leaving and coming back without URL state restores the remembered view.
  await page.goto("/");
  await page.goto(`/library/${id}`);
  await expect(page).toHaveURL(/view=list/);
  await expect(page).toHaveURL(/sort=release_date/);
  // Enter on a row opens the item.
  await rows.first().focus();
  await page.keyboard.press("Enter");
  await expect(page).toHaveURL(/\/item\/\d+/);
  // A watched title says so in its row, in words a screen reader gets (not only a tick).
  const itemId = new URL(page.url()).pathname.split("/").pop();
  const marked = await page.request.post(`/api/v1/items/${itemId}/played`);
  expect(marked.ok()).toBeTruthy();
  await page.goto(`/library/${id}`);
  await expect(rows.first().getByText("Watched", { exact: true })).toHaveCount(1);
  const unmarked = await page.request.delete(`/api/v1/items/${itemId}/played`);
  expect(unmarked.ok()).toBeTruthy();
});

test("W on a focused card toggles watched, with Undo", async ({ page }) => {
  const id = await libraryId(page, "Movies");
  await page.goto(`/library/${id}?sort=release_date`);
  const card = cards(page).first();
  await expect(card).toBeVisible();
  const title = (await card.getAttribute("title"))!;
  const itemId = Number((await card.getAttribute("href"))!.split("/").pop());
  const played = async () =>
    ((await (await page.request.get(`/api/v1/items/${itemId}`)).json()) as { userData: { played: boolean } }).userData.played;
  const before = await played();
  await card.focus();
  await page.keyboard.press("w");
  await expect(page.getByText(new RegExp(`Marked .${title}. ${before ? "unwatched" : "watched"}`)).first()).toBeVisible();
  await expect.poll(played).toBe(!before);
  // Undo puts it back.
  await page.getByRole("button", { name: "Undo" }).first().click();
  await expect.poll(played).toBe(before);
});

test("a full stack of toasts keeps every Undo, and the next one waits for a place", async ({ page }) => {
  // The marks are answered here, so the shared server's watched state doesn't change.
  await page.route(/\/api\/v1\/items\/\d+\/played$/, (route) => route.fulfill({ status: 204 }));
  const id = await libraryId(page, "Movies");
  await page.goto(`/library/${id}?sort=release_date`);
  const all = cards(page);
  await expect(all.nth(3)).toBeVisible();
  const toasts = page.getByRole("region", { name: /Notifications/ }).getByRole("listitem");
  const toastOf = async (i: number) => {
    const title = (await all.nth(i).getAttribute("title"))!.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
    return toasts.filter({ hasText: new RegExp(`Marked .${title}. (un)?watched`) });
  };
  for (let i = 0; i < 4; i++) {
    await all.nth(i).focus();
    await page.keyboard.press("w");
    if (i < 3) await expect(await toastOf(i)).toBeVisible();
  }
  // Three shown, each with its Undo; the fourth waits instead of pushing out the first.
  await expect(toasts).toHaveCount(3);
  await expect(await toastOf(0)).toBeVisible();
  await expect(await toastOf(3)).toHaveCount(0);
  await (await toastOf(1)).getByRole("button", { name: "Dismiss" }).click();
  await expect(await toastOf(3)).toBeVisible();
  await expect(toasts).toHaveCount(3);
});

test("a watched mark shows on the card at once, and goes back when the server says no", async ({ page }) => {
  const id = await libraryId(page, "Movies");
  // The mark's answer waits until the test releases it, then fails; the server is never asked.
  let answer = () => {};
  const answered = new Promise<void>((resolve) => (answer = resolve));
  let marks = 0;
  await page.route(/\/api\/v1\/items\/\d+\/played$/, async (route) => {
    marks++;
    await answered;
    await route.fulfill({ status: 500, json: { code: "internal", message: "test" } });
  });
  // The refetch after the failure is held: what shows then is the rolled-back cache.
  let holdGrid = false;
  let gridHeld = 0;
  let releaseGrid = () => {};
  const gridReleased = new Promise<void>((resolve) => (releaseGrid = resolve));
  await page.route(new RegExp(`/api/v1/libraries/${id}/items\\?`), async (route) => {
    if (holdGrid) {
      gridHeld++;
      await gridReleased;
    }
    await route.fallback();
  });
  await page.goto(`/library/${id}?sort=release_date`);
  const card = cards(page).nth(1);
  await expect(card).toBeVisible();
  const check = card.getByText("Watched", { exact: true });
  const before = (await check.count()) > 0;
  await card.focus();
  await page.keyboard.press("w");
  await expect.poll(() => marks).toBe(1);
  // Still waiting for the answer: the card already shows the change.
  await expect(check).toHaveCount(before ? 0 : 1);
  holdGrid = true;
  answer();
  // The refetch starts once the failure is handled.
  await expect.poll(() => gridHeld).toBeGreaterThan(0);
  await expect(check).toHaveCount(before ? 1 : 0);
  // The mark is done when its refetch is: then it says it failed.
  releaseGrid();
  await expect(page.getByText("The server ran into a problem. Try again in a moment.", { exact: true }).first()).toBeVisible();
  await expect(check).toHaveCount(before ? 1 : 0);
});

test("the watched toast and its Undo outlive a card the change removes from the grid", async ({ page }) => {
  const id = await libraryId(page, "Movies");
  // After the mark, hold one of the page's refetches: the save isn't finished until every
  // refetch is, and by then the unwatched-only grid has dropped the card.
  let holding = false;
  let release = () => {};
  const held = new Promise<void>((resolve) => (release = resolve));
  await page.route("**/api/v1/libraries/*/filters", async (route) => {
    if (holding) await held;
    await route.fallback();
  });
  await page.goto(`/library/${id}?played=0&sort=release_date`);
  await expect(cards(page).first()).toBeVisible();
  const href = (await cards(page).first().getAttribute("href"))!;
  const card = page.locator(`main a[href='${href}'][title]`);
  const title = (await card.getAttribute("title"))!;
  const played = async () => {
    const res = await page.request.get(`/api/v1/items/${href.split("/").pop()}`);
    expect(res.ok()).toBeTruthy();
    return ((await res.json()) as { userData: { played: boolean } }).userData.played;
  };
  await card.focus();
  holding = true;
  await page.keyboard.press("w");
  await expect(card).toHaveCount(0);
  release();
  await expect(page.getByText(new RegExp(`Marked .${title}. watched`)).first()).toBeVisible();
  await expect.poll(played).toBe(true);
  await page.getByRole("button", { name: "Undo" }).first().click();
  await expect.poll(played).toBe(false);
  await expect(card).toBeVisible();
});

test("card menu opens from the keyboard", async ({ page }) => {
  const id = await libraryId(page, "Movies");
  await page.goto(`/library/${id}`);
  const card = cards(page).first();
  await card.focus();
  await page.keyboard.press("Shift+F10");
  // Phones get the menu as a bottom sheet (DESIGN.md §12.2): a dialog of buttons.
  const phone = page.viewportSize()!.width < 600;
  const menu = page.getByRole(phone ? "dialog" : "menu");
  await expect(menu).toBeVisible();
  await expect(menu.getByRole(phone ? "button" : "menuitem", { name: /Mark (un)?watched/ })).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(menu).toBeHidden();
});

test("series details offers a next episode action", async ({ page }) => {
  const id = await libraryId(page, "Shows");
  const pageData = (await (await page.request.get(`/api/v1/libraries/${id}/items`)).json()) as { items: { id: number }[] };
  const series = pageData.items[0]!.id;
  const next = (await (await page.request.get(`/api/v1/items/${series}/next-episode`)).json()) as { episode: { id: number } };
  await page.goto(`/item/${series}`);
  await expect(page.getByRole("link", { name: "Play next episode" })).toHaveAttribute("href", `/play/${next.episode.id}`);
});

test("episode overviews come with the episode list, not from a request per episode", async ({ page }) => {
  const id = await libraryId(page, "Shows");
  const shows = await page.request.get(`/api/v1/libraries/${id}/items`);
  expect(shows.ok()).toBeTruthy();
  const series = ((await shows.json()) as { items: { id: number }[] }).items[0]!.id;
  // The synthetic episodes have no overview: give the first one of each list a text.
  await page.route("**/api/v1/items/*/children", async (route) => {
    const response = await route.fetch();
    const list = (await response.json()) as { kind: string; overview?: string | null }[];
    if (list[0]?.kind === "episode") list[0].overview = "An overview from the episode list.";
    await route.fulfill({ response, json: list });
  });
  const details: string[] = [];
  page.on("request", (r) => {
    if (/\/api\/v1\/items\/\d+$/.test(new URL(r.url()).pathname)) details.push(new URL(r.url()).pathname);
  });
  await page.goto(`/item/${series}`);
  await expect(page.getByText("An overview from the episode list.")).toBeVisible();
  expect(details.filter((path) => path !== `/api/v1/items/${series}`)).toEqual([]);
});

test("a season tab controls the episode list as its tab panel", async ({ page }) => {
  const id = await libraryId(page, "Shows");
  const pageData = (await (await page.request.get(`/api/v1/libraries/${id}/items`)).json()) as { items: { id: number }[] };
  await page.goto(`/item/${pageData.items[0]!.id}`);
  const tab = page.getByRole("tab", { selected: true });
  await expect(tab).toBeVisible();
  const panel = page.getByRole("tabpanel");
  await expect(panel.getByRole("listitem").first()).toBeVisible();
  await expect(tab).toHaveAttribute("aria-controls", String(await panel.getAttribute("id")));
  await expect(panel).toHaveAttribute("aria-labelledby", String(await tab.getAttribute("id")));
});

test("details page: play, technical details remembered", async ({ page }) => {
  const id = await libraryId(page, "Movies");
  await page.goto(`/library/${id}`);
  await open(page);
  await expect(page).toHaveURL(/\/item\/\d+/);
  await expect(page.getByRole("main").getByRole("link", { name: /^(Play|Resume from)/ })).toBeVisible();
  const details = page.getByRole("button", { name: "Technical details" });
  await details.click();
  await expect(page.getByText("Container")).toBeVisible();
  await expect.poll(async () => ((await (await page.request.get("/api/v1/me/preferences")).json()) as { disclosure: { techDetails?: boolean } }).disclosure.techDetails).toBe(true);
  await page.reload();
  await expect(page.getByText("Container")).toBeVisible();
  await details.click();
});