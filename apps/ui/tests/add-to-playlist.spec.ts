import { expect } from "@playwright/test";
import { signInAs } from "./fixtures";
import { test } from "./test";
import { settled } from "./wait";

/** "Create and add" is two requests: when only the first gets through, trying again finishes the job (DESIGN.md §6.6). */

test("Create and add, tried again after the adding failed, fills the playlist it made", async ({ page }, info) => {
  await signInAs(page, `create-add-${info.project.name}-${info.repeatEachIndex}`);
  const mine = async () => (await (await page.request.get("/api/v1/playlists")).json()) as { id: number; name: string; itemCount: number }[];
  for (const p of await mine()) await page.request.delete(`/api/v1/playlists/${p.id}`);
  const found = (await (await page.request.get("/api/v1/search?q=Test%20Pattern%20One&limit=5")).json()) as { id: number; title: string }[];
  await page.goto(`/item/${found.find((i) => i.title === "Test Pattern One")!.id}`);
  await settled(page);

  let failing = true;
  let adds = 0;
  await page.route("**/api/v1/playlists/*/items", (route) => {
    adds += 1;
    return failing ? route.fulfill({ status: 500, json: { code: "internal", message: "no" } }) : route.fallback();
  });
  await page.getByRole("button", { name: /^More actions/ }).click();
  await page.getByRole("menuitem", { name: "Add to playlist…" }).or(page.getByRole("dialog").getByRole("button", { name: "Add to playlist…" })).click();
  const dialog = page.getByRole("dialog", { name: "Add to playlist" });
  const name = dialog.getByRole("textbox", { name: "New playlist" });
  await name.fill("Rainy days");
  const submit = dialog.getByRole("button", { name: "Create and add" });
  await submit.click();
  await expect(dialog.getByRole("alert").filter({ hasText: /\S/ })).toBeVisible();
  await expect(name).toHaveValue("Rainy days");
  expect((await mine()).map((p) => p.name)).toEqual(["Rainy days"]);

  // Fails a second time, then works.
  await submit.click();
  await expect.poll(() => adds).toBe(2);
  await expect(submit).not.toHaveAttribute("aria-disabled", "true");
  failing = false;
  await submit.click();
  await expect(dialog).toHaveCount(0);
  await expect(page.getByText("Added 1 title to “Rainy days”", { exact: true })).toBeVisible();
  expect((await mine()).map((p) => [p.name, p.itemCount])).toEqual([["Rainy days", 1]]);
});

test("another name after a failed add makes another playlist", async ({ page }, info) => {
  await signInAs(page, `create-other-${info.project.name}-${info.repeatEachIndex}`);
  const mine = async () => (await (await page.request.get("/api/v1/playlists")).json()) as { id: number; name: string; itemCount: number }[];
  for (const p of await mine()) await page.request.delete(`/api/v1/playlists/${p.id}`);
  const found = (await (await page.request.get("/api/v1/search?q=Test%20Pattern%20One&limit=5")).json()) as { id: number; title: string }[];
  await page.goto(`/item/${found.find((i) => i.title === "Test Pattern One")!.id}`);
  await settled(page);
  await page.route("**/api/v1/playlists/*/items", (route) => route.fulfill({ status: 500, json: { code: "internal", message: "no" } }), { times: 1 });
  await page.getByRole("button", { name: /^More actions/ }).click();
  await page.getByRole("menuitem", { name: "Add to playlist…" }).or(page.getByRole("dialog").getByRole("button", { name: "Add to playlist…" })).click();
  const dialog = page.getByRole("dialog", { name: "Add to playlist" });
  const name = dialog.getByRole("textbox", { name: "New playlist" });
  await name.fill("Rainy days");
  await dialog.getByRole("button", { name: "Create and add" }).click();
  await expect(dialog.getByRole("alert").filter({ hasText: /\S/ })).toBeVisible();
  await name.fill("Sunny days");
  await dialog.getByRole("button", { name: "Create and add" }).click();
  await expect(dialog).toHaveCount(0);
  expect((await mine()).map((p) => [p.name, p.itemCount]).sort()).toEqual([["Rainy days", 0], ["Sunny days", 1]]);
});
