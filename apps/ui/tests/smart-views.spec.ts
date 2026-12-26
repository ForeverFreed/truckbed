import { expect } from "@playwright/test";
import { signInAs } from "./fixtures";
import { test } from "./test";

test("saving one smart view too many names the limit and keeps the name", async ({ page }, info) => {
  await signInAs(page, `view-limit-${info.project.name}`);
  const libs = (await (await page.request.get("/api/v1/libraries")).json()) as { id: number; name: string }[];
  await page.goto(`/library/${libs.find((l) => l.name === "Movies")!.id}?sort=title&order=desc`);
  // What the server answers to the 101st view (crates/api/src/routes/views.rs).
  await page.route("**/api/v1/me/views", (route) =>
    route.request().method() === "POST" ? route.fulfill({ status: 409, json: { code: "view_limit", message: "you can keep at most 100 views; delete one first" } }) : route.fallback(),
  );
  await page.getByRole("button", { name: "Save view" }).click();
  const dialog = page.getByRole("dialog", { name: "Save this view" });
  const name = dialog.getByRole("textbox", { name: "Name" });
  await name.fill("Backwards");
  await name.press("Enter");
  await expect(dialog.getByRole("alert")).toHaveText("You have as many views as you can keep. Delete one first.");
  await expect(name).toHaveValue("Backwards");
});
