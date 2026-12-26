import { expect, type Locator, type Page } from "@playwright/test";
import { signIn } from "./fixtures";
import { hold } from "./hold";
import { test } from "./test";
import { idle, settled } from "./wait";

/**
 * A control works from the moment it shows, also while the code of its tooltip is on its way
 * (`Tooltip.tsx`): the control is the same element before and after, so it keeps the focus and
 * a press that is under way. What the top bar shows is faked: one server problem, and one
 * stream once a test says so.
 */

/** The top bar's button for one server problem. */
const problems = (page: Page) => page.getByRole("banner").getByRole("button", { name: "1 server problem" });
/** The top bar's link to what is playing. */
const streams = (page: Page) => page.getByRole("banner").getByRole("link", { name: "1 stream playing now" });

/** Signed in, on a page of the Server area, with the tooltip's code and the playback list held back. */
async function open(page: Page) {
  await signIn(page);
  // Keeps the live events out: the streams that other tests play arrive with them.
  await page.route("**/api/v1/events*", (route) => route.fulfill({ status: 503, body: "" }));
  await page.route("**/api/v1/system/problems", (route) => route.fulfill({ json: [{ code: "restart_required", severity: "warning", params: {} }] }));
  const playback = await hold(page, "**/api/v1/playback");
  const code = await hold(page, "**/assets/TooltipImpl-*.js");
  await page.goto("/admin/general");
  await expect(problems(page)).toBeVisible();
  await expect.poll(() => code.asked.length, "the tooltip's code is asked for").toBeGreaterThan(0);
  return {
    /** The playback list arrives, with one stream in it. */
    streamStarts: async () => {
      playback.release((route) => route.fulfill({ json: [{ id: "made-up" }] }));
      await expect(streams(page)).toBeVisible();
    },
    codeArrives: () => code.release((route) => route.continue()),
    /** The server doesn't have the code any more, after an update. */
    codeIsGone: async () => {
      const refused = page.waitForEvent("console", (m) => m.type() === "error" && m.location().url.includes("/TooltipImpl-"));
      code.release((route) => route.fulfill({ status: 404, contentType: "text/plain", body: "Not found" }));
      await refused;
    },
  };
}

/** Marks the control's element: a new one in its place wouldn't have the mark. */
const mark = (control: Locator) => control.evaluate((el) => el.setAttribute("data-marked", ""));
const expectSame = (control: Locator) => expect(control, "the element it was").toHaveAttribute("data-marked");

test("a control that shows up beside the focused one doesn't take its focus", async ({ page }) => {
  const { streamStarts, codeArrives } = await open(page);
  await problems(page).focus();
  // The link goes to the end of the bar, where the button was when it got the focus.
  await streamStarts();
  codeArrives();
  await expect(page.getByRole("tooltip")).toBeVisible();
  await expect(problems(page)).toBeFocused();
  await expect(page.getByRole("tooltip")).toHaveText("1 server problem");
});

const sidebar = (page: Page) => page.getByRole("complementary", { name: "Navigation" });
const MD = ["md"];
const WIDE = ["md", "lg", "tv"];
for (const { kind, tiers, control, name } of [
  { kind: "button that opens a popover", tiers: ["xs", ...WIDE], control: problems, name: "1 server problem" },
  { kind: "link", tiers: ["xs", ...WIDE], control: streams, name: "1 stream playing now" },
  { kind: "icon button", tiers: WIDE, control: (page: Page) => page.getByRole("banner").getByRole("button", { name: "Search" }), name: "Search" },
  // Only a sidebar that is collapsed to its icons has tooltips.
  { kind: "sidebar link", tiers: MD, control: (page: Page) => sidebar(page).getByRole("link", { name: "Home", exact: true }), name: "Home" },
])
  test(`a focused ${kind} keeps the focus when the tooltip's code arrives, and shows its tooltip`, async ({ page }, info) => {
    test.skip(!tiers.includes(info.project.name), "this tier's shell doesn't have it");
    const { streamStarts, codeArrives } = await open(page);
    await streamStarts();
    await control(page).focus();
    await mark(control(page));
    codeArrives();
    await expect(page.getByRole("tooltip", { name, exact: true })).toBeVisible();
    await expect(control(page)).toBeFocused();
    await expectSame(control(page));
  });

test("a focused control keeps the focus when the tooltip's code is gone", async ({ page }) => {
  await page.clock.install();
  const { codeIsGone } = await open(page);
  await problems(page).focus();
  await mark(problems(page));
  await codeIsGone();
  // Nothing on the page says that it did without. What comes after late code may wait for a timer in React.
  await idle(page);
  await page.clock.runFor(1000);
  await idle(page);
  await expect(problems(page)).toBeFocused();
  await expectSame(problems(page));
  await page.keyboard.press("Enter");
  await expect(page.getByRole("dialog", { name: "Server problems" })).toBeVisible();
});

test("a press that is under way when the tooltip's code arrives reaches the control, and leaves no tooltip", async ({ page }, info) => {
  const { streamStarts, codeArrives } = await open(page);
  await streamStarts();
  // The bar is complete: what else arrives in it moves the button away from under the press.
  if (info.project.name !== "xs") await expect(page.getByRole("banner").getByRole("button", { name: /^Account: / })).toBeVisible();
  await settled(page);
  const box = (await problems(page).boundingBox())!;
  await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
  await page.mouse.down();
  await expect(problems(page)).toBeFocused();
  codeArrives();
  // Radix marks what has a tooltip. (The button has the mark of its popover all the time.)
  await expect(streams(page)).toHaveAttribute("data-state", "closed");
  await idle(page);
  const tooltips = await page.getByRole("tooltip").count();
  await page.mouse.up();
  await expect(page.getByRole("dialog", { name: "Server problems" })).toBeVisible();
  expect(tooltips, "tooltips for the focus a press gives").toBe(0);
});
