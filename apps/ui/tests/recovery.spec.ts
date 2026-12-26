import { expect, type Page } from "@playwright/test";
import { audit, openPlayer, setUp, signIn } from "./fixtures";
import { test } from "./test";
import { settled } from "./wait";

/**
 * The app survives what goes wrong around it (DESIGN.md §9): a background refetch that fails
 * leaves the page alone, and a part of the app that can't be loaded any more (chunk names change
 * with every build, and the server only has its own) ends in a message with Reload. Everything
 * here is faked in the browser; the server isn't changed.
 */

/**
 * The viewer comes back to the tab after a while away: what the page knows has gone stale, and
 * TanStack Query asks for it again. Only the page's date moves on; its timers run as before.
 */
async function comeBackLater(page: Page) {
  await page.clock.setSystemTime(Date.now() + 10 * 60_000);
  await page.evaluate(() => document.dispatchEvent(new Event("visibilitychange", { bubbles: true })));
}

const isSetup = (url: string) => new URL(url).pathname === "/api/v1/setup";

test("a server that can't answer whether it is set up doesn't take the running app away", async ({ page }) => {
  await signIn(page);
  await page.goto("/search");
  const box = page.getByRole("main").getByRole("searchbox");
  await expect(box).toBeVisible();
  await settled(page);
  // The element itself: a page taken away and put back would have a new one.
  const before = (await box.elementHandle())!;

  await page.route("**/api/v1/setup", (route) => route.abort("connectionrefused"));
  // Who is signed in is asked again at the same moment, so its answer shows the refetch happened.
  const me = page.waitForResponse((r) => new URL(r.url()).pathname === "/api/v1/auth/me");
  await comeBackLater(page);
  expect((await me).status()).toBe(200);
  await settled(page);

  await expect(page.getByRole("alert")).toHaveCount(0);
  expect(await before.evaluate((el) => el.isConnected), "the page is the same one").toBe(true);
});

test("first-run setup keeps what was typed when a refetch fails", async ({ page }) => {
  await page.route("**/api/v1/setup", (route) => route.fulfill({ json: { setupRequired: true } }));
  await page.goto("/");
  const username = page.getByLabel("Username");
  await username.fill("owner");
  await settled(page);

  await page.unroute("**/api/v1/setup");
  await page.route("**/api/v1/setup", (route) => route.abort("connectionrefused"));
  const failed = page.waitForEvent("requestfailed", (r) => isSetup(r.url()));
  await comeBackLater(page);
  await failed;
  await settled(page);

  // The form's own error region is there all the time, with nothing in it.
  await expect(page.getByRole("alert").filter({ hasText: /\S/ })).toHaveCount(0);
  await expect(username).toHaveValue("owner");
});

/** A details page's own Play or Resume. */
const playLink = (page: Page) => page.getByRole("main").getByRole("link", { name: /^(Play|Resume)/ }).first();

/**
 * After a server update the file of module `name` is gone, as the server answers it. Each lazy
 * module is a file named after it; `asked` counts the requests, so a renamed one can't go unnoticed.
 */
async function chunkGone(page: Page, name: string) {
  const files = `**/assets/${name}-*.js`;
  const gone = { asked: 0, restore: () => page.unroute(files) };
  await page.route(files, (route) => {
    gone.asked++;
    return route.fulfill({ status: 404, contentType: "text/plain", body: "Not found" });
  });
  return gone;
}

test("a page whose code is gone after an update says so, and Reload brings it back", async ({ page }, info) => {
  await signIn(page);
  await page.goto("/");
  const card = page.locator("main a[href^='/item/'][title]").first();
  await expect(card).toBeVisible();
  await settled(page);

  // As a keyboard or remote user does (a click at a card's center hits Play).
  const openCard = async () => {
    await card.focus();
    await page.keyboard.press("Enter");
  };

  const gone = await chunkGone(page, "Item");
  await openCard();
  const message = page.getByRole("alert").filter({ hasText: "TruckBed needs a reload" });
  await expect(message).toBeVisible();
  expect(gone.asked).toBeGreaterThan(0);
  const reload = message.getByRole("button", { name: "Reload" });
  await expect(reload).toBeFocused();
  await audit(page, "a page whose code is gone", { path: `/state/screens/recovery/${info.project.name}-page.png`, fullPage: false });
  // The rest of the app is still there: the way home works, and the page fails again as it did.
  await page.goBack();
  await expect(card).toBeVisible();
  await expect(message).toHaveCount(0);
  await openCard();
  await expect(reload).toBeFocused();

  await gone.restore();
  const reloaded = page.waitForEvent("load");
  await page.keyboard.press("Enter");
  await reloaded;
  await expect(page).toHaveURL(/\/item\/\d+$/);
  await expect(page.getByRole("main").getByRole("heading", { level: 1 })).toBeVisible();
  await expect(message).toHaveCount(0);
});

/** The pieces the shell loads after the page: gone, the page works without them. */
for (const { piece, tiers } of [
  // Nothing on a phone's Libraries page has a tooltip.
  { piece: "TooltipImpl", tiers: ["lg", "tv", "md"] },
  { piece: "Toast", tiers: ["lg", "tv", "md", "xs"] },
  { piece: "LiveEvents", tiers: ["lg", "tv", "md", "xs"] },
  { piece: "ProblemsIndicator", tiers: ["lg", "tv", "md", "xs"] },
  // A phone has no account menu: its Profile tab is the way there.
  { piece: "ProfileMenu", tiers: ["lg", "tv", "md"] },
])
  test(`the page stays when the shell's ${piece} is gone after an update`, async ({ page }, info) => {
    test.skip(!tiers.includes(info.project.name), "this tier's shell doesn't have it");
    await signIn(page);
    const gone = await chunkGone(page, piece);
    await page.goto("/libraries");
    const heading = page.getByRole("main").getByRole("heading", { level: 1, name: "Libraries" });
    await expect(heading).toBeVisible();
    await expect.poll(() => gone.asked, { message: "the piece was asked for" }).toBeGreaterThan(0);
    await settled(page);
    await expect(heading).toBeVisible();
    await expect(page.getByRole("alert")).toHaveCount(0);
    // The shell still leads elsewhere, the viewer's settings included.
    if (info.project.name === "xs") await page.getByRole("link", { name: "Profile" }).click();
    else if (piece === "ProfileMenu") await page.getByRole("banner").getByRole("link", { name: "Profile" }).click();
    else await page.getByRole("navigation", { name: "Main" }).getByRole("link", { name: "Home", exact: true }).click();
    await expect(page).toHaveURL(info.project.name === "xs" || piece === "ProfileMenu" ? /\/settings$/ : /\/$/);
    await audit(page, `a shell whose ${piece} is gone`, { path: `/state/screens/recovery/${info.project.name}-shell-${piece}.png`, fullPage: false });
  });

test("the command palette whose code is gone says so in a toast, and the page stays", async ({ page }) => {
  await signIn(page);
  await page.goto("/search");
  const box = page.getByRole("main").getByRole("searchbox");
  await box.fill("pattern");
  await settled(page);
  const gone = await chunkGone(page, "CommandPalette");
  const toast = page.getByRole("region", { name: /^Notifications/ }).getByRole("listitem").filter({ hasText: "TruckBed needs a reload" });
  await page.keyboard.press("Control+k");
  await expect(toast).toBeVisible();
  expect(gone.asked).toBeGreaterThan(0);
  await expect(page.getByRole("alert")).toHaveCount(0);
  await expect(box).toHaveValue("pattern");
  // Its Reload brings the palette back.
  await gone.restore();
  const reloaded = page.waitForEvent("load");
  await toast.getByRole("button", { name: "Reload" }).click();
  await reloaded;
  await expect(box).toHaveValue("pattern");
  await page.keyboard.press("Control+k");
  await expect(page.getByRole("combobox")).toBeFocused();
});

test("the player outside the app's shell gets the same message when its code is gone", async ({ page }, info) => {
  await signIn(page);
  await page.goto("/item/1");
  await settled(page);
  const gone = await chunkGone(page, "Player");
  await playLink(page).click();
  const message = page.getByRole("alert").filter({ hasText: "TruckBed needs a reload" });
  await expect(message.getByRole("button", { name: "Reload" })).toBeFocused();
  expect(gone.asked).toBeGreaterThan(0);
  await expect(page).toHaveURL(/\/play\/\d+/);
  await audit(page, "a player whose code is gone", { path: `/state/screens/recovery/${info.project.name}-player.png`, fullPage: false });
});

test("a player whose engine is gone after an update says so at once, with Reload", async ({ page }, info) => {
  const movie = await setUp(page, `recovery-engine-${info.project.name}`);
  // hls.js and its glue (src/player/hls.ts), asked for when a stream first needs them.
  const gone = await chunkGone(page, "hls");
  await openPlayer(page, movie, { orResume: true });
  const message = page.getByRole("alert").filter({ hasText: "TruckBed needs a reload" });
  await expect(message).toBeVisible();
  expect(gone.asked, "asked for once: trying again can't help").toBe(1);
  await expect(message.getByRole("button", { name: "Reload" })).toBeFocused();
  await audit(page, "a player whose engine is gone", { path: `/state/screens/recovery/${info.project.name}-engine.png`, fullPage: false });

  await gone.restore();
  const reloaded = page.waitForEvent("load");
  await page.keyboard.press("Enter");
  await reloaded;
  await expect(page).toHaveURL(/\/play\/\d+/);
  // Playing: the engine has the stream's length. (The first segment is a conversion, which a busy machine takes a while over.)
  await expect.poll(async () => Number(await page.getByRole("slider", { name: "Seek" }).getAttribute("aria-valuemax")), { timeout: 15_000 }).toBeGreaterThan(19);
  await expect(message).toHaveCount(0);
  // The session ends with the page.
  await page.goto("/");
});
