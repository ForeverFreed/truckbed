import { expect, type Page } from "@playwright/test";
import { signIn } from "./fixtures";
import {
  BARE,
  candidate,
  detailsOpen,
  dialogOf,
  entryRow,
  fakeTitle,
  fields,
  fill,
  found,
  MATRIX,
  menuItem,
  moreActions,
  openFromMenu,
  openMovie,
  openTitle,
  refused,
  RELOADED,
  sample,
} from "./match";
import { toast } from "./plugin-slots";
import { Admin, forbidden, unique } from "./roles";
import { test } from "./test";
import { idle, settled } from "./wait";

/**
 * Fixing a wrong match on a title's page (docs/decisions.md, Fixing a wrong match; DESIGN.md §7.4):
 * who is offered it, what a search, a pick and taking one back send, and what the dialog says to
 * each answer. The answers are made up (`match.ts`), except where a test says it asks the server.
 * How the dialog looks and is reached at each size: match-layout.spec.ts.
 */

/** An answer that is held back until `release`. */
function held() {
  let release = () => {};
  const until = new Promise<void>((resolve) => (release = resolve));
  return { until, release: () => release() };
}

/** The title's name on its page. */
const heading = (page: Page, name: string) => page.getByRole("main").getByRole("heading", { level: 1, name, includeHidden: true });

test.describe("who is offered it", () => {
  test("not a role that doesn't manage libraries", async ({ page }, info) => {
    const admin = await Admin.open();
    try {
      const role = await admin.role({ name: unique(info, "Viewers"), fileDetails: true });
      const user = await admin.user(unique(info, "viewer"), role.id);
      const refusals = forbidden(page);
      await signIn(page, user.username);
      await detailsOpen(page);
      await page.goto(`/item/${await sample(page, "Test Pattern One", "movie")}`);
      await expect(page.getByText("Container", { exact: true }).first()).toBeVisible();
      await settled(page);
      await expect(page.getByRole("button", { name: "Fix match…" })).toHaveCount(0);
      await expect(page.getByText(/[Mm]atch/)).toHaveCount(0);
      await moreActions(page).click();
      await expect(menuItem(page, "Add to playlist…")).toBeVisible();
      await expect(menuItem(page, "Fix match…")).toHaveCount(0);
      expect(refusals, "requests the server refused").toEqual([]);
    } finally {
      await admin.close();
    }
  });

  test("not on an episode's page, whose details can be refreshed", async ({ page }) => {
    await signIn(page);
    await detailsOpen(page);
    const series = await sample(page, "Test Pattern Show", "series");
    const children = async (id: number) => (await (await page.request.get(`/api/v1/items/${id}/children`)).json()) as { id: number }[];
    const season = (await children(series))[0]!;
    await page.goto(`/item/${(await children(season.id))[0]!.id}`);
    await expect(page.getByRole("button", { name: "Refresh metadata" })).toBeVisible();
    await settled(page);
    await expect(page.getByRole("button", { name: "Fix match…" })).toHaveCount(0);
    await moreActions(page).click();
    await expect(menuItem(page, "Refresh metadata").last()).toBeVisible();
    await expect(menuItem(page, "Fix match…")).toHaveCount(0);
  });

  test("not in a card's menu", async ({ page }) => {
    await signIn(page);
    await page.goto("/library/1");
    const card = page.locator("main a[href^='/item/'][title]").first();
    await expect(card).toBeVisible();
    await settled(page);
    await card.focus();
    await page.keyboard.press(".");
    await expect(menuItem(page, "Refresh metadata")).toBeVisible();
    await expect(menuItem(page, "Fix match…")).toHaveCount(0);
  });
});

test("the technical details say where the match came from, and open the dialog", async ({ page }) => {
  await signIn(page);
  await detailsOpen(page);
  const title = await fakeTitle(page, await sample(page, "Test Pattern One", "movie"), { matchSource: "nfo" });
  for (const [matchSource, line] of [
    ["hand", "Matched by hand"],
    ["nfo", "Matched by an NFO file"],
    ["name", "Matched by the id in its folder or file name"],
    ["search", "Matched by a search"],
    [null, "No match recorded yet"],
  ] as const) {
    title.now = { ...title.now, matchSource };
    await openTitle(page, title);
    await expect(page.getByRole("main").getByText(line, { exact: true })).toBeVisible();
  }
  const opener = page.getByRole("main").getByRole("button", { name: "Fix match…" });
  await opener.click();
  await expect(entryRow(page, "The Matrix (1999)")).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(dialogOf(page)).toHaveCount(0);
  await expect(opener).toBeFocused();
});

test("the first search goes by the name on disk, and its answer fills the fields", async ({ page }) => {
  const { title, dialog } = await openMovie(page);
  await expect(dialog).toHaveAccessibleDescription(/Test Pattern One.*Matched by a search/);
  const { query, year } = fields(dialog);
  await expect(query).toHaveValue("matrix rip");
  await expect(year).toHaveValue("2001");
  await expect(query).toHaveAccessibleDescription(/tmdbid-603/);
  expect(title.calls.searches).toEqual([{ q: null, year: null }]);

  // What a row says: the title with its year, the original title when it differs, the overview, and which entry it is now.
  const matrix = entryRow(page, "The Matrix (1999)");
  await expect(matrix).toContainText(MATRIX.overview!);
  await expect(entryRow(page, /Reloaded/)).toHaveAccessibleName(/^The Matrix Reloaded \(2003\)\s*Current\s*Matrix 2$/);
  await expect(entryRow(page, BARE.title).last()).toHaveText(BARE.title);
  await expect(dialog.getByText("Current", { exact: true })).toHaveCount(1);
  // The provider's host isn't told which page asks.
  const poster = matrix.locator("img");
  await expect(poster).toHaveAttribute("referrerpolicy", "no-referrer");
  await expect(poster).toHaveAttribute("alt", "");
  await expect(poster).toHaveAttribute("loading", "lazy");
});

test("a search sends the text and the year typed, once, when it is submitted", async ({ page }) => {
  const slow = held();
  const { title, dialog } = await openMovie(page, {
    search: async (n) => {
      if (n === 1) await slow.until;
      return n === 0 ? found([RELOADED]) : found([MATRIX], { query: "The Matrix", year: 1999 });
    },
  });
  const { query, year, search } = fields(dialog);
  await expect(entryRow(page, /Reloaded/)).toBeVisible();
  await query.fill("  The Matrix ");
  await year.fill("1999");
  await idle(page);
  expect(title.calls.searches, "nothing is asked while typing").toHaveLength(1);
  await query.press("Enter");
  await expect(search).toHaveAttribute("aria-busy", "true");
  // Sent once, however often it is pressed.
  await query.press("Enter");
  await search.press("Enter");
  // The last search's entries stay, but can't be picked for this one.
  await expect(entryRow(page, /Reloaded/)).toBeDisabled();
  await entryRow(page, /Reloaded/).press("Enter");
  slow.release();
  await expect(entryRow(page, "The Matrix (1999)")).toBeEnabled();
  await expect(entryRow(page, /Reloaded/)).toHaveCount(0);
  expect(title.calls.searches.slice(1)).toEqual([{ q: "The Matrix", year: "1999" }]);
  expect(title.calls.picks).toEqual([]);

  // Without a year, and an id as a folder name has it.
  await query.fill("tmdbid-603");
  await year.fill("");
  await search.click();
  await expect.poll(() => title.calls.searches[2]).toEqual({ q: "tmdbid-603", year: null });
  await expect(query).toHaveValue("tmdbid-603");
  await expect(year).toHaveValue("");
});

test("text typed before the first answer stays, and searches at once", async ({ page }) => {
  const slow = held();
  const { title, dialog } = await openMovie(page, {
    search: async (n) => {
      if (n === 0) await slow.until;
      return found([MATRIX], n === 0 ? {} : { query: "The Matrix", year: null });
    },
  });
  const { query, year } = fields(dialog);
  await query.fill("The Matrix");
  await query.press("Enter");
  await expect(entryRow(page, "The Matrix (1999)")).toBeEnabled();
  slow.release();
  await settled(page);
  await expect(query).toHaveValue("The Matrix");
  await expect(year).toHaveValue("");
  expect(title.calls.searches).toEqual([
    { q: null, year: null },
    { q: "The Matrix", year: null },
  ]);
});

test("an empty title and an impossible year are said at their field, and nothing is sent", async ({ page }) => {
  const { title, dialog } = await openMovie(page);
  const { query, year, search } = fields(dialog);
  await expect(query).toHaveValue("matrix rip");
  await query.fill("  ");
  await year.fill("199");
  await search.click();
  await expect(query).toHaveAccessibleDescription("Enter a title or an id.");
  await expect(year).toHaveAccessibleDescription("Enter a year from 1000 to 9999, or leave it empty.");
  await expect(query).toBeFocused();
  await query.fill("The Matrix");
  await search.click();
  await expect(year).toBeFocused();
  await expect(query).toHaveAccessibleDescription(/tmdbid-603/);
  await idle(page);
  expect(title.calls.searches).toHaveLength(1);
});

test("a pick sends the entry, and the page shows the answer at once", async ({ page }) => {
  const answer = held();
  const refetch = held();
  let picked = false;
  const { title, dialog } = await openMovie(page, {
    pick: async () => {
      await answer.until;
      picked = true;
      return undefined;
    },
    // The new title comes from the pick's own answer: the title asked for again waits.
    detail: () => (picked ? refetch.until : Promise.resolve()),
  });
  const matrix = entryRow(page, "The Matrix (1999)");
  await matrix.click();
  await expect(matrix).toHaveAttribute("aria-busy", "true");
  await expect(entryRow(page, /Reloaded/)).toBeDisabled();
  await expect(fields(dialog).search).toBeDisabled();
  // Neither the pressed row nor another one sends anything more.
  await matrix.press("Enter");
  await entryRow(page, /Reloaded/).press("Enter");
  await fields(dialog).query.press("Enter");
  answer.release();
  await expect(dialog).toHaveCount(0);
  await expect(heading(page, "Entry 603")).toBeVisible();
  await expect(page.getByText("The new entry's story.")).toBeVisible();
  await expect(toast(page, "Matched with “The Matrix (1999)”")).toBeVisible();
  await expect(toast(page, "Its artwork follows in a moment.")).toBeVisible();
  await expect(moreActions(page)).toBeFocused();
  refetch.release();
  expect(title.calls.picks).toEqual([{ provider: "tmdb", id: "603" }]);
  expect(title.calls.searches).toHaveLength(1);

  // Opened again, it asks again, and offers the way back.
  await openFromMenu(page);
  await expect(dialog).toHaveAccessibleDescription(/Entry 603.*Matched by hand/);
  await expect.poll(() => title.calls.searches.length).toBe(2);
});

test("a pick that is answered after the dialog was closed still shows and says so", async ({ page }) => {
  const answer = held();
  const { title, dialog } = await openMovie(page, { pick: () => answer.until.then(() => undefined) });
  await entryRow(page, "The Matrix (1999)").click();
  await expect.poll(() => title.calls.picks.length).toBe(1);
  await page.keyboard.press("Escape");
  await expect(dialog).toHaveCount(0);
  answer.release();
  await expect(heading(page, "Entry 603")).toBeVisible();
  await expect(toast(page, "Matched with “The Matrix (1999)”")).toBeVisible();
});

test("picking the entry the title has says nothing of artwork to come", async ({ page }) => {
  const { title } = await openMovie(page);
  await entryRow(page, /Reloaded/).click();
  await expect(toast(page, "Matched with “The Matrix Reloaded (2003)”")).toBeVisible();
  await expect(toast(page, "Its artwork follows in a moment.")).toHaveCount(0);
  expect(title.calls.picks).toEqual([{ provider: "tmdb", id: "604" }]);
});

test("a series is told that its seasons and episodes follow, and the page follows the server's events", async ({ page }) => {
  await signIn(page);
  const event = held();
  let streams = 0;
  // The page's stream, with one event in it: the details of the title arrived. Another one is never answered.
  await page.route("**/api/v1/events", async (route) => {
    if (streams++ > 0) return;
    await event.until;
    await route.fulfill({
      contentType: "text/event-stream",
      body: `event: ready\ndata: {}\n\nevent: server\ndata: ${JSON.stringify({ type: "metadata_refreshed", itemId: title.id })}\n\n`,
    });
  });
  const title = await fakeTitle(page, await sample(page, "Test Pattern Show", "series"), { matchSource: "name" });
  await openTitle(page, title);
  const dialog = await openFromMenu(page);
  await expect(dialog).toHaveAccessibleDescription(/Test Pattern Show.*Matched by the id in its folder or file name/);
  await entryRow(page, "The Matrix (1999)").click();
  await expect(toast(page, "Its artwork, seasons and episodes follow in a moment.")).toBeVisible();
  await expect(heading(page, "Entry 603")).toBeVisible();
  await settled(page);

  const children = page.waitForResponse((r) => new URL(r.url()).pathname === `/api/v1/items/${title.id}/children`);
  title.now = { ...title.now, title: "Entry 603, refreshed" };
  await idle(page);
  await expect(heading(page, "Entry 603")).toBeVisible();
  event.release();
  await expect(heading(page, "Entry 603, refreshed")).toBeVisible();
  expect((await children).status()).toBe(200);
});

test("only a title matched by hand can go back to automatic matching", async ({ page }) => {
  const answer = held();
  const { title, dialog } = await openMovie(page, { takeBack: () => answer.until.then(() => undefined) }, { matchSource: "hand" });
  const back = dialog.getByRole("button", { name: "Back to automatic matching" });
  await back.click();
  await expect(back).toHaveAttribute("aria-busy", "true");
  await back.press("Enter");
  await expect(entryRow(page, "The Matrix (1999)")).toBeDisabled();
  answer.release();
  await expect(dialog).toHaveCount(0);
  await expect(heading(page, "Found By Itself")).toBeVisible();
  await expect(toast(page, "“Found By Itself” is matched automatically again")).toBeVisible();
  expect(title.calls.takenBack).toBe(1);
  expect(title.calls.picks).toEqual([]);

  await openFromMenu(page);
  await expect(entryRow(page, "The Matrix (1999)")).toBeVisible();
  await expect(back).toHaveCount(0);
});

test("an NFO file that sets the name is said above the entries", async ({ page }) => {
  const { dialog } = await openMovie(page, { search: (n) => found([MATRIX], { nfoTitle: n === 0 ? "My Own Cut" : null }) });
  const notice = dialog.getByText("An NFO file beside this title names it “My Own Cut”. It keeps that name, whichever entry you pick.");
  await expect(notice).toBeVisible();
  const [above, row] = [await notice.boundingBox(), await entryRow(page, "The Matrix (1999)").boundingBox()];
  expect(above!.y + above!.height).toBeLessThanOrEqual(row!.y);
  await fields(dialog).search.click();
  await expect(notice).toHaveCount(0);
});

test("a search without results says so and what to try", async ({ page }) => {
  const { dialog } = await openMovie(page, { search: (n) => (n === 0 ? found([], { query: "matrix rip" }) : found([MATRIX])) });
  await expect(dialog.getByText("Nothing found for “matrix rip”")).toBeVisible();
  await expect(dialog.getByText("Try another title, or leave the year out.")).toBeVisible();
  await expect(page.locator("[data-announcer]")).toHaveText("Nothing found for “matrix rip”");
  const { query, search } = fields(dialog);
  await query.fill("The Matrix");
  await search.click();
  await expect(entryRow(page, "The Matrix (1999)")).toBeVisible();
  await expect(page.locator("[data-announcer]")).toHaveText("1 entry found");
});

test("a poster that is missing or fails to load is a placeholder of the same size", async ({ page }) => {
  const { dialog } = await openMovie(page, { brokenPoster: RELOADED.posterUrl });
  const box = async (name: string | RegExp) => (await entryRow(page, name).last().locator("div").first().boundingBox())!;
  await expect(entryRow(page, "The Matrix (1999)").locator("img")).toHaveCSS("opacity", "1");
  const loaded = await box("The Matrix (1999)");
  expect(loaded.height / loaded.width).toBeCloseTo(1.5, 1);
  for (const name of [/Reloaded/, BARE.title]) {
    await expect(entryRow(page, name).last().locator("img")).toHaveCount(0);
    expect(await box(name)).toMatchObject({ width: loaded.width, height: loaded.height });
    // Its box can be told from the row, under the pointer too.
    const row = entryRow(page, name).last();
    for (const pointer of ["away", "over"]) {
      if (pointer === "over") await row.hover();
      else await dialog.getByRole("heading", { name: "Fix match" }).hover();
      await expect.poll(async () => (await fill(row)) !== (await fill(row.locator("div").first())), `the box shows, pointer ${pointer}`).toBe(true);
    }
  }
  await expect(dialog.getByRole("alert").filter({ hasText: /\S/ })).toHaveCount(0);
});

test.describe("a search that fails", () => {
  test("with the provider off, says so: the server's own answer", async ({ page }) => {
    await signIn(page);
    await page.goto(`/item/${await sample(page, "Test Pattern One", "movie")}`);
    await settled(page);
    const answer = page.waitForResponse((r) => new URL(r.url()).pathname.endsWith("/match/candidates"));
    const dialog = await openFromMenu(page);
    expect((await answer).status()).toBe(409);
    const error = dialog.getByRole("alert").filter({ hasText: "Fetching details from TMDB is turned off" });
    await expect(error).toContainText("Turn it on in the server's settings to search.");
    await expect(error.getByRole("button", { name: "Try again" })).toHaveCount(0);
    await expect(dialog.getByRole("button", { name: "Back to automatic matching" })).toHaveCount(0);
    // The way on, for someone who may change the setting. Back leads to the title again.
    await error.getByRole("link", { name: "Open the setting" }).click();
    await expect(page).toHaveURL(/\/admin\/libraries\?field=metadata\.tmdb_enabled$/);
    await page.goBack();
    await expect(heading(page, "Test Pattern One")).toBeVisible();
  });

  test("with the provider off, someone without the settings is told whom to ask", async ({ page }, info) => {
    const admin = await Admin.open();
    try {
      const role = await admin.role({ name: unique(info, "Librarians"), permissions: ["manage_libraries"] });
      const user = await admin.user(unique(info, "librarian"), role.id);
      await signIn(page, user.username);
      await page.goto(`/item/${await sample(page, "Test Pattern One", "movie")}`);
      await settled(page);
      const dialog = await openFromMenu(page);
      const error = dialog.getByRole("alert").filter({ hasText: "Fetching details from TMDB is turned off" });
      await expect(error).toContainText("Ask your server admin to turn it on.");
      await expect(error.getByRole("link")).toHaveCount(0);
    } finally {
      await admin.close();
    }
  });

  test("with the provider off, a pick can still be taken back", async ({ page }) => {
    const { title, dialog } = await openMovie(page, { search: () => refused(409, "metadata_off") }, { matchSource: "hand" });
    await expect(dialog.getByRole("alert").filter({ hasText: "Fetching details from TMDB is turned off" })).toBeVisible();
    await dialog.getByRole("button", { name: "Back to automatic matching" }).click();
    await expect(dialog).toHaveCount(0);
    expect(title.calls.takenBack).toBe(1);
  });

  for (const { status, code, says, does } of [
    { status: 502, code: "provider_key_refused", says: "TMDB refuses this server's API key", does: "Check the key in the server's settings." },
    { status: 503, code: "provider_unavailable", says: "TMDB isn't answering", does: "It can't be reached or is busy. Try again in a moment." },
    { status: 500, code: "internal", says: /^The server ran into a problem/, does: "" },
  ])
    test(`${code}: in plain words, what was typed stays, and Try again asks again`, async ({ page }) => {
      const { title, dialog } = await openMovie(page, { search: (n) => (n === 1 ? refused(status, code) : found([MATRIX])) });
      const { query, year, search } = fields(dialog);
      await query.fill("The Matrix");
      await year.fill("1999");
      await search.click();
      const error = dialog.getByRole("alert").filter({ has: page.getByRole("heading", { name: says }) });
      await expect(error).toContainText(does);
      await expect(query).toHaveValue("The Matrix");
      await expect(year).toHaveValue("1999");
      await expect(entryRow(page, "The Matrix (1999)")).toHaveCount(0);
      await error.getByRole("button", { name: "Try again" }).click();
      await expect(entryRow(page, "The Matrix (1999)")).toBeEnabled();
      // One request for each press: a failed search isn't repeated by itself.
      expect(title.calls.searches.slice(1)).toEqual([
        { q: "The Matrix", year: "1999" },
        { q: "The Matrix", year: "1999" },
      ]);
      // The button that had the focus is gone with the error.
      await expect(search).toBeFocused();
    });

  test("a refused query is said at the field", async ({ page }) => {
    const { dialog } = await openMovie(page, { search: (n) => (n === 1 ? refused(400, "bad_request", "That can't be searched for.") : found([MATRIX])) });
    const { query, search } = fields(dialog);
    await query.fill("???");
    await search.click();
    await expect(query).toHaveAccessibleDescription("The server didn't accept this: That can't be searched for.");
    await expect(query).toBeFocused();
    await expect(query).toHaveValue("???");
    await expect(dialog.getByRole("button", { name: "Try again" })).toHaveCount(0);
    await query.fill("The Matrix");
    await search.click();
    await expect(entryRow(page, "The Matrix (1999)")).toBeVisible();
    await expect(query).toHaveAccessibleDescription(/tmdbid-603/);
  });
});

test.describe("a pick that fails", () => {
  for (const { status, code, says, does } of [
    { status: 503, code: "provider_unavailable", says: "TMDB isn't answering", does: "It can't be reached or is busy. Try again in a moment." },
    { status: 503, code: "unavailable", says: "This title is being refreshed", does: "Try again in a moment." },
    { status: 502, code: "provider_key_refused", says: "TMDB refuses this server's API key", does: "Check the key in the server's settings." },
  ])
    test(`${code}: said at the entry, and Try again picks it again`, async ({ page }) => {
      const { title, dialog } = await openMovie(page, { pick: (n) => (n === 0 ? refused(status, code) : undefined) });
      const matrix = entryRow(page, "The Matrix (1999)");
      await matrix.click();
      const item = dialog.getByRole("listitem").filter({ has: page.getByText("The Matrix (1999)", { exact: true }) });
      await expect(item.getByRole("alert")).toHaveText(says);
      await expect(item.getByText(does, { exact: true })).toBeVisible();
      await expect(matrix).toHaveAccessibleDescription(new RegExp(says));
      await expect(matrix).toBeFocused();
      await expect(entryRow(page, /Reloaded/)).toBeEnabled();
      await item.getByRole("button", { name: "Try again" }).click();
      await expect(dialog).toHaveCount(0);
      await expect(heading(page, "Entry 603")).toBeVisible();
      expect(title.calls.picks).toEqual([
        { provider: "tmdb", id: "603" },
        { provider: "tmdb", id: "603" },
      ]);
    });

  test("entry_not_found: the way on is another search", async ({ page }) => {
    const { title, dialog } = await openMovie(page, {
      search: (n) => (n === 0 ? found([MATRIX, BARE]) : found([BARE])),
      pick: () => refused(422, "entry_not_found"),
    });
    await entryRow(page, "The Matrix (1999)").click();
    await expect(dialog.getByText("TMDB no longer has this entry", { exact: true })).toBeVisible();
    await expect(dialog.getByRole("button", { name: "Try again" })).toHaveCount(0);
    await dialog.getByRole("button", { name: "Search again" }).click();
    await expect(entryRow(page, "The Matrix (1999)")).toHaveCount(0);
    await expect(dialog.getByText("TMDB no longer has this entry")).toHaveCount(0);
    await expect(entryRow(page, BARE.title)).toBeEnabled();
    await expect(fields(dialog).search).toBeFocused();
    expect(title.calls.searches[1]).toEqual({ q: "matrix rip", year: "2001" });
  });

  test("metadata_off: the provider was turned off meanwhile", async ({ page }) => {
    const { dialog } = await openMovie(page, { pick: () => refused(409, "metadata_off") });
    await entryRow(page, "The Matrix (1999)").click();
    await expect(dialog.getByText("Fetching details from TMDB is turned off", { exact: true })).toBeVisible();
    await expect(dialog.getByRole("link", { name: "Open the setting" })).toHaveAttribute("href", "/admin/libraries?field=metadata.tmdb_enabled");
    await expect(dialog.getByRole("button", { name: "Try again" })).toHaveCount(0);
  });

  test("another search takes the error away", async ({ page }) => {
    const { dialog } = await openMovie(page, { pick: () => refused(503, "unavailable") });
    await entryRow(page, "The Matrix (1999)").click();
    const error = dialog.getByText("This title is being refreshed", { exact: true });
    await expect(error).toBeVisible();
    await fields(dialog).search.click();
    await expect(error).toHaveCount(0);
  });
});

test("taking a pick back that fails is said beside the button, which tries again", async ({ page }) => {
  const { title, dialog } = await openMovie(page, { takeBack: (n) => (n === 0 ? refused(503, "unavailable") : undefined) }, { matchSource: "hand" });
  const back = dialog.getByRole("button", { name: "Back to automatic matching" });
  await back.click();
  await expect(dialog.getByRole("alert").filter({ hasText: "This title is being refreshed" })).toBeVisible();
  await expect(back).toBeFocused();
  await dialog.getByRole("button", { name: "Try again" }).click();
  await expect(dialog).toHaveCount(0);
  expect(title.calls.takenBack).toBe(2);
});

test("the dialog whose code is gone after an update says so in a toast, and the page stays", async ({ page }) => {
  await signIn(page);
  const title = await fakeTitle(page, await sample(page, "Test Pattern One", "movie"), { matchSource: "search" });
  await openTitle(page, title);
  let asked = 0;
  await page.route("**/assets/FixMatch-*.js", (route) => {
    asked++;
    return route.fulfill({ status: 404, contentType: "text/plain", body: "Not found" });
  });
  const message = page.getByRole("region", { name: /^Notifications/ }).getByRole("listitem").filter({ hasText: "TruckBed needs a reload" });
  await moreActions(page).click();
  await menuItem(page, "Fix match…").click();
  await expect(message).toBeVisible();
  expect(asked).toBeGreaterThan(0);
  await expect(heading(page, "Test Pattern One")).toBeVisible();
  await expect(page.getByRole("alert").filter({ hasText: /\S/ })).toHaveCount(0);
  // Asked for again, it says so again.
  await message.getByRole("button", { name: "Dismiss" }).click();
  await expect(message).toHaveCount(0);
  await moreActions(page).click();
  await menuItem(page, "Fix match…").click();
  await expect(message).toBeVisible();

  await page.unroute("**/assets/FixMatch-*.js");
  const reloaded = page.waitForEvent("load");
  await message.getByRole("button", { name: "Reload" }).click();
  await reloaded;
  await expect(heading(page, "Test Pattern One")).toBeVisible();
  await settled(page);
  await openFromMenu(page);
  await expect(entryRow(page, "The Matrix (1999)")).toBeVisible();
});

test("a long list of entries is all there", async ({ page }) => {
  const many = Array.from({ length: 20 }, (_, i) => candidate(String(700 + i), `Entry number ${i + 1}`));
  const { title } = await openMovie(page, { search: () => found(many) });
  await expect(entryRow(page, /^Entry number/)).toHaveCount(20);
  await entryRow(page, "Entry number 20").click();
  await expect(heading(page, "Entry 719")).toBeVisible();
  expect(title.calls.picks).toEqual([{ provider: "tmdb", id: "719" }]);
});
