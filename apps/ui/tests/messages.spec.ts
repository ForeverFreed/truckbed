import AxeBuilder from "@axe-core/playwright";
import { expect, type Browser, type Locator, type Page, type TestInfo } from "@playwright/test";
import { WCAG_TAGS } from "./axe";
import { fakeLog, installDirectShell, leavePlayer, playDirect } from "./fakePlayer";
import { signIn } from "./fixtures";
import { test } from "./test";

/**
 * Messages to players (DESIGN.md §8, §10): someone who manages users writes to a viewer from
 * Server → Activity, and the viewer's player shows it over the picture while it keeps playing;
 * Stop takes a message the stopped notice shows; the player says when it was paused too long
 * and when the server is stopping. The tiers share one server, so these run on one tier, with
 * users of their own, and never message everyone watching (other specs' players would get it;
 * the API tests cover that route).
 */

const PASSWORD = process.env.E2E_PASSWORD ?? "";
const SENDER_NAME = "Sam Supervisor";

/** A name no other test, repeat or earlier run has used. */
const unique = (info: TestInfo, base: string) => `${base}-${info.repeatEachIndex}-${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;

/** The sample movie's id. */
async function sampleMovie(page: Page): Promise<number> {
  const res = await page.request.get("/api/v1/search?q=Test%20Pattern%20One&limit=5");
  expect(res.status()).toBe(200);
  const movie = ((await res.json()) as { id: number; title: string }[]).find((i) => i.title === "Test Pattern One");
  expect(movie, "sample movie (dev/scripts/gen-media.sh)").toBeTruthy();
  return movie!.id;
}

type Cast = { viewer: string; sender: string | null; ids: number[]; role: number | null };

/**
 * A viewer with no permissions, signed in on `page`; with `sender`, also an account whose role
 * only manages users (named `SENDER_NAME`). Made by the e2e admin; `cleanUp` deletes them.
 */
async function makeCast(page: Page, info: TestInfo, sender: boolean): Promise<Cast> {
  await signIn(page, process.env.E2E_USER ?? "");
  const cast: Cast = { viewer: unique(info, "msg-viewer"), sender: null, ids: [], role: null };
  const create = async (data: Record<string, unknown>) => {
    const res = await page.request.post("/api/v1/users", { data: { password: PASSWORD, ...data } });
    expect(res.status(), `create user ${String(data.username)}`).toBe(201);
    cast.ids.push(((await res.json()) as { id: number }).id);
  };
  await create({ username: cast.viewer });
  if (sender) {
    const role = await page.request.post("/api/v1/roles", { data: { name: unique(info, "Messengers"), permissions: ["manage_users"] } });
    expect(role.status()).toBe(201);
    cast.role = ((await role.json()) as { id: number }).id;
    cast.sender = unique(info, "msg-sender");
    await create({ username: cast.sender, displayName: SENDER_NAME, roleId: cast.role });
  }
  await signIn(page, cast.viewer);
  return cast;
}

async function cleanUp(browser: Browser, cast: Cast) {
  const context = await browser.newContext();
  try {
    const page = await context.newPage();
    await signIn(page, process.env.E2E_USER ?? "");
    for (const id of cast.ids) expect([204, 404]).toContain((await page.request.delete(`/api/v1/users/${id}`)).status());
    if (cast.role !== null) expect([204, 404]).toContain((await page.request.delete(`/api/v1/roles/${cast.role}`)).status());
  } finally {
    await context.close();
  }
}

async function axe(page: Page, what: string) {
  const results = await new AxeBuilder({ page }).withTags(WCAG_TAGS).analyze();
  expect(results.violations.map((v) => `${v.id}: ${v.help} (${v.nodes.length})`), `axe on ${what}`).toEqual([]);
}

/** Server → Activity as the sender, in a browser of its own, scrolled to the viewer's row. */
async function activityRow(browser: Browser, cast: Cast) {
  const context = await browser.newContext();
  const page = await context.newPage();
  await signIn(page, cast.sender!);
  await page.goto("/admin/activity");
  const row = page.getByRole("table", { name: "Playing now" }).getByRole("row").filter({ hasText: cast.viewer });
  // With other tests' streams listed, the table only renders the rows near the viewport.
  await expect(async () => {
    await page.evaluate(() => window.scrollTo(0, document.documentElement.scrollHeight));
    await expect(row).toBeVisible({ timeout: 1000 });
  }).toPass({ timeout: 15_000 });
  return { context, page, row };
}

/** Picks an action from the menu next to the playback's title. */
async function choose({ page, row }: { page: Page; row: Locator }, cast: Cast, action: "Message" | "Stop") {
  await row.getByRole("button", { name: `More actions for ${cast.viewer}, watching Test Pattern One` }).click();
  await page.getByRole("menuitem", { name: action, exact: true }).click();
}

/** The toasts' region, where a sent message or a stop is confirmed. */
const toasts = (page: Page) => page.getByRole("region", { name: /^Notifications/ });
/** Text shown over the picture (the live region says it too). */
const shown = (page: Page, text: string) => page.getByRole("paragraph").filter({ hasText: text });
const enginePaused = (page: Page) => page.evaluate(() => (window as unknown as { __fakePlayer: { paused: boolean } }).__fakePlayer.paused);
const liveRegion = (page: Page) => page.locator("[role=status][aria-live=polite]").filter({ hasText: "Message from" });

test("a message shows over the viewer's picture while it keeps playing, and Back or Dismiss closes it", async ({ page, browser }, info) => {
  const cast = await makeCast(page, info, true);
  try {
    const movie = await sampleMovie(page);
    await installDirectShell(page);
    await playDirect(page, movie);

    const sender = await activityRow(browser, cast);
    try {
      const send = async (text: string) => {
        await choose(sender, cast, "Message");
        const dialog = sender.page.getByRole("dialog", { name: `Message ${cast.viewer}` });
        await expect(dialog).toContainText("It shows over the picture while Test Pattern One keeps playing.");
        // An empty message isn't sent.
        await dialog.getByRole("button", { name: "Send" }).click();
        await expect(dialog.getByText("Write a message first.")).toBeVisible();
        if (text === "Dinner is ready") await axe(sender.page, "the message dialog");
        await dialog.getByRole("textbox", { name: "Message" }).fill(text);
        await dialog.getByRole("button", { name: "Send" }).click();
        await expect(dialog).toHaveCount(0);
        // The first one's toast may still show.
        await expect(toasts(sender.page).getByText(`Message sent to ${cast.viewer}`).last()).toBeVisible();
      };
      await send("Dinner is ready");

      // The viewer's player reports at once and shows it; playback carries on.
      const message = page.getByRole("complementary", { name: `Message from ${SENDER_NAME}` });
      await expect(message).toContainText("Dinner is ready", { timeout: 5000 });
      await expect(liveRegion(page)).toHaveText(`Message from ${SENDER_NAME}: Dinner is ready`);
      expect(await enginePaused(page)).toBe(false);
      await axe(page, "the player with a message showing");

      // A second one waits behind the first, in order.
      await send("Bring the popcorn");
      await expect(message).toContainText("1 more message");
      await page.keyboard.press("Escape");
      await expect(message).toContainText("Bring the popcorn");
      await expect(message).not.toContainText("more message");
      await expect(page, "Escape closed the message, not the player").toHaveURL(/\/play\/\d+/);
      await message.getByRole("button", { name: "Dismiss" }).click();
      await expect(message).toHaveCount(0);
      // The live region stays, emptied.
      await expect(page.locator("[role=status][aria-live=polite]").filter({ hasText: "Bring the popcorn" })).toHaveCount(0);
      expect(await enginePaused(page)).toBe(false);
      expect((await fakeLog(page)).loads, "the stream wasn't restarted").toHaveLength(1);
    } finally {
      await sender.context.close();
    }
    await leavePlayer(page);
  } finally {
    await cleanUp(browser, cast);
  }
});

test("Stop with a message: the viewer's stopped notice shows it, and Try again carries on", async ({ page, browser }, info) => {
  const cast = await makeCast(page, info, true);
  try {
    const movie = await sampleMovie(page);
    await installDirectShell(page);
    await playDirect(page, movie);

    const sender = await activityRow(browser, cast);
    try {
      await choose(sender, cast, "Stop");
      const dialog = sender.page.getByRole("dialog", { name: `Stop Test Pattern One for ${cast.viewer}?` });
      await dialog.getByRole("textbox", { name: "Message to the viewer (optional)" }).fill("Bandwidth is needed for a backup");
      await axe(sender.page, "the stop dialog");
      await dialog.getByRole("button", { name: "Stop", exact: true }).click();
      await expect(dialog).toHaveCount(0);
      await expect(toasts(sender.page).getByText("Stopped Test Pattern One")).toBeVisible();
    } finally {
      await sender.context.close();
    }

    const alert = page.getByRole("alert").filter({ hasText: "Playback was stopped by someone who manages this server." });
    await expect(alert).toBeVisible({ timeout: 15_000 });
    await expect(alert).toContainText(`Message from ${SENDER_NAME}`);
    await expect(alert).toContainText("Bandwidth is needed for a backup");
    await alert.getByRole("button", { name: "Try again" }).click();
    await expect.poll(async () => (await fakeLog(page)).loads.length, { message: "a new stream after Try again" }).toBe(2);
    await expect(page.getByRole("alert")).toHaveCount(0);
    await leavePlayer(page);
  } finally {
    await cleanUp(browser, cast);
  }
});

test("a playback the server ended for being paused too long says so, and Try again carries on", async ({ page, browser }, info) => {
  const cast = await makeCast(page, info, false);
  try {
    const movie = await sampleMovie(page);
    await installDirectShell(page);
    // The server's answer once the paused timeout has ended the session. Saving the setting
    // here would change it for every spec; the server side is covered by the API tests.
    let timedOut = false;
    await page.route(/\/api\/v1\/items\/\d+\/progress$/, async (route) => {
      const response = await route.fetch();
      const body = (await response.json()) as Record<string, unknown>;
      await route.fulfill({ response, json: timedOut ? { ...body, sessionEnded: true, sessionStopped: false, stopReason: "paused_timeout", stopMessage: null } : body });
    });
    await playDirect(page, movie);
    // Pause first: an answer that ends the session takes the controls away, Pause included.
    // The paused player's next report gets the answer.
    await page.getByRole("button", { name: "Pause", exact: true }).click();
    timedOut = true;
    const alert = page.getByRole("alert").filter({ hasText: "Playback stopped because it was paused for a long time." });
    await expect(alert).toBeVisible({ timeout: 15_000 });
    timedOut = false;
    await alert.getByRole("button", { name: "Try again" }).click();
    await expect.poll(async () => (await fakeLog(page)).loads.length, { message: "a new stream after Try again" }).toBe(2);
    expect((await fakeLog(page)).loads[1]!.startSec).toBe(12);
    await leavePlayer(page);
  } finally {
    await cleanUp(browser, cast);
  }
});

test("the server's notice that it is stopping shows over the picture until the server answers again", async ({ page, browser }, info) => {
  const cast = await makeCast(page, info, false);
  try {
    const movie = await sampleMovie(page);
    await installDirectShell(page);
    // The player's live feed ends with the server's last event, twice: a restart with no text
    // of the owner's, then a stop with one. After that, the real feed.
    const last = [
      { type: "server_stopping", restart: true, message: null },
      { type: "server_stopping", restart: false, message: "Back after the backup" },
    ];
    await page.route("**/api/v1/events", async (route) => {
      // The details page's own feed (the app shell's) isn't the player's.
      const event = /\/play\//.test(page.url()) ? last.shift() : undefined;
      if (!event) return route.continue();
      await route.fulfill({
        status: 200,
        headers: { "content-type": "text/event-stream" },
        body: `event: ready\ndata: {}\n\nevent: server\ndata: ${JSON.stringify(event)}\n\n`,
      });
    });
    // Away, but for the answers the test lets through, one at a time.
    let answers = 0;
    await page.route("**/health", (route) => {
      if (answers === 0) return route.fulfill({ status: 503, body: "" });
      answers--;
      return route.continue();
    });
    await playDirect(page, movie);

    const restarting = shown(page, "The server is restarting. Playback carries on when it's back.");
    await expect(restarting).toBeVisible();
    await expect(page.locator("[role=status][aria-live=polite]").filter({ hasText: "The server is restarting." })).toHaveCount(1);
    expect(await enginePaused(page), "playback carries on meanwhile").toBe(false);
    answers = 1;
    await expect(restarting).toHaveCount(0, { timeout: 10_000 });

    // The feed opened again and ended with the owner's text this time.
    const owners = shown(page, "Back after the backup");
    await expect(owners).toBeVisible();
    await expect(shown(page, "From the server")).toBeVisible();
    await axe(page, "the player with the server's notice");
    answers = 1;
    await expect(owners).toHaveCount(0, { timeout: 10_000 });
    expect(last, "both events were sent").toEqual([]);
    expect((await fakeLog(page)).loads, "nothing reloaded under the viewer").toHaveLength(1);
    await leavePlayer(page);
  } finally {
    await cleanUp(browser, cast);
  }
});

test("the player's live feed opens again after a proxy refused it, and brings a message", async ({ page, browser }, info) => {
  const cast = await makeCast(page, info, true);
  try {
    const movie = await sampleMovie(page);
    await installDirectShell(page);
    /** The page's feeds while the player is open: the details page's own (the app shell's) aren't the player's. */
    const inPlayer = (url: string) => new URL(url).pathname === "/api/v1/events" && /\/play\//.test(page.url());
    let feeds = 0;
    await page.route("**/api/v1/events", (route) => {
      if (!inPlayer(route.request().url()) || ++feeds > 1) return route.continue();
      return route.fulfill({ status: 502, contentType: "text/html", body: "<h1>502 Bad Gateway</h1>" });
    });
    const session = await playDirect(page, movie);
    await expect.poll(() => feeds, { message: "asked for again after the 502" }).toBe(2);
    const sender = await browser.newContext();
    try {
      const other = await sender.newPage();
      await signIn(other, cast.sender!);
      const sent = await other.request.post(`/api/v1/playback/${session}/message`, { data: { text: "Dinner is ready" } });
      expect(sent.ok(), `message: ${sent.status()}`).toBe(true);
    } finally {
      await sender.close();
    }
    await expect(shown(page, "Dinner is ready")).toBeVisible();
    await leavePlayer(page);
  } finally {
    await cleanUp(browser, cast);
  }
});
