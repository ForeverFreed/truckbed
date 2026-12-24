import { expect, test } from "@playwright/test";
import { audit, trackErrors } from "./fixtures";

/**
 * What a new owner goes through: the Setup screen, the empty Home and the first library, on a
 * server nobody has set up (dev/scripts/ui-e2e.sh starts one per project, on ports of their own).
 * The path is one test: a server is set up once, and each screen follows from the one before it.
 * Every screen gets the checks of `audit` (axe, nothing wider than the page).
 */

/** What the script hands this project: the setup token from its server's config folder. */
const SETUP_TOKENS: Record<string, string | undefined> = {
  firstrun: process.env.E2E_FIRSTRUN_TOKEN,
  "firstrun-xs": process.env.E2E_FIRSTRUN_XS_TOKEN,
};
/** The sample media, where the server sees it. */
const MOVIES = `${process.env.E2E_MEDIA}/movies`;
const OWNER = { username: "owner", displayName: "Olive Owner", password: process.env.E2E_PASSWORD ?? "" };

/** Pictures for review, like the other specs' (/state/screens/e2e). */
const shot = (name: string, project: string) => ({ path: `/state/screens/e2e/firstrun-${name}-${project}.png`, fullPage: false });

// Before the path below, which leaves the Setup screen for good.
test("the Setup screen is accessible and fits the page", async ({ page }, info) => {
  test.fixme(info.project.name === "firstrun-xs", "axe, scrollable-region-focusable: on a phone the setup token's command scrolls sideways and the keyboard can't reach it (src/routes/Setup.tsx, the <pre>)");
  await page.goto("/");
  await expect(page.getByRole("heading", { level: 1, name: "Set up TruckBed" })).toBeVisible();
  await audit(page, "Setup", shot("setup", info.project.name));
});

test("a new owner sets the server up, adds a library and sees its titles", async ({ page }, info) => {
  const token = SETUP_TOKENS[info.project.name];
  expect(token, `the setup token of the ${info.project.name} server (dev/scripts/ui-e2e.sh)`).toBeTruthy();
  const errors = trackErrors(page);
  const screen = (name: string) => shot(name, info.project.name);

  await test.step("the Setup screen makes the admin account and signs it in", async () => {
    await page.goto("/");
    await expect(page.getByRole("heading", { level: 1, name: "Set up TruckBed" })).toBeVisible();
    await page.getByLabel("Setup token").fill(token!);
    await page.getByLabel("Username").fill(OWNER.username);
    await page.getByLabel("Display name").fill(OWNER.displayName);
    await page.getByLabel("Password", { exact: true }).fill(OWNER.password);
    await page.getByLabel("Confirm password").fill(OWNER.password);
    await page.getByRole("button", { name: "Create admin account" }).click();
    // Setup leads straight to the first library.
    await expect(page).toHaveURL(/\/admin\/libraries\?welcome=1$/);
    const me = await page.request.get("/api/v1/auth/me");
    expect(me.status(), "signed in after setup").toBe(200);
    expect(await me.json()).toMatchObject({ username: OWNER.username, displayName: OWNER.displayName });
  });

  const addLibrary = page.getByRole("dialog", { name: "Add library" });

  await test.step("Add library is open, and can wait", async () => {
    await expect(addLibrary).toBeVisible();
    await audit(page, "Add library after setup", screen("welcome"));
    await addLibrary.getByRole("button", { name: "Cancel" }).click();
    await expect(addLibrary).toBeHidden();
  });

  await test.step("Home has no libraries and offers to add one", async () => {
    await page.goto("/");
    await expect(page.getByRole("heading", { name: "No libraries yet" })).toBeVisible();
    await audit(page, "Home without libraries", screen("empty-home"));
    await page.getByRole("main").getByRole("link", { name: "Add library" }).click();
    await expect(addLibrary).toBeVisible();
  });

  await test.step("the folder picker reaches the sample movies from the root", async () => {
    await addLibrary.getByLabel("Name").fill("Films");
    await expect(addLibrary.getByRole("radio", { name: "Movies" })).toBeChecked();
    await addLibrary.getByRole("button", { name: "Browse" }).click();
    const picker = page.getByRole("dialog", { name: "Choose a folder" });
    await expect(picker).toBeVisible();
    let path = "";
    for (const folder of MOVIES.split("/").filter(Boolean)) {
      await picker.getByRole("button", { name: folder, exact: true }).click();
      path += `/${folder}`;
      await expect(picker.getByRole("textbox", { name: "Folder path" })).toHaveValue(path);
    }
    await expect(picker.getByRole("button", { name: "Test Pattern One (2024)" })).toBeVisible();
    await audit(page, "Folder picker", screen("folder-picker"));
    await picker.getByRole("button", { name: "Use this folder" }).click();
    await expect(picker).toBeHidden();
    await expect(addLibrary.getByRole("textbox", { name: "Folder 1" })).toHaveValue(MOVIES);
  });

  await test.step("the library is added and its scan finishes", async () => {
    await addLibrary.getByRole("button", { name: "Add and scan" }).click();
    await expect(addLibrary).toBeHidden();
    const library = page.getByRole("main").getByRole("listitem").filter({ has: page.getByRole("heading", { name: "Films" }) });
    await expect(library.getByText(/^Last scanned /)).toBeVisible();
    await audit(page, "Libraries after the scan", screen("libraries"));
  });

  await test.step("Home shows the new titles", async () => {
    await page.getByRole("navigation").getByRole("link", { name: "Home" }).first().click();
    await expect(page.getByRole("heading", { name: "Recently added in Films" })).toBeVisible();
    await expect(page.getByRole("main").getByRole("link", { name: /^Test Pattern One/ }).first()).toBeVisible();
    await audit(page, "Home with a library", screen("home"));
  });

  expect(errors).toEqual([]);
});
