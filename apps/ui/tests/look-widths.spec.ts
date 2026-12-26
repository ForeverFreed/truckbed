import { expect, type Locator } from "@playwright/test";
import { fakeLog, installDirectShell, leavePlayer } from "./fakePlayer";
import { openPlayer, showControls, signIn, signInAs } from "./fixtures";
import { test } from "./test";
import { opened, settled } from "./wait";

/**
 * Widths set by the design, not by the content, are half as wide again in 10-foot mode, like the
 * text in them (DESIGN.md §4.9.1): the player's panels and messages, tooltips, the volume slider,
 * and where the parts of a form or a notice wrap.
 */

const css = (what: Locator, property: "width" | "maxWidth" | "flexBasis") => what.evaluate((el, name) => Number.parseFloat(getComputedStyle(el)[name]), property);

test("the player's panels, menus and tooltips are as wide as designed", async ({ page }, info) => {
  const wider = info.project.name === "tv" ? 1.5 : 1;
  const phone = info.project.name === "xs";
  await signIn(page);
  const found = (await (await page.request.get("/api/v1/search?q=Test%20Pattern%20Show&limit=20")).json()) as { id: number; kind: string }[];
  const children = async (id: number) => (await (await page.request.get(`/api/v1/items/${id}/children`)).json()) as { id: number }[];
  const episode = (await children((await children(found.find((i) => i.kind === "series")!.id))[0]!.id))[0]!.id;
  await signInAs(page, `look-widths-${info.project.name}-${info.repeatEachIndex}`);
  await installDirectShell(page);
  await openPlayer(page, episode, { orResume: true });
  await expect.poll(async () => (await fakeLog(page)).loads.length).toBe(1);
  await showControls(page);
  await page.getByRole("button", { name: "Pause", exact: true }).click();

  const details = page.getByRole("button", { name: "Playback information" });
  await details.focus();
  const tooltip = page.locator("[data-radix-popper-content-wrapper] > *").filter({ hasText: "Playback information" });
  await expect(tooltip).toBeVisible();
  expect(await css(tooltip, "maxWidth"), "a tooltip at its widest").toBe(280 * wider);
  await page.keyboard.press("Enter");
  const panel = page.getByRole("complementary", { name: "Playback information" });
  await expect(panel).toBeVisible();
  // A phone is narrower than the panels: they take its width.
  if (!phone) {
    expect(await css(panel, "width"), "Playback info").toBe(420 * wider);
    const volume = page.getByRole("slider", { name: "Volume" }).locator("xpath=ancestor::*[@data-orientation][last()]/..");
    expect(await css(volume, "width"), "the volume slider with its padding").toBe(128 * wider);
  }
  await page.keyboard.press("i");
  await expect(panel).toHaveCount(0);

  await page.getByRole("button", { name: "Quality" }).click();
  const menu = page.getByRole(phone ? "dialog" : "menu", { name: "Quality" });
  await opened(menu);
  expect(await css(menu.locator("p").last(), "maxWidth"), "a line of text in a menu").toBe(320 * wider);
  await page.keyboard.press("Escape");
  await expect(menu).toHaveCount(0);

  type Engine = { __fakePlayer: { finish(): void; fail(kind: string): void } };
  await page.evaluate(() => (window as unknown as Engine).__fakePlayer.finish());
  const next = page.getByRole("complementary", { name: "Up next" });
  await expect(next).toBeVisible();
  if (!phone) expect(await css(next, "width"), "the next-episode prompt").toBe(360 * wider);
  await next.getByRole("button", { name: "Cancel" }).click();
  // The first failure asks for a converted stream; the second is said.
  const fail = () => page.evaluate(() => (window as unknown as Engine).__fakePlayer.fail("unsupported"));
  await fail();
  await expect.poll(async () => (await fakeLog(page)).loads.length).toBe(2);
  await fail();
  const failure = page.getByRole("alert");
  await expect(failure).toBeVisible();
  expect(await css(failure, "maxWidth"), "the failure message at its widest").toBe(560 * wider);
  await leavePlayer(page);
});

test("a message to the player is as wide as designed", async ({ page }, info) => {
  test.skip(info.project.name === "xs", "a phone is narrower than the message: it takes the phone's width");
  await signIn(page);
  const found = (await (await page.request.get("/api/v1/search?q=Test%20Pattern%20One&limit=5")).json()) as { id: number; title: string }[];
  await signInAs(page, `look-message-${info.project.name}-${info.repeatEachIndex}`);
  await installDirectShell(page);
  // The message comes with the answer to the player's report (DESIGN.md §8).
  await page.route("**/api/v1/items/*/progress", (route) =>
    route.fulfill({ json: { sessionStopped: false, sessionEnded: false, messages: [{ id: 1, senderName: "Sam", sentAt: Date.now(), text: "Dinner in ten minutes." }] } }),
  );
  await openPlayer(page, found.find((i) => i.title === "Test Pattern One")!.id, { orResume: true });
  await expect.poll(async () => (await fakeLog(page)).loads.length).toBe(1);
  // Nothing is reported before the playback has a position.
  await page.keyboard.press("5");
  const box = page.getByText("Dinner in ten minutes.").first().locator("xpath=../..");
  await expect(box).toBeVisible();
  expect(await css(box, "width")).toBe(info.project.name === "tv" ? 630 : 420);
  await leavePlayer(page);
});

test("where a form's fields and a sign-in method's text wrap", async ({ page }, info) => {
  const wider = info.project.name === "tv" ? 1.5 : 1;
  await signIn(page);
  await page.goto("/admin/notifications");
  await page.getByRole("button", { name: "Add destination" }).first().click();
  const dialog = page.getByRole("dialog", { name: "Add destination" });
  await dialog.getByRole("radio", { name: "Telegram" }).click();
  // Two fields side by side where there is room: each a row's child.
  const field = dialog.getByLabel("Chat id").locator("xpath=..");
  expect(await css(field, "flexBasis"), "a field beside another").toBe(220 * wider);
  await page.goto("/settings/security");
  const method = page.getByRole("main").getByText("Two-step sign-in", { exact: true }).last();
  await expect(method).toBeVisible();
  await settled(page);
  const line = page.locator("[class*='_statusLine']").first();
  expect(await css(line, "flexBasis"), "a sign-in method's icon and text").toBe(260 * wider);
  expect(await css(line.locator("[class*='_statusText']"), "flexBasis"), "its text beside the icon").toBe(200 * wider);
});
