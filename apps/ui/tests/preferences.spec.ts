import { expect, type Page, type Request } from "@playwright/test";
import { signIn, signInAs } from "./fixtures";
import { hold } from "./hold";
import { test } from "./test";
import { unique } from "./unique";
import { settled } from "./wait";

/**
 * Preferences follow an account to every device, and a device's copy can be old (docs/decisions.md,
 * "Preferences are saved field by field"): a change is sent as what it changed and nothing else,
 * so what was changed on another device meanwhile holds. Two pages are the two devices, and each
 * test has an account of its own: preferences belong to the account.
 */

const PREFERENCES = "/api/v1/me/preferences";
const SAVES = `**${PREFERENCES}`;

type Preferences = { autoplayNext: boolean; subtitleColor: string; subtitleEdge: string; libraries: Record<string, { view: string }> };

/** What the server has. */
async function stored(page: Page) {
  const res = await page.request.get(PREFERENCES);
  expect(res.status(), "preferences").toBe(200);
  return (await res.json()) as Preferences;
}

const isSave = (request: Request) => request.url().endsWith(PREFERENCES) && request.method() !== "GET";

test("two devices that change different preferences both keep theirs", async ({ page, browser }, info) => {
  const account = unique(info, "prefs-fields");
  await signInAs(page, account);
  const context = await browser.newContext();
  try {
    const other = await context.newPage();
    await signIn(other, account);
    // Both have their copy before either changes anything.
    const autoplay = (device: Page) => device.getByRole("switch", { name: "Play the next episode automatically" });
    const radio = (device: Page, name: string) => device.getByRole("radio", { name, exact: true });
    await page.goto("/settings/playback");
    await expect(autoplay(page)).toBeChecked();
    await other.goto("/settings/subtitles");
    await expect(radio(other, "White")).toBeChecked();
    await settled(page);
    await settled(other);

    // The other device saves while this one's change is on its way.
    const saves = await hold(page, SAVES, "PATCH");
    await autoplay(page).click();
    await expect.poll(() => saves.asked.length).toBe(1);
    await radio(other, "Yellow").click();
    await expect.poll(async () => (await stored(other)).subtitleColor).toBe("yellow");
    saves.release((route) => route.continue());
    await expect.poll(async () => (await stored(page)).autoplayNext).toBe(false);
    expect((await stored(page)).subtitleColor, "changed on the other device meanwhile").toBe("yellow");
    expect(saves.asked[0]!.postDataJSON()).toEqual({ autoplayNext: false });

    // The other device's copy still says that episodes follow each other.
    const next = other.waitForRequest(isSave);
    await radio(other, "Raised").click();
    expect((await next).postDataJSON()).toEqual({ subtitleEdge: "raised" });
    await expect.poll(async () => (await stored(other)).subtitleEdge).toBe("raised");

    await page.goto("/settings/subtitles");
    await expect(radio(page, "Yellow")).toBeChecked();
    await expect(radio(page, "Raised")).toBeChecked();
    await other.goto("/settings/playback");
    await expect(autoplay(other)).not.toBeChecked();
  } finally {
    await context.close();
  }
});

test("two devices that change two libraries' views both keep theirs", async ({ page, browser }, info) => {
  const account = unique(info, "prefs-views");
  await signInAs(page, account);
  const res = await page.request.get("/api/v1/libraries");
  expect(res.status()).toBe(200);
  const libraries = (await res.json()) as { id: number; name: string }[];
  const idOf = (name: string) => {
    const library = libraries.find((l) => l.name === name);
    expect(library, `${name} library (dev/scripts/ui-e2e.sh)`).toBeTruthy();
    return String(library!.id);
  };
  const [movies, catalog] = [idOf("Movies"), idOf("Catalog")];
  const context = await browser.newContext();
  try {
    const other = await context.newPage();
    await signIn(other, account);
    const list = (device: Page) => device.getByRole("grid", { name: "Titles" });
    const grid = (device: Page) => device.getByRole("main").getByRole("button", { name: "Grid", exact: true });
    for (const [device, library] of [[page, movies], [other, catalog]] as const) {
      await device.goto(`/library/${library}`);
      await expect(grid(device)).toHaveAttribute("aria-pressed", "true");
      await settled(device);
    }
    for (const [device, library] of [[page, movies], [other, catalog]] as const) {
      const save = device.waitForRequest(isSave);
      await device.getByRole("main").getByRole("button", { name: "List", exact: true }).click();
      const body = (await save).postDataJSON() as Partial<Preferences>;
      expect(Object.keys(body)).toEqual(["libraries"]);
      expect(Object.keys(body.libraries!), "only the library whose view changed").toEqual([library]);
      await expect.poll(async () => (await stored(device)).libraries[library]?.view).toBe("list");
    }
    expect(Object.keys((await stored(page)).libraries).sort()).toEqual([movies, catalog].sort());

    await page.goto(`/library/${catalog}`);
    await expect(list(page)).toBeVisible();
    await other.goto(`/library/${movies}`);
    await expect(list(other)).toBeVisible();
  } finally {
    await context.close();
  }
});
