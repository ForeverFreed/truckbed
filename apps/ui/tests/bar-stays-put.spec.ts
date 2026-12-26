import { expect, type Page } from "@playwright/test";
import { signIn } from "./fixtures";
import { hold } from "./hold";
import { sample } from "./match";
import { test } from "./test";
import { idle, opened, settled } from "./wait";

/**
 * The top bar and the phone's tab bar hold still while the shell's deferred pieces arrive
 * (DESIGN.md §5.1): what is there keeps its place, and the account button works from the first paint.
 * What the bar shows is faked: one server problem and one stream.
 */

const problems = (page: Page) => page.getByRole("banner").getByRole("button", { name: "1 server problem" });
const streams = (page: Page) => page.getByRole("banner").getByRole("link", { name: "1 stream playing now" });
const account = (page: Page) => page.getByRole("banner").getByRole("button", { name: /^Account: / });
const menu = (page: Page) => page.getByRole("menu", { name: /^Account/ });

/** An episode of the sample series: its page has a breadcrumb, or on a phone a way back. */
async function episode(page: Page) {
  const children = async (id: number) => {
    const res = await page.request.get(`/api/v1/items/${id}/children`);
    expect(res.status(), "children").toBe(200);
    return ((await res.json()) as { id: number }[])[0]!.id;
  };
  return children(await children(await sample(page, "Test Pattern Show", "series")));
}

/** Signed in on an episode's page, with the files of `piece` held back. */
async function open(page: Page, piece: string) {
  await signIn(page);
  // Keeps the live events out: the streams that other tests play arrive with them.
  await page.route("**/api/v1/events*", (route) => route.fulfill({ status: 503, body: "" }));
  await page.route("**/api/v1/system/problems", (route) => route.fulfill({ json: [{ code: "restart_required", severity: "warning", params: {} }] }));
  await page.route("**/api/v1/playback", (route) => route.fulfill({ json: [{ id: "made-up" }] }));
  const code = await hold(page, `**/assets/${piece}-*.js`);
  await page.goto(`/item/${await episode(page)}`);
  await expect(page.getByRole("banner").getByRole("link", { name: /^(Back to )?Season 1$/ })).toBeVisible();
  await expect(streams(page)).toBeVisible();
  if (piece !== "ProblemsIndicator") await expect(problems(page)).toBeVisible();
  await expect.poll(() => code.asked.length, `${piece} is asked for`).toBeGreaterThan(0);
  await settled(page);
  return {
    arrives: () => code.release((route) => route.continue()),
    /** The server doesn't have the file any more, after an update. */
    isGone: () => code.release((route) => route.fulfill({ status: 404, contentType: "text/plain", body: "Not found" })),
  };
}

/** Where every control of the top bar and the phone's tab bar is, by its name. */
const places = (page: Page) =>
  page.evaluate(() => {
    const controls = Array.from(document.querySelectorAll<HTMLElement>("header a, header button, nav a")).filter((el) => !el.closest("main, aside"));
    return Object.fromEntries(
      controls.map((el) => {
        const { x, y, width, height } = el.getBoundingClientRect();
        return [el.getAttribute("aria-label") ?? el.textContent ?? "", { x, y, width, height }];
      }),
    );
  });

const PHONE = "a phone has no account button: its Profile tab is the way there";

for (const { piece, there } of [
  { piece: "ProfileMenu", there: (page: Page) => expect(account(page)).toHaveAttribute("id", /./) },
  { piece: "ProblemsIndicator", there: (page: Page) => expect(problems(page)).toBeVisible() },
  // Radix marks what has a tooltip.
  { piece: "TooltipImpl", there: (page: Page) => expect(streams(page)).toHaveAttribute("data-state", "closed") },
])
  test(`nothing in the bars moves when ${piece} arrives`, async ({ page }, info) => {
    test.skip(info.project.name === "xs" && piece === "ProfileMenu", PHONE);
    const { arrives } = await open(page, piece);
    const before = await places(page);
    expect(Object.keys(before).length, "controls in the bars").toBeGreaterThan(1);
    arrives();
    await there(page);
    await idle(page);
    const after = await places(page);
    expect(Object.fromEntries(Object.keys(before).map((name) => [name, after[name]]))).toEqual(before);
  });

test.describe("the account button", () => {
  test.beforeEach(({}, info) => test.skip(info.project.name === "xs", PHONE));

  /** The menu is open under the button, with its entries. */
  async function expectMenu(page: Page) {
    await opened(menu(page));
    await expect(menu(page).getByRole("menuitem", { name: "Sign out" })).toBeVisible();
    const [button, list] = [(await page.locator("[data-marked]").boundingBox())!, (await menu(page).boundingBox())!];
    expect(list.y, "below the button").toBeGreaterThanOrEqual(button.y + button.height);
    expect(Math.abs(list.x + list.width - (button.x + button.width)), "at the button's edge").toBeLessThan(button.width);
  }

  test("is one element before and after its menu's code arrives, and keeps the focus", async ({ page }) => {
    const { arrives } = await open(page, "ProfileMenu");
    await expect(account(page)).toHaveAttribute("aria-haspopup", "menu");
    await expect(account(page)).toHaveAttribute("aria-expanded", "false");
    await account(page).focus();
    await account(page).evaluate((el) => el.setAttribute("data-marked", ""));
    arrives();
    await expect(account(page)).toHaveAttribute("id", /./);
    await expect(account(page)).toBeFocused();
    await expect(account(page)).toHaveAttribute("data-marked");
    // Nobody pressed it.
    await idle(page);
    await expect(menu(page)).toHaveCount(0);
    await page.keyboard.press("Enter");
    await expectMenu(page);
    await page.keyboard.press("Escape");
    await expect(menu(page)).toHaveCount(0);
    await expect(account(page)).toBeFocused();
  });

  for (const { press, how } of [
    { press: "a click", how: (page: Page) => account(page).click() },
    { press: "OK", how: (page: Page) => account(page).press("Enter") },
    { press: "two clicks", how: (page: Page) => account(page).click({ clickCount: 2 }) },
  ])
    test(`opens its menu when the code arrives after ${press}`, async ({ page }) => {
      const { arrives } = await open(page, "ProfileMenu");
      await account(page).evaluate((el) => el.setAttribute("data-marked", ""));
      await how(page);
      await expect(account(page), "says that it is at it").toHaveAttribute("aria-busy", "true");
      await expect(menu(page)).toHaveCount(0);
      arrives();
      await expectMenu(page);
      // As with the code there: a key marks the first entry, a pointer none.
      if (press === "OK") await expect(menu(page).getByRole("menuitem").first()).toBeFocused();
      else await expect(menu(page)).toBeFocused();
      await page.keyboard.press("Escape");
      await expect(menu(page)).toHaveCount(0);
      await expect(account(page)).toBeFocused();
      await expect(account(page)).not.toHaveAttribute("aria-busy");
    });

  test("opens its menu after a tap", async ({ page }, info) => {
    test.skip(info.project.name !== "md", "a touch screen: the md tier");
    const { arrives } = await open(page, "ProfileMenu");
    await account(page).evaluate((el) => el.setAttribute("data-marked", ""));
    await account(page).tap();
    arrives();
    await expectMenu(page);
    await idle(page);
    await expect(menu(page)).toBeVisible();
  });

  test("a press that is under way when the code arrives opens the menu once it is over", async ({ page }) => {
    const { arrives } = await open(page, "ProfileMenu");
    await account(page).evaluate((el) => el.setAttribute("data-marked", ""));
    const box = (await account(page).boundingBox())!;
    await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
    await page.mouse.down();
    arrives();
    await expect(account(page)).toHaveAttribute("id", /./);
    await page.mouse.up();
    await expectMenu(page);
    await idle(page);
    await expect(menu(page)).toBeVisible();
  });

  test("a press the viewer has moved on from opens nothing", async ({ page }) => {
    const { arrives } = await open(page, "ProfileMenu");
    await account(page).press("Enter");
    await page.getByRole("banner").getByRole("button", { name: "Search" }).focus();
    await expect(account(page)).toHaveAttribute("aria-busy", "false");
    arrives();
    await expect(account(page)).toHaveAttribute("id", /./);
    await idle(page);
    await expect(menu(page)).toHaveCount(0);
    await expect(page.getByRole("banner").getByRole("button", { name: "Search" })).toBeFocused();
  });

  test("whose menu's code is gone is a link in the same place, and a press it had is answered with a toast", async ({ page }) => {
    const { isGone } = await open(page, "ProfileMenu");
    const before = await places(page);
    await account(page).press("Enter");
    isGone();
    await expect(page.getByRole("region", { name: /^Notifications/ }).getByRole("listitem").filter({ hasText: "TruckBed needs a reload" })).toBeVisible();
    const link = page.getByRole("banner").getByRole("link", { name: "Profile" });
    await expect(link).toBeFocused();
    await expect(account(page)).toHaveCount(0);
    expect(Object.values(await places(page))).toEqual(Object.values(before));
    await page.keyboard.press("Enter");
    await expect(page).toHaveURL(/\/settings$/);
  });
});
