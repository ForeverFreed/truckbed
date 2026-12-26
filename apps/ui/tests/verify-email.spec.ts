import { expect } from "@playwright/test";
import { signIn } from "./fixtures";
import { hold, refuse } from "./hold";
import { test } from "./test";

/** The page an email confirmation link opens (DESIGN.md §11.1), when the server is slow or failing. */

test("Try again on the confirmation page shows that it is trying, and that it worked", async ({ page }) => {
  await page.route("**/api/v1/auth/verify-email", refuse(500, "internal", "disk on fire"));
  await page.goto("/verify-email?token=once");
  const retry = page.getByRole("button", { name: "Try again" });
  await expect(retry).toBeVisible();

  await page.unroute("**/api/v1/auth/verify-email");
  const second = await hold(page, "**/api/v1/auth/verify-email", "POST");
  await retry.click();
  await expect.poll(() => second.asked.length).toBe(1);
  await expect(page.getByText("Confirming your email address…")).toBeVisible();
  await expect(page.getByRole("alert")).toHaveCount(0);
  await expect(retry).toHaveCount(0);

  second.release((route) => route.fulfill({ status: 204, body: "" }));
  await expect(page.getByRole("heading", { name: "Email address confirmed" })).toBeVisible();
  expect(second.asked, "the token is sent once more, and no more").toHaveLength(1);
});

test("a second failure is said again", async ({ page }) => {
  await page.route("**/api/v1/auth/verify-email", refuse(500, "internal", "disk on fire"));
  await page.goto("/verify-email?token=twice");
  const retry = page.getByRole("button", { name: "Try again" });
  await expect(retry).toBeVisible();
  const again = page.waitForResponse((r) => r.url().endsWith("/auth/verify-email"));
  await retry.click();
  await again;
  await expect(page.getByRole("alert")).toBeVisible();
});

test("signed out, the confirmation stays on the page until its link is followed", async ({ page }) => {
  const confirming = await hold(page, "**/api/v1/auth/verify-email", "POST");
  await page.goto("/verify-email?token=stays");
  await expect.poll(() => confirming.asked.length).toBe(1);
  // The app knows that nobody is signed in. While it asks that again, no signed-out page shows, so
  // the question stays unanswered: a page that asked it would be gone for good.
  const whoAmI = await hold(page, "**/api/v1/auth/me");
  confirming.release((route) => route.fulfill({ status: 204, body: "" }));
  await expect(page.getByRole("heading", { name: "Email address confirmed" })).toBeVisible();
  await page.getByRole("link", { name: "Sign in" }).click();
  await expect(page.getByLabel("Password", { exact: true })).toBeVisible();
  expect(whoAmI.asked, "confirming an address signs nobody in").toHaveLength(0);
});

test("signed in, the confirmation asks for the account again, which has the new address", async ({ page }) => {
  await signIn(page);
  const confirming = await hold(page, "**/api/v1/auth/verify-email", "POST");
  await page.goto("/verify-email?token=mine");
  await expect.poll(() => confirming.asked.length).toBe(1);
  const whoAmI = await hold(page, "**/api/v1/auth/me");
  confirming.release((route) => route.fulfill({ status: 204, body: "" }));
  await expect.poll(() => whoAmI.asked.length).toBe(1);
  await expect(page.getByRole("heading", { name: "Email address confirmed" })).toBeVisible();
  await expect(page.getByRole("link", { name: "Go to your profile" })).toBeVisible();
  whoAmI.release((route) => route.continue());
});
